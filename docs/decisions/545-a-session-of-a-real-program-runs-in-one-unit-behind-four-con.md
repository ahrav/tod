# A session of a real program runs in one unit behind four controls
Area: Sessions

`tod peer` hosts a session of a real program in one transient service of the service user's own manager, and in
nothing else. One function of `tod-sandbox-unit` spells that service, the unit, and `tod::peer::unit::SessionUnit`
starts it. Before the link inside binds a port or starts the program, the peer compares four namespace names (section
2.4 and 2.6 of the companion of #533, whose one row B-PR6c this is).

**The controls.** The four controls bind. The properties are what the unit hands the manager to meet them.

| # | What a process inside must not do | What the list holds for it |
|---|---|---|
| 1 | signal a process outside | the configured wrapper words, `ProtectControlGroups=yes` |
| 2 | reach another session's port, the host's metadata endpoint or any address | `PrivateNetwork=yes` with `PrivateUsers=yes` |
| 3 | read the data directory or another task's session directory | `ProtectSystem=strict`, `ProtectHome=tmpfs`, `InaccessiblePaths=` for the data directory, an empty read-only cover over the agent's directory and over `/run`, and a read-only bind of the one session directory, of Tod's binary and of each path of the program |
| 4 | write past its capped place | one `TemporaryFileSystem=<working place>:size=` as the one writable path, and read-only covers over `/tmp`, `/var/tmp`, `/dev/shm` and `/dev/mqueue` |

The list also holds `NoNewPrivileges=yes`, `WorkingDirectory=` at the working place, `RuntimeMaxSec=`, `MemoryMax=` and
`TasksMax=`. The unit runs for at most the service's run deadline, `serve::run::LIMITS`. Its 4 GiB of memory, 256 tasks
and 1 GiB of capped place are the constants `MEMORY_MAX`, `TASKS_MAX` and `PLACE_MAX`: working figures with no
measurement behind them, which the first deployment's reading replaces.

**No property was probed for this decision.** No unit was started while it was built, and no case of the repository
starts one. The spelling was read against the manual of the manager's release 252. That manual says of
`ProtectControlGroups=`: "This option is only available for system services and is not supported for services running in
per-user instances of the service manager." So control 1 may rest on the wrapper words alone, and only the host-run
lines DH-2 to DH-5 of #533 show each control. Where a line shows a control unmet, the list changes by a decision file.

**The unit's command** is `/usr/bin/env -i`, the wrapper words, and then `tod link` with the session's words. The
companion's list also holds "the unit's pairs" behind `env -i`. This unit hands over none: the link's own words carry
the configured pairs, and the link gives them to the program alone. So the link's environment is empty, and a pair
that is named like the test variable cannot switch the check off inside the unit.

**The new words.** #509's grammar holds the two directories, the pairs, `--` and the program. A new word is an option of
two words, `--<name>` and its value, directly behind the two directories. Every line with one was refused before, since
`--<name>` holds no `=`, so no line that parsed changes its meaning.

| Word | Of | Value | Count |
|---|---|---|---|
| `--port` | `tod link` | the port the link binds, 1 to 65535 | at most one |
| `--wrap` | `tod peer` | one wrapper word | one or more |
| `--hide` | `tod peer` | the data directory, which the unit makes inaccessible | one |
| `--cover` | `tod peer` | the agent's directory, which the unit covers | one |
| `--show` | `tod peer` | one path of the program's install, bound read-only | any |

A line of `tod peer` holds at least one `--wrap`, one `--hide` and one `--cover`, or none of the four options; every
other line reads its usage text. The peer takes these options out and hands the link every other word, with
`--port` and its constant put behind the two directories. It refuses a line that holds `--port` itself. The output limit
of the ticket of the placed program's link is one more option of `tod link` behind `--port`, and the peer hands it on
with the words it does not take out.

**When a session starts.** The unit is named `tod-session-<32 hex of the task's id>`, read from the session directory's
name. A unit whose name, wrapper or paths do not read in their form starts no client.

| What the peer finds | What follows |
|---|---|
| the test variable at `1` | #513's hosting, whatever unit settings its words hold; no `names` frame is written or expected |
| any other value or none, and no unit settings | the fixed line `tod peer: no session runs outside a test`, as before |
| unit settings, and the unit does not start | no step |
| a first frame other than `names`, a name out of its form on either side, or one of the four names equal | the child ended, no step |
| four names that all differ | one answer frame of 0 bytes, then the session |

**What the compare rests on.** A unit that the manager leaves in its own namespaces differs from the peer only where the
peer stands outside them. So the check holds where the service's process stands in the user, mount, network and process
namespaces of the user's manager. That is a fact of a deployment, which DH-6 reads. A cover that a manager accepts and
does not apply passes the check, since the check reads namespaces alone.

**The sentences this decision narrows.** Each published text and each file keeps its bytes.

- #509, KTD17: "**KTD17. The session's sandbox unit is a later increment's.** Nothing of it is built here: not the unit,
  not its controls and not its start check." It is built here.
- #509, R20: "A live launch is refused at both processes: without the test variable the peer hosts no session's child,
  and the link binds no listener and starts no program (W8; ruling 4; KTD13, KTD14, KTD17)." The peer now hosts one in a
  unit, and refuses where its words hold no unit settings. The link binds and starts behind the peer's answer.
- #509, KTD13: "**A live launch fails closed at both processes:** each word runs only where `TOD_SESSION_TEST_NO_UNIT`
  holds `1`, which `main` reads once for both arms." Each word also runs live, by the table above. `main` still reads
  the variable once.
- `512-the-peer-stands-outside-the-program-inside-and-no-session-ru.md`: "Without it `tod link` writes
  `tod link: no session runs outside a test` to its standard error and exits with the failed status, ahead of every other
  act: it reads no file, binds nothing and starts nothing." A live link reports its names and waits. Where no empty
  answer comes, it writes `tod link: the peer admitted no session` and exits with the failed status; until the answer
  it opens no prompt, binds nothing and starts nothing.
- The same file: "Under it alone the peer hosts a link, and it hands the link the variable as the one pair of its
  environment." A live peer hosts a link in a unit, with an empty environment.

**The cases that change,** none under a judged prefix.

- `the_link_starts_nothing_where_the_test_variable_does_not_hold_1` and
  `a_refused_link_opens_no_prompt_that_would_block_it` read one `names` frame and the new line in place of no frame and
  the old line.
- `the_test_variable_is_judged_ahead_of_every_act_that_takes_a_descriptor` leaves with its file
  `crates/tod/tests/link_unstarted.rs`. A live link's first act now writes to a descriptor it holds, and
  `crates/tod/tests/link_live.rs` holds what follows it.
- `the_word_link_takes_two_directories_the_pairs_and_the_programs_words` gains `--port` in its line, in the value it
  reads, in its refused lines and in the usage text.

**The limits.** This is no proof of containment. A session can read each file that the service's user can read outside
the paths of control 3. A task's next session cannot start while a unit of the same name still stands, and that start
counts as a grant with no step. A job's unit is not built.
