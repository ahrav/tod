# The sentences that the word serve ends
Area: Service

The binary target requires `intake-spool`, `host-os`, `destination-file`, `listener-https` and `reference-reader`: the
features of the burst driver, of the service's set-up and host, and of the listener and the reader that the word `serve`
starts. `listener-https` already turns `reference-reader` on, so the feature set of a build of the binary stays as it was.

These landed passages turn false with the word `serve`. Each is quoted and ends here, and the landed files keep their bytes.

- `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`: "the binary opens no listener". The command `serve`
  opens one, on loopback or a private address, behind the gate of `217-the-repository-holds-a-listener.md`.
- `220-the-sentences-of-decision-71-that-the-command-load-ends.md`: "whose clause "the binary opens no listener" still
  holds" and "and the binary opens no listener", for the same reason. Its sentence "the binary target requires
  `intake-spool`, `host-os` and `destination-file`, the features of the burst driver and of the service's set-up", to which
  `381-a-command-on-a-held-root-goes-through-the-named-front.md` added `listener-https`, reads as the first paragraph above.
- `217-the-repository-holds-a-listener.md`: "The binary holds no word that starts the entry, so the sentence of
  `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md` that the binary opens no listener stands until the
  change that gives the binary the word `serve`." This is that change.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "The binary holds no word for the entry. `main` parses
  the four operator commands as before, and the built binary answers `serve --mode shadow ...` with status 2 and its
  existing usage line, which one more line of `usage_errors_print_nothing` and of `every_other_line_is_usage` holds." The
  built binary starts the service for that line, and both guards left. The service stays library code of the package, and
  `main` calls `serve::start`, which parses the words once and runs the body that the entry also runs behind its own parse.
- `216-how-each-part-of-72-s-blocking-condition-is-met.md`, "the word `serve` enters with PR8 of issue #209", and
  `220-load-concurrent-is-the-binary-s-first-command-that-steps-a-w.md`, "the word `serve` still enters there". It has
  entered. That file's conditions hold for it: `serve` steps its worker through `Stepper::step` alone.
- `220-the-command-load-its-words-its-statuses-and-its-line.md`: "Every other refused line ends at status 2 with the
  existing usage line, the deployment's line of `serve` among them." The same words stand in
  `221-the-command-drill-its-words-its-statuses-and-its-line.md` as "each such refused line reads the existing usage line,
  the deployment's line of `serve` among them". A line whose first word is `serve` goes to `serve::start`, and a refused one
  reads the usage line of `serve`.
- `222-the-sentences-of-the-drill-decisions-that-kill-after-accept.md`: "every line whose first word is none of `load`,
  `drill` and `drill-holder` goes to `cli::parse`", which `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`
  narrowed to "`cli::line` answers the first word `version` itself and routes a line to one of five arms". This ticket adds
  the variant `Serve` with its arm, beside `replace-spool` of issue 491. The section on the take of the default branch gives
  the command of the count.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "The binary takes `tod status <root>`, `tod pause <root>`,
  `tod resume <root>` and `tod cancel <root> <task id>`" gains the word `serve`, as `load`, `drill` and `version` joined.
- `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`: "`main` reads the three names from the environment
  from PR8 on; at this head the entry takes them as `tod::serve::References` from its caller." `main` reads them, and
  `serve::start` hands them to the body that the entry also runs. The same file says of the deadline of 5 seconds "which
  `main` passes from PR8 on" and of the
  client's path "which PR8's `main` passes". `Host::system` sets the first and `serve::start` passes the second.
- `220-a-load-s-directory-under-tmpdir-or-var-tmp.md`: "`main` reads one name from the environment, `TMPDIR`", which
  `381-a-command-on-a-held-root-goes-through-the-named-front.md` narrowed to "`main` reads four names". This ticket
  adds three names that `main` reads, for `serve` alone: `TOD_TLS_KEY`, `TOD_TLS_CERT` and `TOD_FRONT_CERT`. The latter file's
  "the closed list holds four reads in `src/main.rs`" gains a read of each. The names that `main` reads are the answer of
  `grep -oE 'env::var_os\("[A-Z_]+"\)' crates/tod/src/main.rs`.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`: "or `root` for the four places ahead of the first
  health file". The core dumps that cannot be ended are a fifth and the stop signals that cannot be set up a sixth.
  "Two functions print" gains `serve::start`, which prints both lines through `serve::said`.
- `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md`: "Ahead of the listener's start the process has one
  thread". A process that `main` starts has two: the second waits for the byte of a stop signal and opens nothing. Such a
  process also holds the two ends of that pipe, so a start under a limit of open files meets the limit two descriptors
  earlier than the entry alone does. The shadow case's closed list of descriptors holds what the wiring builds. These two
  stand beside it, and `the_host_s_own_values_open_the_two_ends_of_one_pipe_and_no_other_descriptor` holds that
  `Host::system` leaves no third open.
- `221-the-command-drill-its-words-its-statuses-and-its-line.md`: "`main` converts the one `Exit` of each arm once", as
  `220-the-sentences-of-decision-71-that-the-command-load-ends.md` has it "of either arm". The arm of `serve` has no
  `Exit`: `main` ends with the status that `serve::start` answers.
- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`: "so a test host on another file system runs every
  case of the service". Five cases of `crates/tod/tests/deploy_contract.rs` read the host's own file system: the three that
  send a stop signal, the one of a read that stands at its deadline and the one of the built binary's start. They need
  `CARGO_TARGET_TMPDIR` on XFS, as the cases of `load` do.
- `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`: "None of them reaches a file" holds for what the
  service writes, and for a core file of the service's process, which `serve::start` rules out. For a dump of the platform's
  client it holds where the start finds a hard core limit of 1 byte or more and `core_pattern` names a file or a program, as
  `223-the-binary-takes-the-word-serve.md` states.

## The sentences that came with the take of the default branch

The merge `e10b81d8` of 24 December joined this ticket with the landed entries of issues 472, 489 and 491. They state the loop
and the binary ahead of the word `serve`. On the merged tree `run` of `crates/tod/src/serve/run.rs` reads a stop at the top of
each pass.

`489-the-pending-scan-lists-its-pages-with-no-body-and-reads-on-p.md`:

- "**A stop is not read while the loop claims with no idle step.**" The loop reads it at the top of the next pass, behind a
  claiming pass too.
- "Read from the code: `run` of `crates/tod/src/serve/run.rs` returns for a stop only where its wait answers one, and it waits
  only behind an idle step that is not mid-way." `run` returns 0 where `stop_asked` reads true at the top of a pass. The clause
  on where it waits holds.
- "On the default branch and on this head no host under `crates/tod/src` answers a stop from that wait." The wait of
  `Host::system` still answers none. That host hands its stop to the loop through `stop_asked`, and the signal's wake ends the
  wait.
- "The binary holds no word for the service yet, by `216-the-service-s-entry-is-library-code-of-the-package-tod.md`, and it ends
  by its process's death. So no landed stop is delayed." The binary holds the word `serve`, and SIGTERM and SIGINT end the
  service at status 0. Such a stop waits for the pass in hand and for the rest of the bound that
  `223-a-stop-signal-ends-the-service-at-the-top-of-its-next-pass.md` gives.
- "It does not bring back the loop's idle waits in that state: beside 4,000 refused tasks the loop takes 0 to 2 idle passes in
  each 30 s and beside 6,000 none for 240 s, so a stop laid there is still read late." The last clause ends: by the code, a stop
  laid there is read at the top of the next pass.
- "Now a stop there meets a lap of three passes, each longer than one of that form." It meets the rest of one pass.
- "The fifth lists two, ends `Idle` and reads not mid-way, where the service's loop takes its idle wait and reads a stop." The
  loop takes its idle wait there, and it reads a stop ahead of every pass.
- "Owed, with the lead as holder: the loop reads a stop at a step. It comes with the first ticket that gives the binary a stop
  which the loop reads. This ticket changes no line of the service." This ticket is the one it names, and it brings the read.
- "So is a service loop that reads a stop at a step, which the lead holds: "The limits" state what a stop meets until then." This
  ticket brings that loop, and the wait for it ends.

`472-a-seeking-worker-passes-by-the-tasks-it-knows-to-rest-at-the.md`:

- "So in each of the three states, while each lap ends in a grant, the loop goes on with no idle wait, and it reads a stop at its
  next one." The loop reads the stop at the top of the next pass. What the sentence says of the idle wait holds.
- "A loop whose every step has work reads no stop before this entry either; the added steps are the mid-way passes between two
  grants." Such a loop reads a stop ahead of each step.
  `a_stop_set_behind_a_busy_pass_ends_the_loop_at_the_top_of_the_next_pass` of `crates/tod/tests/deploy_contract.rs` holds it.
- "With no grant and no unread delivery a stop is read behind at most 65 passes, so its time depends on where in that row it is
  asked for." A stop is read at the top of the next pass, a pass in the middle of work included, so its time depends on the
  rest of the pass in hand.

`491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`:

- "Narrowed: `cli::line` answers `version` and `replace-spool` itself and routes a line to one of six arms." This ticket adds
  the variant `Serve` of `cli::Line` with its arm. The arms are one for each variant, and the count is the
  answer of `sed -n '/^pub enum Line {/,/^}/p' crates/tod/src/cli.rs | grep -cE '^    [A-Z]'`.
- "Narrowed: `crates/tod-host-os/src/exchange.rs` holds one block too, so four library files of the workspace hold `unsafe`, three
  of them modules of the host adapter." This ticket adds two such modules, `dumps.rs` and `signals.rs`.
  `git grep -lE '^[^/]*\bunsafe *\{' -- 'crates/*/src/*.rs'` lists the library files that hold `unsafe`, and with
  `'crates/tod-host-os/src/*.rs'` in the place of its last word it lists the modules of the host adapter among them.
- "The four words on a stopped root are five, a root can hold retired spools and other spool left-overs beside its four parts, the
  adapter has three modules that allow `unsafe`, and each rule that an entry gives `leased` for the four words holds for the
  fifth." The modules that allow it gain the same two, `dumps.rs` and `signals.rs`. The other clauses hold.

## What is measured of a stop on the merged loop

Entry 489's rows on a stop during the claim phase were read on a loop with no read of the stop at the top of a pass. On that
entry's head a stop laid 106 s into the phase took 13.5 to 13.6 s beside 4,000 refused goals, and none returned inside 90 s beside
6,000. On the merged loop the stress stage of this ticket read stops of a release build of `f476afdc`, on the worker's own host
over XFS, with a synthetic client and one run a row. Two idle stops took 107 and 113 ms. Behind 1,000 preloaded keys, stops under
a feed of 100, 150 and 400 new keys a second for 15 s took 84, 102 and 75 ms. Each ended at status 0 with the spool's log at 0
bytes, and every acknowledged key was handled once. A stop beside refused goals is not measured on the merged loop.
