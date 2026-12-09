//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The bus's assertions, over the monitor modport, with the bus's
//! configuration (`params`) as a signal: what pzbcm's SVA checker
//! (`pzcorebus_sva_checker`) checks, and MEMORY_H's response pieces and
//! unit enables, as pzvip_corebus's slave drives them.

use std::collections::{HashMap, VecDeque};

use verald::bnum::types::U512;
use verald::prelude::*;
use verald_vip_common::resize;
use veryl_component::Packed;

use crate::{
    CSR_COMMANDS, MEMORY_COMMANDS, PzCoreBusCommand, PzCoreBusConfig, PzCoreBusItem,
    PzCoreBusParams, PzCoreBusResponseType, initial_offset, is_atomic_command,
    is_command_with_data, is_message_command, is_non_posted_command, is_response_with_data,
    pzcorebus_if, pzcorebus_pkg,
};

/// The low `width` bits of `value`; none for a width of 0 (no such signal).
fn fit<T: Packed + Clone + Default>(value: &T, width: u32) -> T {
    if width == 0 {
        T::default()
    } else {
        resize(value, width)
    }
}

/// The command channel's payload, the signals the bus has in use: what is
/// held while the command waits for its accept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PzCoreBusCommandSample {
    pub command: PzCoreBusCommand,
    pub id: u32,
    pub address: u64,
    /// `mlength` as carried: a memory bus's alone.
    pub length: u32,
    pub param: u32,
    pub info: u32,
    /// The data and the byte enable: a CSR bus's alone.
    pub data: U512,
    pub byte_enable: u64,
}

/// The request data channel's payload: the bytes enabled alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PzCoreBusDataSample {
    pub data: U512,
    pub byte_enable: u64,
    pub last: bool,
}

/// The response channel's payload, the signals the bus has in use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PzCoreBusResponseSample {
    pub response_type: PzCoreBusResponseType,
    pub id: u32,
    pub error: bool,
    pub data: U512,
    pub info: u32,
    pub unit_enable: u64,
    /// `sresp_last` as the profile carries it: none on a CSR bus.
    pub last: u8,
}

/// The response a non-posted command waits for.
#[derive(Clone, Debug)]
struct ExpectedResponse {
    command: PzCoreBusCommand,
    address: u64,
    beats: u32,
    /// MEMORY_H: the beats from the response boundary to the first beat,
    /// and a boundary's beats.
    boundary_offset: u32,
    boundary_beats: u32,
    /// MEMORY_H: each beat's `sresp_uniten`.
    unit_enables: Vec<u64>,
}

impl ExpectedResponse {
    /// The response to `item`'s command.
    fn new(config: &PzCoreBusConfig, item: &PzCoreBusItem) -> Self {
        let (boundary_offset, boundary_beats) = if config.is_memory_h() {
            let beat_bytes = u64::from(config.params.data_width / 8);
            let boundary = u64::from(config.params.response_boundary);
            (
                (item.address % boundary / beat_bytes) as u32,
                (boundary / beat_bytes) as u32,
            )
        } else {
            (0, 0)
        };
        ExpectedResponse {
            command: item.command,
            address: item.address,
            beats: item.response_burst_length(config),
            boundary_offset,
            boundary_beats,
            unit_enables: item.response_unit_enables(config),
        }
    }

    /// Whether a piece may end after the beat `beat`: at the response
    /// boundary.
    fn at_boundary(&self, beat: u32) -> bool {
        (self.boundary_offset + beat + 1).is_multiple_of(self.boundary_beats)
    }

    /// The beat `beat`'s `sresp_uniten` on `bus`.
    fn unit_enable(&self, bus: &PzCoreBusParams, beat: u32) -> u64 {
        let enable = self.unit_enables.get(beat as usize).copied().unwrap_or(0);
        fit(&enable, bus.unit_enable_width())
    }

    /// The beat `beat` named in a report.
    fn at(&self, beat: u32) -> String {
        format!(
            "beat {beat} of the response to {:?} at {:#x}",
            self.command, self.address
        )
    }
}

/// A response begun: what it was expected to be (none without a
/// command), and its beats so far.
#[derive(Clone, Debug)]
struct ActiveResponse {
    expected: Option<ExpectedResponse>,
    beat: u32,
}

/// A response's type and ID: its key among the commands waiting.
type ResponseKey = (PzCoreBusResponseType, u32);

/// A response's beat, as the checks take it: its command's response (none
/// without a command), the beat's index, and the response whose piece was
/// going on before it.
#[derive(Debug)]
struct ResponseBeat {
    key: ResponseKey,
    expected: Option<ExpectedResponse>,
    index: u32,
    piece: Option<ResponseKey>,
}

/// The response's type a non-posted command's response has.
fn response_type_of(command: PzCoreBusCommand) -> PzCoreBusResponseType {
    if is_response_with_data(command) {
        PzCoreBusResponseType::ResponseWithData
    } else {
        PzCoreBusResponseType::Response
    }
}

/// The command as an item: its length unpacked (1 on a CSR bus, 0 for a
/// message).
fn command_item(config: &PzCoreBusConfig, c: &PzCoreBusCommandSample) -> PzCoreBusItem {
    let mut item = PzCoreBusItem {
        command: c.command,
        id: c.id,
        address: c.address,
        ..PzCoreBusItem::default()
    };
    if config.is_csr() {
        item.length = 1;
    } else if !is_message_command(c.command) {
        item.unpack_length(c.length, config);
    }
    item
}

/// The commands of the bus's profile.
fn profile_commands(config: &PzCoreBusConfig) -> &'static [PzCoreBusCommand] {
    if config.is_csr() {
        &CSR_COMMANDS
    } else {
        &MEMORY_COMMANDS
    }
}

/// The unit a request starts at within its first beat.
fn first_unit(config: &PzCoreBusConfig, item: &PzCoreBusItem) -> u32 {
    initial_offset(config, item.command, item.address, true)
}

/// What the checks across beats keep: the commands with data waiting for
/// their data and the reverse, the non-posted commands waiting for their
/// responses, the responses begun, and the response whose piece is going
/// on. It checks nothing: the hook does, from what it gives.
#[derive(Debug, Default)]
struct Tracker {
    data_beats: VecDeque<u32>,
    data_bursts: VecDeque<u32>,
    data_count: u32,
    waiting: HashMap<ResponseKey, VecDeque<ExpectedResponse>>,
    active: HashMap<ResponseKey, ActiveResponse>,
    piece: Option<ResponseKey>,
}

impl Tracker {
    /// An accepted command: its data and response awaited.
    fn command(&mut self, config: &PzCoreBusConfig, item: &PzCoreBusItem) {
        if config.is_memory() && is_command_with_data(item.command) {
            self.data_beats.push_back(item.calc_burst_length(config));
        }
        if is_non_posted_command(item.command) {
            self.waiting
                .entry((response_type_of(item.command), item.id))
                .or_default()
                .push_back(ExpectedResponse::new(config, item));
        }
    }

    /// An accepted beat of write data, the last of its burst or not.
    fn data(&mut self, last: bool) {
        self.data_count += 1;
        if last {
            self.data_bursts.push_back(self.data_count);
            self.data_count = 0;
        }
    }

    /// The n-th command with data and the n-th data burst, paired as both
    /// have come: each pair's beats, expected and seen.
    fn match_data(&mut self) -> Vec<(u32, u32)> {
        let pairs = self.data_beats.len().min(self.data_bursts.len());
        self.data_beats
            .drain(..pairs)
            .zip(self.data_bursts.drain(..pairs))
            .collect()
    }

    /// An accepted beat of a response: begun at its first beat, ended at
    /// its last.
    fn response(&mut self, bus: &PzCoreBusParams, r: &PzCoreBusResponseSample) -> ResponseBeat {
        let key = (r.response_type, r.id);
        let piece = self.piece;
        let active = self.active.entry(key).or_insert_with(|| ActiveResponse {
            expected: self.waiting.get_mut(&key).and_then(VecDeque::pop_front),
            beat: 0,
        });
        let beat = ResponseBeat {
            key,
            expected: active.expected.clone(),
            index: active.beat,
            piece,
        };
        let ends = bus.is_csr() || r.last & 0b01 != 0;
        let piece_ends = ends || (bus.is_memory_h() && r.last & 0b10 != 0);
        self.piece = (!piece_ends).then_some(key);
        if ends {
            self.active.remove(&key);
        } else {
            active.beat += 1;
        }
        beat
    }
}

/// The pzcorebus's protocol, checked at each edge of `clk` while `rst` is
/// not asserted. Bound by member names (`tb.bind_to_instance(path,
/// "PzCoreBusAssertions")`): `clk` and `rst`, the monitor modport as
/// `monitor_if` (the testbench's agents' name) and the bus's
/// configuration as the signal `params` (`tb.set_input`).
///
/// - A command, its write data and a response are held until accepted
///   (the signals the bus has in use, a write's bytes enabled alone).
/// - A memory bus's write data has its command's beats: one for an atomic,
///   whose length is a beat's at most.
/// - A response has a non-posted command of its type and ID before it, and
///   its beats; on MEMORY_H, `sresp_last` is never `0b01`, `0b11` at its
///   end, `0b10` within it only at the response boundary, where another
///   response may come between its beats, and `sresp_uniten` is its
///   command's units. On MEMORY_L, a response's beats come together.
#[assertions]
#[derive(Default)]
pub struct PzCoreBusAssertions {
    #[clock]
    clk: Clock,
    #[reset]
    rst: Reset,
    #[modport]
    monitor_if: pzcorebus_if::Monitor,
    #[input]
    params: PzCoreBusParams,
    tracker: Tracker,
}

#[assertions]
impl PzCoreBusAssertions {
    /// The bus's parameters, as its profile takes them.
    fn bus(&self) -> PzCoreBusParams {
        params.normalized()
    }

    fn command_stalled(&self) -> bool {
        monitor_if.mcmd_valid && !monitor_if.scmd_accept
    }

    fn data_stalled(&self) -> bool {
        self.bus().is_memory() && monitor_if.mdata_valid && !monitor_if.sdata_accept
    }

    fn response_stalled(&self) -> bool {
        monitor_if.sresp_valid && !monitor_if.mresp_accept
    }

    fn command_sample(&self) -> PzCoreBusCommandSample {
        let c = self.bus();
        let id: u32 = resize(&monitor_if.mid, pzcorebus_pkg::ID_WIDTH);
        let address: u64 = resize(&monitor_if.maddr, pzcorebus_pkg::ADDRESS_WIDTH);
        let length: u32 = resize(&monitor_if.mlength, pzcorebus_pkg::LENGTH_WIDTH);
        let param: u32 = resize(&monitor_if.mparam, pzcorebus_pkg::REQUEST_PARAM_WIDTH);
        let info: u32 = resize(&monitor_if.minfo, pzcorebus_pkg::REQUEST_INFO_WIDTH);
        let data: U512 = resize(&monitor_if.mdata, pzcorebus_pkg::MAX_DATA_WIDTH);
        let byte_enable: u64 = resize(&monitor_if.mdata_byteen, pzcorebus_pkg::BYTE_ENABLE_WIDTH);
        let csr_data = c.is_csr() && is_command_with_data(monitor_if.mcmd);
        PzCoreBusCommandSample {
            command: monitor_if.mcmd,
            id: fit(&id, c.id_width),
            address: fit(&address, c.address_width),
            length: fit(&length, c.length_width()),
            param: fit(&param, c.request_param_width()),
            info: fit(&info, c.request_info_width),
            data: if csr_data {
                fit(&data, c.data_width)
            } else {
                U512::MIN
            },
            byte_enable: if csr_data && c.use_byte_enable {
                fit(&byte_enable, c.byte_enable_width())
            } else {
                0
            },
        }
    }

    fn data_sample(&self) -> PzCoreBusDataSample {
        let c = self.bus();
        let data: U512 = resize(&monitor_if.mdata, pzcorebus_pkg::MAX_DATA_WIDTH);
        let byte_enable: u64 = if c.use_byte_enable {
            let enable: u64 = resize(&monitor_if.mdata_byteen, pzcorebus_pkg::BYTE_ENABLE_WIDTH);
            fit(&enable, c.byte_enable_width())
        } else {
            fit(&u64::MAX, c.data_width / 8)
        };
        let mut data = fit(&data, c.data_width);
        for byte in 0..c.data_width / 8 {
            if byte_enable >> byte & 1 == 0 {
                let byte_mask: U512 = (U512::MAX >> (512 - 8)) << (8 * byte);
                data &= !byte_mask;
            }
        }
        PzCoreBusDataSample {
            data,
            byte_enable,
            last: monitor_if.mdata_last,
        }
    }

    fn response_sample(&self) -> PzCoreBusResponseSample {
        let c = self.bus();
        let id: u32 = resize(&monitor_if.sid, pzcorebus_pkg::ID_WIDTH);
        let data: U512 = resize(&monitor_if.sdata, pzcorebus_pkg::MAX_DATA_WIDTH);
        let info: u32 = resize(&monitor_if.sinfo, pzcorebus_pkg::RESPONSE_INFO_WIDTH);
        let unit_enable: u64 = resize(&monitor_if.sresp_uniten, pzcorebus_pkg::UNIT_ENABLE_WIDTH);
        let last: u8 = resize(&monitor_if.sresp_last, 2);
        PzCoreBusResponseSample {
            response_type: monitor_if.sresp,
            id: fit(&id, c.id_width),
            error: monitor_if.serror,
            data: fit(&data, c.data_width),
            info: fit(&info, c.response_info_width),
            unit_enable: fit(&unit_enable, c.unit_enable_width()),
            last: fit(&last, c.response_last_width()),
        }
    }

    /// `mcmd_valid && !scmd_accept |=> mcmd_valid && $stable(command)`
    #[assert]
    fn a_stalled_command_is_held(&self) {
        if self.command_stalled() {
            let command: PzCoreBusCommandSample = self.command_sample();
            seq!(delay(1) -> monitor_if.mcmd_valid && self.command_sample() == command);
        }
    }

    /// `mdata_valid && !sdata_accept |=> mdata_valid && $stable(data)`, on
    /// a memory bus: the bytes enabled alone.
    #[assert]
    fn stalled_write_data_is_held(&self) {
        if self.data_stalled() {
            let data: PzCoreBusDataSample = self.data_sample();
            seq!(delay(1) -> monitor_if.mdata_valid && self.data_sample() == data);
        }
    }

    /// `sresp_valid && !mresp_accept |=> sresp_valid && $stable(response)`
    #[assert]
    fn a_stalled_response_is_held(&self) {
        if self.response_stalled() {
            let response: PzCoreBusResponseSample = self.response_sample();
            seq!(delay(1) -> monitor_if.sresp_valid && self.response_sample() == response);
        }
    }

    /// `sresp_valid |-> sresp_last != 2'b01`, on MEMORY_H.
    #[assert]
    fn sresp_last_is_never_0b01(&self) {
        if self.bus().is_memory_h() && monitor_if.sresp_valid {
            self.response_sample().last != 0b01;
        }
    }

    /// The checks across beats, at each accept.
    #[on_clock]
    fn update(&mut self) {
        let bus = self.bus();
        let config = PzCoreBusConfig::from_params(&bus);
        if monitor_if.mcmd_valid && monitor_if.scmd_accept {
            let c = self.command_sample();
            let item = command_item(&config, &c);
            self.check_command_kind(&config, &item, &c);
            self.check_atomic_length(&config, &item, &c);
            self.check_length_from_beat_start(&config, &item, &c);
            self.tracker.command(&config, &item);
        }
        if bus.is_memory() && monitor_if.mdata_valid && monitor_if.sdata_accept {
            self.tracker.data(monitor_if.mdata_last);
        }
        for (expected, beats) in self.tracker.match_data() {
            self.check_data_beats(expected, beats);
        }
        if monitor_if.sresp_valid && monitor_if.mresp_accept {
            let r = self.response_sample();
            let beat = self.tracker.response(&bus, &r);
            self.check_piece(&beat, &r);
            self.check_response_has_command(&beat, &r);
            if let Some(expected) = &beat.expected {
                self.check_response_beat(&bus, expected, beat.index, &r);
            }
        }
    }

    /// A command is one of its profile's.
    #[check]
    fn check_command_kind(
        &self,
        config: &PzCoreBusConfig,
        item: &PzCoreBusItem,
        c: &PzCoreBusCommandSample,
    ) {
        let commands = profile_commands(config);
        check!(
            commands.contains(&item.command),
            "a command {:?} is none of {:?}'s ({commands:?}): {c:x?}",
            item.command,
            config.params.profile
        );
    }

    /// An atomic's length is its largest at most: one beat.
    #[check]
    fn check_atomic_length(
        &self,
        config: &PzCoreBusConfig,
        item: &PzCoreBusItem,
        c: &PzCoreBusCommandSample,
    ) {
        if config.is_memory() && is_atomic_command(item.command) {
            check!(
                item.length <= config.max_atomic_length(),
                "an atomic's length {} is more than its largest {}: {c:x?}",
                item.length,
                config.max_atomic_length()
            );
        }
    }

    /// A memory request's units, from its first beat's start, are the
    /// largest length at most.
    #[check]
    fn check_length_from_beat_start(
        &self,
        config: &PzCoreBusConfig,
        item: &PzCoreBusItem,
        c: &PzCoreBusCommandSample,
    ) {
        if config.is_memory()
            && !is_atomic_command(item.command)
            && !is_message_command(item.command)
        {
            let offset = first_unit(config, item);
            check!(
                item.length + offset <= config.params.max_length,
                "a length {} from unit {offset} of its first beat is more than the largest \
                 length {}: {c:x?}",
                item.length,
                config.params.max_length
            );
        }
    }

    /// A write's data has its command's beats.
    #[check]
    fn check_data_beats(&self, expected: u32, beats: u32) {
        check!(
            beats == expected,
            "write data of {beats} beats, for a command of {expected}"
        );
    }

    /// A response comes between another's beats only after a piece's end.
    #[check]
    fn check_piece(&self, beat: &ResponseBeat, r: &PzCoreBusResponseSample) {
        if let Some(piece) = beat.piece {
            check!(
                piece == beat.key,
                "a response {:?} amid the piece of the response {piece:?}: {r:x?}",
                beat.key
            );
        }
    }

    /// A response has a non-posted command of its type and ID before it.
    #[check]
    fn check_response_has_command(&self, beat: &ResponseBeat, r: &PzCoreBusResponseSample) {
        check!(
            beat.expected.is_some(),
            "a response with no non-posted command: {r:x?}"
        );
    }

    /// A response's beat against its command, as the profile has it.
    #[check]
    fn check_response_beat(
        &self,
        bus: &PzCoreBusParams,
        expected: &ExpectedResponse,
        index: u32,
        r: &PzCoreBusResponseSample,
    ) {
        if bus.is_memory() {
            self.check_last(expected, index, r);
        }
        if bus.is_memory_h() {
            self.check_last_at_end(expected, index, r);
            self.check_piece_boundary(bus, expected, index, r);
            self.check_unit_enable(bus, expected, index, r);
        }
    }

    /// `sresp_last`'s bit 0 is at the response's last beat alone.
    #[check]
    fn check_last(&self, expected: &ExpectedResponse, index: u32, r: &PzCoreBusResponseSample) {
        check!(
            (r.last & 0b01 != 0) == (index + 1 == expected.beats),
            "{}: sresp_last {:#04b}, for a response of {} beats",
            expected.at(index),
            r.last,
            expected.beats
        );
    }

    /// A MEMORY_H response's last beat has `sresp_last` `0b11`.
    #[check]
    fn check_last_at_end(
        &self,
        expected: &ExpectedResponse,
        index: u32,
        r: &PzCoreBusResponseSample,
    ) {
        if r.last & 0b01 != 0 {
            check!(
                r.last == 0b11,
                "{}: sresp_last {:#04b} at its end",
                expected.at(index),
                r.last
            );
        }
    }

    /// A MEMORY_H response's piece ends (`sresp_last` `0b10`) within it
    /// only at the response boundary.
    #[check]
    fn check_piece_boundary(
        &self,
        bus: &PzCoreBusParams,
        expected: &ExpectedResponse,
        index: u32,
        r: &PzCoreBusResponseSample,
    ) {
        if r.last == 0b10 {
            check!(
                expected.at_boundary(index),
                "{}: a piece ends off the response boundary ({} bytes)",
                expected.at(index),
                bus.response_boundary
            );
        }
    }

    /// A MEMORY_H response's `sresp_uniten` is its command's units.
    #[check]
    fn check_unit_enable(
        &self,
        bus: &PzCoreBusParams,
        expected: &ExpectedResponse,
        index: u32,
        r: &PzCoreBusResponseSample,
    ) {
        let unit_enable = expected.unit_enable(bus, index);
        check!(
            r.unit_enable == unit_enable,
            "{}: sresp_uniten {:#b}, expected {unit_enable:#b}",
            expected.at(index),
            r.unit_enable
        );
    }
}
