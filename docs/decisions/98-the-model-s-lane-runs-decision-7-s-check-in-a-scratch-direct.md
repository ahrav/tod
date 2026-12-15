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
its ticket writes a request to the lead. One test holds the pinned count to the checker's line in that entry.

**The command.** Decision 7's `quint verify <model> --main main --backend tlc --apalache-version <version>
--invariants i2 i3 i6`, with `<model>` the path of `quint/tod_kernel.qnt` written whole from the root (two
directories above the script crate's manifest directory, fixed at build time) and `<version>` the `apalache`
pin. One test holds the command's argument vector, its invariant names to the `i2 i3 i6` that the lane's bounds
text names and to its rows. It starts as `unshare --user --map-root-user --net --mount -- sh -c 'ip link set lo
up && mount -t tmpfs -o mode=0700 tmpfs tmp && exec "$@"' sh <quint> verify ...`, inside new user, network and
mount namespaces: the network's one interface is the loopback, and the scratch directory's `tmp` is a private
tmpfs that the host never sees and that ends with the namespace. `<quint>` is the file the runner resolved for
the probe. The Apalache server that `quint verify` starts
listens on every address of that namespace at port 8822, and there every address is the loopback, as the
campaign's security policy on listeners asks (the lead's ruling for this ticket). Quint's default endpoint
`localhost:8822` names the namespace's own loopback, so the translation comes from the 0.63.0 server that the
same invocation starts, and no other server on the host answers it. One `quint verify` runs at a time on a
host: the runner holds no lock, so that stays a rule of the host's use. `P-RUN-ROOT`'s rule binds the Kani
lanes alone, since no Quint command reads the prover's scoping table and the model's lane runs no `cargo`.

The check's environment is the runner's with these changes, which the stand-ins of the runner's tests log:
`OUT_DIR`, which Apalache 0.63.0 reads as its output directory, names `tmp/out` in the scratch directory, and
`RUN_DIR` is removed, so the server's files go to the tmpfs; `TMPDIR` names `tmp`, so Quint's TLC directory,
TLC's state queue and the launcher's temporary directory go there too; `CONFIG_FILE` names the scratch directory's
`.apalache.json`, which holds `{}`, so the server reads that empty configuration and its lookup of
`.apalache.json` from its working directory upward ends in the scratch directory; `APALACHE_JAR` names
`apalache-dist-<version>/apalache/lib/apalache.jar` in the Quint home, the jar that Quint hands to TLC, so the
translation and the search run from one jar; and `grpc_proxy`, `https_proxy`, `http_proxy`, `HTTPS_PROXY` and
`HTTP_PROXY` are removed, so Quint's connection to the server on the loopback goes through no proxy. The JVM
option variables (`JVM_ARGS`, `JAVA_TOOL_OPTIONS` and the like) stay as the host sets them; they are the host's
sizing. These settings bind where the tools write and what they read for their configuration; the mount
namespace is no filesystem sandbox, and a tool that writes outside `tmp` writes on the host.

**The scratch directory.** A run whose lanes include `model` makes, before its first lane, one directory
`tod-formal-<process id>-<nanoseconds since the epoch>` under the system's temporary directory with mode 0700
by `std::fs::DirBuilder`, which fails where the name exists, and then `tmp` inside it with mode 0700 and the
empty configuration, and records each of the three it made; the name is made absolute against the runner's
directory. The runner keeps the
directory's path with every link resolved, so the children's working directory, `PWD` and `TMPDIR` name one
physical directory. A path that holds a space, a tab or a line feed is refused, since the Apalache launcher
expands its temporary directory unquoted. Where any step fails, the run prints `formal: scratch directory
<path>: <the system's error>` on standard error, with the path the runner asked for, and ends with status 2,
with no second name and no lane. Both `quint` commands of the lane, the probe and the check, run with that
directory as their working directory, `PWD` naming it and `TMPDIR` set to its `tmp`, and the check writes its
output, the translation and its own files in its private `tmp`. When the last lane has ended, and on a panic's
unwinding, the run removes what it made by name, in reverse order, with `remove_file` and `remove_dir`, where
the path still names a directory with the device and inode the run made; it walks no tree and removes nothing
recursively, so it enters no mount and no entry below the directory. A directory that holds an entry the run
did not make stays with that entry, another entry at the path stays, and either, or a failed removal, prints
one line `formal: scratch directory <path>: <cause>` on standard error and leaves the status as the lanes give
it. On this worker `quint --version` writes nothing in the scratch directory and the check writes only
under its private `tmp`, so a run leaves no `tod-formal-` directory; the same check with `tmp` on disk left
28 KiB there, Apalache's `server` output and the launcher's temporary directory. The mode keeps other
accounts out of the directory; the identity check leaves a directory that another process put at the path,
and neither binds a process of the runner's own account, which can change the run's files in any case. A
process that a signal ends leaves the directory, and no later run takes its name.

**The probes.** After the pin rule (rule 2 of "One runner, `cargo xtask formal`": a pin line for each of the
lane's tools), the lane's tools must be `quint` and then `apalache`, else `UNRUN no probe for the lane's
tools`, and the `apalache` pin must be dot-separated decimal fields, else `UNRUN apalache pin <pin> is no
version`, since it names a directory of the Quint home and an argument of the check. Then, in this order, and
no command of the lane starts where one fails:

- `quint --version` starts, ends with status 0, and the first whitespace field of its first line, behind a
  leading word `quint` where one stands, is the pinned version, so `0.35.0-rc`, `v0.35.0` and `0.36.0 (0.35.0)`
  fail against `0.35.0` as the Kani probe's lines do. Else `UNRUN quint absent`, where `quint` is no executable
  file on the `PATH`, the probe does not start, ends nonzero or prints no line, or `UNRUN quint <the first
  line>, pinned <version>`. On this worker the line is `0.35.0`. This is the issue's whole-token rule read
  strictly: the pinned version is a whole field of the line, and the field that names the version. The runner
  resolves `quint` once, as the first executable file of that name in the `PATH`'s directories with every link
  resolved against the runner's directory, and both commands start that file; node and the package's files
  are found by that file as Quint finds them.
- The file `apalache-dist-<version>/apalache/bin/apalache-mc` stands in the Quint home: the directory
  `QUINT_HOME` names, an empty value naming the runner's directory as Quint reads it, or, where it is unset,
  `.quint` under the account's home directory (`HOME`, else the account's entry), which is where the pinned
  Quint keeps the distributions it uses. Else `UNRUN apalache absent`. The runner resolves that home once, when
  it makes the scratch directory, absolute against its own directory and with its links resolved where it
  exists, and passes it to both `quint` commands as `QUINT_HOME`, so the probe and the check read one home.
- `ss -ltn` on the host starts, ends with status 0 and prints text, its first line the `State` header, and no
  row shows a listener on port 8822 at a wildcard address: the local endpoints `*:8822`, `0.0.0.0:8822`,
  `[::]:8822` and `:::8822`, each also with an interface scope such as `*%eth0:8822`. This is a host admission
  check: such a listener, whatever process holds it, reaches every interface of the host, which the policy
  forbids, and the lane does not start a checker beside it. The read sees the host's namespace alone, so it
  does not observe the server of the lane's own check. Else `UNRUN a listener on <the endpoint>`, with the
  endpoint and its port as `ss` printed them; `UNRUN ss absent` where `ss` does not start or ends nonzero; the
  probe stream's own cause where its output is no text; `UNRUN ss: no listener table` where the first line is
  not the header; and `UNRUN ss: a row with no local address` for a row of fewer than four fields.
- The model is a regular file at `quint/tod_kernel.qnt` below the root, reached with no link (its path with
  every link resolved is the resolved root's), read as text, and no line, its indentation removed, opens with
  `import ` or `export ` and holds ` from "`, the form that brings in another file. Else `UNRUN model
  quint/tod_kernel.qnt: no regular text file below the root`, which a FIFO also gets without being opened, or
  `UNRUN model quint/tod_kernel.qnt: a file import`. The read is of the path before the check starts, under the
  rule that the checkout stays unchanged while the runner runs ("Run the prover in the checkout that built the
  runner").

**The reader.** A pure function of the pinned count, the exit status and standard output; `<status>` is the
exit status, or `none` where the command did not start or a signal ended it. Both streams are first decoded as
UTF-8 with no byte 0, as for the Kani lanes, by one function that both lanes call. The first rule that holds
decides:

1. Exit status 1 and a line that starts `[violation] Found an issue`: `FAIL violation of q_inv`.
2. The command did not start, another status than 0, no whole line `Model checking completed. No error has been
   found.`, or not exactly one final census line, a line that holds ` states generated, ` and ends ` states
   left on queue.`, in the form `<g> states generated, <n> distinct states found, 0 states left on queue.` with
   both counts in decimal, no sign and no leading zero, and `<n>` at most `<g>`: `UNRUN no complete run, exit
   <status>`. TLC's progress lines read `states generated (`, so they are no census line.
3. `<n>` is not the pinned count: `FAIL states <n>, pinned <d>`.
4. Otherwise `pass`.

Behind a `pass` or a `FAIL`, every line `# APALACHE version: <version> | ...` of the check's standard output,
which the server that the invocation started prints, must name the `apalache` pin, and at least one must
stand: else `UNRUN apalache <the first line off the pin>, pinned <version>`, or `UNRUN apalache: no version line
in the check's output`. So the run names the Apalache that translated the model, as the Kani lanes' runs name
their tools. A banner shows what the check reported and is no checksum of the jar. TLC is the one inside that
distribution's jar, so its version follows the Apalache pin; Java is neither pinned nor probed. Every `quint`
command runs with `FORCE_COLOR=0`, so Quint writes its `[violation]` line with no colour code ahead of it.

A lane that ran its command and did not pass replays the run's standard output, then its standard error, on
standard error behind its line. On this worker, under Quint 0.35.0, Apalache 0.63.0 and Java 21, the checker's
two lines and Quint's own `[violation]` line stand on standard output in the forms above, and standard error
holds the server's start-up warnings alone; the transcript of a pass held 4,529 bytes of standard output and 898
of standard error, and that of the red run of `model-i2`'s mutant 14,371 and 928.

**What a host needs,** beside "Tool pins and what a worker needs": Quint 0.35.0 on the `PATH` with node, Java
21, the Apalache 0.63.0 distribution in the Quint home, `unshare` with user namespaces open to the runner's
user, `ip`, `mount` with tmpfs open to a user namespace, and `ss`. A host without Quint, the distribution,
`unshare`, `ip`, `mount` or `ss` gets an `UNRUN` line for
the lane and status 2 where no lane failed, and so does a host without a Java that runs the checker, through
rule 2. The runner reads no Java version: Java 21 is the setup the pinned results were made on, a fact of the
host and of the evidence. `unshare`, `ip` and `mount` are found through the `PATH` from the scratch directory, so
their `PATH` entries are absolute directories; `ss` is found from the runner's directory. The check runs two JVMs at once: the Apalache server, whose
launcher sets a maximum heap of 4096 MiB unless `JVM_ARGS` names one, and TLC, which Quint 0.35.0 starts with
`-Xmx8G`; TLC keeps its state queue in its metadata directory under `tmp`, the check's tmpfs, so the search's
spilled queue takes the host's memory, up to the tmpfs's default bound of half the memory.

**What no check of the lane observes.** The runner sets no time limit (decision 10), so a hung tool holds its
caller. A Quint that a signal ends before it stops its Apalache server leaves the server holding the run's
output pipes, and the runner waits until that server ends; the lead's list holds a time limit and an output cap
(the answer to request `98-output-cap`), and a process-namespace cure, which changes how a signal reaches the
checker, waits with them.

**The result.** A pass is evidence of decision 7's check as "The model is checked by TLC on one finite
instance" states it: `exhaustive-within-bounds` on the stated instance, under decision 8's assumption, with its
distinct-state count and the three sheets' limits, and no result carries the label `proved`. The lane's line
shows that one complete search of the pinned Apalache's translation ended with the pinned count and no
violation of the three invariants. It does not read the depth, which can differ between runs. The model's
directed runs, witnesses and wrong variants stand outside it, and a ticket that changes the model runs them as
"The receipt row, four more witnesses and whole stored states in the model's directed runs" states. One test
holds each model row's statement text once in the model as a window of trimmed lines, and its mutant's target
once, as a text check; it shows neither that the text is live nor that a variant is red.

**What this entry changes in the entries of ticket 97.** Their rules for the runner, the verdict's order, the
stream decoding, the status and the launcher hold for both tools. These of their sentences now describe the
Kani lanes alone: the pinned tools `kani` and `cbmc`, the probe `cargo kani --version` at the root and its
reading, the cover count and the harness of a lane, the lines and rules of the Kani reader, and `P-RUN-ROOT`.
The model's lane has the tools, probes, count and reader above. Of "No JSON or YAML reader enters the script
crate", the row ids that no lane lists are now `model-code-link` alone; of "One runner, `cargo xtask formal`",
the table holds four lanes, the fourth of the tool `quint-tlc`, a full pass prints four lines, and a scratch
directory that cannot be made ends the run with status 2.
