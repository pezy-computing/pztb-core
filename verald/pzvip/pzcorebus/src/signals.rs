//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! What the drivers and the monitor share on the interface's signals: the
//! bits kept of a value, and a response's beat as sampled.

use verald::bnum::types::U512;
use veryl_component::Packed;

use crate::config::PzCoreBusConfig;
use crate::{PzCoreBusProfile, PzCoreBusResponseType};

/// The bits of `value` kept for a signal `width` bits wide in use, as
/// pzvip_corebus's masks: none for a width of 0 (no such signal); with
/// `mask_unused_bits`, the low `width` bits; otherwise every bit.
pub(crate) fn keep<T: Packed + Clone + Default>(
    value: &T,
    width: u32,
    config: &PzCoreBusConfig,
) -> T {
    if width == 0 {
        T::default()
    } else if config.mask_unused_bits {
        verald_vip_common::resize(value, width)
    } else {
        value.clone()
    }
}

/// A response's beat.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ResponseBeat {
    pub response_type: PzCoreBusResponseType,
    pub id: u32,
    pub error: bool,
    pub data: U512,
    pub info: u32,
    /// `sresp_last`: bit 0 ends the response, bit 1 a MEMORY_H response's
    /// piece (another ID's beats may follow); a CSR bus's beats are all
    /// last, a MEMORY_L bus has bit 0 alone.
    pub last: u8,
}

impl ResponseBeat {
    /// Whether the beat ends its response.
    pub fn ends_response(&self) -> bool {
        self.last & 1 != 0
    }

    /// `sresp_last` as the profile carries it.
    pub fn last_of(sresp_last: u8, config: &PzCoreBusConfig) -> u8 {
        match config.params.profile {
            PzCoreBusProfile::Csr => 0b01,
            PzCoreBusProfile::MemoryL => sresp_last & 0b01,
            _ => sresp_last & 0b11,
        }
    }
}

/// `sample_response(&self, config) -> ResponseBeat` and `response_id` for a
/// clocking block whose modport (`bus`) takes the response channel in.
macro_rules! response_sample {
    ($cb:ty) => {
        impl $cb {
            /// The beat on the response channel.
            fn sample_response(
                &self,
                config: &$crate::config::PzCoreBusConfig,
            ) -> $crate::signals::ResponseBeat {
                use verald_vip_common::resize;
                use $crate::pzcorebus_pkg;
                use $crate::signals::{ResponseBeat, keep};
                let b = &self.bus;
                let data: verald::bnum::types::U512 =
                    resize(&b.sdata, pzcorebus_pkg::MAX_DATA_WIDTH);
                let info: u32 = resize(&b.sinfo, pzcorebus_pkg::RESPONSE_INFO_WIDTH);
                let last: u8 = resize(&b.sresp_last, 2);
                ResponseBeat {
                    response_type: b.sresp,
                    id: self.response_id(config),
                    error: b.serror,
                    data: if b.sresp == $crate::PzCoreBusResponseType::ResponseWithData {
                        keep(&data, config.params.data_width, config)
                    } else {
                        Default::default()
                    },
                    info: keep(&info, config.params.response_info_width, config),
                    last: ResponseBeat::last_of(last, config),
                }
            }

            /// The ID of the beat on the response channel.
            fn response_id(&self, config: &$crate::config::PzCoreBusConfig) -> u32 {
                let id: u32 =
                    verald_vip_common::resize(&self.bus.sid, $crate::pzcorebus_pkg::ID_WIDTH);
                $crate::signals::keep(&id, config.params.id_width, config)
            }
        }
    };
}

pub(crate) use response_sample;
