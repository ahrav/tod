# A seed expands into named streams through the core's hash
Area: Simulation rig

This entry and the next ones of ticket 26 stand under "Seeds and the fault plan". `TOD_SEED` is a decimal
unsigned 64-bit value, and unset means 0. `seed::parse_seed` takes the variable's value as an optional string and
returns the seed, or the standard library's text of why the value does not parse, which `report::run_case` takes
as its error; `seed::read_seed` is the one function that reads the variable. A value is decimal digits alone, as
the sealed tests of the core read it, so a leading `+` fails with the standard library's text of an invalid
digit. A value that does not parse fails every case, an empty value and a value with spaces among them.

A sub-seed is the first eight bytes, read little-endian, of the core's content hash over four fields in this
order, each a `u32` little-endian byte length and then its bytes: the tag `tod-sim/streams/v1`, the case's full
libtest path, the seed as eight little-endian bytes, and the stream's label. A change of the encoding takes a new
tag. A stream is one `InMemoryEntropy` built from its sub-seed, with no wrapper, and a draw below a bound goes
through `seed::below`. The labels and what each stream decides:

| Label | Decides |
|---|---|
| `params` | the scenario's workload plan (U8, U9) |
| `workload-<n>` | the role steps of slot `n`, continued across its refills (U6) |
| `schedule` | the loop's pick of a slot (decision 2) |
| `fault` | the fault rate, once at the plan's build; at each port call the order for a nested step, then the grant; and the refill delay of a drawn crash |
| `clock` | at each port call the clock move; at each fill the slot's clock offset |
| `ports` | no draws: its sub-seed is the seed of `InMemoryPorts::new`, so minted ids follow the case and the seed |

`n` is the slot's number in decimal. The streams are independent values, and a run's count of port calls, which
its schedule moves, sets how far each stream has gone: a crash's refill delay is one more draw on `fault`. The
cohort is `seed % 8` and the episode digit `(seed / 8) % 8`, both of the raw seed. No decision depends on
`debug_assertions`.

The written vectors, for the case `sim::i6::stale_holder_is_fenced_inside_a_verb`, give the sub-seeds of
`params`, `workload-0`, `workload-1`, `schedule`, `fault`, `clock` and `ports` in that order. The unit tests of
`seed.rs` pin them and the bytes of one encoding.

| Seed | Sub-seeds |
|---|---|
| 0 | `b8fdf299fd79d2c1 6010678c73af08d9 9590c510999b7a5c 46d12f0a1336adea c4a57f0b8ce4d8ea a1ca356292cf6ad1 3ba081ffa23ff5a8` |
| 1 | `0e4f55dc4c6cbdb3 64fe239db1b7937f d02001e16c404c19 0ba902e1679aba05 854bb40471a636f5 ed4b056c7b53ccbc f512ba48f5ad05b2` |
| 4294967296 | `96cf1f0fad8c6cb3 863b3514a4761cca 32179853052df4d9 46d28c67873b332a 011aa35da5165bff cc52af679eb9c3c8 fd49ac92d01d1c94` |
| 18446744073709551615 | `66b40088bf0c8022 0e8b84c8d7510d74 8396c04d0bd0341c 14db68724447378b 8287d08a0fdb6a17 d961838246866ad5 dad9f1132bbfb846` |
