# No text under the package tod's src implements a port of the core
Area: Workspace

`crates/tod/src` holds no text of the form `impl <Port> for`, with or without a generic list behind `impl` and a path
ahead of the port's name, in a comment and in a string literal too, and no trait whose name holds a port's name as a
run of letters. A port is a trait that a file under `crates/tod-core/src/ports/` declares as
`pub trait <Name>: Send + Sync`, the form of "Port traits are synchronous and object-safe"
(`6-port-traits-are-synchronous-and-object-safe.md`). The rule is read for the source tree of `src`, its unit-test
modules included, because the grader of the kind `conformance` reads a crate's `src` by the form `impl <Port> for`,
with or without a path, and asks the crate for passing conformance cases of each port it finds, as issue #655 states.

The test target `no_port_impl` of the package holds the rule. At its run it reads the ports from the core's files,
then each file under `crates/tod/src`, at every depth, as text. It fails with the file and the line of each text of
the form, of each such trait, and of each path attribute whose value holds `..` or opens with `/`. The last find
is waived where the line opens with `#[path = "` and ends with `]`, and `#[cfg(test)]` stands among the attribute lines
of its item, so a path attribute brings a file from outside `src` into a test build alone. Among the roads outside the
case's rules are an `include!` of a file from outside `src`, a port that a `use` line brings in under another name, and
a port's name that a macro's caller gives. `src` holds none of the three.

The package's port wrappers for tests stand under `crates/tod/tests`, as "A file under the package tod's tests/
implements the destination port" (`62-a-file-under-the-package-tod-s-tests-implements-the-destinat.md`) has it,
whether a test target or a unit module of `src` reaches them. The unit modules' wrappers stand in
`crates/tod/tests/support/`, a directory with no `main.rs`, so Cargo makes no target of it. The source file whose
unit cases use a wrapper loads its file as the test-only module `doubles`. The wrappers, the fields that the unit
cases name, the enum `Fault` and the function `away` are `pub(super)`, and no other item changes its visibility.

Nine texts of the form stood under `crates/tod/src` ahead of this decision:

| Type and port | Stood in | Stands in |
|---|---|---|
| `Draws`, `Entropy` | `load.rs` | `load.rs`, as a reader that implements no port |
| `Faulted`, `RecordStore` | `drill/world.rs` | `tests/support/drill_world_doubles.rs` |
| `Unreadable`, `Intake` | `drill/world.rs` | `tests/support/drill_world_doubles.rs` |
| `Bounded`, `BlobStore` | `triage/inputs.rs` | `tests/support/triage_inputs_doubles.rs` |
| `Away`, `RecordStore` | `triage/inputs.rs` | `tests/support/triage_inputs_doubles.rs` |
| `Bounds`, `BlobStore` | `triage/inputs.rs` | `tests/support/triage_inputs_doubles.rs` |
| `Down`, `BlobStore` | `triage/inputs.rs` | `tests/support/triage_inputs_doubles.rs` |
| `Unscanned`, `RecordStore` | `triage/inputs.rs` | `tests/support/triage_inputs_doubles.rs` |
| `Draws`, `Entropy` | `serve/projects/tests.rs` | `tests/support/projects_doubles.rs` |

The production form is the first row. `tod load` reads an operation's draws from the random device ahead of the
operation, so a device that ends or fails ends the load as `workload` with that operation not started. `Draws`
holds the prepared bytes as a shared queue that implements `std::io::Read`, and the entropy that the set-up and the
service's ports take is `tod_host_os::OsEntropy` over that queue, whose conformance cases hold a draw as 16 bytes of
its device in order. A draw that was not prepared panics with that adapter's `SHORT_READ`. Four other forms were
weighed. `OsEntropy` over the device itself panics inside an operation where the device ends. `InMemoryEntropy`
draws by seed, so two loads of one seed would take the same draws, and the random part of their ids would be equal. A
type of `tod-host-os` that implements the port adds a type and its conformance case for what the queue does over the
landed adapter. A queue of whole draws that hands one draw a read is right only while the adapter asks 16 bytes in one
read.

Three other roads were weighed for the eight wrappers. No adapter among the package's dev dependencies meets every
unit case of any one of them: no in-memory or simulated adapter stands over the root's own SQLite store or spool, and
the spool's own adapter plants no fault; none tells a bounded read from an unbounded one or records the bound; none
answers a planted page; and the simulation's wrapper fails a call under another error text than the case's.
`InMemoryEntropy` draws by seed, and the module `serve::projects` builds without the feature `host-os` that `OsEntropy`
stands behind. A test target of its own needs `pub` on items that are private
to the package, such as the fields `opened`, `layout` and `run` of `World`. The whole unit module under
`tests/support`, the form of "The runner polls, answers and stops a run with a scripted peer"
(`76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md`), moves the unit cases as well for the same end.

Four landed sentences state the rule. `crates/tod/src` held a text of the form from 17 December 2026, when
`load.rs` landed, to this decision's landing. The first two sentences were false for all of that time, and the last
two, which landed on 19 December 2026, from their landing on. Each landed file keeps its bytes:

- "`crates/tod/src` holds no `impl` of a port trait."
  (`62-a-file-under-the-package-tod-s-tests-implements-the-destinat.md`)
- "The package's `src/` implements no port." (`40-the-package-tod-wires-the-two-stores-behind-two-features.md`)
- "The reader's crate therefore names no port trait, and `tod` implements none."
  (`218-the-reader-is-no-adapter-of-the-core-s-secrets-port-in-this.md`)
- "The wrapper stands in the adapter's own crate, since an adapter crate depends on no other adapter crate and the
  drill that uses it is a command of the binary, and the package `tod` implements no port trait in `src/`."
  (`222-the-file-destination-s-hooked-form-what-it-records-and-where.md`)

The clause "which implements no port" of "recovery_throughput is measured over the SQLite store; the budget table
holds three rows" (`60-recovery-throughput-is-measured-over-the-sqlite-store-the-bu.md`) is read as of the module
`recovery`, and it stays true.
