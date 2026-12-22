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
  narrowed to "`cli::line` answers the first word `version` itself and routes a line to one of five arms". The arms are six,
  with `serve`.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "The binary takes `tod status <root>`, `tod pause <root>`,
  `tod resume <root>` and `tod cancel <root> <task id>`" gains the word `serve`, as `load`, `drill` and `version` joined.
- `218-the-reader-of-referenced-values-is-a-child-of-the-platform-s.md`: "`main` reads the three names from the environment
  from PR8 on; at this head the entry takes them as `tod::serve::References` from its caller." `main` reads them, and
  `serve::start` hands them to the body that the entry also runs. The same file says of the deadline of 5 seconds "which
  `main` passes from PR8 on" and of the
  client's path "which PR8's `main` passes". `Host::system` sets the first and `serve::start` passes the second.
- `220-a-load-s-directory-under-tmpdir-or-var-tmp.md`: "`main` reads one name from the environment, `TMPDIR`", which
  `381-a-command-on-a-held-root-goes-through-the-named-front.md` narrowed to "`main` reads four names". `main` reads seven:
  those four and the three references, for `serve` alone. The latter file's "the closed list holds four reads in
  `src/main.rs`" reads seven in the same way.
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
