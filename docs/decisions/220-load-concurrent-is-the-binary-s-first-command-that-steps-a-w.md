# load concurrent is the binary's first command that steps a worker
Area: Drills and loads

`load concurrent` is the first command of the binary that steps a worker, and `load recovery` claims leases. These
published sentences turn false with them; each is quoted and ends here, and the landed files keep their bytes.

- #72's C3, "No command of the binary starts a run or a worker", and its A7, "the binary holds no command that
  starts a run or a worker", with the same words of #84's closing line A7, "the binary holds no command that
  starts a run or a worker".
- "C3 of issue #72 still holds, because no command of the binary calls `child_runner` or starts a run or a
  worker" and "No command of the binary builds a runner in this increment" of
  `84-the-child-process-runner-is-built-behind-a-descriptor-check.md`.
- "so no command of the binary starts a run (C3 of issue #72)" of
  `83-tod-runner-child-joins-the-workspace-nine-crates.md`.
- "no command of the binary starts a run, and neither driver calls the new verbs", where it names the binary's
  commands, of `81-sandbox-and-compute-join-the-wiring-and-a-call-note-s-id-is.md`; neither driver calls the new
  verbs, and the fixed peer of `load concurrent` calls neither `run_tool` nor `ask_person`.
- "Every peer is scripted, and no command of the binary starts a run or a worker" of
  `81-a-task-s-facts-do-not-follow-the-rows-it-writes-in-package-5.md`; every peer is still scripted.
- "Rule S10 (one command pauses everything) is held by C3 of the specification (#72) until then: no command of the
  binary starts a run or a worker, and every peer of this increment is scripted" of
  `82-a-pause-stops-no-worker-in-this-increment.md`.
- "The binary still holds no command that runs a worker; the word `serve` enters with PR8 of issue #209" of
  `216-how-each-part-of-72-s-blocking-condition-is-met.md`; the word `serve` still enters there.
- "The service's wiring is the crate's one user: it reads the host's clock and entropy for the worker's ids and
  the scope's id" of `216-the-host-s-clock-and-entropy-stand-in-one-adapter-crate.md`: the service's wiring and
  `load` both use `OsClock` and the host's random device. `load::set_up` and the worker mint their ids from
  that clock and device; the store's clock that `load concurrent` reads for its age
  is the record store's own clock, `load::host_clock` on the binary's path.

What holds in their place:

- `load concurrent` steps one worker through the service's step function, `serve::run::Stepper::step`: the loop
  shared by `load::drive` and the command advances the worker only through `Stepper::step`. The case
  `one_call_site_of_the_pass_and_one_of_the_take_in_stand_under_tod_src` of `crates/tod/tests/serve.rs` is a
  literal source check: it counts the spellings `.pass(`, `.take_in(`, `::pass` and `::take_in` under
  `crates/tod/src` and finds one of each name, in `serve/run.rs`; it resolves no alias, macro or indirect call.
  The step function reads the store's
  scope row ahead of each step of a seeking worker and calls the take-in alone while the store is paused, so a
  pause stops the load's claims; `claim` itself refuses under the store's pause since
  `215-claim-refuses-under-the-store-s-pause.md`. That file's cases
  `under_the_pause_a_seeking_worker_takes_in_alone` and
  `a_claimable_task_stays_as_it_stands_under_the_pause_until_resume` hold the step function's read of the pause.
  The case `a_paused_store_prints_empty_figures_and_leaves_no_task` of `crates/tod/tests/load.rs` holds what the
  load prints under the pause: no task stands, the arrivals stand `Pending`, and the line reads `stalled`. Under
  the pause the kernel's `bind` leaves an event that names no task and holds no correlation id, as each of the
  load's arrivals, `Pending` with no task; it keeps the tasks it bound before, and an event that names a task or
  a completion that matches a wait binds as it does unpaused. `claim` answers `Paused` for a readable paused
  store row. So that case holds the load's word and its store, and the step function's own read stands on the
  cases of `crates/tod/tests/serve.rs`.
- `load recovery` claims leases through the kernel's `claim` over a store of its own, and `claim` refuses under
  that store's pause; the load sets no pause there. `load burst` and `load growth` claim nothing.
- The run of `load concurrent` is the host's own fixed peer, a script of the core's in-memory runner under
  `crates/tod/src/serve/peer.rs`: it asks for the wake context and commits one finishing step, and it starts no
  child process, no model call and no tool call. `load concurrent` reads 16 device bytes per draw. It prepares
  two draws for set-up (staging name and scope id) and one for the worker id. Before each step it tops up the
  reserve for one page of event ids and one page of task ids, allowing eight transaction attempts per item.
  This also covers the two ids for starting a run. A failed open or incomplete read returns `workload` with
  empty figures and leaves the load's directory in place. No command of the
  binary calls `descriptors::child_runner` or builds a `ChildRunner`, which holds #72's rule S12 for the
  binary's commands (R11 of issue #209); the source names the runner in `src/descriptors.rs` alone. The case
  `no_command_names_an_item_of_the_child_process_runner` of `crates/tod/tests/serve.rs` is a literal source
  check over the whole text of every source file of `tod`, those on the path of `load` among them: no file but
  `src/descriptors.rs` holds the strings `tod_runner_child`, `ChildRunner`, `child_runner`, `runner-child` or
  `runner_child`, and no file but `src/lib.rs` holds `descriptors::` or `mod descriptors`. The case
  `no_default_build_and_no_kept_table_reaches_the_child_process_runner` of `crates/tod/tests/features.rs`, a
  target with no required feature, reads the manifest: no feature that the default features or the binary's
  table and the tables of the operator's, the service's and the loads' cases reach, through the feature table,
  names `runner-child` or `tod-runner-child` in any form; a feature line or a `required-features` line that is
  no one-line list of quoted names, a feature key that is neither bare nor one quoted name, and a reached
  feature with no definition fail the case; and the one manifest line outside the feature table that names
  `tod-runner-child` is its optional entry under `[dependencies]`. The two cases replace the case
  `the_service_names_no_item_of_the_child_process_runner`, as
  `216-the-service-reaches-no-child-process-runner.md` asks of the first command that steps a worker.
- The package takes `runner-child` out of its default features, by the decision panel's ruling on this
  ticket's request (`ask:ticket220-binary-feature-set`, the lead's course (b) in the order the seats named). The
  optional dependency on `tod-runner-child` stays, named by no default feature and by no required feature of the
  binary, so a build with the default features, and a build of the binary with its required features alone,
  holds no dependency on the child-process runner, which is R11 of issue #209 for the binary that a plain build
  makes. A build that turns on `runner-child`, as the gate command of `start` and the all-features clippy run do,
  holds the optional dependency, and in every build no command of the binary calls `descriptors::child_runner`.
  These sentences end with it, each
  quoted: "The package `tod` takes `tod-runner-child` as an optional dependency behind the default feature
  `runner-child`, so that `tod::descriptors::child_runner` builds the runner behind the check and the case below
  runs under the workspace's default-feature test run" of
  `84-the-child-process-runner-is-built-behind-a-descriptor-check.md`, and "The package `tod` holds the optional
  dependency on `tod-runner-child` behind the default feature `runner-child`" of
  `216-the-service-reaches-no-child-process-runner.md`. The case
  `a_descriptor_open_across_exec_refuses_the_runner` of `crates/tod/tests/start.rs` keeps its table's required
  feature and runs under the local gate's command `cargo nextest run -p tod --features runner-child --test start`,
  which the repository's guide lists beside the workspace's test run; `cargo clippy --workspace --all-targets
  --all-features` still builds `descriptors::child_runner`. The manifest test of `crates/tod/src/lib.rs` pins the
  text of the default features, and that pin moves with them.
