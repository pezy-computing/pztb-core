//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The pzcorebus VIP's example testbench, as pzvip_corebus's sample: a
//! master agent and a slave agent on one bus, the master writing and
//! reading back through the slave's memory. One test, `WriteReadTest`, on
//! each of pzvip_corebus's sample's settings, chosen at run time
//! (`VERALD_TESTNAME`):
//!
//! | Test | Profile | What it sets |
//! |---|---|---|
//! | `Csr`, `CsrDelay` | CSR (32-bit data) | nothing, or the delays |
//! | `MemoryL`, `MemoryLDelay` | MEMORY_L (128-bit data) | |
//! | `MemoryH`, `MemoryHDelay` | MEMORY_H (128-bit data, 256-bit responses) | |
//! | `MemoryHResponseInterleaving` | MEMORY_H | out-of-order, interleaved responses |
//!
//! The delays are those of pzvip_corebus's sample, on both sides; besides,
//! the master's response accept and the slave's data accept are low at
//! rest.
//!
//! Verald's register model runs over the VIP on the bus as a CSR bus: the
//! tests `RalTest`, `RalHwResetTest` and `RalBitBashTest` (the module
//! `ral`).

#![allow(async_fn_in_trait)]

mod ral;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use pzvip_pzcorebus::{
    CSR_COMMANDS, MEMORY_COMMANDS, PzCoreBusCommand, PzCoreBusConfig, PzCoreBusContext,
    PzCoreBusEventKind, PzCoreBusItem, PzCoreBusItemHandle, PzCoreBusMasterAgent,
    PzCoreBusMasterBfm, PzCoreBusMasterSeqBase, PzCoreBusMasterSequence, PzCoreBusMasterSequencer,
    PzCoreBusMonitorPort, PzCoreBusParams, PzCoreBusSlaveAgent, PzCoreBusSlaveBfm,
    PzCoreBusSlaveSequence, PzCoreBusSlaveSequencer, burst_length, is_write_command,
};
use verald::bnum::cast::As;
use verald::bnum::types::U512;
use verald::prelude::*;
use verald::random::urandom_range;
use verald::tb::runtime::fork_scope;
use verald_vip_common::DelayConfig;

/// The configurations of the two agents, which the specs change.
pub struct Setup {
    pub params: PzCoreBusParams,
    pub master: PzCoreBusConfig,
    pub slave: PzCoreBusConfig,
    /// Whether the test expects write data of several beats to end before
    /// its command, and checks that some did.
    pub data_first: bool,
}

impl Setup {
    /// Both agents on `params`.
    fn on(params: PzCoreBusParams) -> Self {
        let config = |driver_if| PzCoreBusConfig {
            driver_if,
            monitor_if: "monitor_if",
            ..PzCoreBusConfig::from_params(&params)
        };
        Setup {
            params,
            master: config("pzcorebus_master"),
            slave: config("pzcorebus_slave"),
            data_first: false,
        }
    }
}

/// Runs `WriteReadSequence` on the master, the slave answering on its own,
/// and checks that both agents' monitors saw the same items.
#[component(test)]
pub struct WriteReadTest {
    config: PzCoreBusConfig,
    sequencer: SequencerHandle<PzCoreBusMasterSequencer>,
    slave_sequencer: SequencerHandle<PzCoreBusSlaveSequencer>,
    master_items: Rc<RefCell<Vec<PzCoreBusItem>>>,
    slave_items: Rc<RefCell<Vec<PzCoreBusItem>>>,
    /// The writes whose data of several beats ended before their commands,
    /// as the master's monitor saw them; checked with `data_first`.
    data_first: Rc<Cell<u32>>,
    expect_data_first: bool,
}

#[component(test)]
impl Component for WriteReadTest {
    type Context = Setup;

    fn setup(setup_context: &mut SetupContext) -> Result<Setup, TestError> {
        let params: PzCoreBusParams = setup_context.get("params")?;
        Ok(Setup::on(params))
    }

    fn build(scope: &Scope, setup: Setup) -> Result<Self, TestError> {
        for config in [&setup.master, &setup.slave] {
            config
                .validate()
                .map_err(|e| TestError::new(e.to_string()))?;
        }
        let config = setup.master.clone();
        let expect_data_first = setup.data_first;
        let master: Instance<PzCoreBusMasterAgent> =
            scope.create_instance("master", PzCoreBusContext::from(setup.master))?;
        // Answers on its own, by its default sequence.
        let slave: Instance<PzCoreBusSlaveAgent> =
            scope.create_instance("slave", PzCoreBusContext::from(setup.slave))?;
        let collect = |items: &Rc<RefCell<Vec<PzCoreBusItem>>>| {
            let items = items.clone();
            move |item: &PzCoreBusItemHandle| items.borrow_mut().push(item.borrow().clone())
        };
        let master_items = Rc::new(RefCell::new(Vec::new()));
        let slave_items = Rc::new(RefCell::new(Vec::new()));
        master.analysis_port().subscribe(collect(&master_items));
        slave.analysis_port().subscribe(collect(&slave_items));
        let data_first = Rc::new(Cell::new(0));
        master.analysis_port().subscribe({
            let data_first = data_first.clone();
            move |item: &PzCoreBusItemHandle| {
                let command = item.time(PzCoreBusEventKind::CommandEnd);
                let data = item.time(PzCoreBusEventKind::DataEnd);
                if item.borrow().request_data.len() >= 2
                    && let (Some(command), Some(data)) = (command, data)
                    && data < command
                {
                    data_first.set(data_first.get() + 1);
                }
            }
        });
        Ok(WriteReadTest {
            config,
            sequencer: master.sequencer_handle(),
            slave_sequencer: slave.sequencer_handle(),
            master_items,
            slave_items,
            data_first,
            expect_data_first,
        })
    }

    async fn run(&mut self, run_context: &mut RunContext) -> Result<(), TestError> {
        WriteReadSequence::new().start(&self.sequencer).await?;
        waiters_and_backdoor(
            &self.config,
            &self.sequencer,
            &self.slave_sequencer,
            run_context,
        )
        .await?;
        compare_monitored(
            &self.master_items.borrow(),
            &self.slave_items.borrow(),
            run_context,
        );
        if self.expect_data_first && self.data_first.get() == 0 {
            run_context.error("no write data of several beats ended before its command");
        }
        run_context.info(format!(
            "{} items, {} with data of several beats ended before their commands",
            self.master_items.borrow().len(),
            self.data_first.get()
        ));
        Ok(())
    }
}

/// Writes and reads back as pzvip_corebus's sample sequence, in two rounds:
/// 20 writes sent at once, then their reads; 20 writes and reads back in
/// parallel, each waiting for its response (`WriteReadAccess`). Each access
/// has a region of its own (the address's top 16 bits). Then requests of
/// every command of the profile, 20 one at a time and 8 at once.
#[sequence(sequencer = PzCoreBusMasterSequencer, base = PzCoreBusMasterSeqBase)]
pub struct WriteReadSequence {}

impl Sequence for WriteReadSequence {
    async fn body(&mut self, run_context: &mut RunContext) -> Result<(), TestError> {
        let config = self.config();
        let mut writes = Vec::new();
        for region in 0..20 {
            writes.push(self.send(write_request(&config, region)?).await?);
        }
        for write in &writes {
            write.end_event().wait_on().await;
        }
        let mut reads = Vec::new();
        for write in &writes {
            let read = read_request(&config, &write.borrow())?;
            reads.push(self.send(read).await?);
        }
        for (write, read) in writes.iter().zip(&reads) {
            read.end_event().wait_on().await;
            compare(&config, &write.borrow(), &read.borrow(), run_context);
        }

        let sequencer = self.sequencer_handle().clone();
        let parent: &Self = self;
        let failures = RefCell::new(Vec::new());
        fork_scope(async |scope| {
            for region in 20..40 {
                let (sequencer, failures) = (&sequencer, &failures);
                scope.fork(async move {
                    let mut access = WriteReadAccess::new(region);
                    if let Err(error) = access.start_from(sequencer, parent).await {
                        failures.borrow_mut().push(error);
                    }
                });
            }
        })
        .await;
        if let Some(error) = failures.into_inner().into_iter().next() {
            return Err(error);
        }

        for _ in 0..20 {
            self.access(random_request(&config)?).await?;
        }
        let mut sent = Vec::new();
        for _ in 0..8 {
            sent.push(self.send(random_request(&config)?).await?);
        }
        for item in sent {
            item.end_event().wait_on().await;
        }
        Ok(())
    }
}

/// The item waiters and the slave's memory backdoor, in the region 0x40:
/// the slave's waiter of a write's ID sees its request, the master's sees
/// its response; a read gets what the backdoor put; the backdoor gets what
/// a write wrote.
async fn waiters_and_backdoor(
    config: &PzCoreBusConfig,
    sequencer: &SequencerHandle<PzCoreBusMasterSequencer>,
    slave_sequencer: &SequencerHandle<PzCoreBusSlaveSequencer>,
    run_context: &RunContext,
) -> Result<(), TestError> {
    let mut master = PzCoreBusMasterBfm::new(sequencer);
    let slave = PzCoreBusSlaveBfm::new(slave_sequencer);
    let length = config.params.max_length.min(4 * config.data_size());
    let base = 0x40_0000;

    let write = master.request(PzCoreBusCommand::WriteNp, base, length)?;
    let request = slave.wait_for_item(PzCoreBusMonitorPort::Request, Some(write.id));
    let response = master.wait_for_item(PzCoreBusMonitorPort::Response, Some(write.id));
    let write = master.access(write).await?;
    let (request, response) = (request.await, response.await);
    if request.borrow().address != write.address || response.borrow().address != write.address {
        run_context.error(format!(
            "the waiters of ID {}: the request at {:#x}, the response at {:#x}, the write at {:#x}",
            write.id,
            request.borrow().address,
            response.borrow().address,
            write.address
        ));
    }

    let address = base + 0x1000;
    let beats = burst_length(config, PzCoreBusCommand::Read, address, length) as usize;
    let data: Vec<U512> = (0..beats)
        .map(|beat| keep(pattern(address, beat), config))
        .collect();
    slave.backdoor_put(address, &data, &[])?;
    let read = master.read(address, length).await?;
    if read.response_data != data {
        run_context.error(format!(
            "a read of the backdoor's {address:#x}: {:x?}, put {:x?}",
            read.response_data, data
        ));
    }

    let address = base + 0x2000;
    let data: Vec<U512> = (0..beats)
        .map(|beat| keep(pattern(address, beat), config))
        .collect();
    master.write(address, length, &data).await?;
    let got = slave.backdoor_get(address, beats)?;
    if got != data {
        run_context.error(format!(
            "the backdoor's get of {address:#x}: {got:x?}, written {data:x?}"
        ));
    }
    Ok(())
}

/// A pattern of the address, for a beat.
fn pattern(address: u64, beat: usize) -> U512 {
    let word: U512 = ((address as u32) ^ (beat as u32).wrapping_mul(0x0101_0101)).as_();
    (0..16).fold(U512::MIN, |data, i| data | (word << (32 * i)))
}

/// `data` within the bus's data width.
fn keep(data: U512, config: &PzCoreBusConfig) -> U512 {
    data & (U512::MAX >> (512 - config.params.data_width))
}

/// A write within `region` and a read of it, each waiting for its
/// response, as pzvip_corebus's sample's `do_write_read_access`.
#[sequence(sequencer = PzCoreBusMasterSequencer, base = PzCoreBusMasterSeqBase)]
pub struct WriteReadAccess {
    region: u64,
}

impl Sequence for WriteReadAccess {
    async fn body(&mut self, run_context: &mut RunContext) -> Result<(), TestError> {
        let config = self.config();
        let write = self.access(write_request(&config, self.region)?).await?;
        let read = self.access(read_request(&config, &write)?).await?;
        compare(&config, &write, &read, run_context);
        Ok(())
    }
}

fn commands(config: &PzCoreBusConfig) -> &'static [PzCoreBusCommand] {
    if config.is_csr() {
        &CSR_COMMANDS
    } else {
        &MEMORY_COMMANDS
    }
}

/// A random write within `region`, not crossing its end.
fn write_request(config: &PzCoreBusConfig, region: u64) -> Result<PzCoreBusItem, TestError> {
    let writes: Vec<PzCoreBusCommand> = commands(config)
        .iter()
        .copied()
        .filter(|&command| is_write_command(command))
        .collect();
    let mut item = PzCoreBusItem::master();
    randomize_with!(item, config, {
        command.inside({ writes.clone() });
        address >> 16 == { region };
        address & 0xffff <= 0xff00;
    })
    .map_err(|e| TestError::new(e.report()))?;
    Ok(item)
}

/// A read of what `write` wrote: the same address and length.
fn read_request(
    config: &PzCoreBusConfig,
    write: &PzCoreBusItem,
) -> Result<PzCoreBusItem, TestError> {
    let mut item = PzCoreBusItem::master();
    let (address, length) = (write.address, write.length);
    randomize_with!(item, config, {
        command == PzCoreBusCommand::Read;
        address == { address };
        length == { length };
    })
    .map_err(|e| TestError::new(e.report()))?;
    Ok(item)
}

/// A master's request of any command of the profile.
fn random_request(config: &PzCoreBusConfig) -> Result<PzCoreBusItem, TestError> {
    let all = commands(config).to_vec();
    let mut item = PzCoreBusItem::master();
    randomize_with!(item, config, {
        command.inside({ all.clone() });
    })
    .map_err(|e| TestError::new(e.report()))?;
    Ok(item)
}

/// Compares the bytes `write` wrote (its byte enables, on each beat's
/// lanes) with those `read` read.
fn compare(
    config: &PzCoreBusConfig,
    write: &PzCoreBusItem,
    read: &PzCoreBusItem,
    run_context: &RunContext,
) {
    for beat in 0..write.burst_length as usize {
        let enable = write.byte_enable_at(beat, config);
        let read_data = read.response_data.get(beat).copied().unwrap_or_default();
        let differs = (0..config.params.data_width / 8)
            .filter(|lane| enable >> lane & 1 != 0)
            .any(|lane| byte(&write.request_data[beat], lane) != byte(&read_data, lane));
        if differs {
            run_context.error(format!(
                "{:#x} beat {beat}: read {:#x}, written {:#x} (byte enable {enable:#x})",
                write.address, read_data, write.request_data[beat]
            ));
            return;
        }
    }
}

fn byte(data: &U512, lane: u32) -> u8 {
    (*data >> (8 * lane)).as_()
}

/// The slave's monitor saw the items the master's did, with the same
/// requests and responses.
fn compare_monitored(master: &[PzCoreBusItem], slave: &[PzCoreBusItem], run_context: &RunContext) {
    let key = |i: &PzCoreBusItem| {
        (
            i.command,
            i.id,
            i.address,
            i.length,
            i.burst_length,
            i.atomic_command,
            i.message_code,
            i.request_data.clone(),
            i.byte_enable.clone(),
            i.response_type,
            i.error.clone(),
            i.response_data.clone(),
        )
    };
    let mut left: Vec<_> = slave.iter().map(key).collect();
    if left.len() != master.len() {
        run_context.error(format!(
            "the slave's monitor saw {} items, the master's {}",
            left.len(),
            master.len()
        ));
    }
    for item in master {
        let k = key(item);
        match left.iter().position(|m| *m == k) {
            Some(i) => {
                left.swap_remove(i);
            }
            None => run_context.error(format!("the slave's monitor did not see {item:?}")),
        }
    }
}

/// pzvip_corebus's sample delays: 0 to 10 cycles, zero, short and long
/// weighted 3, 2 and 1.
fn sample_delay() -> Knob<DelayConfig> {
    Knob::new(DelayConfig::new(0, 10).with_weights(3, 2, 1))
}

/// The delays and the interleaved responses of pzvip_corebus's sample's
/// configuration; the bus is the test module's.
pub struct SampleSpec {
    delay: bool,
    interleave: bool,
}

impl Spec<WriteReadTest> for SampleSpec {
    fn pre_build(&self, setup: &mut Setup) {
        if self.delay {
            for config in [&mut setup.master, &mut setup.slave] {
                config.request_start_delay = sample_delay();
                config.response_start_delay = sample_delay();
                config.response_delay = sample_delay();
                config.command_accept_delay = sample_delay();
                config.response_accept_delay = sample_delay();
                if config.is_memory() {
                    config.data_delay = sample_delay();
                    config.data_accept_delay = sample_delay();
                }
            }
            setup.master.default_response_accept = Knob::new(false);
            setup.slave.default_data_accept = Knob::new(false);
        }
        if self.interleave {
            let slave = &mut setup.slave;
            slave.in_order_response = false;
            slave.outstanding_non_posted_accesses = urandom_range(10, 20);
            slave.outstanding_responses = urandom_range(10, slave.outstanding_non_posted_accesses);
            slave.enable_response_interleaving = true;
        }
    }
}

/// Write data ending before its command: the master's command starts late,
/// and the slave accepts it late, its data without a delay.
pub struct DataFirstSpec;

impl Spec<WriteReadTest> for DataFirstSpec {
    fn pre_build(&self, setup: &mut Setup) {
        setup.master.request_start_delay = Knob::new(DelayConfig::new(4, 16));
        setup.slave.default_command_accept = Knob::new(false);
        setup.slave.command_accept_delay = Knob::new(DelayConfig::new(4, 16));
        setup.data_first = true;
    }
}

const fn sample(delay: bool) -> SampleSpec {
    SampleSpec {
        delay,
        interleave: false,
    }
}

// pzvip_corebus's samples, each run by the test module of its bus.
register_test!(Csr, WriteReadTest, sample(false));
register_test!(CsrDelay, WriteReadTest, sample(true));
register_test!(MemoryL, WriteReadTest, sample(false));
register_test!(MemoryLDelay, WriteReadTest, sample(true));
register_test!(MemoryLDataFirst, WriteReadTest, DataFirstSpec);
register_test!(MemoryH, WriteReadTest, sample(false));
register_test!(MemoryHDelay, WriteReadTest, sample(true));
register_test!(MemoryHDataFirst, WriteReadTest, DataFirstSpec);
register_test!(
    MemoryHResponseInterleaving,
    WriteReadTest,
    SampleSpec {
        delay: false,
        interleave: true
    }
);

// The testbench and the bus's assertions (the VIP's) in one component.
verald::export!(
    "pzcorebus_example",
    testbench = Methodology,
    assertions = [pzvip_pzcorebus::PzCoreBusAssertions]
);
