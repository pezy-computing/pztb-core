# pzvip for Verald: design notes

VIPs built on [Verald](https://github.com/taichi-ishitani/verald), the
UVM-style verification framework in Rust for Veryl. The first is pzcorebus,
ported from `pzvip/pzvip_corebus` (SystemVerilog and UVM). The design
follows verald-vip's AXI VIP
([taichi-ishitani/verald-vip](https://github.com/taichi-ishitani/verald-vip));
this file records where it departs from it, and why.

Status: steps 1 to 8 below, all of the port: the skeleton, the
configuration and the item, the monitor and the master agent with its
sequences, the slave agent with its delays, orderings and limits,
pzvip_corebus's sample tests, the item waiters and the memory's
backdoor, the register model's front door and subscriber, and the bus's
assertions. Not ported, or narrowed: see
[Decisions](#decisions-for-the-vip) and [The register
model](#the-register-model); what is left is in [todo.md](todo.md).

- [Layout](#layout)
- [Toolchain and dependencies](#toolchain-and-dependencies)
- [The interface and its widths](#the-interface-and-its-widths)
- [The bus's configuration from the test module](#the-buss-configuration-from-the-test-module)
- [The configuration and the item](#the-configuration-and-the-item)
- [The monitor and the master agent](#the-monitor-and-the-master-agent)
- [The slave agent](#the-slave-agent)
- [The item waiters and the backdoor](#the-item-waiters-and-the-backdoor)
- [The register model](#the-register-model)
- [Decisions for the VIP](#decisions-for-the-vip)
- [Steps](#steps)

## Layout

```
verald/pzvip/
  pzcorebus/           the Veryl project `pzcorebus` and its Rust crate
                       `pzvip-pzcorebus`
    Veryl.toml         [properties] (the widths), [[exports]] (the crate)
    src/               Veryl and Rust side by side
    examples/pzcorebus/
                       a testbench of the VIP
  docs/                these notes
```

- A VIP's examples sit under its own directory (`<vip>/examples/`), so
  that each VIP keeps its testbenches with it, each a Veryl project and a
  Cargo package of its own. The VIP's `Veryl.toml` names its sources
  (`[build] sources = ["src"]`). Veryl reserves a project's `examples`
  (its files are the project's examples, analyzed and tested, whatever
  `sources` says), but leaves out a directory with a `Veryl.toml` of its
  own, an inner project: the examples' files stay theirs. Cargo looks in
  `examples/` only for `*.rs` and `*/main.rs`, so the VIP's crate takes
  none of them in either.

- As verald-vip's: a VIP is a Veryl project with its Rust crate as an
  `[[exports]]` package; a project using it takes it in as a Veryl
  dependency, and its testbench depends on the crate.
- It sits apart from the SystemVerilog `pzvip/` at the top of pztb-core.
- A Veryl project's name cannot hold a hyphen (`[a-zA-Z_][0-9a-zA-Z_]*`), so
  the project is `pzcorebus` and only the crate is `pzvip-pzcorebus`.
- The VIP's Rust types are prefixed `PzCoreBus` (`PzCoreBusConfig`,
  `PzCoreBusItem`, ..), so that a test using several VIPs, or Verald's own
  types, meets no clash of names.

## Toolchain and dependencies

- Veryl's nightly (`veryl +nightly`), and `veryl-component` from the
  nightly's commit (`veryl-lang/veryl`, `6e3ab8a`), the commit Verald
  depends on: it has veryl-lang/veryl#3772 (Rust types of `#[export]`
  items, with `Packed::from_value`) and #3815 (`Packed` for `bnum`'s
  integers).
- Verald and verald-vip's `common` (the delays, the memory, `resize`) are
  git dependencies. `common` still depends on `veryl-component` from
  `taichi-ishitani/veryl` (`1b7004e`), so a `[patch]` moves it to the
  nightly's, keeping one `Packed` trait; a patch holds at a workspace's
  root only, so the example's `Cargo.toml` repeats it (see
  [todo.md](todo.md)).
- Cargo fetches verald-vip only through the git CLI here
  (`net.git-fetch-with-cli`, set in `.cargo/config.toml`, which is not
  kept, or `CARGO_NET_GIT_FETCH_WITH_CLI=true`).
- `Cargo.lock` is not kept, as verald-vip's.

## The interface and its widths

- `pzcorebus_pkg` defines the signals' types, the enums of the profile,
  the command and the response type, and `pzcorebus_if` declares its
  signals with them; both are `#[export]`, and the crate generates them
  with `import!`.
- The interface is not generic: its signals have the widths of the
  project's properties, the largest by default, which a project taking the
  VIP in narrows through `properties` in its `[dependencies]`:

  | Property | Default (the limit) |
  |---|---|
  | `ID_WIDTH` | 32 (1 to 32) |
  | `ADDRESS_WIDTH` | 64 (1 to 64) |
  | `MAX_LENGTH` | 1024 (a power of two, 1 to 1024) |
  | `ATOMIC_COMMAND_WIDTH` | 8 (1 to 32) |
  | `MESSAGE_CODE_WIDTH` | 1 (1 to 32) |
  | `REQUEST_INFO_WIDTH` | 32 (1 to 32) |
  | `RESPONSE_INFO_WIDTH` | 32 (1 to 32) |
  | `MIN_DATA_WIDTH` | 32 (a power of two, 8 to `MAX_DATA_WIDTH`) |
  | `MAX_DATA_WIDTH` | 512 (a multiple of `MIN_DATA_WIDTH`, at most 512) |

  The defaults are pzvip_corebus's (`PZVIP_COREBUS_MAX_*`), but for the
  ID's, 32 rather than 20. They are the limits too: the VIP's own code
  holds the values in fixed types (ID `u32`, address `u64`, data `U512`,
  ..). `const` assertions in the crate check them, as Veryl has no check
  at compile time: a project setting one beyond them fails to build its
  testbench (checked: `ID_WIDTH = 33` fails, a narrower bus runs).
- The derived widths are the package's constants: the length's
  (`$clog2(MAX_LENGTH)`, 1 for a length of 1; 0 on the bus means the
  largest; written with `$clog2`, as an `#[export]` package cannot refer to
  the std's `utils::clog2_clipped`, which is not exported), the parameter's (the wider of the atomic command's and the
  message code's), the byte enable's (`MAX_DATA_WIDTH / 8`) and the unit
  enable's (`MAX_DATA_WIDTH / MIN_DATA_WIDTH`). `sresp_last` is 2 bits, as
  MEMORY_H's.
- The profile (CSR, MEMORY_L, MEMORY_H) is not a property but the agent's
  configuration, chosen at run time: one interface at the largest widths
  serves the three, each agent using the widths of its own bus.
- The command's encoding is pzbcm's Veryl `pzcorebus_mcmd`: no
  `BROADCAST_NON_POSTED`, which pzvip_corebus has.
- The interface holds its clock and reset, `clk: clock` and `rst: reset`,
  in every modport as inputs, as the AXI VIP's `aclk` / `areset`: the test
  module connects them, and an agent finds them from its modport's name
  (`<name>.clk`, `<name>.rst`).
- Beside `master`, `slave` and `monitor`, the interface has a modport per
  channel (command, request data, response) and side, for a driver or a
  monitor running each channel on a clocking block of its own. The
  command's modports hold the data and the byte enable too: a CSR bus
  carries its data with the command. On a memory bus the request data's
  clocking block drives them, and the command's leaves them alone, as a
  clocking block drives only the outputs it changed. For the same reason
  `master` and `slave` list their members rather than compose the
  channels' modports (`..same`), which would hold the data twice.

## The bus's configuration from the test module

- A design's bus is configured on the Veryl side (pzbcm's
  `pzcorebus_config`), and Verald takes its values from the test module
  alone (`tb.set`). `pzcorebus_pkg::bus_params` holds what the testbench
  needs of it, its fields named as `pzcorebus_config`'s (`profile`,
  `id_width`, .., `response_boundary`), so that a test module copies them
  one by one and passes the struct: `tb.set("params", cfg)`.
  `pzcorebus_config`'s derived fields (the data size, the byte enable's
  width, ..) and the signals' positions are not taken; the testbench
  derives them.
- `SetupContext::get` takes any `Packed` type, as the struct `import!`
  generates is (`PzCoreBusParams`), so a test's `setup` reads it typed:
  `setup_context.get::<PzCoreBusParams>("params")`.
  Checked in the example: every field comes through.
- The enum of the profile is `bus_profile`, since the struct's field is
  `profile`, as `pzcorebus_config`'s, and Veryl takes the two for one name.
- No module adapting pzbcm's generic `pzcorebus_if::<PKG>` to the VIP's
  interface: the VIP does not depend on pzbcm, and a test module connects
  the two itself.

## The configuration and the item

- `PzCoreBusConfig` holds pzvip_corebus's settings, not randomized, as
  the AXI VIP's: a test sets them, usually from the bus's configuration
  (`from_params`), and `validate()` checks them as pzvip_corebus's
  constraints. The delays, the accepts at rest and the switches a test
  flips while it runs (`force_*_accept_low`, `drop_response`,
  `block_sending_response`) are `Knob`s.
- The bus's widths are not fields of the configuration but its member
  `params`, the package's struct (`PzCoreBusParams`) the test module
  hands over: the configuration and the assertions read the bus the same
  way. The values a profile takes (`PzCoreBusParams::normalized`), the
  widths and sizes derived from them (`length_width()`, `data_size()`,
  `address_shift()`, ..) and their check (`validate()`) are the struct's
  methods (`src/params.rs`); the configuration's methods of the same
  names delegate to them, and its `validate()` adds the interleaved
  pieces' sizes.
- The widths follow pzbcm's Veryl `create_config`, not its SystemVerilog
  one nor pzvip_corebus's constraints: on a bus other than MEMORY_H, the
  unit data width and the largest data width are the data width (a
  MEMORY_L length counts beats of the data width), and a CSR bus has a
  length of 1 and no atomic command or message code. `normalized()`
  takes the values so (`from_params` holds its result, so `params` holds
  the values in use, not the test module's as given), and `validate()`
  requires it.
- The settings pzvip_corebus leaves to its randomization without a
  default take the AXI VIP's: the accepts high at rest, out-of-order
  responses. The default configuration is MEMORY_L at the project's
  widths.
- pzvip_corebus's `response_order` (an enum of in-order and out-of-order)
  is a flag, `in_order_response`, false by default.
- `PzCoreBusItem` is one item with the request's and the response's
  fields, shared by handle from the sequences to the drivers and the
  monitors' subscribers: Rust has no subclass that pzvip_corebus's
  master and slave items are, and an item of each side's type would be
  copied between them, its events with it.
- pzvip_corebus's master and slave items are constraint sets instead
  (`PzCoreBusMasterConstraints`, `PzCoreBusSlaveConstraints`, in
  `master_constraints.rs` and `slave_constraints.rs`), attached by the
  constructors `PzCoreBusItem::master()` and `PzCoreBusItem::slave()`. A
  set leaves
  the other side's fields alone (`#[rand_off]`, Verald's since
  `2d107e7`), so no switch of modes, nor lists of the fields and
  constraints to turn off, as the AXI VIP's `request_mode()` and
  `response_mode()` keep. A master's sequence makes its item with
  `master()`; a slave's monitor makes it with `slave()` and fills the
  request in, the burst length with it, so that the slave's sequence
  only randomizes it: a monitor knows the side of its agent, as
  pzvip_corebus's master and slave monitors.
- The constraints are pzvip_corebus's; the burst length is a random field
  solved from the command, the address and the length, as there.
  `use_response_port` is `need_response`, as the AXI VIP's, and the
  master's only.
- The response's type is a hard constraint (with data for a read and a
  non-posted atomic), not pzvip_corebus's soft one: the command decides
  it.
- The unit enables of a MEMORY_H response, which pzvip_corebus's slave
  driver works out beat by beat, are the item's
  (`response_unit_enables()`): a beat's do not hang on the interleaving.
- The commands' helpers (`is_write_command`, `burst_length`, ..) are
  pzvip_corebus's `pzvip_corebus_utils`. A write is a write, posted or
  not, or a broadcast; a broadcast is a CSR bus's only.
- A randomization takes about 20 ms in a debug build, and a tenth of it
  in a release one.

## The monitor and the master agent

As the AXI VIP's (`monitor.rs`, `master_agent.rs`, `master_sequence.rs`),
where these notes do not say otherwise.

- Each runs the command, the request data and the response channels in
  threads of their own (`fork_scope`), each on its channel's clocking
  block bound to the agent's modport; on a CSR bus, which carries its data
  with the command, no data thread. With one channel of each kind there
  is no side to share code between, so no channel traits as the AXI
  VIP's; the response's sampling, the same for the monitor and the
  master's driver, is a macro (`signals.rs`).
- The items' events (`PzCoreBusEventKind`) are triggered as the channels
  go; `Transfer::Begin` at the request's begin (its command's or its
  data's), `Transfer::End` at the item's end: the response's, or a posted
  request's at the request's end (pzvip_corebus's `component_base`).
- The monitor publishes on `command_item_port` (a command's end),
  `request_item_port` (a request's end), `response_item_port` (a
  response's end) and `item_port`, the agent's analysis port (an item's
  end, a posted request's included). A request's data may come before its
  command. Its items are made by its agent's side, a type parameter
  (`PzCoreBusMonitor<S: PzCoreBusSide>`, `PzCoreBusMasterMonitor`): a
  master's with `PzCoreBusItem::master()`.
- A response's beats go to the oldest item waiting with their ID
  (`payload.rs`); `sresp_last`'s bit 0 ends the response, its bit 1 a
  MEMORY_H response's piece, after which another ID's may come. A response
  of no request is a warning.
- The values sampled are masked as pzvip_corebus's: with
  `mask_unused_bits`, to the widths in use; otherwise whole, but a signal
  of width 0, read as 0. A response's data is `data_width` wide, as
  pzbcm's `sdata`: `sresp_uniten` places its units within
  `max_data_width`, the data itself is not widened. The master's driver
  masks what it drives the
  same way, and leaves the signals not in use (of width 0: the ID, the
  length on a CSR bus, the information, the byte enable without it)
  undriven; the parameter is driven for an atomic or a message only.
- The master's driver takes the items as they come, so several are
  outstanding; an item asking for its response (`need_response`) gets it
  back at its end, a posted request's at its request's end, so `access`
  waits for either. The items taken and not ended are kept, so that a
  reset ends them all, those a thread holds included, and drops the
  responses asked for.
- The response accept follows the item's `response_accept_delay`, a beat
  each, as the AXI VIP's readies: at rest high, low for the delay after
  each beat; at rest low, high for one beat after the delay. With
  `use_force_response_accept_low` (false by default), it is held low while
  `force_response_accept_low` is set, and at rest high raised again at
  the next response; the driver then looks at the knob every cycle, and
  otherwise sleeps until a response's valid.
- The master's sequences (`PzCoreBusMasterSequence`, on any sequence of
  its sequencer, and the proxy `PzCoreBusMasterBfm`): `access`, `send`,
  `request` (a request of a command, an address and a length, the rest
  random), `write` (non-posted, the bytes of its units enabled), `read`
  and `send_message`.

## The slave agent

As the AXI VIP's (`slave_agent.rs`, `slave_sequence.rs`), where these
notes do not say otherwise.

- The monitor publishes each request at its command's begin on its
  `#[request_port]`, which the agent connects to its sequencer; its items
  are the slave's side's (`PzCoreBusSlaveMonitor`,
  `PzCoreBusItem::slave()`). The slave's sequence randomizes the response
  in the monitor's item (`PzCoreBusSlaveConstraints`) and sends the same
  item to the driver; the default sequence
  (`PzCoreBusSlaveDefaultSequence`, the configuration's
  `default_sequence`) puts into a response's data the beats the memory
  holds, each where any of its bytes was written.
- The driver accepts the commands and the data with the items' accept
  delays, in the order the requests came; a valid seen before its item's
  delay draws one from the configuration, and that item's delay is
  skipped (pzvip_corebus's `preceded_accept_delay`). At rest high, the
  accept goes low for the delay after each valid; at rest low, high for
  one cycle after it.
- The command accept is held low while the non-posted requests waiting
  for their responses are at `outstanding_non_posted_accesses`, and with
  `use_force_command_accept_low` while `force_command_accept_low` is set;
  the data accept with `use_force_data_accept_low` while
  `force_data_accept_low` is. As the master's response accept, the
  driver looks at them every cycle only with these, and otherwise sleeps
  until a valid.
- The responses wait in queues, by ID, or one for all with
  `in_order_response`; each counts its start delay from its request's
  end, at once with the others, a queue keeping its order. The first of
  each queue becomes active, up to `outstanding_responses`; one active
  response is chosen (out of order, any at even odds as pzvip_corebus's;
  in order, the oldest) and drives its beats, each after its delay. With
  `enable_response_interleaving` on a MEMORY_H bus,
  it drives a piece of them ending at the response boundary (or the
  response's end), within `min_interleave_size` and
  `max_interleave_size`, with `sresp_last`'s bit 1, and another may go
  on. `block_sending_response` holds the responses back while set.
- A request whose response is dropped is marked on the item
  (`PzCoreBusItem::drop_response`): by the monitor at the command's begin
  while the configuration's `drop_response` is set, as the item goes from
  the monitor through the sequence to the driver, or by the sequence for
  that item alone. The driver reads only the mark; the monitor ends the
  item at its request's end, as a posted request's, and skips it when a
  response's ID is looked up. pzvip_corebus's driver and monitor each
  read the knob as well, at different times, so they could disagree. A
  master's monitor marks by its own configuration: it waits for the
  dropped responses unless that sets the knob too.
- The data monitor writes each write's data into the status's memory at
  its request's end, the bytes enabled on their lanes, and with
  `monitor_read_data` each read's at its response's end; it makes the
  memory at the build, at `data_width`, unless the test has. The access
  count monitor counts the commands at their ends, and the non-posted
  requests outstanding: from their commands' ends to their responses'
  ends (or their requests' ends, those dropped); a reset clears them.
- The example runs a master agent and a slave agent on one bus, on
  pzvip_corebus's sample's settings: the three profiles (the test
  modules' buses), with and
  without the sample's delays on both sides (besides, the master's
  response accept and the slave's data accept low at rest), and MEMORY_H
  with out-of-order, interleaved responses. Its sequence writes and reads
  back, 20 accesses sent at once then their reads, and 20 in parallel,
  each in a region of its own, comparing the bytes written; then sends
  requests of every command. The test checks that both agents' monitors
  saw the same items.

## The item waiters and the backdoor

- As pzvip_corebus's sequencers, each agent's sequencer has an item
  waiter per monitor's port as its children (`PzCoreBusItemWaiter`, a
  component over Verald's `ItemWaiter`, keyed by ID: `command_item_waiter`,
  `request_item_waiter`, `response_item_waiter`, `item_waiter`), made by
  the sequencer's own `build`; the agent's own `build` subscribes them to
  its monitor's ports after `create_agent_components`, as
  pzvip_corebus's connect phase. A passive agent with no sequencer has
  none. The slave agent's `build` makes its data monitor and access count
  monitor the same way.
- Both sides' sequences wait with `wait_for_item(port, id)`, through
  their sequencer
  (`PzCoreBusMonitorPort`: `Command`, `Request`, `Response`, `Item`; an
  ID, or `None` for the next item), pzvip_corebus's
  `get_<port>_item(_by_id)`. The future is registered at the call, so it
  may be made before the access is sent and awaited after. The slave's
  get request sequence (`id`, `command_only`) is `wait_for_item` on
  `Request` or `Command`, with no sequence of its own.
- The slave's sequences put into and get from the memory without the bus
  (`backdoor_put(address, data, byte_enable)`, `backdoor_get(address,
  beats)`), as pzvip_corebus's backdoor put and get sequences, a beat of
  the bus's data width each, its bytes on their lanes as on the bus.
  pzvip_corebus's `width` (any multiple of the unit up to
  `max_data_width`) is not taken: verald-vip's `Memory` keeps the lanes of
  one width, the bus's, which the data monitor writes, and a wider beat
  would put the bytes on other lanes than the bus's.
- `PzCoreBusSlaveBfm`, a proxy on the slave's sequencer as the master's
  BFM, lets a test call them while the default sequence answers.
- The example checks, after the sample's rounds, that the slave's waiter
  of a write's ID sees its request and the master's its response, that a
  read gets what the backdoor put, and that the backdoor gets what a write
  wrote.

## The register model

`pzcorebus/src/ral.rs` supports Verald's register model, as
pzvip_corebus's adapter and predictor, on a CSR bus only, as the AXI
VIP's for AXI4-Lite: an access is a single beat. Either side used on a
memory bus is an error (the front door's at its first access, the
subscriber's at its build).

- The front door is `RalFrontdoor` on `PzCoreBusMasterSequencer`: each
  access through `PzCoreBusMasterBfm`, a request per bus word the
  register covers (`beats`, of the register's bytes or the bus's, the
  fewer). A register narrower than the bus is on the lanes of its
  address, and a write's byte enable is its bytes alone, so a register
  sharing a bus word with another does not write it; without the byte
  enable such a write is an error, where pzvip_corebus writes the whole
  word. A write is posted (`WRITE`), as pzvip_corebus's adapter by
  default, or non-posted with `ral_non_posted_write`
  (`use_non_posted_write`). An error bit is the access's error response;
  a posted write's is taken as fine. The requests' delays are the
  configuration's, where pzvip_corebus's adapter sets the start and
  response accept delays to 0.
- The subscriber is `PzCoreBusRalSubscriber<M>` (Verald's
  `#[ral_subscriber]`), on the analysis port of the agent on the register
  block's side, in that agent's context. A read or a write (a broadcast
  too) is one `RalObserved`: the bytes from its address to the end of its
  bus word, a write's enabled by its byte enable; an atomic or a message
  is none. It follows the bus's reset (`<monitor_if>.rst`).
- The example's module `ral` runs the model on a CSR bus, with
  a 64-bit register accessed in two beats: a model's accesses (`RalTest`)
  and Verald's built-in sequences (`RalHwResetTest`, `RalBitBashTest`);
  the subscriber, on the slave's agent, checks every read
  (`ReadCheck::On`). The slave's memory is loaded with the registers'
  reset values at the build, as the AXI VIP's example.

## The assertions

- `PzCoreBusAssertions` (`src/assertions.rs`), a Verald assertion block,
  checks what pzbcm's SVA checker (`pzcorebus_sva_checker`) checks, and
  MEMORY_H's response pieces and unit enables, as pzvip_corebus's slave
  drives them (there is no written specification: pzvip_corebus is the
  reference). pzvip_corebus has no assertions.
- It is written on the VIP's interface: Rust reaches an interface's
  modports only through `import!` of an `#[export]` interface, which
  pzbcm's is not. It binds by member names (the SDK checks a signal's
  width fits the field's type), not by the interface's type, so the VIP's
  struct reads any interface of the same members' names.
- The bus's configuration is a constant, `#[constant] params` of the
  package's `bus_params` struct: bound at the root, the block reads the
  same `tb.set("params", ..)` as the testbench; bound to an instance, its
  key is `<path>.params`. It is read once, when the block is bound. The
  block takes the widths and sizes from it every cycle, through its methods
  (`params.normalized()`), and makes a `PzCoreBusConfig` where it
  computes a command's beats or unit enables: the configuration holds
  `Rc`s, and an assertion block is `Send`, so the block does not keep one.
- The members are `clk`, `rst`, `monitor_if` (the testbench's
  agents' name) and `params`; a member's name is its field's, so the
  test module registers the clock and the reset as `clk` and `rst`.
- Properties (`#[assert]`): a command, its write data (the bytes enabled
  alone) and a response are held until accepted, the signals the bus has
  in use, masked by their widths; MEMORY_H's `sresp_last` is never
  `0b01`.
- Checks across beats (`#[on_clock]`, `check!`), at the accepts: the
  hook's `Tracker` keeps the commands waiting and checks nothing; each
  check is a `#[check]` helper of the block (`check_command_kind`,
  `check_last`, ..), called by the hook with what it checks, its
  `check!` on the condition itself, so a failure names its condition and
  line. A
  command is one of its profile's (`CSR_COMMANDS`, `MEMORY_COMMANDS`); a
  memory request's length from its first beat's start is the largest length at
  most (see [Decisions](#decisions-for-the-vip)); a memory bus's n-th
  command with data has the n-th data burst's beats (an
  atomic's is one beat, its length at most a beat's units, see
  [Decisions](#decisions-for-the-vip)); a response has a non-posted
  command of its type and ID before it, and that command's beats
  (`sresp_last`'s bit 0 at its last beat alone); on a memory bus, the
  response to a command with data comes after the last beat of its data
  (its burst's: the n-th), a beat of both accepted at the same edge
  taking the data first. On MEMORY_H, a response
  ends with `0b11`, a piece ends (`0b10`) within it only at the response
  boundary, and `sresp_uniten` is the command's units
  (`PzCoreBusItem::response_unit_enables`; a response without data's is
  undefined, and not checked). Another response comes between a
  response's beats only after a piece's end (MEMORY_H), never on
  MEMORY_L.
- The beats and unit enables are the VIP's own calculations (the item's),
  as the slave drives them: written once, so the assertions do not find an
  error the VIP's slave shares, but find a design's.
- The example binds them in every test. Each test is a `#[test]` module
  instantiating the testbench, a `#[testbench]` module (`pzcorebus_tb`)
  taking the bus's configuration and the test's name as inputs (a string
  input reaches the `initial` at time 0): `veryl test` runs test modules
  in parallel, not one module with other runtime arguments, and the
  assertions read the test module's bus, so a spec no longer changes the
  profile. Write data ending before its command (the master's command
  started late and accepted late, its data without a delay) has a spec
  of its own on MEMORY_L and MEMORY_H (`DataFirstSpec`), the test
  checking that some data of several beats did (about 45 of a run's
  writes); the sample's delays made it once in a run, of one beat.
  Checked by breaking the VIP's drivers for a while: a unit
  enable, a piece off the boundary, a response's or write data's last
  beat early, and a command's address changed while waiting were each
  reported.

## Decisions for the VIP

Made with the plan; each is detailed at its step.

- The agents bring their valids low and their accepts to rest at each
  reset, always: pzvip_corebus's `reset_by_agent` is not taken. The
  testbench alone drives the signals it drives: Veryl's simulator refuses
  an RTL driver on them (`output to bus.mcmd_valid conflicts with an RTL
  driver`), so the module connected cannot reset them, and a valid left
  high at a reset would stay high after it. The drivers and the monitor
  follow the reset (their queues emptied, the items in flight ended).
- A signal no agent drives (a side without a VIP) is given its value by
  the test module's `initial`, so that no unknown value spreads before the
  testbench drives it: `initial { bus.scmd_accept = 1; .. }`, before
  `tb.set_modport`. Checked: the value holds until the testbench drives
  the signal, and the testbench's drive overrides it. A value an agent's
  clocking block declares (`#[modport(init(..))]`) is taken as driven
  until `init()`, so a value given in `initial` agrees with it.
- The slave's response start delays are counted as the AXI VIP's: each
  from its request's end, in parallel, a response queue keeping its order;
  pzvip_corebus counts a queue's delays one after another.
- An atomic is one beat, its request's data and its response's (the
  user's decision): a response may be split only where it can be told
  that it can, and an atomic's cannot. So a path an atomic takes is at
  least as wide as its payload, and a narrowing width conversion still
  carries it in one beat. Its payload does not follow the address's byte
  position (an operation of two operands), so its valid units start at
  the beat's first unit, `mlength` of them, which a conversion needs to
  know: its length is at most the bus's `data_size`. pzvip_corebus
  sends an atomic over several beats when its length exceeds a beat.
- A memory request's units, counted from its first beat's start (its
  address's offset in the beat), are the largest length at most:
  `length + offset <= max_length` (the user's decision). So its beats
  are `max_length / data_size` at most, as on MEMORY_L. A request of the
  largest length starts at a beat's start, and one starting within a beat
  is shorter by its offset. pzvip_corebus has no such rule. The master's
  constraints keep it, and the assertions check it. An atomic (from the
  first unit) and a message are not concerned.
- Not ported: the Verdi protocol analyzer's writer.

## Steps

1. The skeleton: the layout, the package (with `params`) and the
   interface with the crate generating them, the properties' limits, and
   an example whose test reads `params` and binds clocking blocks to
   the modports. Done.
2. The configuration and the item: `PzCoreBusConfig` from `params`,
   `validate()`, the burst length and unit enable
   calculations, with unit tests. Done.
3. The monitor and the master agent, with the master's sequences and
   `PzCoreBusMasterBfm`. Done.
4. The slave agent, its default sequence, data monitor and access count;
   the example writing and reading back on the three profiles. Done.
5. Delays, ordering, outstanding limits and interleaving; pzvip_corebus's
   seven sample tests as specs. Done, with step 4: they are the slave's
   driver.
6. The item waiters (a request by ID, or its command alone) and the
   memory's backdoor. Done.
7. The register model's front door and subscriber. Done, on a CSR bus
   only.
8. The assertions. Done.
