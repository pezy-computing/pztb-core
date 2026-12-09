//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The slave agent: its driver, sequencer, data monitor, access count
//! monitor and agent, as pzvip_corebus's slave driver, sequencer, data
//! monitor, access count monitor and agent.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};

use verald::bnum::types::U1024;
use verald::prelude::*;
use verald::random::{urandom, urandom_range};
use verald::tb::runtime::fork_scope;
use verald_vip_common::{DelayConfig, Memory, resize};

use crate::config::{PzCoreBusConfig, PzCoreBusContext};
use crate::item::{PzCoreBusItem, PzCoreBusItemHandle, request_ended};
use crate::monitor::PzCoreBusSlaveMonitor;
use crate::signals::keep;
use crate::waiter::{PzCoreBusItemWaiters, PzCoreBusMonitorPort};
use crate::{PzCoreBusProfile, PzCoreBusResponseType, pzcorebus_if, pzcorebus_pkg};

#[clocking]
struct CommandCb {
    #[clock]
    clk: Clock,
    #[modport]
    bus: pzcorebus_if::SlaveMcmd,
}

#[clocking]
struct DataCb {
    #[clock]
    clk: Clock,
    #[modport]
    bus: pzcorebus_if::SlaveMdata,
}

#[clocking]
struct ResponseCb {
    #[clock]
    clk: Clock,
    #[modport(init(sresp_valid = false))]
    bus: pzcorebus_if::SlaveSresp,
}

/// A request channel's accept, as the slave drives it.
trait AcceptChannel {
    fn valid(&self) -> bool;
    /// The accept as last set.
    fn accept(&self) -> bool;
    fn set_accept(&mut self, accept: bool);
    async fn cycles(&mut self, n: u32);
    /// Ticks until the valid is high (at least one tick).
    async fn until_valid(&mut self);
}

impl AcceptChannel for CommandCb {
    fn valid(&self) -> bool {
        self.bus.mcmd_valid
    }

    fn accept(&self) -> bool {
        self.bus.scmd_accept
    }

    fn set_accept(&mut self, accept: bool) {
        self.bus.scmd_accept = accept;
    }

    async fn cycles(&mut self, n: u32) {
        self.ticks(u64::from(n)).await;
    }

    async fn until_valid(&mut self) {
        self.tick_until(|c| c.bus.mcmd_valid).await;
    }
}

impl AcceptChannel for DataCb {
    fn valid(&self) -> bool {
        self.bus.mdata_valid
    }

    fn accept(&self) -> bool {
        self.bus.sdata_accept
    }

    fn set_accept(&mut self, accept: bool) {
        self.bus.sdata_accept = accept;
    }

    async fn cycles(&mut self, n: u32) {
        self.ticks(u64::from(n)).await;
    }

    async fn until_valid(&mut self) {
        self.tick_until(|c| c.bus.mdata_valid).await;
    }
}

/// A response being driven, and the beats it has driven.
struct Active {
    item: PzCoreBusItemHandle,
    queue: u32,
    beat: usize,
    beats: usize,
    unit_enables: Vec<u64>,
}

impl Active {
    fn new(item: PzCoreBusItemHandle, queue: u32, config: &PzCoreBusConfig) -> Self {
        let (beats, unit_enables) = {
            let it = item.borrow();
            let beats = if it.needs_response_data() {
                it.burst_length as usize
            } else {
                1
            };
            (beats, it.response_unit_enables(config))
        };
        Active {
            item,
            queue,
            beat: 0,
            beats,
            unit_enables,
        }
    }
}

impl ResponseCb {
    /// Drives the beat `response` is at, the last of a piece of it when
    /// `piece_last`. The signals not in use (of width 0) are left
    /// undriven.
    fn drive_beat(&mut self, response: &Active, piece_last: bool, config: &PzCoreBusConfig) {
        let item = response.item.borrow();
        let beat = response.beat;
        let with_data = item.response_type == PzCoreBusResponseType::ResponseWithData;
        let b = &mut self.bus;
        b.sresp_valid = true;
        b.sresp = item.response_type;
        if config.params.id_width > 0 {
            b.sid = resize(
                &keep(&item.id, config.params.id_width, config),
                pzcorebus_pkg::ID_WIDTH,
            );
        }
        b.serror = item.error.get(beat).copied().unwrap_or(false);
        if with_data && let Some(data) = item.response_data.get(beat) {
            b.sdata = resize(
                &keep(data, config.params.data_width, config),
                pzcorebus_pkg::MAX_DATA_WIDTH,
            );
        }
        if config.params.response_info_width > 0 {
            let info = item.response_info.get(beat).copied().unwrap_or(0);
            b.sinfo = resize(
                &keep(&info, config.params.response_info_width, config),
                pzcorebus_pkg::RESPONSE_INFO_WIDTH,
            );
        }
        if config.is_memory_h() {
            let enable = response.unit_enables.get(beat).copied().unwrap_or(0);
            b.sresp_uniten = resize(
                &keep(&enable, config.unit_enable_width(), config),
                pzcorebus_pkg::UNIT_ENABLE_WIDTH,
            );
        }
        if config.is_memory() {
            let last: u8 = if !with_data {
                0b11
            } else {
                u8::from(piece_last) << 1 | u8::from(beat + 1 == response.beats)
            };
            let last = if config.params.profile == PzCoreBusProfile::MemoryL {
                last & 0b01
            } else {
                last
            };
            b.sresp_last = resize(&last, 2);
        }
    }

    /// Drives `sresp_valid` low now.
    fn drive_idle(&mut self) {
        self.bus.sresp_valid = false;
        self.drive();
    }
}

/// The accept delays of a request channel, in the order its requests came:
/// a valid seen before its item's delay is here draws one from the
/// configuration, and that item's delay is skipped when it comes
/// (pzvip_corebus's `preceded_accept_delay`).
#[derive(Default)]
struct AcceptDelays {
    delays: RefCell<VecDeque<u32>>,
    preceded: Cell<usize>,
}

impl AcceptDelays {
    fn push(&self, delay: u32) {
        self.delays.borrow_mut().push_back(delay);
    }

    fn next(&self, config: impl FnOnce() -> DelayConfig) -> u32 {
        let mut delays = self.delays.borrow_mut();
        while self.preceded.get() > 0 && delays.pop_front().is_some() {
            self.preceded.set(self.preceded.get() - 1);
        }
        delays.pop_front().unwrap_or_else(|| {
            self.preceded.set(self.preceded.get() + 1);
            config().pick()
        })
    }

    fn clear(&self) {
        self.delays.borrow_mut().clear();
        self.preceded.set(0);
    }
}

/// What the driver's threads share: the accept delays, the items taken
/// waiting for their start delays, and those whose responses may start,
/// with the queue they go in (their ID, or one queue in order).
struct Queues {
    command_accept: AcceptDelays,
    data_accept: AcceptDelays,
    taken: Fifo<PzCoreBusItemHandle>,
    started: Fifo<(u32, PzCoreBusItemHandle)>,
}

impl Default for Queues {
    fn default() -> Self {
        Queues {
            command_accept: AcceptDelays::default(),
            data_accept: AcceptDelays::default(),
            taken: Fifo::new(),
            started: Fifo::new(),
        }
    }
}

impl Queues {
    fn clear(&self) {
        self.command_accept.clear();
        self.data_accept.clear();
        self.taken.clear();
        self.started.clear();
    }
}

/// Answers the requests its sequence sends back (the monitor's items,
/// their responses randomized in place): it accepts the commands and the
/// data with the items' accept delays, starts each response its start
/// delay after its request ends, and drives the responses in the
/// configuration's order, outstanding and interleaved as it allows. The
/// items' events are the monitor's, which watches the same bus: the
/// driver triggers none.
///
/// The command accept is held low while the non-posted requests waiting
/// for their responses are at `outstanding_non_posted_accesses`, and,
/// with `use_force_command_accept_low`, while `force_command_accept_low`
/// is set; the data accept with `use_force_data_accept_low`, while
/// `force_data_accept_low` is set. The responses of the items marked
/// `drop_response` (by the monitor, while the knob is set, or by the
/// sequence) are dropped, and the responses are held back while
/// `block_sending_response` is set.
#[component(driver)]
pub struct PzCoreBusSlaveDriver {
    #[context]
    context: PzCoreBusContext,
    #[seq_item_port]
    port: SeqItemPort<PzCoreBusItemHandle>,
    clk: Clock,
    command: CommandCb,
    data: DataCb,
    response: ResponseCb,
    queues: Queues,
}

#[component(driver)]
impl Component for PzCoreBusSlaveDriver {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let path = context.config().driver_if;
        let clk = format!("{path}.clk");
        let clk = Some(clk.as_str());
        let bus = Some(path);
        let command: CommandCb = scope.clocking_with(CommandCbPaths {
            clk,
            bus,
            ..Default::default()
        })?;
        // Follows the bus's reset: `run` stops at its assertion, and starts
        // at its release, the first time too.
        scope.reset(&format!("{path}.rst"))?;
        Ok(PzCoreBusSlaveDriver {
            port: SeqItemPort::new(),
            clk: command.clk,
            command,
            data: scope.clocking_with(DataCbPaths {
                clk,
                bus,
                ..Default::default()
            })?,
            response: scope.clocking_with(ResponseCbPaths {
                clk,
                bus,
                ..Default::default()
            })?,
            queues: Queues::default(),
            context,
        })
    }

    async fn run(&mut self, _run_context: &mut RunContext) -> Result<(), TestError> {
        let d = self;
        let context = &d.context;
        let config = context.config();
        let q = &d.queues;
        let clk = d.clk;
        fork_scope(async |scope| {
            scope.fork(receive_thread(&d.port, q));
            scope.fork(accept_thread(
                &mut d.command,
                &q.command_accept,
                AcceptRule {
                    default: || config.default_command_accept.get(),
                    delay: || config.command_accept_delay.get(),
                    blocked: || command_accept_blocked(context),
                    every_cycle: config.use_force_command_accept_low
                        || config.outstanding_non_posted_accesses > 0,
                },
            ));
            if config.is_memory() {
                scope.fork(accept_thread(
                    &mut d.data,
                    &q.data_accept,
                    AcceptRule {
                        default: || config.default_data_accept.get(),
                        delay: || config.data_accept_delay.get(),
                        blocked: || {
                            config.use_force_data_accept_low && config.force_data_accept_low.get()
                        },
                        every_cycle: config.use_force_data_accept_low,
                    },
                ));
            }
            scope.fork(start_delay_thread(clk, q, config));
            scope.fork(response_thread(&mut d.response, &q.started, config));
        })
        .await;
        unreachable!("the channels' threads never end")
    }

    /// At a reset: the items in flight are dropped (the monitor ends them),
    /// the accepts at rest and the response's valid low.
    fn reset(&mut self, _reset_context: &mut ResetContext) {
        self.queues.clear();
        let config = self.context.config();
        self.command.set_accept(config.default_command_accept.get());
        self.command.drive();
        if config.is_memory() {
            self.data.set_accept(config.default_data_accept.get());
            self.data.drive();
        }
        self.response.init();
    }
}

/// Whether the command accept is held low: by the outstanding limit, or
/// forced.
fn command_accept_blocked(context: &PzCoreBusContext) -> bool {
    let config = context.config();
    let limit = u64::from(config.outstanding_non_posted_accesses);
    (config.use_force_command_accept_low && config.force_command_accept_low.get())
        || (limit > 0 && context.status().access_count.ongoing_non_posted_accesses >= limit)
}

/// Takes each item as it comes: its accept delays to the request channels,
/// and a non-posted request's to its start delay, unless its response is
/// dropped.
async fn receive_thread(port: &SeqItemPort<PzCoreBusItemHandle>, q: &Queues) {
    loop {
        // The agent connects the port: neither fails.
        let item = port
            .get_next_item()
            .await
            .expect("the driver's port is connected");
        port.item_done().expect("the driver's port is connected");
        let item = item.borrow().clone();
        // A request a reset cut short, sent after it.
        if item.ended() {
            continue;
        }
        let non_posted = {
            let it = item.borrow();
            q.command_accept.push(it.command_accept_delay);
            for &delay in &it.data_accept_delay {
                q.data_accept.push(delay);
            }
            it.is_non_posted_request() && !it.drop_response
        };
        if non_posted {
            q.taken.push(item);
        }
    }
}

/// How an accept is driven.
struct AcceptRule<D, L, B> {
    /// Its value at rest.
    default: D,
    /// How its delay is drawn when no item gives it.
    delay: L,
    /// Whether it is held low.
    blocked: B,
    /// Whether `blocked` is looked at every cycle; otherwise the thread
    /// sleeps until a valid.
    every_cycle: bool,
}

/// A request channel's accept: at rest high, it goes low for the delay
/// after each valid; at rest low, it goes high for one cycle after the
/// delay. Held low while blocked.
async fn accept_thread<C, D, L, B>(cb: &mut C, delays: &AcceptDelays, rule: AcceptRule<D, L, B>)
where
    C: AcceptChannel,
    D: Fn() -> bool,
    L: Fn() -> DelayConfig,
    B: Fn() -> bool,
{
    loop {
        if rule.every_cycle {
            cb.cycles(1).await;
            if (rule.blocked)() {
                cb.set_accept(false);
                continue;
            }
            if !cb.valid() {
                continue;
            }
        } else {
            cb.until_valid().await;
        }
        let delay = delays.next(&rule.delay);
        if (rule.default)() {
            // Accepted at this edge, or at the next once raised.
            if !cb.accept() {
                cb.set_accept(true);
                cb.cycles(1).await;
            }
            if delay > 0 {
                cb.set_accept(false);
                cb.cycles(delay).await;
                cb.set_accept(true);
            }
        } else {
            cb.cycles(delay).await;
            cb.set_accept(true);
            cb.cycles(1).await;
            cb.set_accept(false);
        }
    }
}

/// The start delays of the responses, in one thread: the items wait in a
/// queue per response queue, and each counts its delay down, an edge at a
/// time from its request's end, at once with the others, as a slave
/// processes its requests in parallel. A queue's first starts at 0, and the
/// next in its queue as soon as it is first with its delay out: the
/// responses keep their queue's order.
async fn start_delay_thread(clk: Clock, q: &Queues, config: &PzCoreBusConfig) {
    let mut waiting: BTreeMap<u32, VecDeque<(PzCoreBusItemHandle, u32)>> = BTreeMap::new();
    loop {
        if waiting.is_empty() {
            q.taken.peek().await;
        }
        while let Some(item) = q.taken.try_get() {
            let (queue, delay) = {
                let it = item.borrow();
                (queue_of(&it, config), it.start_delay)
            };
            waiting.entry(queue).or_default().push_back((item, delay));
        }
        for (&queue, items) in &mut waiting {
            // The firsts whose delays are out start, in order.
            while let Some((item, 0)) = items.front()
                && request_ended(item, config)
            {
                let (item, _) = items.pop_front().expect("a first item");
                q.started.push((queue, item));
            }
            // The others count down, each from its request's end.
            for (item, left) in items.iter_mut() {
                if *left > 0 && request_ended(item, config) {
                    *left -= 1;
                }
            }
        }
        waiting.retain(|_, items| !items.is_empty());
        if !waiting.is_empty() {
            clk.edge().await;
        }
    }
}

/// The queue a response waits in: its ID, or one for all in order.
fn queue_of(item: &PzCoreBusItem, config: &PzCoreBusConfig) -> u32 {
    if config.in_order_response { 0 } else { item.id }
}

/// The response channel: the first of each queue becomes active, within
/// the outstanding limit; one active response is chosen (any, out of order;
/// the oldest, in order) and drives some of its beats (all, or a piece of
/// them when interleaving), each after its delay.
async fn response_thread(
    cb: &mut ResponseCb,
    started: &Fifo<(u32, PzCoreBusItemHandle)>,
    config: &PzCoreBusConfig,
) {
    let mut queues: BTreeMap<u32, VecDeque<PzCoreBusItemHandle>> = BTreeMap::new();
    let mut active: Vec<Active> = Vec::new();
    loop {
        if active.is_empty() && queues.is_empty() {
            cb.drive_idle();
            started.peek().await;
        }
        while let Some((queue, item)) = started.try_get() {
            queues.entry(queue).or_default().push_back(item);
        }
        let limit = config.outstanding_responses as usize;
        for (&queue, items) in &mut queues {
            if limit > 0 && active.len() >= limit {
                break;
            }
            if active.iter().any(|a| a.queue == queue) {
                continue;
            }
            if let Some(item) = items.pop_front() {
                active.push(Active::new(item, queue, config));
            }
        }
        queues.retain(|_, items| !items.is_empty());
        if active.is_empty() {
            continue;
        }
        while config.block_sending_response.get() {
            cb.ticks(1).await;
        }
        let current = select_response(active.len(), config);
        let response = &mut active[current];
        let size = response_size(response, config);
        for i in 0..size {
            let delay = {
                let item = response.item.borrow();
                item.response_delay.get(response.beat).copied().unwrap_or(0)
            };
            cb.ticks(u64::from(delay)).await;
            cb.drive_beat(response, i + 1 == size, config);
            cb.tick_until(|c| c.bus.mresp_accept).await;
            cb.bus.sresp_valid = false;
            response.beat += 1;
        }
        if response.beat >= response.beats {
            active.remove(current);
        }
    }
}

/// The active response to drive: out of order, each in turn taken at even
/// odds (the first if none is), as pzvip_corebus; in order, the oldest.
fn select_response(active: usize, config: &PzCoreBusConfig) -> usize {
    if config.in_order_response {
        0
    } else {
        (0..active).find(|_| urandom() & 1 == 0).unwrap_or(0)
    }
}

/// The beats to drive at once: the rest of the response, or with
/// interleaving on a MEMORY_H bus a piece of them
/// ending at the response boundary, within the configuration's sizes.
fn response_size(response: &Active, config: &PzCoreBusConfig) -> usize {
    let remaining = response.beats - response.beat;
    let item = response.item.borrow();
    if remaining <= 1 || !config.enable_response_interleaving || !config.is_memory_h() {
        return remaining;
    }
    let beat_bytes = u64::from(config.params.data_width / 8);
    let boundary = u64::from(config.params.response_boundary);
    let offset = (item.address % boundary / beat_bytes) as usize;
    let boundary_beats = (boundary / beat_bytes) as usize;
    let (min, max) = (
        config.min_interleave_size as usize,
        config.max_interleave_size as usize,
    );
    let sizes: Vec<usize> = (1..=remaining)
        .filter(|&size| {
            size == remaining || (offset + response.beat + size).is_multiple_of(boundary_beats)
        })
        .filter(|&size| max == 0 || remaining <= max || size <= max)
        .filter(|&size| remaining <= min || size >= min)
        .collect();
    if sizes.is_empty() {
        remaining
    } else {
        sizes[urandom_range(0, sizes.len() as u32 - 1) as usize]
    }
}

/// Writes each write into the slave's memory at its request's end, and
/// with `monitor_read_data` each read's data at its response's end, as
/// pzvip_corebus's slave data monitor; the memory is made at the build at
/// the configuration's data width, unless the test set one in the status.
#[component(subscriber)]
pub struct PzCoreBusSlaveDataMonitor {
    #[context]
    context: PzCoreBusContext,
}

#[component(subscriber, passive)]
impl Component for PzCoreBusSlaveDataMonitor {
    type Context = PzCoreBusContext;

    fn build(_scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        {
            let mut status = context.status_mut();
            if status.memory.is_none() {
                let bytes = (context.config().params.data_width / 8) as usize;
                status.memory = Some(Memory::new(bytes));
            }
        }
        Ok(PzCoreBusSlaveDataMonitor { context })
    }
}

impl Subscriber<PzCoreBusItemHandle> for PzCoreBusSlaveDataMonitor {
    type Id = PzCoreBusMonitorPort;

    fn write(
        &mut self,
        port: PzCoreBusMonitorPort,
        item: &PzCoreBusItemHandle,
        _run_context: &mut RunContext,
    ) {
        let config = self.context.config();
        let item = item.borrow();
        let beats: Vec<(&verald::bnum::types::U512, u64)> = match port {
            PzCoreBusMonitorPort::Request if item.is_write_request() => item
                .request_data
                .iter()
                .enumerate()
                .map(|(beat, data)| (data, item.byte_enable_at(beat, config)))
                .collect(),
            PzCoreBusMonitorPort::Response
                if config.monitor_read_data && item.is_read_request() =>
            {
                let all = byte_mask(config.params.data_width / 8);
                item.response_data.iter().map(|data| (data, all)).collect()
            }
            _ => return,
        };
        let mut status = self.context.status_mut();
        let memory = status.memory.as_mut().expect("made at the build");
        let size = (config.params.data_width / 8) as usize;
        for (beat, (data, enable)) in beats.into_iter().enumerate() {
            let data: U1024 = resize(data, pzcorebus_pkg::MAX_DATA_WIDTH);
            memory.put(&data, u128::from(enable), size, item.address, beat);
        }
    }
}

/// `bytes` ones.
fn byte_mask(bytes: u32) -> u64 {
    if bytes >= 64 {
        u64::MAX
    } else {
        (1 << bytes) - 1
    }
}

/// Counts the requests the slave agent sees into the status's access count,
/// as pzvip_corebus's access count monitor: each command at its command's
/// end, and the non-posted requests from their commands' ends to their
/// responses' ends (or their requests' ends, those whose responses are
/// dropped). A reset clears the non-posted ones.
#[component(subscriber)]
pub struct PzCoreBusAccessCountMonitor {
    #[context]
    context: PzCoreBusContext,
}

#[component(subscriber, passive)]
impl Component for PzCoreBusAccessCountMonitor {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        scope.reset(&format!("{}.rst", context.config().monitor_if))?;
        Ok(PzCoreBusAccessCountMonitor { context })
    }

    fn reset(&mut self, _reset_context: &mut ResetContext) {
        self.context
            .status_mut()
            .access_count
            .ongoing_non_posted_accesses = 0;
    }
}

impl Subscriber<PzCoreBusItemHandle> for PzCoreBusAccessCountMonitor {
    type Id = PzCoreBusMonitorPort;

    fn write(
        &mut self,
        port: PzCoreBusMonitorPort,
        item: &PzCoreBusItemHandle,
        _run_context: &mut RunContext,
    ) {
        let (command, non_posted, dropped) = {
            let it = item.borrow();
            (it.command, it.is_non_posted_request(), it.drop_response)
        };
        let mut status = self.context.status_mut();
        let count = &mut status.access_count;
        match port {
            PzCoreBusMonitorPort::Command => {
                count.count_command(command);
                if non_posted {
                    count.ongoing_non_posted_accesses += 1;
                }
            }
            PzCoreBusMonitorPort::Request if non_posted && dropped => {
                count.ongoing_non_posted_accesses =
                    count.ongoing_non_posted_accesses.saturating_sub(1);
            }
            PzCoreBusMonitorPort::Response => {
                count.ongoing_non_posted_accesses =
                    count.ongoing_non_posted_accesses.saturating_sub(1);
            }
            _ => {}
        }
    }
}

/// The slave's sequencer, taking the monitor's requests, with the item
/// waiters of the monitor's ports as its children.
#[component(sequencer(
    item = PzCoreBusItemHandle,
    request = PzCoreBusItemHandle,
    default_sequence = default_sequence
))]
pub struct PzCoreBusSlaveSequencer {
    #[context]
    context: PzCoreBusContext,
    pub waiters: PzCoreBusItemWaiters,
}

#[component(sequencer)]
impl Component for PzCoreBusSlaveSequencer {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let waiters = PzCoreBusItemWaiters::create(scope)?;
        Ok(Self { context, waiters })
    }
}

/// The slave agent: a monitor, and when active a sequencer and a driver;
/// the monitor's requests go to the sequencer, whose default sequence
/// answers them, and its items to the sequencer's item waiters. A data
/// monitor writes the writes it sees into the status's memory, which it
/// makes at the configuration's data width if the test has not, and an
/// access count monitor counts the requests.
#[component(agent(
    reactive,
    monitor = PzCoreBusSlaveMonitor,
    sequencer = PzCoreBusSlaveSequencer,
    driver = PzCoreBusSlaveDriver
))]
pub struct PzCoreBusSlaveAgent {
    pub data_monitor: Instance<PzCoreBusSlaveDataMonitor>,
    pub access_count_monitor: Instance<PzCoreBusAccessCountMonitor>,
}

#[component(agent, passive)]
impl Component for PzCoreBusSlaveAgent {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let (monitor, sequencer, driver) = Self::create_agent_components(scope, &context)?;
        if let Some(sequencer) = &sequencer {
            sequencer.waiters.subscribe(&monitor);
        }
        let data_monitor =
            scope.create_instance::<PzCoreBusSlaveDataMonitor>("data_monitor", context.clone())?;
        monitor
            .request_item_port()
            .connect(&data_monitor, PzCoreBusMonitorPort::Request);
        monitor
            .response_item_port()
            .connect(&data_monitor, PzCoreBusMonitorPort::Response);
        let access_count_monitor = scope.create_instance::<PzCoreBusAccessCountMonitor>(
            "access_count_monitor",
            context.clone(),
        )?;
        monitor
            .command_item_port()
            .connect(&access_count_monitor, PzCoreBusMonitorPort::Command);
        monitor
            .request_item_port()
            .connect(&access_count_monitor, PzCoreBusMonitorPort::Request);
        monitor
            .response_item_port()
            .connect(&access_count_monitor, PzCoreBusMonitorPort::Response);
        Ok(Self {
            data_monitor,
            access_count_monitor,
            monitor,
            sequencer,
            driver,
            context,
        })
    }
}
