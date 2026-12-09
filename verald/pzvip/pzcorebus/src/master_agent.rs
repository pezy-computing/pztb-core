//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The master agent: its driver, sequencer and agent, as pzvip_corebus's
//! master driver, sequencer and agent.

use std::cell::RefCell;

use verald::prelude::*;
use verald::tb::runtime::fork_scope;
use verald_vip_common::resize;

use crate::config::{PzCoreBusConfig, PzCoreBusContext};
use crate::item::{
    PzCoreBusEventKind, PzCoreBusItem, PzCoreBusItemHandle, begin_command, begin_data,
    begin_response, end_command, end_data, end_response, end_unfinished,
};
use crate::monitor::PzCoreBusMasterMonitor;
use crate::payload::ResponseStore;
use crate::signals::{keep, response_sample};
use crate::waiter::PzCoreBusItemWaiters;
use crate::{pzcorebus_if, pzcorebus_pkg};

#[clocking]
struct CommandCb {
    #[clock]
    clk: Clock,
    #[modport(init(mcmd_valid = false))]
    bus: pzcorebus_if::MasterMcmd,
}

#[clocking]
struct DataCb {
    #[clock]
    clk: Clock,
    #[modport(init(mdata_valid = false))]
    bus: pzcorebus_if::MasterMdata,
}

#[clocking]
struct ResponseCb {
    #[clock]
    clk: Clock,
    #[modport]
    bus: pzcorebus_if::MasterSresp,
}

response_sample!(ResponseCb);

impl CommandCb {
    /// Drives `item`'s command, with its data and byte enable on a CSR
    /// bus, and its parameter for an atomic or a message. The signals not
    /// in use (of width 0) are left undriven.
    fn drive_command(&mut self, item: &PzCoreBusItem, config: &PzCoreBusConfig) {
        let b = &mut self.bus;
        b.mcmd_valid = true;
        b.mcmd = item.command;
        if config.params.id_width > 0 {
            b.mid = resize(
                &keep(&item.id, config.params.id_width, config),
                pzcorebus_pkg::ID_WIDTH,
            );
        }
        b.maddr = resize(
            &keep(&item.address, config.params.address_width, config),
            pzcorebus_pkg::ADDRESS_WIDTH,
        );
        if config.is_memory() {
            b.mlength = resize(
                &keep(&item.pack_length(config), config.length_width(), config),
                pzcorebus_pkg::LENGTH_WIDTH,
            );
        }
        let param = if item.is_atomic_request() {
            Some(item.atomic_command)
        } else if item.is_message_request() {
            Some(item.message_code)
        } else {
            None
        };
        if let Some(param) = param {
            b.mparam = resize(
                &keep(&param, config.request_param_width(), config),
                pzcorebus_pkg::REQUEST_PARAM_WIDTH,
            );
        }
        if config.params.request_info_width > 0 {
            b.minfo = resize(
                &keep(&item.request_info, config.params.request_info_width, config),
                pzcorebus_pkg::REQUEST_INFO_WIDTH,
            );
        }
        if config.is_csr() && item.is_request_with_data() {
            if let Some(data) = item.request_data.first() {
                b.mdata = resize(
                    &keep(data, config.params.data_width, config),
                    pzcorebus_pkg::MAX_DATA_WIDTH,
                );
            }
            if config.params.use_byte_enable
                && let Some(enable) = item.byte_enable.first()
            {
                b.mdata_byteen = resize(
                    &keep(enable, config.byte_enable_width(), config),
                    pzcorebus_pkg::BYTE_ENABLE_WIDTH,
                );
            }
        }
    }

    /// Drives `mcmd_valid` low now.
    fn drive_idle(&mut self) {
        self.bus.mcmd_valid = false;
        self.drive();
    }
}

impl DataCb {
    /// Drives the beat `beat` of `item`'s data; the byte enable only when
    /// in use.
    fn drive_beat(&mut self, item: &PzCoreBusItem, beat: usize, config: &PzCoreBusConfig) {
        let b = &mut self.bus;
        b.mdata_valid = true;
        b.mdata = resize(
            &keep(&item.request_data[beat], config.params.data_width, config),
            pzcorebus_pkg::MAX_DATA_WIDTH,
        );
        if config.params.use_byte_enable {
            let enable = item.byte_enable.get(beat).copied().unwrap_or(0);
            b.mdata_byteen = resize(
                &keep(&enable, config.byte_enable_width(), config),
                pzcorebus_pkg::BYTE_ENABLE_WIDTH,
            );
        }
        b.mdata_last = beat + 1 == item.request_data.len();
    }

    /// Drives `mdata_valid` low now.
    fn drive_idle(&mut self) {
        self.bus.mdata_valid = false;
        self.drive();
    }
}

/// The items between the driver's threads.
struct Queues {
    command: Fifo<PzCoreBusItemHandle>,
    data: Fifo<PzCoreBusItemHandle>,
    responses: ResponseStore,
    /// The items taken and not ended, which a reset ends.
    outstanding: RefCell<Vec<PzCoreBusItemHandle>>,
}

impl Default for Queues {
    fn default() -> Self {
        Queues {
            command: Fifo::new(),
            data: Fifo::new(),
            responses: ResponseStore::default(),
            outstanding: RefCell::new(Vec::new()),
        }
    }
}

impl Queues {
    /// Empties the queues at a reset, ending the items in flight; an item
    /// asking for its response has it dropped (`drop_response`), so its
    /// sequence's `get_response` returns an error rather than waiting on.
    fn clear(&self, port: &SeqItemPort<PzCoreBusItem>) -> Result<(), TestError> {
        while self.command.try_get().is_some() {}
        while self.data.try_get().is_some() {}
        self.responses.clear();
        for item in self.outstanding.borrow_mut().drain(..) {
            if !item.ended() {
                end_unfinished(&item);
                if item.borrow().need_response {
                    port.drop_response(&item)?;
                }
            }
        }
        Ok(())
    }
}

/// Drives the requests of the items it is given and takes their responses,
/// the command, the request data (but on a CSR bus) and the response
/// channels each in a thread of its own: the requests are taken as they
/// come (`item_done` at once), so several are outstanding, and the
/// responses are matched by ID. An item asking for its response
/// (`need_response`) gets it back (`put_response`) at its end: its
/// response's, or a posted request's.
///
/// The response accept follows the item's delays: at rest high
/// (`default_response_accept`), it goes low for the delay after each beat;
/// at rest low, it goes high for one beat after the delay. With
/// `use_force_response_accept_low`, it is held low while
/// `force_response_accept_low` is set.
#[component(driver)]
pub struct PzCoreBusMasterDriver {
    #[context]
    context: PzCoreBusContext,
    #[seq_item_port]
    port: SeqItemPort<PzCoreBusItem>,
    command: CommandCb,
    data: DataCb,
    response: ResponseCb,
    queues: Queues,
}

#[component(driver)]
impl Component for PzCoreBusMasterDriver {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let path = context.config().driver_if;
        let clk = format!("{path}.clk");
        let clk = Some(clk.as_str());
        let bus = Some(path);
        // Follows the bus's reset: `run` stops at its assertion, and starts
        // at its release, the first time too.
        scope.reset(&format!("{path}.rst"))?;
        Ok(PzCoreBusMasterDriver {
            port: SeqItemPort::new(),
            command: scope.clocking_with(CommandCbPaths {
                clk,
                bus,
                ..Default::default()
            })?,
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

    async fn run(&mut self, run_context: &mut RunContext) -> Result<(), TestError> {
        let run_context: &RunContext = run_context;
        let d = self;
        let config = d.context.config();
        let q = &d.queues;
        let port = &d.port;
        fork_scope(async |scope| {
            scope.fork(receive_thread(port, q, config));
            scope.fork(command_thread(&mut d.command, q, port, config));
            if config.is_memory() {
                scope.fork(data_thread(&mut d.data, q, port, config));
            }
            scope.fork(response_thread(
                &mut d.response,
                q,
                port,
                config,
                run_context,
            ));
        })
        .await;
        unreachable!("the channels' threads never end")
    }

    /// At a reset: the items in flight are ended and dropped (their
    /// responses too), the valids low and the response accept at rest.
    fn reset(&mut self, _reset_context: &mut ResetContext) {
        self.queues
            .clear(&self.port)
            .expect("the driver's port is connected");
        self.command.init();
        self.data.init();
        self.response.bus.mresp_accept = self.context.config().default_response_accept.get();
        self.response.drive();
    }
}

/// Takes each item as it comes and hands it to the channels.
async fn receive_thread(port: &SeqItemPort<PzCoreBusItem>, q: &Queues, config: &PzCoreBusConfig) {
    loop {
        // The agent connects the port: neither fails.
        let item = port
            .get_next_item()
            .await
            .expect("the driver's port is connected");
        port.item_done().expect("the driver's port is connected");
        {
            let mut outstanding = q.outstanding.borrow_mut();
            outstanding.retain(|i| !i.ended());
            outstanding.push(item.clone());
        }
        let (with_data, non_posted) = {
            let it = item.borrow();
            (it.is_request_with_data(), it.is_non_posted_request())
        };
        if non_posted {
            q.responses.push(item.clone());
        }
        if with_data && config.is_memory() {
            q.data.push(item.clone());
        }
        q.command.push(item);
    }
}

/// At a request's end: a posted request's item has ended, and gets its
/// response back if it asked.
fn request_done(item: &PzCoreBusItemHandle, port: &SeqItemPort<PzCoreBusItem>) {
    let posted = item.borrow().is_posted_request();
    if posted {
        put_response(item, port);
    }
}

/// Returns an ended item to its sequence if it asked.
fn put_response(item: &PzCoreBusItemHandle, port: &SeqItemPort<PzCoreBusItem>) {
    if item.borrow().need_response {
        let response = item.borrow().clone();
        port.put_response(item, response)
            .expect("the driver's port is connected");
    }
}

/// The command channel: each request after its start delay, held until the
/// slave accepts it.
async fn command_thread(
    cb: &mut CommandCb,
    q: &Queues,
    port: &SeqItemPort<PzCoreBusItem>,
    config: &PzCoreBusConfig,
) {
    loop {
        let item = q.command.get().await;
        let delay = item.borrow().start_delay;
        cb.ticks(u64::from(delay)).await;
        begin_command(&item);
        cb.drive_command(&item.borrow(), config);
        cb.tick_until(|c| c.bus.scmd_accept).await;
        cb.drive_idle();
        if end_command(&item, config) {
            request_done(&item, port);
        }
    }
}

/// The request data channel: each beat after its delay, held until the
/// slave accepts it.
async fn data_thread(
    cb: &mut DataCb,
    q: &Queues,
    port: &SeqItemPort<PzCoreBusItem>,
    config: &PzCoreBusConfig,
) {
    loop {
        let item = q.data.get().await;
        let beats = item.borrow().request_data.len();
        for beat in 0..beats {
            let delay = item.borrow().data_delay.get(beat).copied().unwrap_or(0);
            cb.ticks(u64::from(delay)).await;
            if beat == 0 {
                begin_data(&item);
            }
            cb.drive_beat(&item.borrow(), beat, config);
            cb.tick_until(|c| c.bus.sdata_accept).await;
            cb.drive_idle();
        }
        if end_data(&item, config) {
            request_done(&item, port);
        }
    }
}

/// The response channel: the accept, and each beat into the oldest item
/// waiting with its ID.
async fn response_thread(
    cb: &mut ResponseCb,
    q: &Queues,
    port: &SeqItemPort<PzCoreBusItem>,
    config: &PzCoreBusConfig,
    run_context: &RunContext,
) {
    loop {
        if config.use_force_response_accept_low {
            cb.tick().await;
            if config.force_response_accept_low.get() {
                cb.bus.mresp_accept = false;
                continue;
            }
            if !cb.bus.sresp_valid {
                continue;
            }
        } else {
            cb.tick_until(|c| c.bus.sresp_valid).await;
        }
        let id = cb.response_id(config);
        let delay = match q.responses.front(id) {
            Some(item) => {
                if !item.is_on(PzCoreBusEventKind::ResponseBegin) {
                    begin_response(&item);
                }
                let beat = q.responses.beats(id);
                item.borrow()
                    .response_accept_delay
                    .get(beat)
                    .copied()
                    .unwrap_or(0)
            }
            None => {
                run_context.warning(format!("unexpected response: id {id:#x}"));
                0
            }
        };
        if config.default_response_accept.get() {
            // Accepted at this edge, or at the next once raised.
            if !cb.bus.mresp_accept {
                cb.bus.mresp_accept = true;
                cb.tick().await;
            }
            take_beat(cb, q, port, config);
            if delay > 0 {
                cb.bus.mresp_accept = false;
                cb.ticks(u64::from(delay)).await;
                cb.bus.mresp_accept = true;
            }
        } else {
            cb.ticks(u64::from(delay)).await;
            cb.bus.mresp_accept = true;
            cb.tick().await;
            take_beat(cb, q, port, config);
            cb.bus.mresp_accept = false;
        }
    }
}

/// Stores the beat accepted; at the response's last, ends the item and
/// returns it to its sequence if it asked.
fn take_beat(
    cb: &ResponseCb,
    q: &Queues,
    port: &SeqItemPort<PzCoreBusItem>,
    config: &PzCoreBusConfig,
) {
    if let Some(item) = q.responses.store(cb.sample_response(config), config) {
        end_response(&item);
        put_response(&item, port);
    }
}

/// The master's sequencer, with the item waiters of the monitor's ports
/// as its children.
#[component(sequencer(item = PzCoreBusItem))]
pub struct PzCoreBusMasterSequencer {
    #[context]
    context: PzCoreBusContext,
    pub waiters: PzCoreBusItemWaiters,
}

#[component(sequencer)]
impl Component for PzCoreBusMasterSequencer {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let waiters = PzCoreBusItemWaiters::create(scope)?;
        Ok(Self { context, waiters })
    }
}

/// The master agent: a monitor, and when active a sequencer and a driver;
/// the sequencer's item waiters take the monitor's items.
#[component(agent(
    monitor = PzCoreBusMasterMonitor,
    sequencer = PzCoreBusMasterSequencer,
    driver = PzCoreBusMasterDriver
))]
pub struct PzCoreBusMasterAgent {}

#[component(agent, passive)]
impl Component for PzCoreBusMasterAgent {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let (monitor, sequencer, driver) = Self::create_agent_components(scope, &context)?;
        if let Some(sequencer) = &sequencer {
            sequencer.waiters.subscribe(&monitor);
        }
        Ok(Self {
            monitor,
            sequencer,
            driver,
            context,
        })
    }
}
