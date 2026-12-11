//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! Verald's register model over the VIP, on the bus as a CSR bus (32-bit
//! data): the master is the model's front door, and the VIP's subscriber
//! predicts the model from the slave's monitor, the register block's side;
//! the slave's memory stands for the register block, loaded with the
//! registers' reset values as a design's reset would. The tests:
//!
//! | Test | What it does |
//! |---|---|
//! | `RalTest` | accesses through the model: a register by its fields' values, `update`, a 64-bit register in two beats, reads |
//! | `RalHwResetTest` | every register's reset value (`HwResetSequence`) |
//! | `RalBitBashTest` | each bit of the fields written and read back (`BitBashSequence`) |

use std::rc::Rc;

use pzvip_pzcorebus::{
    PzCoreBusContext, PzCoreBusMasterAgent, PzCoreBusMasterSequencer, PzCoreBusParams,
    PzCoreBusRalSubscriber, PzCoreBusSlaveAgent,
};
use verald::bnum::types::U1024;
use verald::prelude::*;
use verald::tb::ral::field_types::Rw;
use verald::tb::ral::{BitBashSequence, HasRegs, HwResetSequence, block, from_words, reg};
use verald_vip_common::Memory;

use crate::Setup;

/// 0x00: bits 4 to 7 and 16 to 31 are no field's, so neither checked nor
/// bashed.
#[reg(width = 32)]
pub struct Ctrl {
    #[field(lsb = 0, width = 1)]
    pub enable: Rw,
    #[field(lsb = 1, width = 3)]
    pub mode: Rw,
    #[field(lsb = 8, width = 8, reset = 0x10)]
    pub threshold: Rw,
}

/// 0x04: a bit per channel, an arrayed field.
#[reg(width = 32)]
pub struct Mask {
    #[field(lsb = 0, width = 1, array = [16])]
    pub channel: Rw,
}

/// 0x08 to 0x14: an arrayed register.
#[reg(width = 32)]
pub struct Data {
    #[field(lsb = 0, width = 32)]
    pub value: Rw,
}

/// 0x18: wider than the bus, accessed in two beats.
#[reg(width = 64)]
pub struct Counter {
    #[field(lsb = 0, width = 32)]
    pub low: Rw,
    #[field(lsb = 32, width = 32, reset = 0x5a5a)]
    pub high: Rw,
}

#[block]
pub struct RegModel {
    #[addrmap(0x00)]
    pub ctrl: Ctrl,
    #[addrmap(0x04)]
    pub mask: Mask,
    #[addrmap(0x08, array = [4])]
    pub data: Data,
    #[addrmap(0x18)]
    pub counter: Counter,
}

/// The base of the tests: the agents on the bus as a CSR bus, the model at
/// 0x1000, and the subscriber predicting it from the slave's monitor
/// (checking reads too).
#[component(test, base)]
pub struct RalBase {
    sequencer: SequencerHandle<PzCoreBusMasterSequencer>,
    model: Rc<RegModel>,
}

#[component(test, base)]
impl Component for RalBase {
    type Context = Setup;

    fn setup(setup_context: &mut SetupContext) -> Result<Setup, TestError> {
        // On the test module's bus: a CSR bus, as the register model's
        // subscriber checks.
        let params: PzCoreBusParams = setup_context.get("params")?;
        Ok(Setup::on(params))
    }

    fn build(scope: &Scope, setup: Setup) -> Result<Self, TestError> {
        for config in [&setup.master, &setup.slave] {
            config
                .validate()
                .map_err(|e| TestError::new(e.to_string()))?;
        }
        let bus_bytes = (setup.slave.params.data_width / 8) as usize;
        let model = Rc::new(RegModel::new(0x1000, Prediction::Explicit, ReadCheck::On)?);
        let master: Instance<PzCoreBusMasterAgent> =
            scope.create_instance("master", PzCoreBusContext::from(setup.master))?;
        // Answers from its memory, by its default sequence.
        let slave_context = PzCoreBusContext::from(setup.slave);
        slave_context.status_mut().memory = Some(reset_memory(&*model, bus_bytes));
        let slave: Instance<PzCoreBusSlaveAgent> =
            scope.create_instance("slave", slave_context.clone())?;
        // On the register block's side: the slave's context (its bus's width
        // and monitor) and its monitor's items.
        let ral =
            scope.create_instance::<PzCoreBusRalSubscriber<RegModel>>("ral", slave_context)?;
        ral.connect_model(&model)?;
        slave.analysis_port().connect(&ral, ());
        Ok(RalBase {
            sequencer: master.sequencer_handle(),
            model,
        })
    }
}

/// The slave's memory, behind a bus of `bus_bytes`, holding each register's
/// reset value at its address, a bus word each, as the design's reset
/// would.
fn reset_memory(model: &dyn HasRegs, bus_bytes: usize) -> Memory {
    let mut memory = Memory::new(bus_bytes);
    for reg in model.regs() {
        let value: U1024 = from_words(&reg.reset_value());
        let bytes = reg.width().div_ceil(8);
        for beat in 0..bytes.div_ceil(bus_bytes) {
            let data = value >> (beat * bus_bytes * 8) as u32;
            memory.put(&data, u128::MAX, bus_bytes, reg.address(), beat);
        }
    }
    memory
}

/// Accesses through the register model: a register written by its fields'
/// values, a field written alone (`update`, from the mirror), the 64-bit
/// register in two beats, and reads, checked by the model against its
/// mirror (`ReadCheck::On`).
#[testcase(base = RalBase)]
async fn ral_test(test: &mut RalBase, run_context: &mut RunContext) -> Result<(), TestError> {
    let seqr = &test.sequencer;
    let m = &test.model;
    m.ctrl
        .write(
            seqr,
            CtrlValue {
                enable: true,
                mode: 5,
                threshold: 0x80,
            },
        )
        .await?;
    // written once, as `mode` differs from the mirror
    m.ctrl
        .update(
            seqr,
            CtrlValue {
                mode: 2,
                ..m.ctrl.get()
            },
        )
        .await?;
    let mut channel = [false; 16];
    channel[3] = true;
    m.mask.write(seqr, MaskValue { channel }).await?;
    for (i, data) in m.data.iter().enumerate() {
        data.write_raw(seqr, 0x1234_0000 + i as u32).await?;
    }
    m.counter
        .write(
            seqr,
            CounterValue {
                low: 0x0123_4567,
                high: 0x89ab_cdef,
            },
        )
        .await?;
    let ctrl = m.ctrl.read(seqr).await?;
    run_context.info(format!("ctrl: {ctrl:?}"));
    m.mask.read(seqr).await?;
    for data in &m.data {
        data.read(seqr).await?;
    }
    let counter = m.counter.read(seqr).await?;
    run_context.info(format!("counter: {counter:?}"));
    Ok(())
}

/// Checks every register's reset value (`HwResetSequence`).
#[testcase(base = RalBase)]
async fn ral_hw_reset_test(
    test: &mut RalBase,
    _run_context: &mut RunContext,
) -> Result<(), TestError> {
    HwResetSequence::new(&*test.model)
        .start(&test.sequencer)
        .await
}

/// Writes each bit of every register's fields to 0 and 1 and reads it back
/// (`BitBashSequence`), leaving out the data registers.
#[testcase(base = RalBase)]
async fn ral_bit_bash_test(
    test: &mut RalBase,
    _run_context: &mut RunContext,
) -> Result<(), TestError> {
    BitBashSequence::new(&*test.model)
        .skip::<Data>()
        .start(&test.sequencer)
        .await
}
