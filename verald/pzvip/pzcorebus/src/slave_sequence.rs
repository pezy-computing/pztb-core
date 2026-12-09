//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The slave's sequences: the base every one has, the protocol's methods,
//! and the default sequence, which answers every request (pzvip_corebus's
//! slave default sequence).

use verald::bnum::types::{U512, U1024};
use verald::prelude::*;
use verald_vip_common::resize;

use crate::item::PzCoreBusItemHandle;
use crate::pzcorebus_pkg;
use crate::slave_agent::PzCoreBusSlaveSequencer;
use crate::waiter::{PzCoreBusItemFuture, PzCoreBusMonitorPort};

/// What every slave sequence holds.
#[derive(Default)]
pub struct PzCoreBusSlaveSeqBase {}

/// The slave's protocol, for any sequence on its sequencer. A request
/// (`get_request`, at its command's begin) is the monitor's item, made by
/// `PzCoreBusItem::slave`: its response is randomized in it, and the same
/// item is sent back to the driver, which answers with it.
pub trait PzCoreBusSlaveSequence:
    SequenceCore<Sequencer = PzCoreBusSlaveSequencer> + HasBase<PzCoreBusSlaveSeqBase>
{
    /// Randomizes the response to `request` in it, on the configuration:
    /// its type, error bits, data, information and delays.
    fn randomize_response(&self, request: &PzCoreBusItemHandle) -> Result<(), TestError> {
        let mut item = request.borrow_mut();
        self.randomize_item(&mut *item)
            .map_err(|e| TestError::new(e.report()))
    }

    /// Puts into the data of a response with data the beats the memory
    /// holds (those written before), as pzvip_corebus's default sequence;
    /// the others keep their random data.
    fn read_memory(&self, request: &PzCoreBusItemHandle) {
        let config = self.config();
        let mut item = request.borrow_mut();
        if !item.needs_response_data() {
            return;
        }
        let sequencer = self.sequencer();
        let status = sequencer.context().status();
        let Some(memory) = status.memory.as_ref() else {
            return;
        };
        let size = (config.params.data_width / 8) as usize;
        let address = item.address;
        for (beat, data) in item.response_data.iter_mut().enumerate() {
            if memory.exists(size, address, beat) {
                *data = resize(
                    &memory.get(size, address, beat),
                    pzcorebus_pkg::MAX_DATA_WIDTH,
                );
            }
        }
    }

    /// Sends `request`, its response set, to the driver.
    async fn respond(&mut self, request: PzCoreBusItemHandle) -> Result<(), TestError> {
        let mut item = request;
        self.start_item(&mut item).await?;
        self.finish_item(item).await?;
        Ok(())
    }

    /// Waits for the next item the agent's monitor publishes on `port`,
    /// of `id` if given, as pzvip_corebus's `get_<port>_item(_by_id)`;
    /// `Request` and `Command` take pzvip_corebus's slave get request
    /// sequence's place. Only the items published after the call are
    /// waited for: the future is registered at the call, so it may be
    /// made before the access is sent and awaited after.
    fn wait_for_item(&self, port: PzCoreBusMonitorPort, id: Option<u32>) -> PzCoreBusItemFuture {
        self.sequencer().waiters.wait(port, id)
    }

    /// Writes beats into the slave's memory without the bus, as
    /// pzvip_corebus's backdoor put sequence: `data` a beat each of the
    /// bus's data width from `address`'s beat on, the bytes on their lanes
    /// as on the bus, written where `byte_enable` (a beat each) is set, or
    /// all of them when it is empty.
    fn backdoor_put(
        &self,
        address: u64,
        data: &[U512],
        byte_enable: &[u64],
    ) -> Result<(), TestError> {
        if !byte_enable.is_empty() && byte_enable.len() != data.len() {
            return Err(TestError::new(format!(
                "a backdoor put of {} beats has {} byte enables",
                data.len(),
                byte_enable.len()
            )));
        }
        let config = self.config();
        let size = (config.params.data_width / 8) as usize;
        let sequencer = self.sequencer();
        let mut status = sequencer.context().status_mut();
        let memory = status
            .memory
            .as_mut()
            .ok_or_else(|| TestError::new("the slave has no memory"))?;
        for (beat, data) in data.iter().enumerate() {
            let strobe = byte_enable.get(beat).map_or(u128::MAX, |&e| u128::from(e));
            let data: U1024 = resize(data, 1024);
            memory.put(&data, strobe, size, address, beat);
        }
        Ok(())
    }

    /// Reads `beats` beats of the bus's data width from `address`'s beat
    /// on out of the slave's memory without the bus, as pzvip_corebus's
    /// backdoor get sequence: the bytes on their lanes as on the bus, those
    /// never written as the memory's default.
    fn backdoor_get(&self, address: u64, beats: usize) -> Result<Vec<U512>, TestError> {
        let config = self.config();
        let size = (config.params.data_width / 8) as usize;
        let sequencer = self.sequencer();
        let status = sequencer.context().status();
        let memory = status
            .memory
            .as_ref()
            .ok_or_else(|| TestError::new("the slave has no memory"))?;
        Ok((0..beats)
            .map(|beat| {
                resize(
                    &memory.get(size, address, beat),
                    pzcorebus_pkg::MAX_DATA_WIDTH,
                )
            })
            .collect())
    }
}

impl<S> PzCoreBusSlaveSequence for S where
    S: SequenceCore<Sequencer = PzCoreBusSlaveSequencer> + HasBase<PzCoreBusSlaveSeqBase>
{
}

/// Answers every request as it comes: its response random by the
/// configuration, a read's data from the memory where written.
#[sequence(sequencer = PzCoreBusSlaveSequencer, base = PzCoreBusSlaveSeqBase)]
pub struct PzCoreBusSlaveDefaultSequence {}

impl Sequence for PzCoreBusSlaveDefaultSequence {
    async fn body(&mut self, _run_context: &mut RunContext) -> Result<(), TestError> {
        loop {
            let request = self.get_request().await;
            self.randomize_response(&request)?;
            self.read_memory(&request);
            self.respond(request).await?;
        }
    }
}

/// The slave as a BFM: a sequence with no body, on which a test calls
/// `PzCoreBusSlaveSequence`'s methods (the item waiters, the backdoor),
/// while the default sequence answers the requests.
#[sequence(sequencer = PzCoreBusSlaveSequencer, base = PzCoreBusSlaveSeqBase, proxy)]
pub struct PzCoreBusSlaveBfm {}
