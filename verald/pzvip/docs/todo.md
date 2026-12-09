# TODO

What is left to do, gathered from [design.md](design.md). Each item is
described, with its reasons, where it links to; this list only collects
them.

## pzcorebus VIP

- The assertions on a design's bus (pzbcm's interface) are not tried
  yet: the example binds them to the VIP's interface. A response with no
  command, write data or a response changed while waiting, and
  `sresp_last` `0b01` were not broken on purpose
  ([The assertions](design.md#the-assertions)).
- The assertions match a non-posted command with the next response of its
  type and ID: a slave's `drop_response` would leave a command waiting and
  mismatch the next.
- A reset in the middle of a test is not tried yet: a reset the test
  module makes from an expression (`assign bus.rst = rst & soft_rst;`)
  was not seen by the testbench's reset handle (`asserted()` never
  returned), unlike one assigned from `$tb::reset_gen` alone. To be
  looked into before the agents' resets are tested.
- A slave's `drop_response`, `block_sending_response` and the forced
  accepts' knobs set during a test are not tried yet: the example's
  master waits for every response. `use_force_command_accept_low` and
  `use_force_data_accept_low` were tried with the knobs left unset, and
  `outstanding_non_posted_accesses` at 2 in order.
- verald-vip's `common` is patched to the nightly's `veryl-component`
  (`veryl-lang/veryl`, `6e3ab8a`) in the VIP's and the example's
  `Cargo.toml`, until verald-vip moves to it
  ([Toolchain and dependencies](design.md#toolchain-and-dependencies)).
