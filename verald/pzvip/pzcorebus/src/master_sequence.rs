//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The master's sequences: the base every one has, the protocol's methods
//! (pzvip_corebus's access sequence and its write, read and message
//! sequences), and the proxy for calling them from a test.

use verald::bnum::types::U512;
use verald::prelude::*;

use crate::PzCoreBusCommand;
use crate::config::PzCoreBusConfig;
use crate::item::{PzCoreBusItem, PzCoreBusItemHandle, initial_offset};
use crate::master_agent::PzCoreBusMasterSequencer;
use crate::waiter::{PzCoreBusItemFuture, PzCoreBusMonitorPort};

/// What every master sequence holds.
#[derive(Default)]
pub struct PzCoreBusMasterSeqBase {}

/// The master's protocol, for any sequence on its sequencer.
pub trait PzCoreBusMasterSequence:
    SequenceCore<Sequencer = PzCoreBusMasterSequencer> + HasBase<PzCoreBusMasterSeqBase>
{
    /// Sends `item` (a request) and waits for its end, its response's or a
    /// posted request's, returning the item with its response:
    /// pzvip_corebus's access sequence. An error if a reset cut it short
    /// (`ResponseDropped`).
    async fn access(&mut self, mut item: PzCoreBusItem) -> Result<PzCoreBusItem, TestError> {
        item.need_response = true;
        let request = self.send(item).await?;
        Ok(self.get_response(&request).await?)
    }

    /// Sends `item` (a request) without waiting for its end, and returns
    /// its handle: the driver fills the response in, and marks its end
    /// (`item.end_event().wait_on().await`). An item with `need_response`
    /// also gets it back (`get_response`), or an error if a reset cut it
    /// short.
    async fn send(&mut self, mut item: PzCoreBusItem) -> Result<PzCoreBusItemHandle, TestError> {
        self.start_item(&mut item).await?;
        self.finish_item(item).await
    }

    /// A non-posted write of `length` units from `address`, `data` a beat
    /// each, the bytes of its units enabled; the rest (ID, delays, ..)
    /// random. Returns the item with its response.
    async fn write(
        &mut self,
        address: u64,
        length: u32,
        data: &[U512],
    ) -> Result<PzCoreBusItem, TestError> {
        let config = self.config();
        let mut item = self.request(PzCoreBusCommand::WriteNp, address, length)?;
        let beats = item.burst_length as usize;
        if data.len() != beats {
            return Err(TestError::new(format!(
                "a write of {length} units from {address:#x} has {beats} beats, not {}",
                data.len()
            )));
        }
        item.request_data = data.to_vec();
        if config.params.use_byte_enable {
            item.byte_enable = unit_byte_enables(&config, &item);
        }
        self.access(item).await
    }

    /// A read of `length` units from `address`, as `write`: returns the
    /// item with its data.
    async fn read(&mut self, address: u64, length: u32) -> Result<PzCoreBusItem, TestError> {
        let item = self.request(PzCoreBusCommand::Read, address, length)?;
        self.access(item).await
    }

    /// A message of `code`, non-posted or posted, the rest random. Returns
    /// the item with its response, a non-posted one's.
    async fn send_message(
        &mut self,
        code: u32,
        non_posted: bool,
    ) -> Result<PzCoreBusItem, TestError> {
        let command = if non_posted {
            PzCoreBusCommand::MessageNp
        } else {
            PzCoreBusCommand::Message
        };
        let config = self.config();
        let mut item = PzCoreBusItem::master();
        randomize_with!(item, &config, {
            command == { command };
            message_code == { code };
        })
        .map_err(|e| TestError::new(e.report()))?;
        self.access(item).await
    }

    /// Waits for the next item the agent's monitor publishes on `port`,
    /// of `id` if given, as pzvip_corebus's `get_<port>_item(_by_id)`.
    /// Only the items published after the call are waited for: the future
    /// is registered at the call, so it may be made before the access is
    /// sent and awaited after.
    fn wait_for_item(&self, port: PzCoreBusMonitorPort, id: Option<u32>) -> PzCoreBusItemFuture {
        self.sequencer().waiters.wait(port, id)
    }

    /// A request of the command, address and length given, the rest
    /// random (the data of a write too).
    fn request(
        &self,
        command: PzCoreBusCommand,
        address: u64,
        length: u32,
    ) -> Result<PzCoreBusItem, TestError> {
        let config = self.config();
        let mut item = PzCoreBusItem::master();
        randomize_with!(item, &config, {
            command == { command };
            address == { address };
            length == { length };
        })
        .map_err(|e| TestError::new(e.report()))?;
        Ok(item)
    }
}

impl<S> PzCoreBusMasterSequence for S where
    S: SequenceCore<Sequencer = PzCoreBusMasterSequencer> + HasBase<PzCoreBusMasterSeqBase>
{
}

/// The byte enable of each beat of `item`'s data: the bytes of the units
/// from the address's on, `length` of them.
fn unit_byte_enables(config: &PzCoreBusConfig, item: &PzCoreBusItem) -> Vec<u64> {
    let unit_bytes = config.params.unit_data_width / 8;
    let unit_mask = if unit_bytes >= 64 {
        u64::MAX
    } else {
        (1u64 << unit_bytes) - 1
    };
    let data_size = config.data_size();
    let first = initial_offset(config, item.command, item.address, true);
    let units = first..first + item.length;
    (0..item.burst_length)
        .map(|beat| {
            (0..data_size)
                .filter(|unit| units.contains(&(beat * data_size + unit)))
                .fold(0, |enable, unit| enable | unit_mask << (unit * unit_bytes))
        })
        .collect()
}

/// The master as a BFM: a sequence with no body, on which a test calls
/// `PzCoreBusMasterSequence`'s methods as tasks.
#[sequence(sequencer = PzCoreBusMasterSequencer, base = PzCoreBusMasterSeqBase, proxy)]
pub struct PzCoreBusMasterBfm {}
