# pzvip for Verald

Verification IPs for [Verald](https://github.com/taichi-ishitani/verald),
the UVM-style verification framework in Rust for
[Veryl](https://github.com/veryl-lang/veryl).

> **Status:** in development. The pzcorebus VIP's interface and package,
> the bus's configuration handed from the test module, the agent's
> configuration, the item, the monitor, the master agent with its
> sequences, the slave agent with its memory and backdoor, the item
> waiters, Verald's register model on a CSR bus, and the bus's
> assertions work. It runs
> on Veryl's nightly (`veryl +nightly`).

## Contents

```
pzcorebus/           the pzcorebus VIP: the Veryl project `pzcorebus` and
                     its Rust crate `pzvip-pzcorebus`
  examples/pzcorebus/
                     an example testbench
docs/                the design notes
```

## Using it

A Veryl project takes the VIP in as a dependency, setting the widths it
needs:

```toml
# Veryl.toml
[dependencies]
pzcorebus = { path = "../pztb-core/verald/pzvip/pzcorebus", properties = { ID_WIDTH = 8, ADDRESS_WIDTH = 32, MAX_DATA_WIDTH = 256 } }
```

Its testbench crate depends on the VIP's crate:

```toml
# Cargo.toml
[dependencies]
verald = { git = "https://github.com/taichi-ishitani/verald" }
pzvip-pzcorebus = { path = "../pztb-core/verald/pzvip/pzcorebus" }
```

The test module connects the interface's clock and reset, registers its
modports, and hands the bus's configuration to the testbench:

```veryl
inst bus: pzcorebus::pzcorebus_if;
assign bus.clk = clk;
assign bus.rst = rst;

var params: pzcorebus::pzcorebus_pkg::bus_params;

initial {
  params.profile  = pzcorebus::pzcorebus_pkg::bus_profile::MEMORY_H;
  params.id_width = 4;
  // ..
  tb.set("params", params);
  tb.set_modport("pzcorebus_master", bus.master);
  tb.set_modport("pzcorebus_slave", bus.slave);
  tb.set_modport("monitor_if", bus.monitor);
}
```

A test reads it in its `setup`, and makes an agent's configuration from
it:

```rust
let params: PzCoreBusParams = setup_context.get("params")?;
let config = PzCoreBusConfig::from_params(&params);
config.validate()?;
```

and builds the master agent with it, calling the master's sequences
through its BFM:

```rust
let config = PzCoreBusConfig {
    driver_if: "pzcorebus_master",
    monitor_if: "monitor_if",
    ..PzCoreBusConfig::from_params(&params)
};
let master: Instance<PzCoreBusMasterAgent> =
    scope.create_instance("master", PzCoreBusContext::from(config))?;
// in `run`
let mut bus = PzCoreBusMasterBfm::new(&master.sequencer_handle());
let item = bus.read(0x1000, 4).await?;
```

A slave agent answers on its own, by its default sequence, from its
memory, which its data monitor writes:

```rust
let config = PzCoreBusConfig {
    driver_if: "pzcorebus_slave",
    monitor_if: "monitor_if",
    ..PzCoreBusConfig::from_params(&params)
};
let slave: Instance<PzCoreBusSlaveAgent> =
    scope.create_instance("slave", PzCoreBusContext::from(config))?;
// in `run`: the backdoor, and the next request of an ID
let slave = PzCoreBusSlaveBfm::new(&slave.sequencer_handle());
slave.backdoor_put(0x2000, &data, &[])?;
let request = slave.wait_for_item(PzCoreBusMonitorPort::Request, Some(3));
// .. send it
let request = request.await;
```

The bus's assertions (`PzCoreBusAssertions`) go into the component's
`export!` (`assertions = [PzCoreBusAssertions]`) and bind by their members'
names: the clock `clk`, the reset `rst`, the monitor modport
`monitor_if` and the bus's configuration as the signal
`params`:

```veryl
initial {
  tb.set_modport("monitor_if", bus.monitor);
  tb.set_clock("clk", clk);
  tb.set_reset("rst", rst);
  tb.set_input("params", params);
  tb.bind_to_instance("", "PzCoreBusAssertions");
  // ..
}
```

A signal no agent drives (a side without a VIP) takes its value from the
test module's `initial`, so that no unknown value spreads:

```veryl
initial {
  bus.scmd_accept = 1;
  // ..
  tb.set_modport("pzcorebus_master", bus.master);
}
```

## Running the example

```
cd pzcorebus/examples/pzcorebus
veryl +nightly test                   # every test, in parallel
veryl +nightly test -t memory_h_test  # one
```

Each test is a test module instantiating the testbench (`pzcorebus_tb`, a
`#[testbench]` module) with its bus's configuration and its test's name,
the bus's assertions bound. The tests are pzvip_corebus's sample's:
`csr_test`, `memory_l_test` and `memory_h_test`, the same with delays,
`csr_delay_test`, `memory_l_delay_test` and `memory_h_delay_test`, and
`memory_h_response_interleaving_test`; write data ending before its
command, `memory_l_data_first_test` and `memory_h_data_first_test`; and Verald's register model on a
CSR bus: `ral_test`, `ral_hw_reset_test` and `ral_bit_bash_test`.

Fetching verald-vip may need the git CLI: `CARGO_NET_GIT_FETCH_WITH_CLI=true`,
or `net.git-fetch-with-cli = true` in `.cargo/config.toml`.

## License

Apache-2.0, as pztb-core; see [LICENSE](../../LICENSE).
