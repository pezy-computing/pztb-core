//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The constraints of a master's item, as pzvip_corebus's
//! `pzvip_corebus_master_constraints`.

use verald::prelude::constraints;
use verald_vip_common::delay_constraint;

use crate::PzCoreBusCommand;
use crate::item::{
    CSR_COMMANDS, MEMORY_COMMANDS, PzCoreBusItem, atomic, beat_offset, max_beat_offset, message,
    posted, with_data,
};

/// The constraints of a master's request ([`PzCoreBusItem::master`]),
/// on the configuration: the command of the profile, the widths in use,
/// the burst length from the address and the length, the data of its
/// beats, and the master's delays. The response's fields, the slave's,
/// are left alone.
#[constraints(for PzCoreBusItem)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PzCoreBusMasterConstraints;

#[constraints(for PzCoreBusItem)]
#[rand_off(
    response_type,
    error,
    response_data,
    response_info,
    response_delay,
    command_accept_delay,
    data_accept_delay
)]
impl PzCoreBusMasterConstraints {
    /// The command, the address and the length first, then the burst
    /// length: the arrays are solved with them as constants.
    fn solve_order() {
        solve_before([command, address, length], [burst_length]);
        solve_before(
            [command, burst_length],
            [request_data, byte_enable, data_delay, response_accept_delay],
        );
    }

    fn valid_command() {
        if { context.is_csr() } {
            command.inside({ CSR_COMMANDS });
        } else {
            command.inside({ MEMORY_COMMANDS });
        }
    }

    fn valid_id() {
        id >> { context.params.id_width } == 0;
    }

    fn valid_address() {
        address >> { context.params.address_width } == 0;
    }

    fn valid_length() {
        if { context.is_csr() } {
            length == 1;
        } else if message(command) {
            length == 0;
        } else if atomic(command) {
            // An atomic's payload is one beat, from the beat's first unit.
            length >= 1;
            length <= { context.max_atomic_length() };
        } else {
            // A request's units, from the start of the widest beat on the
            // path (the address's offset in `max_data_width`), are the
            // largest length at most: so on every bus of the path.
            let offset: u32 = max_beat_offset(context, address);
            length >= 1;
            length + offset <= { context.params.max_length };
        }
    }

    fn valid_burst_length() {
        burst_length <= { context.max_burst_length() };
        if { context.is_csr() } {
            burst_length == 1;
        } else if message(command) {
            burst_length == 0;
        } else if atomic(command) {
            burst_length == 1;
        } else {
            let offset: u32 = beat_offset(context, address);
            burst_length
                == (length + offset + { context.data_size() - 1 }) / { context.data_size() };
        }
    }

    fn valid_atomic_command() {
        if atomic(command) {
            atomic_command >> { context.params.atomic_command_width } == 0;
        } else {
            atomic_command == 0;
        }
    }

    fn valid_message_code() {
        if message(command) {
            message_code >> { context.params.message_code_width } == 0;
        } else {
            message_code == 0;
        }
    }

    fn valid_request_info() {
        request_info >> { context.params.request_info_width } == 0;
    }

    fn valid_request_data() {
        if with_data(command) {
            request_data.len() == burst_length;
        } else {
            request_data.len() == 0;
        }
        for data in request_data {
            data >> { context.params.data_width } == 0;
        }
    }

    fn valid_byte_enable() {
        if { context.params.use_byte_enable } && with_data(command) {
            byte_enable.len() == burst_length;
        } else {
            byte_enable.len() == 0;
        }
        for enable in byte_enable {
            enable >> { context.byte_enable_width() } == 0;
        }
    }

    fn request_start_delay() {
        delay_constraint(start_delay, { context.request_start_delay.get() });
    }

    fn data_delays() {
        if { context.is_memory() } && with_data(command) {
            data_delay.len() == burst_length;
        } else {
            data_delay.len() == 0;
        }
        for delay in data_delay {
            delay_constraint(delay, { context.data_delay.get() });
        }
    }

    fn response_accept_delays() {
        if posted(command) {
            response_accept_delay.len() == 0;
        } else if command.inside([PzCoreBusCommand::WriteNp, PzCoreBusCommand::MessageNp]) {
            response_accept_delay.len() == 1;
        } else {
            response_accept_delay.len() == burst_length;
        }
        for delay in response_accept_delay {
            delay_constraint(delay, { context.response_accept_delay.get() });
        }
    }

    fn default_need_response() {
        soft(!need_response);
    }
}
