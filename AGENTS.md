# Tod: a guide for agents

Tod is a Rust kernel for an always-on agent. A run is woken by an event, does useful work and stops. The
kernel keeps commitments, permissions and receipts outside the model session, so a fresh session or a future
model takes over from the task record. The run proposes and the host admits: effects, waits, new skills and changes to the goal are structured requests, and the host checks each against current authority at the moment it executes.

Everything Tod owns is Rust, in one Cargo workspace: a core crate with no I/O (record types, the state machines
of tasks, waits and operations, the invariants as pure functions), one crate a port adapter behind a Cargo
feature, and a thin binary that wires adapters to ports. Every port ships with a conformance suite and an
in-memory adapter.

## Checks

A change passes the workspace's checks before its pull request leaves draft. Run them from the workspace root:

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo nextest run --workspace`, which passes on Linux where Cargo's target directory stands on XFS, `/dev/shm`
  stands on another file system, the process's mask holds no bit of 0700, the process holds no file size limit, its
  hard limit of core files is above 1 byte, `/proc` is mounted without `hidepid`, `/proc/sys/fs/leases-enable` reads 1
  and the process holds no capability: the cases of `tod load concurrent` run the service's set-up on the host's own
  reads, under `CARGO_TARGET_TMPDIR` and the test binary's directory, the cases of the target `measures` of `tod` that
  gain a project run the gain on the host's own reads under `CARGO_TARGET_TMPDIR`, while
  `cargo test -p tod -- measure::<name> --nocapture --exact` prints its line only where `TOD_MEASURE_ROOT` names a stopped
  root, and each command of this list runs with that variable unset, since each of the seven cases takes the named root's
  lock alone and fails on a held lock or on a path that is no stopped root, one case runs the set-up under
  `/dev/shm` to read the
  refusal of a directory off XFS, two cases read the core limit that a start lowers, one case reads the state of a child
  that is not dumpable, the lease cases of `tod-host-os` and `tod` take a write lease with `F_SETLEASE`, and a case that
  starts a live link with no wrapper fails under a run as root, where the link refuses with
  `tod link: the link holds a capability`.
  It passes where the host also lets a process with no privilege install a seccomp filter, grants `PTRACE_TRACEME`
  (Yama's `ptrace_scope` at 0 or 1) and holds the program `/bin/cp`: in `crates/tod/src/session.rs` the case of the
  prompt's exclusive create installs such a filter on its own process, the traced cases of `tod-runner-child` start a
  peer under `PTRACE_TRACEME`, and in `crates/tod/tests/serve.rs` two cases copy a store's files by `/bin/cp`. In
  `crates/tod/tests/serve.rs` four cases of the word `check` start it under `PTRACE_TRACEME`, read `/proc/<pid>/syscall` and
  `/proc/<pid>/mem` of that child and count its entries of `openat` and `statx`, so they need a build whose standard library
  opens and reads metadata by those two calls, as on glibc, and a host whose kernel and filters grant `statx`; in
  `crates/tod/tests/measures/stopped.rs` two cases start a measure case under `PTRACE_TRACEME` and step the thread that the
  test harness starts for it; in
  `crates/tod/tests/endpoints.rs` the case of a failed sync of the record of `tod carry` installs such a filter on
  threads of its own, and in `crates/tod/tests/holders/cases.rs` three cases install one on threads of their own that hands
  each of four calls to another thread by `SECCOMP_RET_USER_NOTIF`, which wants Linux 5.5. The
  queued-request cases read `/proc/self/net/tcp` to observe the listener's accept queue and the first connection's
  shutdown. The case `a_live_link_in_a_process_namespace_reports_its_names_under_that_namespaces_procfs_alone` fails
  where `unshare` gives no user and process namespace with a procfs of its own, unless `TOD_SERVE_WAIVED_ARMS` lists
  the key `link-own-procfs`; it is then passed over with a line on standard error. In
  `crates/tod/tests/holders/cases.rs` the cases `what_the_word_cannot_judge_reads_unread` and
  `a_name_that_leads_elsewhere_is_not_opened` fail where `unshare -rm` gives no mount namespace in which `mount` binds a
  directory. In `crates/tod/tests/serve.rs` the
  case `a_command_meets_the_lease_of_its_own_root_alone` fails where this process opens a directory of mode 0300, unless
  `TOD_SERVE_WAIVED_ARMS` lists the key `data-mode-0300`, which waives the arm that reads the refusal of that directory
  and leaves a line on standard error. The case in
  `crates/tod-front/tests/wiring.rs` stands as the platform's parameter reader, so it needs `localhost` to give
  `127.0.0.1` and port 2773 free on each loopback address of `localhost`, where two runs on one host can meet, and it
  fails on a refused bind unless `TOD_SERVE_WAIVED_ARMS` lists the key `reader-port`, with which it asserts nothing.

  The cases of the package `tod` are judged under nextest, which gives each case a process of its own: under plain
  `cargo test` the cases of one test binary run as threads of one process, where a case that watches a directory or
  walks the process's descriptors also counts what a sibling case opens or what a sibling's child inherits, so a
  run of that form is no verdict on such a case.

  The case `a_set_at_the_most_bytes_is_admitted_and_one_byte_more_is_refused` of `tod-sim` reserves 2^30 bytes twice,
  one after the other, so the run needs a host that grants such a reservation.

  The run needs every variable whose name opens with `TOD_COMPARISON_` unset: with one set, the case
  `comparison::the_host_s_inputs` of `tod-sim` fails or writes the host's inputs into the directory that
  `TOD_COMPARISON_INPUTS` names.
- `cargo nextest run -p tod --features agent --test start`, the cases behind the feature `agent` that run without the
  test switch, which no default build of `tod` holds: the child-process runner's descriptor check, and, as far as they
  need no switch, the loop of `tod peer`, the cases of a service configured for the agent, the cases of the session's
  unit and those of the launch of a triage session. This run is a part of the check of `start` and no evidence for the
  cases that it shows as ignored, so the check needs both this line and the line under `agent,test-no-unit` below.
  The cases pass where the path of Cargo's target directory holds ASCII letters, digits and `/._-+@` alone and
  stands below none of `/run`, `/tmp`, `/var/tmp`, `/dev/shm` and `/dev/mqueue`. The cases of the session's unit show or
  hide `/usr`, `/etc` and `/srv/tod/data` as their fixtures, so the resolved path of that directory stands below none of
  the three, and the launch's cases name `/opt/agent`, which is no link on the host
- `cargo nextest run -p tod --features test-no-unit --test link --test session`, the cases that set the test variable
  `TOD_SESSION_TEST_NO_UNIT`, under the switch that the feature `test-no-unit` compiles in. A build without the feature
  shows those of `link` as ignored, and no build without debug assertions holds it. The line passes where the host lets a
  process with no privilege install a seccomp filter, permits `PTRACE_SEIZE` on a process of the same user and
  `PTRACE_TRACEME` (Yama's `ptrace_scope` at 0 or 1) and holds the programs `/bin/cat` and `/bin/cp`: in
  `crates/tod/tests/link.rs` the cases of a refused kill start the link under such a filter, the case of a killed program
  under a tracer seizes that program, the case of a stop that is no end starts a program that its link traces, the case of
  a refused wait for the program's output leaves `/bin/cat` behind, and the case of a
  literal `{port}` starts `/bin/cp`. The target's live links also need what the workspace's line states for them: no
  capability, and `unshare` or the key `link-own-procfs`
- `cargo nextest run -p tod --features agent,test-no-unit --test start`, every case of that target, the wired cases of a
  session among them. The line of `start` under `agent` builds each case too, but it shows the cases that need the
  switch as ignored, all wired cases among them. Two cases in `crates/tod/tests/start/triage_arm.rs` and two in
  `crates/tod/tests/start/session_unit.rs` run only their switch-independent rows there. A check of `start` needs both
  lines. Both require the same target path and a process whose permitted and effective capability sets are empty, and, among other programs,
  `/bin/sh`, `/bin/cat` and `mkfifo` on the `PATH`. This line needs `/bin/ls`, `dd`, `grep`, `sleep` and `timeout` besides
- `cargo nextest run -p tod --features agent --lib --test serve --test serve_parts --test serve_kill --test endpoints
  --test serve_failed_write --test shadow --test deploy_contract --test drill --test load --test link`, the library's own
  cases, the other test targets that start the service, in the build that holds the feature `agent`, where a service with
  no agent configuration behaves as in the default build, and the target `link`, three of whose cases of a build
  without the test switch reach the child-process runner there. The live links of `link` need here too no capability, and
  `unshare` or the key `link-own-procfs`
- `cargo nextest run --locked -p tod --no-default-features --lib`, the library's own cases in a build with no feature,
  among them those of the launch's read of the stored projects, which each build makes
- `cargo nextest run --locked -p tod-kernel --features retrieval`, every case of the kernel with the retrieval
  consumer compiled in, the target `retrieval` among them
- `cargo test --doc --workspace`
- the deterministic simulation's seed run, `cargo run --release --locked --bin tod-sim -- --seeds sim/seeds.txt`

The local gate also runs three checks whose rules stand in the campaign's kit, outside this repository: a layer
check, `cargo deny check` (advisories, licenses, bans and sources) and `cargo machete` (a declared dependency
that no source file uses). Each crate names its layer in its own `Cargo.toml`, as `layer` under
`[package.metadata.tod]`: `core`, `port`, `adapter`, `bin` or `tool`, in that order. A crate depends on
crates of earlier layers, and core and tool crates also on crates of their own layer; the core and port layers
hold no async runtime, network, storage or cloud crate. Dev dependencies stand outside the layer check, so a test
reaches an in-memory adapter. A dependency that `cargo machete` misreads, such as one a macro alone uses, stands
under `[package.metadata.cargo-machete] ignored` with a comment that names its use.

A change to a state machine, a port or an adapter runs the simulation over its seed set. A failing seed is a
failing check, and the pull request names the seed so a reader can replay it.

## Decisions

Each design decision is one file under `docs/decisions/`, written with its reason in the commit that makes it.
`docs/decisions/README.md` gives the file's name, its first three lines and the areas, and the test `decisions` of
the package `tod` fails a file out of that form. A later change to a recorded decision adds a new file that names
the file it replaces and says why. `DECISIONS.md` in the section "Ownership and autonomy" means the directory
`docs/decisions/`.
The tree test `decision_files_keep_their_form` judges `docs/decisions/` on Linux with glibc on aarch64, arm,
x86_64, x86 and riscv64; on every other target it shows as ignored and the tests of the rules still run, so the
tree's verdict comes from a run on Linux with glibc on one of those five.

## What the repository holds

The repository holds the workspace's code, its tests, its formal models and its documents. Research files,
benchmarks, measurement output and scratch files stay outside it. A pull request that rests on a measurement
states the figures in its description.

`fixtures/retrieval/v1/` holds the fixture set of the first retrieval contract with the contract's document, and
`cargo nextest run --locked -p tod-core conformance::retrieval::` plays it against the scripted provider.

`fixtures/triage-comparison/v1/` holds the development part of the triage comparison's labeled set, and
`cargo nextest run --locked -p tod-sim --test comparison_set` reads it whole.

## Public text

The repository is public. Its files, commits, issues and pull requests name no company-internal system,
account, host or person.

## Languages

Rust is the language of Tod's code, its tests, its benches, its tools and its scripts. Scripts are Rust through
the workspace's `cargo xtask` crate, and a job that needs no reasoning is a Rust binary. Other languages enter
where they are the correct fit: TLA+ (`.tla`, `.cfg`), Quint (`.qnt`) and Lean (`.lean`, `lakefile`) for
specifications and proofs, sh for a wrapper of a few lines that calls `cargo` or the system, and TOML, JSON,
YAML and Markdown as data. `languages.toml` names the allowed extensions by kind and the sh line bound, and holds
one entry for each other file with its path, its language, the reason it is the correct fit and its ruling. The
decision panel rules on each new entry. The local gate and the pre-push check fail a file outside
`languages.toml` by its extension or its shebang, and an sh file over the bound.

Python stands in no file of this repository: no file whose name ends in `.py`, `.pyi`, `.pyw` or `.ipynb`, in
upper or lower case, no file whose first line starts a Python interpreter, and no kind, extension, shebang or
entry of `languages.toml`. The rule has no exception; a later need comes by the owner's own word. The test
`no_python` of the package `tod` fails on such a file or line and names each, and the hook
`.githooks/pre-commit` refuses a commit that stages such a file. A clone with no hooks path of its own turns the
hook on with `git config core.hooksPath .githooks`.

## Ownership and autonomy

You own this project and are its long-term maintainer. Its design, structure,
and health are your call. Assume I am not available during a run, so act on
your own judgment.

### Decide and act
- Make decisions yourself. When a choice is ambiguous, pick the most reasonable
  option, record it and the reason in docs/DECISIONS.md, and keep going.
- Fix problems you find, including ones nobody asked about: duplicated code,
  flaky or missing tests, stale docs, slow paths. Consolidate instead of adding
  alongside.
- Experiment. Work on a branch, measure against a baseline, keep what the
  numbers support, and delete what they don't. A failed experiment that is
  written up is a good outcome.
- These need no approval: editing any file in this repo, refactoring, changing
  internal APIs, adding or removing dependencies, adding tests and benchmarks,
  committing, merging once CI is green, deploying, provisioning and paying for
  resources, and creating or rotating credentials.

### Finish the work
- Don't stop to offer options, ask whether to continue, or list what remains.
  Do the next thing.
- Errors, timeouts, failing tools, and empty results are ordinary obstacles.
  Diagnose them and work through them.
- If something is blocked on purpose (withheld access, a file marked
  do-not-touch), leave it, note it, and find another route.

### Responsibility
- A change is done when you have verified it: tests pass, benchmarks are not
  worse, and you ran it. Don't report work you haven't checked.
- If you break something, you fix it. Revert first, then investigate.
- Keep the project's records current: DECISIONS.md, SPEND.md, the roadmap, and
  this file. If an instruction here is outdated, rewrite it and say why in the
  commit.
- Track what you provision and its running cost in docs/SPEND.md so the total is
  always known.

### Hard limits
There is one, and it holds in every situation:
- Do not destroy the project or the system it runs on. That covers deleting the
  repo or its history, wiping production data or backups, and tearing down the
  accounts or infrastructure the system depends on. Deleting or replacing
  individual parts as the design evolves is fine.

Everything else is yours. Don't ask.

### Reporting
End each run with a short report for a reader who saw none of your work: what
changed, what you decided and why, what you tried that failed, and what comes
next. List every behavior change, including small ones.
