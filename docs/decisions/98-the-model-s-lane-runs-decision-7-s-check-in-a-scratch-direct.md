# The model's lane runs decision 7's check in a scratch directory and a loopback network namespace
Area: Formal evidence

The lane table's fourth entry, `model`, stands behind the three Kani entries, which keep their bytes. It judges
the rows `model-i2`, `model-i3` and `model-i6`, so `cargo xtask formal --row` with one of those ids runs it, and
the launcher's three model arms name a lane the table holds; `model-code-link` keeps no lane and its row id is
refused as before. Its tool word is `quint-tlc`, its label `exhaustive-within-bounds`, its pinned tools `quint`
and then `apalache`, and its pinned count is the 5690695 distinct states that "The model is checked by TLC on
one finite instance" states for decision 7's check. Its line on a pass, behind the three Kani lines:

```text
formal: model quint-tlc exhaustive-within-bounds [2 workers, 1 task, 1 wait, 1 action, tokens to 3, 1 kill, 1 send and 1 read a worker, start bound, commits as one step; i2 i3 i6; 5690695 distinct states] quint 0.35.0 apalache 0.63.0: pass
```

The count is rendered into the claim prefix from the entry, so a changed pinned count changes the prefix. A run that prints another count reads `FAIL states <n>, pinned 5690695`, and
its ticket writes a request to the lead.

**The command.** Decision 7's `quint verify <model> --main main --backend tlc --apalache-version <version>
--invariants i2 i3 i6`, with `<model>` the path of `quint/tod_kernel.qnt` written whole from the root (two
directories above the script crate's manifest directory, fixed at build time) and `<version>` the `apalache`
pin. One test holds the command's invariant names to the `i2 i3 i6` that the lane's bounds text names and to
its rows. It starts as `unshare --user --map-root-user --net -- sh -c 'ip link set lo up && exec "$@"' sh quint
verify ...`, inside a new user and network namespace whose one interface is the loopback. The Apalache server
that `quint verify` starts listens on every address of that namespace at port 8822, and there every address is
the loopback, as the campaign's security policy on listeners asks (the lead's ruling for this ticket). Quint's
default endpoint `localhost:8822` names the namespace's own loopback, so the translation comes from the 0.63.0
server that the same invocation starts, and no other server on the host answers it. One `quint verify` runs at
a time on a host: the runner holds no lock, so that stays a rule of the host's use. `P-RUN-ROOT`'s rule binds the
Kani lanes alone, since no Quint command reads the prover's scoping table and the model's lane runs no `cargo`.

**The scratch directory.** A run whose lanes include `model` makes, before its first lane, one directory
`tod-formal-<process id>-<nanoseconds since the epoch>` under the system's temporary directory by
`std::fs::create_dir`, which fails where the name exists, and `tmp` inside it; the name is made absolute
against the runner's directory, since the children run in the scratch directory. Where either call fails, the run
prints `formal: scratch directory <path>: <the system's error>` on standard error and ends with status 2, with no
second name and no lane. Both `quint` commands of the lane, the probe and the check, run with that directory as
their working directory, `PWD` naming it and `TMPDIR` set to its `tmp`, so `_apalache-out`, the translation and
the checker's own files stand in it. The run removes that path when its last lane has ended, and on a panic's
unwinding; a process that a signal ends leaves the directory, and no later run takes its name.

**The probes.** After rule 2 (a pin line for `quint` and one for `apalache`), in this order, and no command of
the lane starts where one fails:

- `quint --version` starts, ends with status 0, and the first whitespace field of its first line, behind a
  leading word `quint` where one stands, is the pinned version, so `0.35.0-rc`, `v0.35.0` and `0.36.0 (0.35.0)`
  fail against `0.35.0` as the Kani probe's lines do. Else `UNRUN quint absent`, or `UNRUN quint <the first
  line>, pinned <version>`. On this worker the line is `0.35.0`. This is the issue's whole-token rule read
  strictly: the pinned version is a whole field of the line, and the field that names the version.
- The file `apalache-dist-<version>/apalache/bin/apalache-mc` stands in the Quint home: the directory
  `QUINT_HOME` names or, where it is unset, `.quint` under the home directory, which is where the pinned Quint
  keeps the distributions it uses. Else `UNRUN apalache absent`. The runner makes that path absolute and passes
  it to both `quint` commands as `QUINT_HOME`, so the probe and the check read one home.
- `ss -ltn` on the host shows no listener on port 8822 at a wildcard address (`*`, `0.0.0.0` or `[::]`). Such a
  listener reaches every interface of the host, which the policy forbids, and it marks a `quint verify` started
  outside a namespace. Else `UNRUN a listener on <address>`, and `UNRUN ss absent` where `ss` does not start or
  ends nonzero.

**The reader.** A pure function of the pinned count, the exit status and standard output; `<status>` is the
exit status, or `none` where the command did not start or a signal ended it. Both streams are first decoded as
UTF-8 with no byte 0, as for the Kani lanes. The first rule that holds decides:

1. Exit status 1 and a line that starts `[violation] Found an issue`: `FAIL violation of q_inv`.
2. The command did not start, another status than 0, no whole line `Model checking completed. No error has been
   found.`, or not exactly one whole line `<g> states generated, <n> distinct states found, 0 states left on
   queue.` with both counts in decimal, no sign and no leading zero: `UNRUN no complete run, exit <status>`.
3. `<n>` is not the pinned count: `FAIL states <n>, pinned <d>`.
4. Otherwise `pass`.

Behind a `pass` or a `FAIL`, the check's own line `# APALACHE version: <version> | ...`, which the server that
the invocation started prints on standard output, must name the `apalache` pin: else `UNRUN apalache <the line>,
pinned <version>`, or `UNRUN apalache: no version line in the check's output`. So the run names the Apalache that
translated the model, as the Kani lanes' runs name their tools. TLC is the one inside that distribution's jar, so
its version follows the Apalache pin; Java is neither pinned nor probed, and a host's Java 21 is a fact of the
host ("Tool pins and what a worker needs"). Every `quint` command runs with `FORCE_COLOR=0`, so Quint writes its
`[violation]` line with no colour code ahead of it.

A lane that ran its command and did not pass replays the run's standard output, then its standard error, on
standard error behind its line. On this worker, under Quint 0.35.0, Apalache 0.63.0 and Java 21, the checker's
two lines and Quint's own `[violation]` line stand on standard output in the forms above, and standard error
holds the server's start-up warnings alone; the transcript of a pass held 4,529 bytes of standard output and 898
of standard error, and that of the red run of `model-i2`'s mutant 14,371 and 928.

**What a host needs,** beside "Tool pins and what a worker needs": Quint 0.35.0 on the `PATH` with node, Java
21, the Apalache 0.63.0 distribution in the Quint home, `unshare` with user namespaces open to the runner's
user, `ip` and `ss`. A host without one of them gets an `UNRUN` line for the lane and status 2 where no lane
failed.

**The result.** A pass is evidence of decision 7's check as "The model is checked by TLC on one finite
instance" states it: `exhaustive-within-bounds` on the stated instance, under decision 8's assumption, with its
distinct-state count and the three sheets' limits, and no result carries the label `proved`. The lane's line
shows that one complete search of the pinned Apalache's translation ended with the pinned count and no
violation of the three invariants. It does not read the depth, which can differ between runs. The model's
directed runs, witnesses and wrong variants stand outside it, and a ticket that changes the model runs them as
"The receipt row, four more witnesses and whole stored states in the model's directed runs" states.

This entry changes two sentences of earlier entries, which otherwise stand: of "No JSON or YAML reader enters
the script crate", the row ids that no lane lists are now `model-code-link` alone; of "One runner, `cargo
xtask formal`", the table holds four lanes, the fourth of the tool `quint-tlc`.
