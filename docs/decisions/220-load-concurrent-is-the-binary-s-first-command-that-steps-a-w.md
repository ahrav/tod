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

What holds in their place:

- `load concurrent` steps one worker through the service's step function, `serve::run::Stepper::step`, the one
  place under `crates/tod/src` that calls the worker's pass or its take-in. The step function reads the store's
  scope row ahead of each step of a seeking worker and calls the take-in alone while the store is paused, so a
  pause stops the load's claims; `claim` itself refuses under the store's pause since
  `215-claim-refuses-under-the-store-s-pause.md`. The case `one_call_site_of_the_pass_and_one_of_the_take_in_stand_under_tod_src`
  of `crates/tod/tests/serve.rs` stays green, and the case `a_paused_store_prints_empty_figures_and_leaves_no_task`
  of `crates/tod/tests/load.rs` holds that a paused store makes no task under the load.
- `load recovery` claims leases through the kernel's `claim` over a store of its own, and `claim` refuses under
  that store's pause; the load sets no pause there. `load burst` and `load growth` claim nothing.
- The run of `load concurrent` is the host's own fixed peer, a script of the core's in-memory runner under
  `crates/tod/src/serve/peer.rs`: it asks for the wake context and commits one finishing step, and it starts no
  child process, no model call and no tool call. No command of the binary calls `descriptors::child_runner` or
  builds a `ChildRunner`, which holds #72's rule S12 for the binary's commands (R11 of issue #209). The case
  `no_command_names_an_item_of_the_child_process_runner` of `crates/tod/tests/serve.rs` reads every source file of
  `tod` outside its test modules, those on the path of `load` among them: no file but `src/descriptors.rs` names an
  item of the child-process runner, no file but `src/lib.rs` names the module `descriptors`, and neither the
  binary's table nor the tables of the service's and the loads' cases name the feature `runner-child`. It
  replaces the case `the_service_names_no_item_of_the_child_process_runner`, as
  `216-the-service-reaches-no-child-process-runner.md` asks of the first command that steps a worker.
- The package keeps `tod-runner-child` behind its default feature `runner-child`, as ticket 216 left it, so a
  default build of the binary still links the crate that no command calls. The feature set of a binary that runs
  a worker is the decision panel's ruling, which the lead puts to it on this ticket's request; this pull request
  lands behind that ruling.
