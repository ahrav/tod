# The wire of eval replay writes every line to standard error
Area: Eval rig

Ticket 229, ticket 1b of the eval and replay rig (#212), fills `crates/tod-sim/src/eval/version.rs` and
`crates/tod-sim/src/eval/replay.rs` and adds `crates/tod/tests/eval.rs` with its fixture directory
`crates/tod/tests/eval_cases/`. This entry records decisions D4, D6 and D7 and the form F2 of the specification
as the code holds them, and the wire's endings.

**The seam (D6).** `version::Version` is a trait of two methods, called as `&dyn Version`: `design`, which gives
the version's three design fields `prompt`, `rule` and `model` as `version::Design`, three optional texts with
no checking constructor, and `attempt`, which takes the case's `Pinned` value and the memory condition and
returns an optional `Verdict`. A word outside the contract cannot be built, and `None` is the state of no
verdict. The memory condition, `version::Condition`, is `Reset`, `Frozen` or `Updating`, the last two with the
memory file's bytes or `None` where the directory holds none. A version carries state behind `&self`, in a
`Cell` or an atomic, since the crate's rules allow no lock call. `DoNothing` states no verdict for any input;
`Scripted::MatchKnown` and `Scripted::IgnoreKnown` follow D6's scripted rule. Each gives its `rule` alone, so
its `prompt` and its `model` are absent.

**The replay of a case (D4).** `replay::replay` runs `case::pin` on a case and hands the `Pinned` value and the
condition to the version on a replayable answer alone. Its `Outcome` is `Attempted` with the stated verdict or
`None`, `Refused` with the changed input's address, or `Unreplayable` with the expired addresses.
`replay::replay` holds the rig's one call site of `Version::attempt`; ticket 3's report calls this function
and adds no second one. The count `judged` of a directory's result counts the stated verdicts alone.

**The check of every pin (D7, D14).** `replay::check` takes a `CaseSet` and gives the first case, in the set's
order, that holds a changed input, as `Changed` with the case's id and the input's address. A set knows no file
name, so the directory replay names the entry, the id with `.json`, in its own refusal, and ticket 3's report
hands back the address alone.

**The two phases (D7, F2).** `replay::directory` is one pure function over values: each entry as a name with
its text, the memory file as its bytes or `None`, the memory word and the version. `replay::cases` gives the
entries whose names end in `.json`, `memory.json` aside, in the order of the bytes of the name without
`.json`, which the first phase then requires to equal the case's id; the shell calls it on the names it
lists, and `directory` calls it on the entries it is handed. A directory with no case gives the
counts 0, 0, 0 before any set is built; through the shell under `frozen` and `updating` a listed `memory.json`
is read ahead of that, so its failed read refuses a directory with no case too. The first phase reads each
case with `case::read`, refuses an entry whose case's id differs from its name without `.json`, builds the
`CaseSet` and calls `check`; it returns one refusal and nothing else, and no version has run. Where several
faults stand, the wire names the one it meets first: the memory word, then the directory's listing, then the
shell's reads of the cases in the order `cases` gives and of the memory file, then each entry's form and name
rule in that order, then the set, then the pins in the set's order. So a fault of a later entry's read, form or name is
named ahead of an earlier entry's changed input. Within one text F1's order holds for a text that the
reader's library parses, and decision 228 states the texts that read as `Json` ahead of it; within one case
D4's order holds. F2 leaves the order across faults open. The second phase calls `replay` once for each case
in id order. A case with an expired input gives no line and counts as unreplayable, and its version is never
called. The result, `Replayed`, holds the verdict lines in id order and the counts `cases`, `judged` (the
count of lines) and `unreplayable`.

The directory replay reads each case with `case::read`, which takes a case file of any size, as F1 states. The
bounded reader `Limits::read` stays the recorder's caller's tool: F2 names no bound, and the directory is the
grader's, written by its own program, or the repository's fixtures.

**The shell.** `replay::read_directory` is the one function of the rig that reads a file. It lists the
directory with `fs::read_dir`, which lists one level, reads the text of each entry that is a case, and under
`frozen` and `updating` the bytes of the listed entry named `memory.json`; a listing that holds no entry of
that exact name gives `None`. Under `reset` the memory file is not read. A failed listing or read is
`Refusal::Path` with the path and the error's kind: an absent path, the empty path, a file that is no UTF-8,
an entry such as a directory named `nested.json` and a listed `memory.json` whose read fails, a dangling link
among them, each fail their read and name their path. A case filename outside UTF-8 is refused with its native
path before the files are read. The listing's entries and the reads go through one
private function, `replay::listed`, over the entries as the listing gives them and a reader; its unit table
hands it a failed entry and read results as values.

**The shell's limits.** The listing and the reads are separate calls by path, so a directory that changes
during a replay gives the replay of what each path holds at its read. Every case text that is read is still
checked for its form, its name rule and its pins, and a fault refuses the directory before any version runs.
The replay holds every case text, every parsed case and the memory
bytes at once, with no bound on a file's size or on the count of the cases, and an exhausted memory ends the
test with no verdict line. An entry whose open or read never ends, such as a FIFO with no writer, holds the
test with no refusal and no verdict line.

**The fixture's memory file.** `crates/tod/tests/eval_cases/memory.json` holds its JSON list and ends at the
closing bracket, with no line end, so a checkout that converts line ends leaves its bytes as the row's literal
types them. The form belongs to this fixture alone: a memory file of another directory holds any bytes, line
ends among them, and the shell hands them on as read.

**The lines (F2).** `replay::line` takes a `CaseId` and a `Verdict`, never a text, and gives exactly
`tod-verdict {"case": "<id>", "verdict": "<word>"}`; the id's alphabet needs no escape. `replay::summary` gives
`eval::replay: dir=<the directory in Rust's debug form> memory=<word> cases=<n> judged=<n> unreplayable=<n>`.
The rig returns both as text and writes nothing (R17). The text of `replay::Refusal` quotes each path, value,
entry and address in Rust's debug form, so no line of a refusal starts with `tod-verdict `.

**Every line goes to standard error.** The one function `run` of `crates/tod/tests/eval.rs` takes the version
and holds the one write: each verdict line and then the summary line, each built as one string of a line end,
the line and a line end and handed whole to one `eprint!`, the form of `Score::emit`, so each line leaves in
one write. The grader counts the case lines on standard output against
the figures of its result lines, and with one test thread a write to standard output lands inside the case
line `test eval::replay ... ok`, so the grader refuses the run. Standard error keeps the case lines whole at
one test thread and at several.

**The two variables (F2).** `TOD_MEMORY` resolves in the rig, as `replay::Memory::of` over the bytes of the
variable's lossy text (`OsStr::to_string_lossy`, taken in the test file where the variable is read) or `None`
where it is unset: unset reads as `reset`, the bytes `reset`, `frozen` and `updating` read as their word, and
every other value, the empty one included, is refused with `TOD_MEMORY=` and its lossy text in Rust's debug
form, on every target. `TOD_CASES` resolves in `crates/tod/tests/eval.rs`: unset replays
`tests/eval_cases`, resolved against the current directory at run time, which Cargo sets to the package's
directory; a set value goes to `read_directory` as given, so the empty value reads as the empty path and is
refused.

**The endings.**

| Run | Status | Lines on standard error |
|---|---|---|
| every case reads, every pin holds or expires | 0 | one verdict line for each case a version judged, and the summary with the three counts |
| a refusal of the first phase: the memory word, the listing, the memory file, an entry's read, form, name rule or pins | 101, the test fails whole | the refusal's text; no verdict line, and no version has run |
| a case with an expired input | 0 | no line for that case; it counts under `unreplayable` |

A corrupt case therefore never reads as a miss. The name rule catches two source files of one id only where a
set is replayed from its source directory, so a set is replayed once from that directory before it is sealed.

**The version of `eval::replay`.** `eval::replay` is the test function `replay` of the module `eval` of
`crates/tod/tests/eval.rs`, the one test of the package `tod` whose name holds `eval::replay`. It calls
`run` with the version that the function `version` builds, which `eval::replay` alone calls and which returns
`DoNothing`; no variable selects the version. So `eval::replay` prints no verdict line, and the grader's `eval`
and `memory` verbs read it as fail (Q13). The triage agent's cycle changes the body of `version` and replaces
the wire test that pins the silence of `eval::replay` itself,
`acceptance::p9::child_runs::eval_replay_ends_zero_with_its_summary_and_no_verdict_line`, whose rows expect 0
judged and no verdict line. The rows of `acceptance::p9::fixtures`, the siblings' child runs and the run over
an absent path each name their own version or their refusal, and they stay. The sibling test
`wire::the_scripted_version_writes_its_lines_through_the_same_function` calls `run` with
`Scripted::MatchKnown`, so the child runs observe the write of `eval::replay` itself; its name holds no
`eval::replay`, so the grader's filter never runs it. A second sibling,
`wire::a_version_that_states_its_condition_writes_through_the_same_function`, calls `run` with a test-side
version that states `new` under `Reset`, `repeat` under `Frozen` with bytes and `quiet` under `Updating` with
bytes, so its child runs observe that `run` hands the directory read the memory word that its summary prints.
