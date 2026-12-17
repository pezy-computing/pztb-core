//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The configuration's checks, the burst length and unit enable
//! calculations, and the item's constraints.

use std::collections::HashSet;

use pzvip_pzcorebus::{
    CSR_COMMANDS, MEMORY_COMMANDS, PzCoreBusCommand, PzCoreBusConfig, PzCoreBusItem,
    PzCoreBusParams, PzCoreBusProfile, PzCoreBusResponseType, burst_length, initial_offset,
    response_burst_length,
};
use verald::bnum::cast::As;
use verald::bnum::types::U512;
use verald::prelude::randomize_with;
use verald::random::set_seed;
use verald_vip_common::DelayConfig;

use pzvip_pzcorebus::pzcorebus_pkg::Command::*;

/// The bus's configuration of pzvip_corebus's sample environment.
fn params(profile: PzCoreBusProfile) -> PzCoreBusParams {
    let (data_width, max_data_width, max_length, response_boundary) = match profile {
        PzCoreBusProfile::Csr => (32, 32, 1, 0),
        PzCoreBusProfile::MemoryL => (128, 128, 32, 0),
        _ => (128, 256, 32, 64),
    };
    PzCoreBusParams {
        profile,
        id_width: 4,
        address_width: 32,
        data_width,
        unit_data_width: 32,
        max_data_width,
        use_byte_enable: true,
        max_length,
        atomic_command_width: 8,
        message_code_width: 1,
        request_info_width: 0,
        response_info_width: 0,
        response_boundary,
    }
}

fn config(profile: PzCoreBusProfile) -> PzCoreBusConfig {
    PzCoreBusConfig::from_params(&params(profile))
}

/// A slave's item holding a request, as the slave's monitor fills it in.
/// `config` with its bus's parameters changed by `change`.
fn with(config: &PzCoreBusConfig, change: impl FnOnce(&mut PzCoreBusParams)) -> PzCoreBusConfig {
    let mut config = config.clone();
    change(&mut config.params);
    config
}

fn slave_request(
    c: &PzCoreBusConfig,
    command: PzCoreBusCommand,
    id: u32,
    address: u64,
    length: u32,
) -> PzCoreBusItem {
    let mut item = PzCoreBusItem {
        command,
        id,
        address,
        length,
        ..PzCoreBusItem::slave()
    };
    item.burst_length = item.calc_burst_length(c);
    item
}

const PROFILES: [PzCoreBusProfile; 3] = [
    PzCoreBusProfile::Csr,
    PzCoreBusProfile::MemoryL,
    PzCoreBusProfile::MemoryH,
];

#[test]
fn the_default_and_the_sample_configurations_are_valid() {
    PzCoreBusConfig::default().validate().unwrap();
    for profile in PROFILES {
        config(profile).validate().unwrap();
    }
}

#[test]
fn a_bus_configuration_is_taken_as_pzbcm_takes_it() {
    let h = config(PzCoreBusProfile::MemoryH);
    assert_eq!(
        (
            h.params.data_width,
            h.params.unit_data_width,
            h.params.max_data_width
        ),
        (128, 32, 256)
    );
    assert_eq!((h.params.max_length, h.params.response_boundary), (32, 64));
    assert!(h.params.use_byte_enable);

    // Not MEMORY_H: the unit and the largest widths are the data width.
    let l = config(PzCoreBusProfile::MemoryL);
    assert_eq!(
        (
            l.params.data_width,
            l.params.unit_data_width,
            l.params.max_data_width
        ),
        (128, 128, 128)
    );

    // CSR: a length of 1, no atomic command or message code.
    let csr = PzCoreBusConfig::from_params(&PzCoreBusParams {
        max_length: 16,
        ..params(PzCoreBusProfile::Csr)
    });
    assert_eq!(csr.params.max_length, 1);
    assert_eq!(
        (
            csr.params.atomic_command_width,
            csr.params.message_code_width
        ),
        (0, 0)
    );
}

#[test]
fn the_derived_widths() {
    let h = config(PzCoreBusProfile::MemoryH);
    assert_eq!(h.length_width(), 5);
    assert_eq!(h.request_param_width(), 8);
    assert_eq!(h.byte_enable_width(), 16);
    assert_eq!(h.unit_enable_width(), 8);
    assert_eq!(h.response_last_width(), 2);
    assert_eq!((h.max_burst_length(), h.max_atomic_length()), (8, 4));
    assert_eq!(
        (h.data_size(), h.max_data_size(), h.address_shift()),
        (4, 8, 2)
    );

    let l = config(PzCoreBusProfile::MemoryL);
    assert_eq!((l.unit_enable_width(), l.response_last_width()), (0, 1));
    assert_eq!((l.data_size(), l.address_shift()), (1, 4));

    let csr = config(PzCoreBusProfile::Csr);
    assert_eq!((csr.length_width(), csr.response_last_width()), (0, 0));
    let one = with(&l, |p| p.max_length = 1);
    assert_eq!(one.length_width(), 1);
    let no_byte_enable = with(&l, |p| p.use_byte_enable = false);
    assert_eq!(no_byte_enable.byte_enable_width(), 0);
}

#[test]
fn settings_out_of_range_are_reported() {
    let bad = |c: PzCoreBusConfig| c.validate().unwrap_err().to_string();
    let h = config(PzCoreBusProfile::MemoryH);
    assert!(bad(with(&h, |p| p.id_width = 33)).contains("id_width 33"));
    assert!(bad(with(&h, |p| p.max_length = 24)).contains("max_length 24"));
    assert!(bad(with(&h, |p| p.unit_data_width = 16)).contains("unit_data_width 16"));
    assert!(bad(with(&h, |p| p.data_width = 96 + 512)).contains("data_width"));
    assert!(bad(with(&h, |p| p.response_boundary = 48)).contains("response_boundary 48"));
    assert!(
        bad(PzCoreBusConfig {
            min_interleave_size: 4,
            max_interleave_size: 2,
            ..h
        })
        .contains("min_interleave_size")
    );
    assert!(
        bad(with(&config(PzCoreBusProfile::MemoryL), |p| p
            .unit_data_width =
            32))
        .contains("unit_data_width (32)")
    );
    assert!(
        bad(with(&config(PzCoreBusProfile::Csr), |p| p.max_length = 2))
            .contains("CSR's max_length")
    );
}

#[test]
fn burst_lengths() {
    let h = config(PzCoreBusProfile::MemoryH);
    // 4 units a beat; the address's offset in it counts.
    assert_eq!(initial_offset(&h, Read, 0x14, true), 1);
    assert_eq!(initial_offset(&h, Read, 0x14, false), 5);
    assert_eq!(initial_offset(&h, Atomic, 0x14, true), 0);
    assert_eq!(burst_length(&h, Read, 0x00, 4), 1);
    assert_eq!(burst_length(&h, Read, 0x14, 4), 2);
    assert_eq!(burst_length(&h, WriteNp, 0x1c, 1), 1);
    assert_eq!(burst_length(&h, Write, 0x1c, 2), 2);
    // An atomic is one beat.
    assert_eq!(burst_length(&h, Atomic, 0x14, 4), 1);
    assert_eq!(burst_length(&h, Message, 0x14, 0), 0);
    assert_eq!(response_burst_length(&h, Read, 0x14, 4), 2);
    assert_eq!(response_burst_length(&h, AtomicNp, 0x14, 3), 1);
    assert_eq!(response_burst_length(&h, WriteNp, 0x14, 4), 1);
    assert_eq!(response_burst_length(&h, MessageNp, 0, 0), 1);
    assert_eq!(response_burst_length(&h, Write, 0x14, 4), 0);
    assert_eq!(response_burst_length(&h, Atomic, 0x14, 4), 0);

    // A beat a unit on MEMORY_L.
    let l = config(PzCoreBusProfile::MemoryL);
    assert_eq!(burst_length(&l, Read, 0x14, 4), 4);

    let csr = config(PzCoreBusProfile::Csr);
    assert_eq!(burst_length(&csr, Write, 0x14, 1), 1);
    assert_eq!(response_burst_length(&csr, Broadcast, 0, 1), 0);
    assert_eq!(response_burst_length(&csr, Read, 0, 1), 1);
}

#[test]
fn unit_enables_of_a_memory_h_response() {
    let h = config(PzCoreBusProfile::MemoryH);
    let item = |command, address, length| PzCoreBusItem {
        command,
        address,
        length,
        ..PzCoreBusItem::default()
    };
    // From unit 5 of 8: 3 units to the request's beat's end, then 3.
    assert_eq!(
        item(Read, 0x14, 6).response_unit_enables(&h),
        [0b1110_0000, 0b0000_0111]
    );
    // Whole beats, wrapping at the widest beat's end.
    assert_eq!(
        item(Read, 0x10, 12).response_unit_enables(&h),
        [0b1111_0000, 0b0000_1111, 0b1111_0000]
    );
    // An atomic's payload is its length's units from unit 0, whatever its
    // address.
    assert_eq!(
        item(AtomicNp, 0x14, 3).response_unit_enables(&h),
        [0b0000_0111]
    );
    // No data, or not MEMORY_H: none.
    assert!(item(WriteNp, 0x14, 6).response_unit_enables(&h).is_empty());
    let l = config(PzCoreBusProfile::MemoryL);
    assert!(item(Read, 0x14, 6).response_unit_enables(&l).is_empty());
}

#[test]
fn lengths_are_packed_with_the_largest_as_0() {
    let h = config(PzCoreBusProfile::MemoryH);
    let mut item = PzCoreBusItem {
        length: 32,
        ..PzCoreBusItem::default()
    };
    assert_eq!(item.pack_length(&h), 0);
    item.unpack_length(0, &h);
    assert_eq!(item.length, 32);
    item.unpack_length(7, &h);
    assert_eq!((item.length, item.pack_length(&h)), (7, 7));
}

#[test]
fn a_request_follows_the_configuration() {
    set_seed(1);
    for profile in PROFILES {
        let c = config(profile);
        let commands: &[PzCoreBusCommand] = if c.is_csr() {
            &CSR_COMMANDS
        } else {
            &MEMORY_COMMANDS
        };
        let mut item = PzCoreBusItem::master();
        let mut seen = HashSet::new();
        for _ in 0..100 {
            item.randomize(&c).unwrap();
            seen.insert(item.command);
            assert!(commands.contains(&item.command), "{profile:?}: {item:?}");
            assert!(item.id < 16 && item.address >> 32 == 0);
            if c.is_csr() {
                assert_eq!(item.length, 1);
            } else if item.is_message_request() {
                assert_eq!(item.length, 0);
            } else if item.is_atomic_request() {
                // One beat at most.
                assert!((1..=c.max_atomic_length()).contains(&item.length));
            } else {
                assert!((1..=32).contains(&item.length));
                // Within the largest length from the widest beat's start.
                let offset = initial_offset(&c, item.command, item.address, false);
                assert!(item.length + offset <= 32, "{profile:?}: {item:?}");
            }
            let beats = item.calc_burst_length(&c);
            assert_eq!(
                item.burst_length,
                beats,
                "{profile:?}: {:?}",
                item.debug_all()
            );
            if item.is_atomic_request() {
                assert!(item.atomic_command < 256);
            } else {
                assert_eq!(item.atomic_command, 0);
            }
            if item.is_message_request() {
                assert!(item.message_code < 2);
            } else {
                assert_eq!(item.message_code, 0);
            }
            assert_eq!(item.request_info, 0);
            let with_data = item.is_request_with_data();
            let data_beats = if with_data { beats as usize } else { 0 };
            assert_eq!(item.request_data.len(), data_beats);
            assert_eq!(item.byte_enable.len(), data_beats);
            assert!(
                item.request_data
                    .iter()
                    .all(|d| U512::BITS - d.leading_zeros() <= c.params.data_width)
            );
            let byte_enable_bits = c.byte_enable_width();
            assert!(item.byte_enable.iter().all(|b| b >> byte_enable_bits == 0));
            let data_delays = if c.is_csr() { 0 } else { data_beats };
            assert_eq!(item.data_delay.len(), data_delays);
            let accept_delays = match item.command {
                _ if item.is_posted_request() => 0,
                WriteNp | MessageNp => 1,
                _ => beats as usize,
            };
            assert_eq!(item.response_accept_delay.len(), accept_delays);
            // The response's fields are the slave's.
            assert!(item.error.is_empty() && item.response_data.is_empty());
            assert!(item.response_delay.is_empty() && item.data_accept_delay.is_empty());
            assert_eq!(item.command_accept_delay, 0);
            assert!(!item.need_response);
        }
        assert_eq!(seen.len(), commands.len(), "{profile:?}: {seen:?}");
    }
}

#[test]
fn a_request_takes_inline_constraints_and_delays() {
    set_seed(2);
    let c = config(PzCoreBusProfile::MemoryH);
    c.request_start_delay.set(DelayConfig::new(3, 3));
    c.data_delay.set(DelayConfig::new(1, 4));
    let mut item = PzCoreBusItem::master();
    randomize_with!(item, &c, {
        command == PzCoreBusCommand::Write;
        address == 0x1c;
        length == 6;
        need_response;
    })
    .unwrap();
    assert_eq!(item.burst_length, 3);
    assert_eq!(item.request_data.len(), 3);
    assert_eq!(item.start_delay, 3);
    assert!(item.data_delay.iter().all(|d| (1..=4).contains(d)));
    assert!(item.need_response);
}

#[test]
fn a_response_follows_the_request() {
    set_seed(3);
    let c = config(PzCoreBusProfile::MemoryH);
    let request = |command, length| slave_request(&c, command, 3, 0x14, length);

    let mut read = request(Read, 6);
    read.randomize(&c).unwrap();
    assert_eq!(read.burst_length, 2);
    assert_eq!((read.id, read.address, read.length), (3, 0x14, 6));
    assert_eq!(read.response_type, PzCoreBusResponseType::ResponseWithData);
    assert_eq!(read.error, [false, false]);
    assert_eq!(read.response_data.len(), 2);
    assert!(
        read.response_data
            .iter()
            .all(|d| U512::BITS - d.leading_zeros() <= 128)
    );
    assert_eq!(read.response_delay.len(), 2);
    assert!(read.response_info.is_empty());
    assert!(read.data_accept_delay.is_empty());
    // The request's fields are the master's.
    assert!(read.request_data.is_empty() && read.response_accept_delay.is_empty());
    assert!(!read.need_response);

    let mut write = request(WriteNp, 6);
    write.randomize(&c).unwrap();
    assert_eq!(write.response_type, PzCoreBusResponseType::Response);
    assert_eq!(write.error.len(), 1);
    assert!(write.response_data.is_empty());
    assert_eq!(write.response_delay.len(), 1);
    assert_eq!(write.data_accept_delay.len(), 2);

    let mut posted = request(Write, 6);
    posted.randomize(&c).unwrap();
    assert!(posted.error.is_empty() && posted.response_delay.is_empty());
    assert_eq!(posted.data_accept_delay.len(), 2);
}

#[test]
fn a_response_takes_the_weights_and_the_information() {
    set_seed(4);
    let c = PzCoreBusConfig {
        weight_no_error: 0,
        weight_error: 1,
        ..with(&config(PzCoreBusProfile::MemoryH), |p| {
            p.response_info_width = 4
        })
    };
    let mut item = slave_request(&c, Read, 0, 0x14, 6);
    item.randomize(&c).unwrap();
    assert_eq!(item.error, [true, true]);
    assert_eq!(item.response_info.len(), 2);
    assert!(item.response_info.iter().all(|&i| i < 16));
    // Each beat's the same as the first, by default.
    assert_eq!(item.response_info[0], item.response_info[1]);
    assert!(item.has_error());
}

#[test]
fn an_item_is_compared_and_shown_as_the_bus_carries_it() {
    let item = PzCoreBusItem {
        command: WriteNp,
        address: 0x1000,
        length: 4,
        request_data: vec![U512::MAX],
        ..PzCoreBusItem::default()
    };

    let mut other = item.clone();
    other.burst_length = 1;
    other.start_delay = 1;
    other.data_delay = vec![2];
    other.response_delay = vec![3];
    other.command_accept_delay = 4;
    other.data_accept_delay = vec![5];
    other.response_accept_delay = vec![6];
    other.need_response = true;
    other.drop_response = true;
    assert_eq!(item, other);
    assert_eq!(format!("{item:?}"), format!("{other:?}"));
    assert_ne!(
        format!("{:?}", item.debug_all()),
        format!("{:?}", other.debug_all())
    );

    let changes: [fn(&mut PzCoreBusItem); 13] = [
        |i| i.command = Write,
        |i| i.id = 1,
        |i| i.address = 0x2000,
        |i| i.length = 3,
        |i| i.atomic_command = 1,
        |i| i.message_code = 1,
        |i| i.request_info = 1,
        |i| i.request_data = vec![U512::MIN],
        |i| i.byte_enable = vec![1],
        |i| i.response_type = PzCoreBusResponseType::ResponseWithData,
        |i| i.error = vec![true],
        |i| i.response_data = vec![U512::MAX],
        |i| i.response_info = vec![1],
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut other = item.clone();
        change(&mut other);
        assert_ne!(item, other, "change {index}");
        assert_ne!(format!("{item:?}"), format!("{other:?}"), "change {index}");
    }

    let shown = format!("{:x?}", item.debug_all());
    for field in [
        "address: 1000",
        "start_delay",
        "drop_response",
        "burst_length",
    ] {
        assert!(shown.contains(field), "{field}: {shown}");
    }
}

#[test]
fn the_request_data_is_compared_on_its_bytes_enabled() {
    let item = |data: [u64; 2], byte_enable: &[u64]| PzCoreBusItem {
        command: Write,
        request_data: data.iter().map(|&d| d.as_()).collect(),
        byte_enable: byte_enable.to_vec(),
        ..PzCoreBusItem::default()
    };

    // Each beat by its own byte enable.
    let enables = [0b01, 0b10];
    let base = item([0x1122, 0x3344], &enables);
    assert_eq!(base, item([0xff22, 0x33ff], &enables));
    assert_ne!(base, item([0x11ff, 0x3344], &enables));
    assert_ne!(base, item([0x1122, 0xff44], &enables));
    // The byte enable and the beats are compared themselves.
    assert_ne!(base, item([0x1122, 0x3344], &[0b01, 0b11]));
    let mut short = base.clone();
    short.request_data.pop();
    assert_ne!(base, short);
    // The highest byte of the widest data.
    let top = |data: U512, enable: u64| PzCoreBusItem {
        request_data: vec![data],
        byte_enable: vec![enable],
        ..PzCoreBusItem::default()
    };
    let high = U512::MAX << 504;
    assert_eq!(top(high, !(1 << 63)), top(U512::MIN, !(1 << 63)));
    assert_ne!(top(high, 1 << 63), top(U512::MIN, 1 << 63));
    // Every byte without the byte enable.
    assert_ne!(item([0x1122, 0x3344], &[]), item([0xff22, 0x3344], &[]));
}

#[test]
fn the_request_and_the_response_are_compared_and_shown_alone() {
    let item = PzCoreBusItem {
        command: Read,
        id: 1,
        address: 0x1000,
        length: 4,
        error: vec![false],
        response_data: vec![U512::MAX],
        ..PzCoreBusItem::default()
    };
    let request = |i: &PzCoreBusItem| format!("{:?}", i.debug_request());
    let response = |i: &PzCoreBusItem| format!("{:?}", i.debug_response());

    // Each change, and whether it is the request's and the response's.
    type Change = fn(&mut PzCoreBusItem);
    let changes: [(Change, bool, bool); 13] = [
        (|i| i.id = 2, true, true),
        (|i| i.command = WriteNp, true, false),
        (|i| i.address = 0x2000, true, false),
        (|i| i.length = 3, true, false),
        (|i| i.atomic_command = 1, true, false),
        (|i| i.message_code = 1, true, false),
        (|i| i.request_info = 1, true, false),
        (|i| i.request_data = vec![U512::MAX], true, false),
        (|i| i.byte_enable = vec![1], true, false),
        (
            |i| i.response_type = PzCoreBusResponseType::ResponseWithData,
            false,
            true,
        ),
        (|i| i.error = vec![true], false, true),
        (|i| i.response_data = Vec::new(), false, true),
        (|i| i.response_info = vec![1], false, true),
    ];
    for (index, (change, in_request, in_response)) in changes.iter().enumerate() {
        let mut other = item.clone();
        change(&mut other);
        assert_eq!(!item.matches_request(&other), *in_request, "{index}");
        assert_eq!(!item.matches_response(&other), *in_response, "{index}");
        assert_eq!(request(&item) != request(&other), *in_request, "{index}");
        assert_eq!(response(&item) != response(&other), *in_response, "{index}");
    }
    // The whole has the ID once.
    assert_eq!(format!("{item:?}").matches(" id: ").count(), 1);
}

#[test]
fn the_command_and_the_write_data_are_compared_alone() {
    let item = PzCoreBusItem {
        command: Write,
        id: 1,
        address: 0x1000,
        length: 4,
        request_data: vec![0x1122u64.as_()],
        byte_enable: vec![0b01],
        ..PzCoreBusItem::default()
    };

    // Each change, and whether it is the command's and the write data's.
    type Change = fn(&mut PzCoreBusItem);
    let changes: [(Change, bool, bool); 15] = [
        (|i| i.command = WriteNp, true, false),
        (|i| i.id = 2, true, false),
        (|i| i.address = 0x2000, true, false),
        (|i| i.length = 3, true, false),
        (|i| i.atomic_command = 1, true, false),
        (|i| i.message_code = 1, true, false),
        (|i| i.request_info = 1, true, false),
        (|i| i.request_data = vec![0x11ffu64.as_()], false, true),
        (|i| i.request_data = Vec::new(), false, true),
        (|i| i.byte_enable = vec![0b11], false, true),
        // A byte not enabled.
        (|i| i.request_data = vec![0xff22u64.as_()], false, false),
        // The response's, and the agents'.
        (|i| i.error = vec![true], false, false),
        (|i| i.response_data = vec![U512::MAX], false, false),
        (|i| i.burst_length = 1, false, false),
        (|i| i.data_delay = vec![1], false, false),
    ];
    for (index, (change, in_command, in_write_data)) in changes.iter().enumerate() {
        let mut other = item.clone();
        change(&mut other);
        assert_eq!(!item.match_command(&other), *in_command, "{index}");
        assert_eq!(!item.match_write_data(&other), *in_write_data, "{index}");
    }
}
