# A failed run of the simulation leaves one bundle file named by its finding
Area: Simulation rig

`tod-sim` takes two flags beside those of `29-the-tod-sim-binary-its-command-line-and-the-seed-list.md`, and that entry
keeps its bytes: `--bundles <directory>` and `--build <text>`. Under them each failed run writes one file into the
directory. A sender, a program outside this repository, can put the file's bytes into the `body` of an envelope of the
feed `dst`, and the door of a configured service then routes it to `triage`.

**The ruling.** The decision panel rules on the form as built at this pull request's draft: the two flags, the bundle's
bytes and its name and, as a named point, the invariant's text. The ruling and its date are written here ahead of the
merge, and no bundle is sent to a deployed root ahead of it.

**1. The flags.** Each stands at most once and needs the other. `--bundles` names a directory that stands, and the binary
makes none. `--build` is a text that a replay takes: 1 to 256 bytes, the first an ASCII letter or digit, each later one
an ASCII letter, a digit, `.`, `_` or `-`. A commit's 40 hexadecimal digits pass. The door also types a bundle whose
build is another text, but triage then has no command to replay it with. The rule stands in `command` of
`crates/tod/src/triage/replay.rs`, which is private to its crate, so `tod-sim` states it again and a case holds it byte
by byte. A line that breaks a rule of the flags ends at status 2 with no case run: one line that names the flag and the
reason, then the usage line. The flags are judged ahead of the read of a seed file. `cli::USAGE` keeps its bytes, which
a landed case holds, so the usage line does not name the two flags.

**2. The bytes** are `{"build":"<text>","seed":<n>,"invariant":"<text>","artifacts":[]}` and no other byte, a line end
included. The seed is a decimal number, and each text stands as `serde_json` writes a string. The file holds no time, no
host, no path and no fifth member, so one failure gives equal bytes at every run and on every host.

- *Four members.* The reader of a body, `decode` of `crates/tod/src/triage/envelope.rs`, has no default: a body that
  lacks one of the four is no bundle, and the door appends it under `intake`. The list of artifacts is empty, since no
  code of triage outside that reader reads an artifact.
- *The seed as a number.* That reader takes the seed as a `u64` and never through a float. A reader of floats does not
  keep each seed above 2^53, and another seed is another finding. So a sender that parses the file keeps the seed only
  where it reads an integer as an integer. A sender that copies the file's bytes as they stand keeps it always.

**3. The invariant's text** is `<case> <failure id>`: the values that the run's report line holds behind `case=` and
`verdict=fail:`, with one space between them. A panic outside the engine's catch leaves no report, and its text is
`<case> panic`, as for a panic that the engine caught. The ids `panic`, `unclassified-error` and `not-live` say nothing
without their case, and the id alone would give unlike failures of one seed one finding, of which triage reports one. So
two cases that fail at one seed with one failure id are two findings. From the first sent bundle on this text fixes a
finding's identity, by rule 2 of `521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`: a renamed case or
a reworded id is a new finding of the same failure. A text over `MAX_INVARIANT_LEN`, 256 bytes, gives no file, since a
text cut to the bound could be the text of another failure.

A case's name is not empty and holds no space, so the first space of the text ends the name and the failure id, which can
hold a space, is the rest. A case holds that rule over the two lists that the binary runs, `cases::all` and
`replay_cases::CASES`.

**4. The name** is `<finding>.json`, with the 32 lowercase hexadecimal digits of `finding(build, seed, invariant)` over
the three values that the file holds. A second run of one failure writes the same name, so the directory holds one file a
finding.

**5. The write.** The bytes go to `<finding>.json.<process id>-<n>.tmp` in the same directory, a file that this
write makes: `<n>` is the first number from 0 on whose name no entry of the directory holds. That file is closed and
then renamed to its name, so a reader of every `*.json` of the directory sees a whole file or none. The process's
id alone does not name one writer, since two containers that share the directory can give their processes one id,
and one of them would cut the file that the other renames. A count tells them apart and no reading of a clock, since
`25-the-crate-s-rules.md` has it that the rig reads no host clock. A file that stands under the name is replaced, also
one with no write bit. A write that fails removes the other name that it made, where it can. A process killed inside a
write leaves its other name, which no reader of `*.json` sees.

Nothing is synced, so the entry claims nothing for a power cut. The program does not read the answer of the close. A
network file system that tells a full volume at the close alone can leave a cut file under the name, with no line.

**6. The lines.** A written file gets no line. Where a failed run's file was not written, one line stands on standard
output behind the failure text and opens with `tod-sim: bundle`:

- `tod-sim: bundle not written: the invariant's text is over 256 bytes`
- `tod-sim: bundle <finding>.json not written: <step>: <error>`, with the step `create`, `write` or `rename` and the
  system's own words for the error. It names no directory.

A failed run ends at status 1 with the file written or not.

**7. What keeps its bytes.** A passing run writes no file and no such line, also where its report line could not be
written. A failed run whose report line could not be written still writes its file. An error ahead of a run's report, such
as a report of another case or seed, writes no file and no such line. A command line without the two flags writes the
bytes and returns the status that it did before. `report::run_case` keeps its signature and what it returns. Its body
stands in a sibling, `run_found`, which also hands the binary's body the failure id of the run's report.

**What a caller of the library gains** is the module `tod_sim::bundle` with the type `Bundle`: its `new` gives the name and
the text of the file for a build, a case, a seed and a failure id. It judges no grammar of the build. The cases of the
package `tod` post what it gives.

**Weighed.**

- A word of `cargo xtask` that starts `tod-sim` and reads its lines would be a second place that knows the form of the
  report line.
- A word of `cargo xtask` that runs the cases in process would make `xtask` depend on the simulation and the kernel.

**Left out:** an adapter of the port `FailureBundles`, artifacts, bundles of unit tests and of the formal lanes, and any
reader or sender of the directory.
