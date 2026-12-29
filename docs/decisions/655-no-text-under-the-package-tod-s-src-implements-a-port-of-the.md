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
the form, of each such trait, and of each path attribute whose value holds `..` or opens with `/`, where the text
shows them. The last find is waived where the trimmed line opens with `#[path = "` and ends with the `]` that closes
the attribute, and the exact line `#[cfg(test)]` stands in the unbroken run of attribute lines directly above or below
it. A line of that run opens with `#[` and ends with the `]` that closes it. A comment, an empty line and an attribute
wrapped over several lines each end the run, and the find then stands, even where `#[cfg(test)]` belongs to the same
item. A path inside `cfg_attr` is never waived.

Among the roads outside the case's rules are an `include!` of a file from outside `src`; a port that a `use` line
brings in under another name; a port's name or a path that a macro's caller gives; a port's name as a raw identifier;
a comment between the words of the form, and a line comment or a string that goes on from one line to the next between
them; the sign `>` as a character or inside braces in the generic list of the form; a path attribute whose value is
written with escapes, or that holds a comment ahead of its value; an inner path attribute, `#![path = ...]`; a line
`#[cfg(test)]` inside a string beside the path; and a comment with a lone quote in an attribute wrapped over several
lines. To find them the case would have to parse Rust. The rule holds for each of them all the same, and `src` holds
none, by these searches of its text at this decision. It holds no `include!`, no `macro_rules!`, no raw identifier and
no inner attribute. Each macro that it calls is one of the standard library or `rusqlite`'s `params!`. No port's name
stands ahead of `as`, or ahead of `for` with only blanks, comments and string signs between. In an attribute, the word
`path` with an equals sign stands only in a whole line of the form `#[path = "..."]` whose value holds no escape, and
each such line that leads out of `src` stands directly below the line `#[cfg(test)]`. A whole text of the form inside a
comment is a find. So is one whose first word ends in `impl`, such as `ximpl`, since the grader's pattern has no word
boundary there.

The target also fails where a `pub trait` under `crates/tod-core/src/ports/` holds `Send` and `Sync` among its bounds
and is declared in another form, such as `pub trait <Name>: Sync + Send`, since the three rules would pass over it. The
remedy is to declare it in the form above. The case is silent on a trait that lacks one of the two bounds, that is not
`pub`, that is `unsafe` or that a macro declares. The target reads the ports from the core, so its own file holds no
port's name. A new port whose name stands in that file by chance turns a case red, and the remedy is to reword the file.

The package's port wrappers for tests stand under `crates/tod/tests`, as "A file under the package tod's tests/
implements the destination port" (`62-a-file-under-the-package-tod-s-tests-implements-the-destinat.md`) has it,
whether a test target or a unit module of `src` reaches them. The unit modules' wrappers stand in
`crates/tod/tests/support/`, a directory with no `main.rs`, so Cargo makes no target of it. The source file whose
unit cases use a wrapper loads its file as the test-only module `doubles`: `src/drill/world.rs` loads
`drill_world_doubles.rs`, `src/triage/inputs.rs` loads `triage_inputs_doubles.rs`, and `src/serve/projects/tests.rs`
loads `projects_doubles.rs`. The wrappers, the fields that the unit cases name, the enum `Fault` and the function
`away` are `pub(super)`, and no other item changes its visibility.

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

The production form is the first row. `tod load concurrent` reads an operation's draws from the random device ahead of
the operation, so a device that ends or fails ends that load as `workload` with that operation not started. The loads
`burst`, `growth` and `recovery` draw by seed and hold no `Draws`. `Draws` holds the prepared bytes as a shared queue
that implements `std::io::Read`, and the entropy that the set-up and the service's ports of `load concurrent` take is
`tod_host_os::OsEntropy` over that queue, whose conformance cases hold a draw as 16 bytes of its device in order. A
draw that was not prepared panics with that adapter's `SHORT_READ`. That text names the random device, and the cause
is a count passed to `prepare` that is below the draws of the operation. Four other forms were weighed. `OsEntropy`
over the device itself panics inside an operation where the device ends. `InMemoryEntropy` draws by seed, so two runs
of `load concurrent` with one seed would take the same draws, and the random part of their ids would be equal. A type
of `tod-host-os` that implements the port adds a type and its conformance case for what the queue does over the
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

On 29 December 2026 the project's decision panel admitted the form as built at `9fbca7b78d6d`, on three points: the
production form; the road of each double, with the roads it was weighed against; and the rule for a helper trait. It
did so by one pass and one vote for one change of the tree case in test lines, which this decision's change holds: the
path rule reads `path` and the equals sign with any white space between and around them. It admitted two corrections of
the ticket's words as well: the reasons for the doubles `Faulted` and `Unscanned`, and the dates of two of the four
landed sentences below. A change of a production line after that commit returns to the panel.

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
