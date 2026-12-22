# The binary takes the word serve
Area: Service

The binary holds the word `serve`, and a command of it starts the service. Until this commit the binary held no word for
the entry, for the reason that `216-the-service-s-entry-is-library-code-of-the-package-tod.md` gives: a head that could
start the service would make the first stores that outlive a test run before in-place changes of the stored form had
ended. `223-the-first-deployment-s-stores-end-in-place-changes-of-stored.md` ends them in the same commit.

`cli::line` answers `Line::Serve` with every word behind `serve`, unread. `serve::start` judges them: a line that
`serve::args::parse` refuses ends at status 2 with the usage line of `serve`, before any path is touched. The usage lines
of the other commands keep their bytes.

`main` releases its locks on standard output and standard error, since the thread that writes the start line takes
standard output for itself. It reads the three references `TOD_TLS_KEY`, `TOD_TLS_CERT` and `TOD_FRONT_CERT` once each
and the working directory once, as the root. Where the working directory does not read, the root is `.`, which the start
refuses by name. `main` hands the words, the root and the three values to `serve::start` and ends with its status.

`serve::start` parses the words once and first ends the process's core dumps, by `tod_host_os::dumps::forbid`. It then runs
the body that the entry also runs behind its own parse, with

- the host's own values, `Host::system`;
- the three references. An unset name is an absent reference. A value outside UTF-8 is handed on with U+FFFD in the place
  of the bytes that do not read, which the reader's grammar refuses. So a trust anchor that is set and unreadable ends the
  start and never reads as unset;
- the constant `serve::CLIENT_PROGRAM`, `/usr/bin/aws`, as the client. No setting of the binary changes it.

Where the core dumps cannot be ended, or the pipe, the thread or the handler of the stop signals cannot be made,
`serve::start` touches no path. A line that `serve::args::parse` refuses ends at status 2 with the usage line ahead of both.
Any other line ends at status 1 with `tod serve: root: the core dumps: <the error>` or
`tod serve: root: the stop signals: <the error>`, through `serve::said`.

Two texts of issue #223's second scope item narrow here. To the host's own values, "(its clock, the real waits, the reader's
deadline of 5 seconds and no stop point)", the clean stop adds the flag of the stop signals and their handler. The clause "it
exits with the entry's status" holds behind both set-ups: one that fails ends the process at status 1 ahead of the entry.

## The process writes no core file

The process holds the listener's private key in memory for its life. `forbid` sets the soft and the hard limit of
`RLIMIT_CORE` to 0. The kernel does not apply that limit to a `core_pattern` that names a program, so on Linux `forbid`
also clears the process's dumpable flag, which stops a dump of either kind. It runs ahead of the first read of a reference.

- The platform's client inherits the limit and not the flag, since exec sets the flag anew. A crash of the client while it
  holds the key can still reach a collector that a `core_pattern` names. The host's own setting is the guard there.
- Without the flag the kernel gives the process's files under `/proc` to root. A user who is not root can no longer trace the
  process or list its descriptors. The process reads its own entries as before, and the health file, the word `status` and
  what the unit's manager reads stay as they were.
- The entry itself sets neither. A caller of `serve::entry`, such as a test host, keeps its own settings.

## What this asks of the deployment's unit

The deployment's unit stands outside this repository. Three of its settings rest on facts of the service.

- A stop timeout of 60 seconds, by the bound in `223-a-stop-signal-ends-the-service-at-the-top-of-its-next-pass.md`.
- `KillMode=mixed`, so that the stop signal reaches the service's process alone and a stop inside the start does not end the
  platform's client under a read. At the timeout the manager still ends every process of the unit.
- `LimitCORE=0`, as a second layer over the service's own setting. It holds from the process's first instruction and for each
  process of the unit.

## What no repository test reads

`main`'s own lines on the healthy path, the three names of the environment and the call of the entry: "their first reading
is a host-run line of PR8's deployment of its own head, ahead of its merge", in the words of issue #209. A healthy start of
the built binary calls the platform's client, which no test may do.

The cases read a part of it. `the_deployment_s_line_with_no_usable_reference_ends_unhealthy_with_listener_at_status_1` of
`crates/tod/tests/deploy_contract.rs` starts the built binary with a reference that the reader refuses ahead of its child.
With `TOD_TLS_KEY` alone set the refusal names the chain as absent, and with `TOD_TLS_CERT` beside it the refusal is the
reader's, of the key. So the case reads those two names. No case reads `TOD_FRONT_CERT`, the constant path in use, or the
release of standard output.

## The cases

- The case above has five rows: no name set, all but the key's, the key's alone, the key's and the chain's, and the same two
  with a key's value outside UTF-8. Each ends at status 1 with its one line and an empty standard output, `unhealthy` with
  `listener`, and both connection records stored.
- `every_other_line_of_serve_reads_status_2_and_its_usage_line_and_creates_no_path`: six wrong lines through the built binary.
- `stop_signals_that_cannot_be_set_up_end_a_start_at_status_1_and_a_wrong_line_at_2` also reads the core limit and the owner
  of the process's own entry under `/proc` behind each start. A start that ends at the stop signals has both limits at 0 and
  root as the owner, so the setting stands ahead of the entry. A wrong line leaves both as they were.
- `forbid_ends_the_core_limit_and_the_dumpable_flag_of_the_process`, in `crates/tod-host-os/tests/dumps.rs`, reads both
  values back from the kernel. The children of the two cases that send a stop signal, and of the case with a request in
  service, call `forbid` ahead of the entry, so a healthy start runs with the flag cleared.
- `line_hands_every_word_behind_serve_on`, a unit case of `crates/tod/src/cli.rs`.
- The closed list of `the_sources_read_the_environment_by_the_closed_list_alone`, in `crates/tod/tests/serve.rs` and
  `crates/tod/tests/serve_parts.rs`, gains the three names and holds seven reads of `src/main.rs`.
- `the_four_forms_read_200_and_every_other_form_reads_400_with_no_store_call` lists the binary's words `load`, `drill`,
  `drill-holder` and `serve` as `OTHER_WORDS`. The operator endpoint reads 400 for each.
- The guards that held the deployment's line at status 2 leave `usage_errors_print_nothing`, `every_other_line_is_usage` and
  `crates/tod/tests/drill.rs`. The case of the last, `the_deployments_line_of_serve_still_reads_the_existing_usage_line`,
  leaves whole. It also pinned the text of the existing usage line, which `usage_errors_print_nothing` still pins. The bare
  word `serve` leaves the usage lines of `line_routes_load_to_its_own_words_and_every_other_line_to_parse`.
