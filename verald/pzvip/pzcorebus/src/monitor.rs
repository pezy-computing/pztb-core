//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The monitor of a pzcorebus bus, as pzvip_corebus's `monitor_base` and
//! its master's and slave's monitors.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::marker::PhantomData;

use verald::bnum::types::U512;
use verald::prelude::*;
use verald::tb::runtime::fork_scope;
use verald_vip_common::resize;

use crate::config::{PzCoreBusConfig, PzCoreBusContext};
use crate::item::{
    PzCoreBusEventKind, PzCoreBusItem, PzCoreBusItemHandle, begin_command, begin_data,
    begin_response, end_command, end_data, end_response, end_unfinished,
};
use crate::payload::ResponseStore;
use crate::signals::{keep, response_sample};
use crate::{is_atomic_command, is_message_command, pzcorebus_if, pzcorebus_pkg};

#[clocking]
struct CommandCb {
    #[clock]
    clk: Clock,
    #[modport]
    bus: pzcorebus_if::MonitorMcmd,
}

#[clocking]
struct DataCb {
    #[clock]
    clk: Clock,
    #[modport]
    bus: pzcorebus_if::MonitorMdata,
}

#[clocking]
struct ResponseCb {
    #[clock]
    clk: Clock,
    #[modport]
    bus: pzcorebus_if::MonitorSresp,
}

response_sample!(ResponseCb);

impl CommandCb {
    /// The request on the command channel, into `item`: the data and the
    /// byte enable too on a CSR bus.
    fn sample(&self, item: &mut PzCoreBusItem, config: &PzCoreBusConfig) {
        let b = &self.bus;
        let id: u32 = resize(&b.mid, pzcorebus_pkg::ID_WIDTH);
        let address: u64 = resize(&b.maddr, pzcorebus_pkg::ADDRESS_WIDTH);
        let length: u32 = resize(&b.mlength, pzcorebus_pkg::LENGTH_WIDTH);
        let param: u32 = resize(&b.mparam, pzcorebus_pkg::REQUEST_PARAM_WIDTH);
        let info: u32 = resize(&b.minfo, pzcorebus_pkg::REQUEST_INFO_WIDTH);
        item.command = b.mcmd;
        item.id = keep(&id, config.params.id_width, config);
        item.address = keep(&address, config.params.address_width, config);
        item.request_info = keep(&info, config.params.request_info_width, config);
        let param = keep(&param, config.request_param_width(), config);
        let length = keep(&length, config.length_width(), config);
        item.atomic_command = 0;
        item.message_code = 0;
        if config.is_csr() {
            item.length = 1;
            if item.is_request_with_data() {
                let data: U512 = resize(&b.mdata, pzcorebus_pkg::MAX_DATA_WIDTH);
                item.request_data = vec![keep(&data, config.params.data_width, config)];
                if config.params.use_byte_enable {
                    let enable: u64 = resize(&b.mdata_byteen, pzcorebus_pkg::BYTE_ENABLE_WIDTH);
                    item.byte_enable = vec![keep(&enable, config.byte_enable_width(), config)];
                }
            }
        } else if is_message_command(item.command) {
            item.length = 0;
            item.message_code = param;
        } else {
            item.unpack_length(length, config);
            if is_atomic_command(item.command) {
                item.atomic_command = param;
            }
        }
        item.burst_length = item.calc_burst_length(config);
    }
}

impl DataCb {
    /// The beat on the request data channel: its data and byte enable.
    fn sample(&self, config: &PzCoreBusConfig) -> (U512, u64) {
        let b = &self.bus;
        let data: U512 = resize(&b.mdata, pzcorebus_pkg::MAX_DATA_WIDTH);
        let enable: u64 = resize(&b.mdata_byteen, pzcorebus_pkg::BYTE_ENABLE_WIDTH);
        (
            keep(&data, config.params.data_width, config),
            keep(&enable, config.byte_enable_width(), config),
        )
    }
}

/// The side of the agent a monitor is in: how it makes the items it
/// fills in, with the constraints of the side's sequences.
pub trait PzCoreBusSide: 'static {
    fn new_item() -> PzCoreBusItem;
}

/// A master agent's side: items made by [`PzCoreBusItem::master`].
pub struct PzCoreBusMasterSide;

impl PzCoreBusSide for PzCoreBusMasterSide {
    fn new_item() -> PzCoreBusItem {
        PzCoreBusItem::master()
    }
}

/// A slave agent's side: items made by [`PzCoreBusItem::slave`], whose
/// responses the slave's sequence randomizes.
pub struct PzCoreBusSlaveSide;

impl PzCoreBusSide for PzCoreBusSlaveSide {
    fn new_item() -> PzCoreBusItem {
        PzCoreBusItem::slave()
    }
}

/// The monitor of a master agent.
pub type PzCoreBusMasterMonitor = PzCoreBusMonitor<PzCoreBusMasterSide>;

/// The monitor of a slave agent.
pub type PzCoreBusSlaveMonitor = PzCoreBusMonitor<PzCoreBusSlaveSide>;

/// The monitor's ports, which its threads share.
struct Ports {
    /// Each request at its command's begin, for a slave's sequencer to
    /// answer.
    begin: AnalysisPort<PzCoreBusItemHandle>,
    /// Each request at its command's end.
    command: AnalysisPort<PzCoreBusItemHandle>,
    /// Each request at its end: its command's, and its data's.
    request: AnalysisPort<PzCoreBusItemHandle>,
    /// Each item at its response's end.
    response: AnalysisPort<PzCoreBusItemHandle>,
    /// Each item, whole, at its end: its response's, or a posted
    /// request's.
    item: AnalysisPort<PzCoreBusItemHandle>,
}

/// The items between the channels.
#[derive(Default)]
struct Stores {
    /// Requests with data whose command came before their data, and whose
    /// data came before their command.
    command_first: RefCell<VecDeque<PzCoreBusItemHandle>>,
    data_first: RefCell<VecDeque<PzCoreBusItemHandle>>,
    /// Non-posted requests waiting for their responses.
    responses: ResponseStore,
}

impl Stores {
    fn clear(&self) {
        for queue in [&self.command_first, &self.data_first] {
            for item in queue.borrow_mut().drain(..) {
                end_unfinished(&item);
            }
        }
        self.responses.clear();
    }
}

/// Watches the command, the request data (but on a CSR bus) and the
/// response channels, each in a thread of its own, and publishes the items
/// it puts together: `request_port` (a slave agent's requests) at a
/// command's begin, `command_item_port` at a command's end,
/// `request_item_port` at a request's end, `response_item_port` at a
/// response's end, and `item_port` (the agent's analysis port) at an
/// item's end, a posted request's at its request's. A request's data may
/// come before its command. The items' events (`PzCoreBusEventKind`,
/// `Transfer`) are triggered as the channels go. Its items are made by
/// the side `S` of its agent.
#[component(monitor)]
pub struct PzCoreBusMonitor<S: PzCoreBusSide> {
    #[context]
    context: PzCoreBusContext,
    #[analysis_port]
    item_port: AnalysisPort<PzCoreBusItemHandle>,
    #[request_port]
    request_port: AnalysisPort<PzCoreBusItemHandle>,
    ports: Ports,
    command: CommandCb,
    data: DataCb,
    response: ResponseCb,
    stores: Stores,
    side: PhantomData<S>,
}

#[component(monitor)]
impl<S: PzCoreBusSide> Component for PzCoreBusMonitor<S> {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let path = context.config().monitor_if;
        let clk = format!("{path}.clk");
        let clk = Some(clk.as_str());
        let bus = Some(path);
        let item_port = AnalysisPort::new();
        let request_port = AnalysisPort::new();
        // Follows the bus's reset: `run` stops at its assertion, and starts
        // at its release, the first time too.
        scope.reset(&format!("{path}.rst"))?;
        Ok(PzCoreBusMonitor {
            ports: Ports {
                begin: request_port.clone(),
                command: AnalysisPort::new(),
                request: AnalysisPort::new(),
                response: AnalysisPort::new(),
                item: item_port.clone(),
            },
            item_port,
            request_port,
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
            stores: Stores::default(),
            side: PhantomData,
            context,
        })
    }

    async fn run(&mut self, run_context: &mut RunContext) -> Result<(), TestError> {
        let run_context: &RunContext = run_context;
        let m = self;
        let config = m.context.config();
        fork_scope(async |scope| {
            scope.fork(command_thread::<S>(
                &mut m.command,
                config,
                &m.stores,
                &m.ports,
            ));
            if config.is_memory() {
                scope.fork(data_thread::<S>(&mut m.data, config, &m.stores, &m.ports));
            }
            scope.fork(response_thread(
                &mut m.response,
                config,
                &m.stores,
                &m.ports,
                run_context,
            ));
        })
        .await
    }

    /// At a reset: the items being gathered are ended and dropped.
    fn reset(&mut self, _reset_context: &mut ResetContext) {
        self.stores.clear();
    }
}

impl<S: PzCoreBusSide> PzCoreBusMonitor<S> {
    /// The port publishing each request at its command's end.
    pub fn command_item_port(&self) -> AnalysisPort<PzCoreBusItemHandle> {
        self.ports.command.clone()
    }

    /// The port publishing each request at its end.
    pub fn request_item_port(&self) -> AnalysisPort<PzCoreBusItemHandle> {
        self.ports.request.clone()
    }

    /// The port publishing each item at its response's end.
    pub fn response_item_port(&self) -> AnalysisPort<PzCoreBusItemHandle> {
        self.ports.response.clone()
    }
}

/// Publishes a request at its end, and a posted request's item, which
/// ends with it.
fn request_ended(item: &PzCoreBusItemHandle, ports: &Ports) {
    ports.request.write(item);
    if item.borrow().is_posted_request() {
        ports.item.write(item);
    }
}

/// The command channel: an item for each request, the one its data began
/// if it came first.
async fn command_thread<S: PzCoreBusSide>(
    cb: &mut CommandCb,
    config: &PzCoreBusConfig,
    stores: &Stores,
    ports: &Ports,
) -> Result<(), TestError> {
    loop {
        cb.tick_until(|c| c.bus.mcmd_valid).await;
        let command = cb.bus.mcmd;
        let with_data = config.is_memory() && crate::is_command_with_data(command);
        let first = if with_data {
            stores.data_first.borrow_mut().pop_front()
        } else {
            None
        };
        let item = first.unwrap_or_else(|| {
            let item = S::new_item().into_handle();
            if with_data {
                stores.command_first.borrow_mut().push_back(item.clone());
            }
            item
        });
        cb.sample(&mut item.borrow_mut(), config);
        begin_command(&item);
        if config.drop_response.get() {
            item.borrow_mut().drop_response = true;
        }
        if item.borrow().is_non_posted_request() {
            stores.responses.push(item.clone());
        }
        ports.begin.write(&item);
        cb.wait(|c| c.bus.scmd_accept).await;
        if end_command(&item, config) {
            request_ended(&item, ports);
        }
        ports.command.write(&item);
    }
}

/// The request data channel: each burst into its request's item, the one
/// whose command came first or a new one.
async fn data_thread<S: PzCoreBusSide>(
    cb: &mut DataCb,
    config: &PzCoreBusConfig,
    stores: &Stores,
    ports: &Ports,
) -> Result<(), TestError> {
    let mut current: Option<(PzCoreBusItemHandle, Vec<U512>, Vec<u64>)> = None;
    loop {
        cb.tick_until(|c| c.bus.mdata_valid).await;
        if current.is_none() {
            let item = stores
                .command_first
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| {
                    let item = S::new_item().into_handle();
                    stores.data_first.borrow_mut().push_back(item.clone());
                    item
                });
            begin_data(&item);
            current = Some((item, Vec::new(), Vec::new()));
        }
        cb.wait(|c| c.bus.sdata_accept).await;
        let (_, data, enables) = current.as_mut().expect("set above");
        let (beat_data, beat_enable) = cb.sample(config);
        data.push(beat_data);
        enables.push(beat_enable);
        if cb.bus.mdata_last {
            let (item, data, enables) = current.take().expect("set above");
            {
                let mut it = item.borrow_mut();
                it.request_data = data;
                it.byte_enable = if config.params.use_byte_enable {
                    enables
                } else {
                    Vec::new()
                };
            }
            if end_data(&item, config) {
                request_ended(&item, ports);
            }
        }
    }
}

/// The response channel: each beat into the oldest item waiting with its
/// ID, but those whose responses a slave drops; a MEMORY_H response's
/// pieces may be interleaved with other IDs'.
async fn response_thread(
    cb: &mut ResponseCb,
    config: &PzCoreBusConfig,
    stores: &Stores,
    ports: &Ports,
    run_context: &RunContext,
) -> Result<(), TestError> {
    loop {
        cb.tick_until(|c| c.bus.sresp_valid).await;
        let id = cb.response_id(config);
        match stores.responses.front(id) {
            Some(item) => {
                if !item.is_on(PzCoreBusEventKind::ResponseBegin) {
                    begin_response(&item);
                }
            }
            None => run_context.warning(format!("unexpected response: id {id:#x}")),
        }
        cb.wait(|c| c.bus.mresp_accept).await;
        if let Some(item) = stores.responses.store(cb.sample_response(config), config) {
            end_response(&item);
            ports.item.write(&item);
            ports.response.write(&item);
        }
    }
}
