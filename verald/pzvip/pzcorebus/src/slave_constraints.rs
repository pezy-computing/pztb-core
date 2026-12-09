//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The constraints of a slave's item, as pzvip_corebus's
//! `pzvip_corebus_slave_constraints`.

use verald::prelude::constraints;
use verald_vip_common::delay_constraint;

use crate::item::{PzCoreBusItem, posted, with_data};
use crate::{PzCoreBusCommand, PzCoreBusResponseType};

/// The constraints of a slave's response ([`PzCoreBusItem::slave`]) to the
/// request the item holds, on the configuration: the response's type from
/// the command, its beats, the error bits by their weights, the response
/// information, and the slave's delays. The request's fields, the master's,
/// are left alone.
#[constraints(for PzCoreBusItem)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PzCoreBusSlaveConstraints;

#[constraints(for PzCoreBusItem)]
#[rand_off(
    command,
    id,
    address,
    length,
    burst_length,
    atomic_command,
    message_code,
    request_info,
    request_data,
    byte_enable,
    data_delay,
    response_accept_delay,
    need_response
)]
impl PzCoreBusSlaveConstraints {
    /// The response's type first: the arrays are solved with it as a
    /// constant, the request's fields being constants already.
    fn solve_order() {
        solve_before(
            [response_type],
            [error, response_data, response_info, response_delay],
        );
    }

    /// With data for a read's and a non-posted atomic's response, without
    /// for the others'.
    fn valid_response_type() {
        if command.inside([PzCoreBusCommand::Read, PzCoreBusCommand::AtomicNp]) {
            response_type == PzCoreBusResponseType::ResponseWithData;
        } else {
            response_type == PzCoreBusResponseType::Response;
        }
    }

    fn valid_error() {
        if posted(command) {
            error.len() == 0;
        } else if response_type == PzCoreBusResponseType::ResponseWithData {
            error.len() == burst_length;
        } else {
            error.len() == 1;
        }
        for e in error {
            dist!(e,
                false => each { context.weight_no_error },
                true => each { context.weight_error });
        }
    }

    fn valid_response_data() {
        if response_type == PzCoreBusResponseType::ResponseWithData {
            response_data.len() == burst_length;
        } else {
            response_data.len() == 0;
        }
        for data in response_data {
            data >> { context.params.data_width } == 0;
        }
    }

    fn valid_response_info() {
        if { context.params.response_info_width == 0 } || posted(command) {
            response_info.len() == 0;
        } else if response_type == PzCoreBusResponseType::ResponseWithData {
            response_info.len() == burst_length;
        } else {
            response_info.len() == 1;
        }
        for info in response_info {
            info >> { context.params.response_info_width } == 0;
        }
    }

    fn default_response_info() {
        for (i, info) in response_info.iter().enumerate() {
            if i > 0 {
                soft(info == response_info[i - 1]);
            }
        }
    }

    fn response_start_delay() {
        delay_constraint(start_delay, { context.response_start_delay.get() });
    }

    fn response_delays() {
        if posted(command) {
            response_delay.len() == 0;
        } else if response_type == PzCoreBusResponseType::ResponseWithData {
            response_delay.len() == burst_length;
        } else {
            response_delay.len() == 1;
        }
        for delay in response_delay {
            delay_constraint(delay, { context.response_delay.get() });
        }
    }

    fn command_accept_delays() {
        delay_constraint(command_accept_delay, { context.command_accept_delay.get() });
    }

    fn data_accept_delays() {
        if { context.is_memory() } && with_data(command) {
            data_accept_delay.len() == burst_length;
        } else {
            data_accept_delay.len() == 0;
        }
        for delay in data_accept_delay {
            delay_constraint(delay, { context.data_accept_delay.get() });
        }
    }
}
