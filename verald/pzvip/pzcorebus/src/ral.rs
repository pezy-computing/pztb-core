//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The bus for Verald's register model, as pzvip_corebus's adapter and
//! predictor: the front door, on the master's sequencer, and the subscriber
//! predicting a model from the monitor's items. A CSR bus only: an access
//! is a single beat, each register's bytes on the lanes of their addresses.

use verald::bnum::types::U512;
use verald::prelude::*;
use verald::tb::ral::ral_subscriber;

use crate::PzCoreBusCommand;
use crate::config::{PzCoreBusConfig, PzCoreBusContext};
use crate::item::{PzCoreBusItem, PzCoreBusItemHandle};
use crate::master_agent::PzCoreBusMasterSequencer;
use crate::master_sequence::{PzCoreBusMasterBfm, PzCoreBusMasterSequence};

/// Each access as requests through the master's BFM, a request per bus
/// word the register covers: a register narrower than the bus on the
/// lanes of its address, a write's bytes alone enabled. A write is posted
/// (`WRITE`), or non-posted with `ral_non_posted_write` (pzvip_corebus's
/// `use_non_posted_write`); an error bit of a response is the access's
/// error response, a posted write's taken as fine. An error on a bus other
/// than CSR, and for a write narrower than the bus without the byte enable,
/// which would write the bytes of its word beside it.
impl RalFrontdoor for PzCoreBusMasterSequencer {
    async fn ral_access(
        sequencer: &SequencerHandle<Self>,
        access: &mut RalAccess<'_>,
    ) -> Result<(), TestError> {
        let mut bus = PzCoreBusMasterBfm::new(sequencer);
        let config = bus.config();
        csr_only(&config, "front door")?;
        let bus_bytes = (config.params.data_width / 8) as usize;
        let beat_bytes = access.n_bytes.min(bus_bytes);
        let write_command = if config.ral_non_posted_write {
            PzCoreBusCommand::WriteNp
        } else {
            PzCoreBusCommand::Write
        };
        let mut status = Status::Ok;
        for mut beat in access.beats::<U512, u64>(beat_bytes) {
            let lane = lane(beat.addr(), beat_bytes, bus_bytes)?;
            let shift = (lane * 8) as u32;
            let item = match beat.direction() {
                Direction::Write => {
                    if !config.params.use_byte_enable && beat_bytes < bus_bytes {
                        return Err(TestError::new(format!(
                            "a write of {beat_bytes} bytes at {:#x} without the byte enable \
                             writes its whole {bus_bytes}-byte bus word",
                            beat.addr()
                        )));
                    }
                    let mut item = bus.request(write_command, beat.addr(), 1)?;
                    item.request_data = vec![beat.data() << shift];
                    if config.params.use_byte_enable {
                        item.byte_enable = vec![beat.byte_enable() << lane];
                    }
                    bus.access(item).await?
                }
                Direction::Read => {
                    let item = bus.read(beat.addr(), 1).await?;
                    beat.set_data(item.response_data[0] >> shift);
                    item
                }
            };
            status |= status_of(&item);
        }
        access.status = status;
        Ok(())
    }
}

/// Predicts the model `M` from the monitor's items (the agent's analysis
/// port), its mirrors reset at each reset of the bus, as pzvip_corebus's
/// predictor. An error at its build on a bus other than CSR.
#[component(subscriber)]
#[ral_subscriber]
pub struct PzCoreBusRalSubscriber<M: RalModel> {
    #[context]
    context: PzCoreBusContext,
    #[ral_model]
    model: RalModelRef<M>,
}

#[component(subscriber, passive)]
#[ral_subscriber]
impl<M: RalModel> Component for PzCoreBusRalSubscriber<M> {
    type Context = PzCoreBusContext;

    fn build(scope: &Scope, context: PzCoreBusContext) -> Result<Self, TestError> {
        let config = context.config();
        csr_only(config, "subscriber")?;
        scope.reset(&format!("{}.rst", config.monitor_if))?;
        Ok(PzCoreBusRalSubscriber {
            context,
            model: RalModelRef::new(),
        })
    }
}

impl<M: RalModel> RalSubscriber for PzCoreBusRalSubscriber<M> {
    type Item = PzCoreBusItemHandle;

    fn convert(&self, item: &PzCoreBusItemHandle) -> Vec<RalObserved> {
        observed(&item.borrow(), self.context.config())
            .into_iter()
            .collect()
    }
}

/// An error on a bus other than CSR.
fn csr_only(config: &PzCoreBusConfig, what: &str) -> Result<(), TestError> {
    if config.is_csr() {
        Ok(())
    } else {
        Err(TestError::new(format!(
            "the register model's {what} is for a CSR bus, not {:?}",
            config.params.profile
        )))
    }
}

/// The lane of a beat of `beat_bytes` at `addr`: an error if it crosses a
/// bus word.
fn lane(addr: u64, beat_bytes: usize, bus_bytes: usize) -> Result<usize, TestError> {
    let lane = (addr % bus_bytes as u64) as usize;
    if lane + beat_bytes > bus_bytes {
        return Err(TestError::new(format!(
            "the access of {beat_bytes} bytes at {addr:#x} crosses a {bus_bytes}-byte bus word"
        )));
    }
    Ok(lane)
}

/// An error response for an error bit; none for a posted request.
fn status_of(item: &PzCoreBusItem) -> Status {
    if item.error.iter().any(|&e| e) {
        Status::Error
    } else {
        Status::Ok
    }
}

/// A read or a write (a broadcast too) as the bytes from its address to
/// the end of its bus word, a write's enabled by its byte enable; none for
/// another request.
fn observed(item: &PzCoreBusItem, config: &PzCoreBusConfig) -> Option<RalObserved> {
    let direction = if item.is_write_request() {
        Direction::Write
    } else if item.is_read_request() {
        Direction::Read
    } else {
        return None;
    };
    let bus_bytes = (config.params.data_width / 8) as usize;
    let lane = (item.address % bus_bytes as u64) as usize;
    let n_bytes = bus_bytes - lane;
    let words = n_bytes.div_ceil(8);
    let data = match direction {
        Direction::Write => item.request_data.first(),
        Direction::Read => item.response_data.first(),
    }
    .copied()
    .unwrap_or_default()
        >> (lane * 8) as u32;
    let mut observed = RalObserved::new(item.address, &data, n_bytes, direction, status_of(item));
    observed.data.truncate(words);
    if direction == Direction::Write && config.params.use_byte_enable {
        let enable = item.byte_enable.first().copied().unwrap_or(0) >> lane;
        observed.byte_enable = (0..words).map(|w| (enable >> (w * 8)) as u8).collect();
    }
    Some(observed)
}

#[cfg(test)]
mod tests {
    use verald::bnum::cast::As;

    use super::*;
    use crate::{PzCoreBusParams, PzCoreBusProfile, PzCoreBusResponseType};

    fn config(data_width: u32) -> PzCoreBusConfig {
        let defaults = PzCoreBusConfig::default();
        PzCoreBusConfig::from_params(&PzCoreBusParams {
            profile: PzCoreBusProfile::Csr,
            data_width,
            ..defaults.params
        })
    }

    fn item(command: PzCoreBusCommand, address: u64, data: u64, enable: u64) -> PzCoreBusItem {
        let write = command != PzCoreBusCommand::Read;
        PzCoreBusItem {
            command,
            address,
            length: 1,
            burst_length: 1,
            request_data: if write { vec![data.as_()] } else { Vec::new() },
            byte_enable: if write { vec![enable] } else { Vec::new() },
            response_type: if write {
                PzCoreBusResponseType::Response
            } else {
                PzCoreBusResponseType::ResponseWithData
            },
            response_data: if write { Vec::new() } else { vec![data.as_()] },
            error: if command == PzCoreBusCommand::Write {
                Vec::new()
            } else {
                vec![false]
            },
            ..Default::default()
        }
    }

    #[test]
    fn a_write_on_the_upper_lanes_is_its_address_s_bytes() {
        // 64-bit bus, a 32-bit register at 0x4: lanes 4 to 7
        let item = item(PzCoreBusCommand::Write, 0x1004, 0x1234_5678_0000_0000, 0xf0);
        let observed = observed(&item, &config(64)).expect("a write");
        assert_eq!(observed.addr, 0x1004);
        assert_eq!(observed.n_bytes, 4);
        assert_eq!(observed.direction, Direction::Write);
        assert_eq!(observed.data, [0x1234_5678]);
        assert_eq!(observed.byte_enable, [0x0f]);
        assert_eq!(observed.status, Status::Ok);
    }

    #[test]
    fn a_read_enables_every_byte_and_an_error_is_kept() {
        let mut item = item(PzCoreBusCommand::Read, 0x2000, 0xabcd, 0);
        item.error = vec![true];
        let observed = observed(&item, &config(32)).expect("a read");
        assert_eq!((observed.n_bytes, observed.data.clone()), (4, vec![0xabcd]));
        assert!(observed.byte_enable.is_empty());
        assert_eq!(observed.status, Status::Error);
    }

    #[test]
    fn a_write_without_the_byte_enable_enables_every_byte() {
        let mut config = config(32);
        config.params.use_byte_enable = false;
        let item = item(PzCoreBusCommand::WriteNp, 0x0, 0x55, 0x1);
        assert!(
            observed(&item, &config)
                .expect("a write")
                .byte_enable
                .is_empty()
        );
    }

    #[test]
    fn a_message_is_no_access() {
        let mut item = item(PzCoreBusCommand::Write, 0x0, 0, 0);
        item.command = PzCoreBusCommand::Message;
        assert!(observed(&item, &config(32)).is_none());
    }

    #[test]
    fn a_beat_crossing_a_bus_word_is_an_error() {
        assert_eq!(lane(0x4, 4, 8).unwrap(), 4);
        assert_eq!(lane(0x8, 8, 8).unwrap(), 0);
        assert!(lane(0x6, 4, 8).is_err());
    }
}
