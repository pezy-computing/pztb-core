//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! A pzcorebus transaction, as pzvip_corebus's `pzvip_corebus_item` with its
//! master's and slave's variants, and the helpers on commands
//! (`pzvip_corebus_utils`).

use std::fmt;

use verald::bnum::types::U512;

use verald::prelude::{ItemEvent, constraint_fn, randomize, sequence_item};

use crate::config::PzCoreBusConfig;
use crate::master_constraints::PzCoreBusMasterConstraints;
use crate::slave_constraints::PzCoreBusSlaveConstraints;
use crate::{PzCoreBusCommand, PzCoreBusResponseType};

use crate::pzcorebus_pkg::Command::*;

/// The commands of a CSR bus, and of a memory bus (MEMORY_L, MEMORY_H).
pub const CSR_COMMANDS: [PzCoreBusCommand; 4] = [Read, Write, WriteNp, Broadcast];
pub const MEMORY_COMMANDS: [PzCoreBusCommand; 7] =
    [Read, Write, WriteNp, Atomic, AtomicNp, Message, MessageNp];

/// The bit of a command for a request carrying data, and for a non-posted
/// request.
const WITH_DATA_BIT: u8 = 2;
const NON_POSTED_BIT: u8 = 3;

fn bit(command: PzCoreBusCommand, index: u8) -> bool {
    (command as u8) >> index & 1 != 0
}

/// Whether the request carries data: a write, a broadcast or an atomic.
pub fn is_command_with_data(command: PzCoreBusCommand) -> bool {
    bit(command, WITH_DATA_BIT)
}

/// Whether the request asks for a response.
pub fn is_non_posted_command(command: PzCoreBusCommand) -> bool {
    bit(command, NON_POSTED_BIT)
}

pub fn is_posted_command(command: PzCoreBusCommand) -> bool {
    !is_non_posted_command(command)
}

pub fn is_read_command(command: PzCoreBusCommand) -> bool {
    command == Read
}

/// A write, posted or not, or a broadcast.
pub fn is_write_command(command: PzCoreBusCommand) -> bool {
    matches!(command, Write | WriteNp | Broadcast)
}

pub fn is_atomic_command(command: PzCoreBusCommand) -> bool {
    matches!(command, Atomic | AtomicNp)
}

pub fn is_message_command(command: PzCoreBusCommand) -> bool {
    matches!(command, Message | MessageNp)
}

/// Whether the response carries data: a read's, or a non-posted atomic's.
pub fn is_response_with_data(command: PzCoreBusCommand) -> bool {
    is_non_posted_command(command) && !is_write_command(command) && !is_message_command(command)
}

/// The unit of the bus's data an address starts at, within a request's
/// beat (`request`) or a MEMORY_H response's widest beat: 0 for an atomic,
/// and on a CSR bus.
pub fn initial_offset(
    config: &PzCoreBusConfig,
    command: PzCoreBusCommand,
    address: u64,
    request: bool,
) -> u32 {
    if is_atomic_command(command) || config.is_csr() {
        return 0;
    }
    let size = if request {
        config.data_size()
    } else {
        config.max_data_size()
    };
    ((address >> config.address_shift()) % u64::from(size)) as u32
}

/// The beats of a request's data: its units from the address's offset in
/// a beat, in beats; 1 on a CSR bus and for an atomic (its payload is one
/// beat, from the beat's first unit), 0 for a message.
pub fn burst_length(
    config: &PzCoreBusConfig,
    command: PzCoreBusCommand,
    address: u64,
    length: u32,
) -> u32 {
    if config.is_csr() || is_atomic_command(command) {
        1
    } else if is_message_command(command) {
        0
    } else {
        let size = config.data_size();
        (length + initial_offset(config, command, address, true)).div_ceil(size)
    }
}

/// The beats of a response: none for a posted request, 1 for a response
/// without data, a beat of the request's for one with data.
pub fn response_burst_length(
    config: &PzCoreBusConfig,
    command: PzCoreBusCommand,
    address: u64,
    length: u32,
) -> u32 {
    if is_posted_command(command) {
        0
    } else if is_response_with_data(command) {
        burst_length(config, command, address, length)
    } else {
        1
    }
}

/// The events of an item's channels, each holding its time:
/// `item.event(PzCoreBusEventKind::ResponseEnd).wait_on().await`. The
/// item's `Transfer::Begin` is at the request's begin (its command's, or
/// its data's before it), its `Transfer::End` at the item's end: the
/// response's, or a posted request's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ItemEvent)]
pub enum PzCoreBusEventKind {
    CommandBegin,
    CommandEnd,
    DataBegin,
    DataEnd,
    ResponseBegin,
    ResponseEnd,
}

/// The command's begin: the item's too if it has not begun (its data may
/// have come first).
pub(crate) fn begin_command(item: &PzCoreBusItemHandle) {
    if !item.began() {
        item.mark_begin();
    }
    item.trigger(PzCoreBusEventKind::CommandBegin);
}

/// The command's end; whether the request ended with it (see
/// [`end_request`]).
pub(crate) fn end_command(item: &PzCoreBusItemHandle, config: &PzCoreBusConfig) -> bool {
    item.trigger(PzCoreBusEventKind::CommandEnd);
    end_request(item, config)
}

/// The request data's begin, the item's too if it has not begun.
pub(crate) fn begin_data(item: &PzCoreBusItemHandle) {
    if !item.began() {
        item.mark_begin();
    }
    item.trigger(PzCoreBusEventKind::DataBegin);
}

/// The request data's end; whether the request ended with it.
pub(crate) fn end_data(item: &PzCoreBusItemHandle, config: &PzCoreBusConfig) -> bool {
    item.trigger(PzCoreBusEventKind::DataEnd);
    end_request(item, config)
}

/// If the request has ended, ends the item of a posted request, or of one
/// whose response a slave drops, which has no response; whether it has.
fn end_request(item: &PzCoreBusItemHandle, config: &PzCoreBusConfig) -> bool {
    if !request_ended(item, config) {
        return false;
    }
    let ends = {
        let it = item.borrow();
        it.is_posted_request() || it.drop_response
    };
    if ends {
        item.mark_end();
    }
    true
}

pub(crate) fn begin_response(item: &PzCoreBusItemHandle) {
    item.trigger(PzCoreBusEventKind::ResponseBegin);
}

/// The response's end, and the item's.
pub(crate) fn end_response(item: &PzCoreBusItemHandle) {
    item.trigger(PzCoreBusEventKind::ResponseEnd);
    item.mark_end();
}

/// Whether the request has ended: its command, and the data of a request
/// with data, which a CSR bus carries with the command.
pub fn request_ended(item: &PzCoreBusItemHandle, config: &PzCoreBusConfig) -> bool {
    item.is_on(PzCoreBusEventKind::CommandEnd)
        && (config.is_csr()
            || !item.borrow().is_request_with_data()
            || item.is_on(PzCoreBusEventKind::DataEnd))
}

/// Ends an item a reset cut short.
pub(crate) fn end_unfinished(item: &PzCoreBusItemHandle) {
    if !item.ended() {
        item.mark_end();
    }
}

/// The commands' kinds, for the constraints of the master's and the
/// slave's items.
#[constraint_fn]
pub(crate) fn with_data(command: PzCoreBusCommand) -> bool {
    command.inside([
        PzCoreBusCommand::Write,
        PzCoreBusCommand::WriteNp,
        PzCoreBusCommand::Broadcast,
        PzCoreBusCommand::Atomic,
        PzCoreBusCommand::AtomicNp,
    ])
}

#[constraint_fn]
pub(crate) fn posted(command: PzCoreBusCommand) -> bool {
    command.inside([
        PzCoreBusCommand::Write,
        PzCoreBusCommand::Broadcast,
        PzCoreBusCommand::Atomic,
        PzCoreBusCommand::Message,
    ])
}

#[constraint_fn]
pub(crate) fn atomic(command: PzCoreBusCommand) -> bool {
    command.inside([PzCoreBusCommand::Atomic, PzCoreBusCommand::AtomicNp])
}

#[constraint_fn]
pub(crate) fn message(command: PzCoreBusCommand) -> bool {
    command.inside([PzCoreBusCommand::Message, PzCoreBusCommand::MessageNp])
}

/// The unit `address` starts at within a request's beat on the bus of
/// `config` ([`initial_offset`] in constraints).
#[constraint_fn]
pub(crate) fn beat_offset(#[constant] config: PzCoreBusConfig, address: u64) -> u32 {
    (address >> { config.address_shift() }) % { u64::from(config.data_size()) }
}

/// The unit `address` starts at within the widest beat on the path, of
/// `max_data_width` ([`initial_offset`] for a response, in constraints):
/// a request's length is counted from it, so that it is within the largest
/// length on every bus of the path, whatever their widths.
#[constraint_fn]
pub(crate) fn max_beat_offset(#[constant] config: PzCoreBusConfig, address: u64) -> u32 {
    (address >> { config.address_shift() }) % { u64::from(config.max_data_size()) }
}

/// A pzcorebus transaction: its request (command, address, length, data)
/// and its response, with the delays a master or a slave drives it with.
///
/// One item serves both sides, as pzvip_corebus's master and slave items
/// share their base: a master's sequence randomizes the request of an item
/// made by [`master`], a slave's the response to a request in an item made
/// by [`slave`], which the slave's monitor makes. Each attaches its side's
/// constraints ([`PzCoreBusMasterConstraints`], [`PzCoreBusSlaveConstraints`],
/// pzvip_corebus's), which leave the other side's fields alone, on the
/// configuration given as the randomization's context.
///
/// `==` and `{:?}` take what the bus carries alone: not the delays,
/// `need_response` and `drop_response`, which the agents alone use, nor
/// `burst_length`, which follows from the others. With the byte enable in
/// use, `==` takes the request data's bytes enabled alone.
/// [`matches_request`] and [`matches_response`] compare, and
/// [`debug_request`] and [`debug_response`] show, one side of it;
/// [`debug_all`] shows every field. [`match_command`] and
/// [`match_write_data`] compare one channel of the request.
///
/// [`matches_request`]: PzCoreBusItem::matches_request
/// [`matches_response`]: PzCoreBusItem::matches_response
/// [`match_command`]: PzCoreBusItem::match_command
/// [`match_write_data`]: PzCoreBusItem::match_write_data
/// [`debug_request`]: PzCoreBusItem::debug_request
/// [`debug_response`]: PzCoreBusItem::debug_response
/// [`debug_all`]: PzCoreBusItem::debug_all
/// [`master`]: PzCoreBusItem::master
/// [`slave`]: PzCoreBusItem::slave
#[randomize(context = PzCoreBusConfig)]
#[sequence_item]
#[derive(Clone, Default)]
pub struct PzCoreBusItem {
    #[rand]
    pub command: PzCoreBusCommand,
    #[rand]
    pub id: u32,
    #[rand]
    pub address: u64,
    /// Units, 1 to the largest length: 1 on a CSR bus, 0 for a message.
    #[rand]
    pub length: u32,
    /// The beats of the request's data, from the command, the address and
    /// the length ([`burst_length`]): solved with the request, and set by
    /// the monitor.
    #[rand]
    pub burst_length: u32,
    #[rand]
    pub atomic_command: u32,
    #[rand]
    pub message_code: u32,
    #[rand]
    pub request_info: u32,
    /// A beat each, for a request with data.
    #[rand]
    pub request_data: Vec<U512>,
    /// A beat each, with the byte enable in use.
    #[rand]
    pub byte_enable: Vec<u64>,
    #[rand]
    pub response_type: PzCoreBusResponseType,
    /// A beat each for a response with data, one for one without.
    #[rand]
    pub error: Vec<bool>,
    #[rand]
    pub response_data: Vec<U512>,
    /// As the error bits, with the response information in use.
    #[rand]
    pub response_info: Vec<u32>,
    /// Cycles before the command (a master), or before the response (a
    /// slave).
    #[rand]
    pub start_delay: u32,
    /// Cycles before each request data beat.
    #[rand]
    pub data_delay: Vec<u32>,
    /// Cycles before each response beat.
    #[rand]
    pub response_delay: Vec<u32>,
    /// Cycles before the slave's command accept.
    #[rand]
    pub command_accept_delay: u32,
    /// Cycles before the slave's accept of each request data beat.
    #[rand]
    pub data_accept_delay: Vec<u32>,
    /// Cycles before the master's accept of each response beat.
    #[rand]
    pub response_accept_delay: Vec<u32>,
    /// Whether the master's sequence waits for the response.
    #[rand]
    pub need_response: bool,
    /// Whether a slave drops the response: set by the monitor at the
    /// command's begin while the configuration's `drop_response` is, or by
    /// the slave's sequence. The slave's driver sends no response, and the
    /// monitor waits for none.
    pub drop_response: bool,
}

/// What the bus carries alone, as `{:?}` shows it, but the request data's
/// bytes not enabled: the request and the response.
impl PartialEq for PzCoreBusItem {
    fn eq(&self, other: &Self) -> bool {
        self.matches_request(other) && self.matches_response(other)
    }
}

/// What the bus carries alone, as `==` compares it.
impl fmt::Debug for PzCoreBusItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("PzCoreBusItem");
        self.request_fields(&mut s);
        self.response_fields(&mut s);
        s.finish()
    }
}

/// The fields of an item a [`DebugFields`] shows.
#[derive(Clone, Copy)]
enum Fields {
    Request,
    Response,
    All,
}

/// An item with some of its fields shown.
struct DebugFields<'a> {
    item: &'a PzCoreBusItem,
    fields: Fields,
}

impl fmt::Debug for DebugFields<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("PzCoreBusItem");
        match self.fields {
            Fields::Request => self.item.request_fields(&mut s),
            Fields::Response => {
                s.field("id", &self.item.id);
                self.item.response_fields(&mut s);
            }
            Fields::All => {
                self.item.request_fields(&mut s);
                self.item.response_fields(&mut s);
                self.item.agent_fields(&mut s);
            }
        }
        s.finish()
    }
}

impl PzCoreBusItem {
    /// A master's item: its sequence randomizes the request.
    pub fn master() -> Self {
        Self::default().with_constraints(PzCoreBusMasterConstraints)
    }

    /// A slave's item: the slave's monitor fills the request in, and the
    /// slave's sequence randomizes the response.
    pub fn slave() -> Self {
        Self::default().with_constraints(PzCoreBusSlaveConstraints)
    }

    /// Whether the request is `other`'s, as `==` compares it, whatever
    /// their responses: also before they have come.
    pub fn matches_request(&self, other: &Self) -> bool {
        self.match_command(other) && self.match_write_data(other)
    }

    /// Whether the command (the mcmd channel) is `other`'s, whatever their
    /// request data: also before it has come. The data a CSR bus carries
    /// with the command is [`match_write_data`]'s.
    ///
    /// [`match_write_data`]: PzCoreBusItem::match_write_data
    pub fn match_command(&self, other: &Self) -> bool {
        self.command == other.command
            && self.id == other.id
            && self.address == other.address
            && self.length == other.length
            && self.atomic_command == other.atomic_command
            && self.message_code == other.message_code
            && self.request_info == other.request_info
    }

    /// Whether the request data and its byte enable (the mdata channel on a
    /// memory bus, with the command on a CSR bus) are `other`'s, whatever
    /// their commands: the data's bytes enabled alone, as `==` compares
    /// them. Two without data match.
    pub fn match_write_data(&self, other: &Self) -> bool {
        self.byte_enable == other.byte_enable && self.is_request_data_equal(other)
    }

    /// Whether the response is `other`'s, its ID with it, whatever their
    /// requests.
    pub fn matches_response(&self, other: &Self) -> bool {
        self.id == other.id
            && self.response_type == other.response_type
            && self.error == other.error
            && self.response_data == other.response_data
            && self.response_info == other.response_info
    }

    /// The item's request alone, to show:
    /// `format!("{:x?}", item.debug_request())`.
    pub fn debug_request(&self) -> impl fmt::Debug + '_ {
        DebugFields {
            item: self,
            fields: Fields::Request,
        }
    }

    /// The item's response alone, its ID with it, to show.
    pub fn debug_response(&self) -> impl fmt::Debug + '_ {
        DebugFields {
            item: self,
            fields: Fields::Response,
        }
    }

    /// The item with every field, those `{:?}` leaves out too:
    /// `format!("{:x?}", item.debug_all())`.
    pub fn debug_all(&self) -> impl fmt::Debug + '_ {
        DebugFields {
            item: self,
            fields: Fields::All,
        }
    }

    /// Whether the request data is `other`'s, whose byte enable is the
    /// same: its bytes enabled alone, or all without the byte enable.
    fn is_request_data_equal(&self, other: &Self) -> bool {
        self.request_data.len() == other.request_data.len()
            && self
                .request_data
                .iter()
                .zip(&other.request_data)
                .enumerate()
                .all(|(beat, (data, other))| {
                    let enable = self.byte_enable.get(beat).copied().unwrap_or(u64::MAX);
                    enabled_bytes(data, enable) == enabled_bytes(other, enable)
                })
    }

    /// The request's fields: those `matches_request` compares.
    fn request_fields(&self, s: &mut fmt::DebugStruct<'_, '_>) {
        s.field("command", &self.command)
            .field("id", &self.id)
            .field("address", &self.address)
            .field("length", &self.length)
            .field("atomic_command", &self.atomic_command)
            .field("message_code", &self.message_code)
            .field("request_info", &self.request_info)
            .field("request_data", &self.request_data)
            .field("byte_enable", &self.byte_enable);
    }

    /// The response's fields: those `matches_response` compares, but the
    /// ID, which is the request's.
    fn response_fields(&self, s: &mut fmt::DebugStruct<'_, '_>) {
        s.field("response_type", &self.response_type)
            .field("error", &self.error)
            .field("response_data", &self.response_data)
            .field("response_info", &self.response_info);
    }

    /// The other fields: those the agents alone use, and `burst_length`.
    fn agent_fields(&self, s: &mut fmt::DebugStruct<'_, '_>) {
        s.field("burst_length", &self.burst_length)
            .field("start_delay", &self.start_delay)
            .field("data_delay", &self.data_delay)
            .field("response_delay", &self.response_delay)
            .field("command_accept_delay", &self.command_accept_delay)
            .field("data_accept_delay", &self.data_accept_delay)
            .field("response_accept_delay", &self.response_accept_delay)
            .field("need_response", &self.need_response)
            .field("drop_response", &self.drop_response);
    }

    pub fn is_request_with_data(&self) -> bool {
        is_command_with_data(self.command)
    }

    pub fn is_non_posted_request(&self) -> bool {
        is_non_posted_command(self.command)
    }

    pub fn is_posted_request(&self) -> bool {
        is_posted_command(self.command)
    }

    pub fn is_read_request(&self) -> bool {
        is_read_command(self.command)
    }

    pub fn is_write_request(&self) -> bool {
        is_write_command(self.command)
    }

    pub fn is_atomic_request(&self) -> bool {
        is_atomic_command(self.command)
    }

    pub fn is_message_request(&self) -> bool {
        is_message_command(self.command)
    }

    /// Whether a response follows the request: a non-posted one.
    pub fn needs_response(&self) -> bool {
        self.is_non_posted_request()
    }

    pub fn needs_response_data(&self) -> bool {
        is_response_with_data(self.command)
    }

    pub fn has_error(&self) -> bool {
        self.error.iter().any(|&e| e)
    }

    /// The beats of the request's data, from its command, address and
    /// length ([`burst_length`]).
    pub fn calc_burst_length(&self, config: &PzCoreBusConfig) -> u32 {
        burst_length(config, self.command, self.address, self.length)
    }

    /// The beats of the response ([`response_burst_length`]).
    pub fn response_burst_length(&self, config: &PzCoreBusConfig) -> u32 {
        response_burst_length(config, self.command, self.address, self.length)
    }

    /// The length as `mlength` carries it: the largest as 0.
    pub fn pack_length(&self, config: &PzCoreBusConfig) -> u32 {
        if self.length == config.params.max_length {
            0
        } else {
            self.length
        }
    }

    /// The length from `mlength`: 0 as the largest.
    pub fn unpack_length(&mut self, packed: u32, config: &PzCoreBusConfig) {
        self.length = if packed == 0 {
            config.params.max_length
        } else {
            packed
        };
    }

    /// A beat's byte enable: the item's, or all the bytes of a beat
    /// without the byte enable in use.
    pub fn byte_enable_at(&self, index: usize, config: &PzCoreBusConfig) -> u64 {
        if config.params.use_byte_enable {
            self.byte_enable[index]
        } else {
            mask(config.params.data_width / 8)
        }
    }

    /// The unit enable (`sresp_uniten`) of each beat of a MEMORY_H
    /// response with data: its units of the request's, from the address's
    /// unit in the widest beat on (an atomic's from the first unit), a
    /// request's beat at most and not crossing one. Empty for a response
    /// without data, and on another bus.
    pub fn response_unit_enables(&self, config: &PzCoreBusConfig) -> Vec<u64> {
        if !config.is_memory_h() || !self.needs_response_data() {
            return Vec::new();
        }
        let data_size = config.data_size();
        let max_data_size = config.max_data_size();
        let offset = initial_offset(config, self.command, self.address, false);
        let beats = self.calc_burst_length(config);
        let mut index = 0;
        (0..beats)
            .map(|_| {
                let position = offset + index;
                let size = (data_size - position % data_size).min(self.length - index);
                index += size;
                mask(size) << (position % max_data_size)
            })
            .collect()
    }
}

/// `data` with its bytes enabled alone, the others 0.
pub(crate) fn enabled_bytes(data: &U512, byte_enable: u64) -> U512 {
    let byte_mask: U512 = U512::MAX >> (512 - 8);
    (0..64)
        .filter(|byte| byte_enable >> byte & 1 == 0)
        .fold(*data, |data, byte| {
            let disabled: U512 = byte_mask << (8 * byte);
            data & !disabled
        })
}

/// `width` ones.
fn mask(width: u32) -> u64 {
    if width >= 64 {
        u64::MAX
    } else {
        (1 << width) - 1
    }
}
