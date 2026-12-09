//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The configuration of a pzcorebus agent, as pzvip_corebus's
//! `pzvip_corebus_configuration`.

use std::fmt;

use verald::prelude::{AgentConfig, DefaultSequence, InstanceContext, Knob};
use verald_vip_common::{DelayConfig, Memory};

use crate::slave_agent::PzCoreBusSlaveSequencer;
use crate::slave_sequence::PzCoreBusSlaveDefaultSequence;
use crate::{PzCoreBusCommand, PzCoreBusParams, PzCoreBusProfile, pzcorebus_pkg};

/// The configuration of a pzcorebus agent (master or slave). Not
/// randomized, unlike pzvip_corebus's: a test sets the values it wants,
/// usually from the bus's configuration ([`from_params`]), and
/// [`validate`] checks them as pzvip_corebus's constraints do. The delays,
/// the accepts at rest and the switches a test flips while it runs are
/// [`Knob`]s.
///
/// The bus's widths are its parameters ([`PzCoreBusParams`]), taken as
/// pzbcm's Veryl `pzcorebus_config` takes them.
///
/// [`from_params`]: PzCoreBusConfig::from_params
/// [`validate`]: PzCoreBusConfig::validate
#[derive(Clone)]
pub struct PzCoreBusConfig {
    /// Whether the agent drives the bus (a driver and a sequencer), or
    /// only watches it (a monitor).
    pub active: bool,
    /// The path the test module registered the driver's modport under
    /// (`tb.set_modport`): the master's, or the slave's. Its clock and reset
    /// (`<path>.clk`, `<path>.rst`) are the bus's.
    pub driver_if: &'static str,
    /// The path of the monitor's modport.
    pub monitor_if: &'static str,
    /// The bus's parameters, as a profile takes them
    /// ([`PzCoreBusParams::normalized`]): the widths in use, at most the
    /// project's properties (`pzcorebus_pkg::ID_WIDTH`, ..); a width of 0:
    /// no such signal. The widths and sizes derived from them are its
    /// methods, which the configuration's delegate to.
    pub params: PzCoreBusParams,
    /// Whether a slave's data monitor writes the read data it sees into
    /// the memory.
    pub monitor_read_data: bool,
    /// The weights of a response's error bit, 0 and 1.
    pub weight_no_error: u32,
    pub weight_error: u32,
    /// Whether a slave responds in the order of the requests; otherwise
    /// in any order, keeping the order of an ID's.
    pub in_order_response: bool,
    /// The non-posted requests a slave takes before it holds its command
    /// accept low, until their responses end; 0: no limit.
    pub outstanding_non_posted_accesses: u32,
    /// The responses a slave keeps outstanding; 0: no limit.
    pub outstanding_responses: u32,
    /// Whether a MEMORY_H slave interleaves the responses of IDs, in
    /// pieces of `min_interleave_size` to `max_interleave_size` beats (0:
    /// no limit).
    pub enable_response_interleaving: bool,
    pub min_interleave_size: u32,
    pub max_interleave_size: u32,
    pub request_start_delay: Knob<DelayConfig>,
    pub data_delay: Knob<DelayConfig>,
    pub response_start_delay: Knob<DelayConfig>,
    pub response_delay: Knob<DelayConfig>,
    /// An accept's value at rest, and its delay after a valid.
    pub default_command_accept: Knob<bool>,
    pub command_accept_delay: Knob<DelayConfig>,
    pub default_data_accept: Knob<bool>,
    pub data_accept_delay: Knob<DelayConfig>,
    pub default_response_accept: Knob<bool>,
    pub response_accept_delay: Knob<DelayConfig>,
    /// Holds an accept low while set; only with its `use_force_*`, which
    /// makes the driver look at it every cycle.
    pub force_command_accept_low: Knob<bool>,
    pub use_force_command_accept_low: bool,
    pub force_data_accept_low: Knob<bool>,
    pub use_force_data_accept_low: bool,
    pub force_response_accept_low: Knob<bool>,
    pub use_force_response_accept_low: bool,
    /// While set, the monitor marks the requests whose commands begin
    /// (`PzCoreBusItem::drop_response`), and a slave drops their responses;
    /// the master's monitor waits for them unless its configuration sets it
    /// too.
    pub drop_response: Knob<bool>,
    /// A slave holds its responses back while set.
    pub block_sending_response: Knob<bool>,
    /// Whether the drivers drive 0 on the bits beyond the widths in use;
    /// otherwise they drive what the items hold.
    pub mask_unused_bits: bool,
    /// Whether the register model's front door writes with a non-posted
    /// write (`WRITE_NP`), whose response it checks; a posted one
    /// (`WRITE`) otherwise, as pzvip_corebus's adapter by default.
    pub ral_non_posted_write: bool,
    /// The sequence a slave's sequencer runs in the background: by
    /// default [`PzCoreBusSlaveDefaultSequence`], which answers every
    /// request.
    pub default_sequence: DefaultSequence<PzCoreBusSlaveSequencer>,
}

/// An active MEMORY_L agent at the project's widths, without request and
/// response information, the byte enable used, the response's error bit
/// always 0, out-of-order responses without limit or interleaving, no
/// delays and the accepts high at rest.
impl Default for PzCoreBusConfig {
    fn default() -> Self {
        PzCoreBusConfig {
            active: true,
            driver_if: "",
            monitor_if: "",
            params: PzCoreBusParams {
                profile: PzCoreBusProfile::MemoryL,
                id_width: pzcorebus_pkg::ID_WIDTH,
                address_width: pzcorebus_pkg::ADDRESS_WIDTH,
                data_width: pzcorebus_pkg::MAX_DATA_WIDTH,
                unit_data_width: pzcorebus_pkg::MAX_DATA_WIDTH,
                max_data_width: pzcorebus_pkg::MAX_DATA_WIDTH,
                use_byte_enable: true,
                max_length: pzcorebus_pkg::MAX_LENGTH,
                atomic_command_width: pzcorebus_pkg::ATOMIC_COMMAND_WIDTH,
                message_code_width: pzcorebus_pkg::MESSAGE_CODE_WIDTH,
                request_info_width: 0,
                response_info_width: 0,
                response_boundary: 0,
            },
            monitor_read_data: false,
            weight_no_error: 1,
            weight_error: 0,
            in_order_response: false,
            outstanding_non_posted_accesses: 0,
            outstanding_responses: 0,
            enable_response_interleaving: false,
            min_interleave_size: 0,
            max_interleave_size: 0,
            request_start_delay: Knob::default(),
            data_delay: Knob::default(),
            response_start_delay: Knob::default(),
            response_delay: Knob::default(),
            default_command_accept: Knob::new(true),
            command_accept_delay: Knob::default(),
            default_data_accept: Knob::new(true),
            data_accept_delay: Knob::default(),
            default_response_accept: Knob::new(true),
            response_accept_delay: Knob::default(),
            force_command_accept_low: Knob::new(false),
            use_force_command_accept_low: false,
            force_data_accept_low: Knob::new(false),
            use_force_data_accept_low: false,
            force_response_accept_low: Knob::new(false),
            use_force_response_accept_low: false,
            drop_response: Knob::new(false),
            block_sending_response: Knob::new(false),
            mask_unused_bits: false,
            ral_non_posted_write: false,
            default_sequence: DefaultSequence::new(PzCoreBusSlaveDefaultSequence::new),
        }
    }
}

impl AgentConfig for PzCoreBusConfig {
    fn active(&self) -> bool {
        self.active
    }
}

/// What an agent keeps while it runs, as pzvip_corebus's
/// `pzvip_corebus_status`: the slave's memory and access count.
#[derive(Debug, Default)]
pub struct PzCoreBusStatus {
    /// What the writes a slave answered wrote, and its reads read: made at
    /// the slave agent's build, at the configuration's data width, unless
    /// the test set one first.
    pub memory: Option<Memory>,
    /// The slave agent's count of the requests it has seen.
    pub access_count: PzCoreBusAccessCount,
}

/// The requests a slave agent has seen, as pzvip_corebus's
/// `pzvip_corebus_access_count`: by command, at their commands' ends, and
/// the non-posted ones waiting for their responses, which a reset clears.
#[derive(Clone, Debug, Default)]
pub struct PzCoreBusAccessCount {
    commands: [u64; 16],
    pub ongoing_non_posted_accesses: u64,
}

impl PzCoreBusAccessCount {
    /// The requests of `command` seen.
    pub fn command_count(&self, command: PzCoreBusCommand) -> u64 {
        self.commands[command as usize]
    }

    pub(crate) fn count_command(&mut self, command: PzCoreBusCommand) {
        self.commands[command as usize] += 1;
    }
}

/// The context the agent's parts share: the configuration and the status,
/// as an instance's (`PzCoreBusContext::from(config)`).
pub type PzCoreBusContext = InstanceContext<PzCoreBusConfig, PzCoreBusStatus>;

/// A setting out of its range, as [`PzCoreBusConfig::validate`] reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PzCoreBusConfigError(pub String);

impl fmt::Display for PzCoreBusConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "pzcorebus configuration: {}", self.0)
    }
}

impl std::error::Error for PzCoreBusConfigError {}

impl PzCoreBusConfig {
    /// The bus's parameters, as a test module hands them over and as a
    /// profile takes them ([`PzCoreBusParams::normalized`]), and the
    /// defaults for the rest.
    pub fn from_params(params: &PzCoreBusParams) -> Self {
        PzCoreBusConfig {
            params: params.normalized(),
            ..PzCoreBusConfig::default()
        }
    }

    pub fn is_csr(&self) -> bool {
        self.params.is_csr()
    }

    /// Whether the bus is a memory bus: MEMORY_L or MEMORY_H.
    pub fn is_memory(&self) -> bool {
        self.params.is_memory()
    }

    pub fn is_memory_h(&self) -> bool {
        self.params.is_memory_h()
    }

    /// The width of `mlength` ([`PzCoreBusParams::length_width`]).
    pub fn length_width(&self) -> u32 {
        self.params.length_width()
    }

    /// The width of `mparam` ([`PzCoreBusParams::request_param_width`]).
    pub fn request_param_width(&self) -> u32 {
        self.params.request_param_width()
    }

    /// The width of `mdata_byteen` ([`PzCoreBusParams::byte_enable_width`]).
    pub fn byte_enable_width(&self) -> u32 {
        self.params.byte_enable_width()
    }

    /// The width of `sresp_uniten` ([`PzCoreBusParams::unit_enable_width`]).
    pub fn unit_enable_width(&self) -> u32 {
        self.params.unit_enable_width()
    }

    /// The width of `sresp_last` ([`PzCoreBusParams::response_last_width`]).
    pub fn response_last_width(&self) -> u32 {
        self.params.response_last_width()
    }

    /// The units of a request's beat.
    pub fn data_size(&self) -> u32 {
        self.params.data_size()
    }

    /// The units of a MEMORY_H response's beat at most.
    pub fn max_data_size(&self) -> u32 {
        self.params.max_data_size()
    }

    /// A request's beats at most ([`PzCoreBusParams::max_burst_length`]).
    pub fn max_burst_length(&self) -> u32 {
        self.params.max_burst_length()
    }

    /// An atomic's largest length ([`PzCoreBusParams::max_atomic_length`]).
    pub fn max_atomic_length(&self) -> u32 {
        self.params.max_atomic_length()
    }

    /// The bits of an address below a unit's (log2 of a unit's bytes).
    pub fn address_shift(&self) -> u32 {
        self.params.address_shift()
    }

    /// Checks the settings: the bus's parameters
    /// ([`PzCoreBusParams::validate`]), and the interleaved pieces' sizes.
    pub fn validate(&self) -> Result<(), PzCoreBusConfigError> {
        self.params.validate()?;
        if self.is_memory_h()
            && self.min_interleave_size > self.max_interleave_size
            && self.max_interleave_size > 0
        {
            return Err(PzCoreBusConfigError(format!(
                "min_interleave_size {} is above max_interleave_size {}",
                self.min_interleave_size, self.max_interleave_size
            )));
        }
        Ok(())
    }
}
