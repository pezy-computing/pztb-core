//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! A pzcorebus VIP for Verald, ported from pzvip_corebus. So far it
//! provides:
//!
//! - the interface and the types of its signals, for Veryl
//!   (`pzcorebus_if.veryl`, `pzcorebus_pkg.veryl`, marked `#[export]`),
//!   generated here ([`pzcorebus_if`], [`pzcorebus_pkg`]) at the widths of
//!   the project's properties;
//! - the bus's configuration as a test module hands it over
//!   ([`PzCoreBusParams`], read with `setup_context.get`);
//! - the configuration of an agent ([`PzCoreBusConfig`]), made from it;
//! - the item ([`PzCoreBusItem`]), shared as a [`PzCoreBusItemHandle`], with
//!   the helpers on commands and burst lengths;
//! - the monitor ([`PzCoreBusMonitor`]) and the master agent
//!   ([`PzCoreBusMasterAgent`]), with the master's sequences
//!   ([`PzCoreBusMasterSequence`], [`PzCoreBusMasterBfm`]);
//! - the slave agent ([`PzCoreBusSlaveAgent`]), its default sequence
//!   ([`PzCoreBusSlaveDefaultSequence`]) answering from the status's memory,
//!   which its data monitor writes, and its access count;
//! - the register model's front door on the master's sequencer, and its
//!   subscriber ([`PzCoreBusRalSubscriber`]), on a CSR bus;
//! - the item waiters of both agents' sequences (`wait_for_item`), and the
//!   slave's memory backdoor (`backdoor_put`, `backdoor_get`,
//!   [`PzCoreBusSlaveBfm`]).

#![allow(async_fn_in_trait)]

use verald::tb::core::FromSetting;
use veryl_component::{Packed, Value};

// Generated from the description Veryl writes into this crate at each run
// (`veryl.types.json`).
veryl_component::import!(pzcorebus_pkg);
veryl_component::import!(pzcorebus_if, use(pzcorebus_pkg = crate::pzcorebus_pkg));

/// `pzcorebus_pkg`'s types, named as the VIP's other types.
pub type PzCoreBusProfile = pzcorebus_pkg::BusProfile;
pub type PzCoreBusCommand = pzcorebus_pkg::Command;
pub type PzCoreBusResponseType = pzcorebus_pkg::ResponseType;
pub type PzCoreBusParams = pzcorebus_pkg::BusParams;

// The enums of the package as random variables.
verald::random::impl_rand_enum!(pzcorebus_pkg::Command, pzcorebus_pkg::ResponseType);

mod assertions;
mod config;
mod item;
mod master_agent;
mod master_constraints;
mod master_sequence;
mod monitor;
mod params;
mod payload;
mod ral;
mod signals;
mod slave_agent;
mod slave_constraints;
mod slave_sequence;
mod waiter;

pub use assertions::{
    PzCoreBusAssertions, PzCoreBusCommandSample, PzCoreBusDataSample, PzCoreBusResponseSample,
};
pub use config::{
    PzCoreBusAccessCount, PzCoreBusConfig, PzCoreBusConfigError, PzCoreBusContext, PzCoreBusStatus,
};
pub use item::{
    CSR_COMMANDS, MEMORY_COMMANDS, PzCoreBusEventKind, PzCoreBusItem, PzCoreBusItemHandle,
    burst_length, initial_offset, is_atomic_command, is_command_with_data, is_message_command,
    is_non_posted_command, is_posted_command, is_read_command, is_response_with_data,
    is_write_command, request_ended, response_burst_length,
};
pub use master_agent::{PzCoreBusMasterAgent, PzCoreBusMasterDriver, PzCoreBusMasterSequencer};
pub use master_constraints::PzCoreBusMasterConstraints;
pub use master_sequence::{PzCoreBusMasterBfm, PzCoreBusMasterSeqBase, PzCoreBusMasterSequence};
pub use monitor::{
    PzCoreBusMasterMonitor, PzCoreBusMasterSide, PzCoreBusMonitor, PzCoreBusSide,
    PzCoreBusSlaveMonitor, PzCoreBusSlaveSide,
};
pub use ral::PzCoreBusRalSubscriber;
pub use slave_agent::{
    PzCoreBusAccessCountMonitor, PzCoreBusSlaveAgent, PzCoreBusSlaveDataMonitor,
    PzCoreBusSlaveDriver, PzCoreBusSlaveSequencer,
};
pub use slave_constraints::PzCoreBusSlaveConstraints;
pub use slave_sequence::{
    PzCoreBusSlaveBfm, PzCoreBusSlaveDefaultSequence, PzCoreBusSlaveSeqBase, PzCoreBusSlaveSequence,
};
pub use waiter::{
    PzCoreBusItemFuture, PzCoreBusItemWaiter, PzCoreBusItemWaiters, PzCoreBusMonitorPort,
};

/// The bus's configuration, as a test module passes it
/// (`tb.set("<key>", config)`), read in a test's `setup`:
/// `setup_context.get::<PzCoreBusParams>("<key>")?`.
impl FromSetting for PzCoreBusParams {
    fn from_setting(value: &Value) -> Result<Self, String> {
        Self::from_value(value).map_err(|e| e.to_string())
    }
}

// The limits on the project's properties. Veryl has no check at compile
// time, so they are checked here, on the description it writes: a project
// setting a property beyond them fails to build its testbench. The limits
// are those of the types the VIP's own code holds the values in.
const _: () = {
    use pzcorebus_pkg::{
        ADDRESS_WIDTH, ATOMIC_COMMAND_WIDTH, ID_WIDTH, MAX_DATA_WIDTH, MAX_LENGTH,
        MESSAGE_CODE_WIDTH, MIN_DATA_WIDTH, REQUEST_INFO_WIDTH, RESPONSE_INFO_WIDTH,
    };
    assert!(ID_WIDTH >= 1 && ID_WIDTH <= 32, "ID_WIDTH must be 1 to 32");
    assert!(
        ADDRESS_WIDTH >= 1 && ADDRESS_WIDTH <= 64,
        "ADDRESS_WIDTH must be 1 to 64"
    );
    assert!(
        MAX_LENGTH >= 1 && MAX_LENGTH <= 1024 && MAX_LENGTH.is_power_of_two(),
        "MAX_LENGTH must be one of 1, 2, 4, .., 1024"
    );
    assert!(
        ATOMIC_COMMAND_WIDTH >= 1 && ATOMIC_COMMAND_WIDTH <= 32,
        "ATOMIC_COMMAND_WIDTH must be 1 to 32"
    );
    assert!(
        MESSAGE_CODE_WIDTH >= 1 && MESSAGE_CODE_WIDTH <= 32,
        "MESSAGE_CODE_WIDTH must be 1 to 32"
    );
    assert!(
        REQUEST_INFO_WIDTH >= 1 && REQUEST_INFO_WIDTH <= 32,
        "REQUEST_INFO_WIDTH must be 1 to 32"
    );
    assert!(
        RESPONSE_INFO_WIDTH >= 1 && RESPONSE_INFO_WIDTH <= 32,
        "RESPONSE_INFO_WIDTH must be 1 to 32"
    );
    assert!(MAX_DATA_WIDTH <= 512, "MAX_DATA_WIDTH must be at most 512");
    assert!(
        MIN_DATA_WIDTH >= 8 && MIN_DATA_WIDTH.is_power_of_two() && MIN_DATA_WIDTH <= MAX_DATA_WIDTH,
        "MIN_DATA_WIDTH must be one of 8, 16, 32, .., up to MAX_DATA_WIDTH"
    );
    assert!(
        MAX_DATA_WIDTH.is_multiple_of(MIN_DATA_WIDTH),
        "MAX_DATA_WIDTH must be a multiple of MIN_DATA_WIDTH"
    );
};
