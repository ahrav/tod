# A deploy pauses ahead of its stop, and sentences of six files end
Area: Service

The page `docs/runbook/a-deploy-of-a-new-build.md` takes an operator from one build of `tod` to another on one root, and
back. This file holds the three choices of that page that the code decides, and the sentences of landed decision files that
no longer hold. Each landed file keeps its bytes.

## The choices of the page

- **The sign of the pause is read in the health document.** Its members `paused` at `true` and `leases_held` at 0 say
  together that no session is at work. `health.json` holds neither (`HealthFile::line`, `crates/tod/src/serve/health.rs`),
  and `tod status` prints `paused=yes` at once, ahead of the end of a call in flight. Where nothing reads the document,
  `paused=yes` with `reserved_billionths=0` on each `spend` line says that no call is in flight, which is the part that costs.
- **What a stop inside a call costs goes by the unit's `KillMode`.** At `mixed`, which
  `223-the-binary-takes-the-word-serve.md` asks of the deployment, the stop signal reaches the service alone. The pass that
  holds the call runs to its end where `TimeoutStopUSec` gives it the time, and the settle of the call is in that pass
  (`Kernel::provider_turn`, `crates/tod-kernel/src/model/provider.rs`): the call is charged what it cost. At `control-group` the signal reaches the
  platform's client too, and the cut call is charged as its whole reservation. The page holds a reading of each.
- **The way back with no copy needs three equal numbers of `tod version`.** An open refuses a record store of a newer form
  level or of a newer layout (`Error::is_newer`, `crates/tod/src/stores.rs`), and a spool of any other layout (`check`,
  `crates/tod-intake-spool/src/lib.rs`). So `form_level` alone does not decide it. The line prints no layout of the blob
  store, whose adapter refuses a newer one as well (`check`, `crates/tod-blob-fs/src/file.rs`), so the page asks the
  deployment's record for that one. A root that gained a project is refused by a build that knows none, whatever the
  numbers are. Nor do equal numbers say that both builds refuse the same logs: an earlier one can empty a log that the new
  one kept and named. So the page reads the lines of the ended processes ahead of any word and any start.

The pause and its sign stand ahead of the write of the blob store's pages, and that write directly ahead of the stop. The
write then runs with no session at work, and nothing falls between it and the stop.

## The sentences that end

Behind each quoted sentence stands what holds now.

In `513-the-word-peer-stands-behind-the-feature-runner-child-in-one.md`:

- "Its table gains the binary's four features, since its cases run the built binary." The binary's table names five:
  `intake-spool`, `host-os`, `destination-file`, `listener-https` and `reference-reader`. The table of the target `start`
  names the first four of them and `agent` (`crates/tod/Cargo.toml`).

In `585-each-store-reads-its-log-s-length-through-a-descriptor-its-h.md`:

- "*The other form*, a read by the name with the flags at each read, carries the same gain in the loop's passes by the
  search's reading of scratch forms, and pays at a lengthening log: of the record store's first 260 syncs behind a start,
  13 to 47 percent were one device write, against 98.8 percent with the held descriptor and 99.6 percent without this
  entry." It stands for the record store's log alone. A later control over the logs of the three stores together, outside
  the repository, read 55 to 57 percent, beside the 86 to 87 percent that the description of that change gives.

In `598-an-open-refuses-a-log-whose-first-block-does-not-stand-as-it.md`:

- "In a compartment the step of entry 588 already read each whole frame behind the count, in pieces of at most 1 MiB, where
  the header holds the index's salts and, at a count of 0, the engine's magic." It is not exact for a hole of the log, whose
  frames that walk passes by the file's map since
  `657-an-open-of-each-store-passes-a-hole-of-its-log-by-the-file-s.md`.
- "In the record store the step of entry 577 already read each whole frame behind the count, in pieces of at most 1 MiB,
  where the header's salts are the index's, up to the frame that refused." The same holds of it.

In `627-a-first-configured-start-takes-a-fresh-root-a-typed-drain-an.md`:

- "No landed line prints a key or reads a sender's record, so at the compare of the senders' ids an operator stops and sends
  nothing again." Its first half stands for a key. Its second half ended with
  `626-the-word-check-accounts-for-a-sender-s-record-of-its-deliver.md`: `tod check <root> <record>` reads a sender's record
  against a stopped root. The page of a first configured start makes the compare by that word now.
- "The compare waits for a word that accounts for a sender's record of ids. Until it lands an operator with no compare of
  their own stops ahead of point 2." The word has landed. An operator whose sender holds no record stops ahead of point 2.

In `652-no-build-that-ships-holds-the-test-switch-of-a-session.md`:

- "Each of its 23 cases that needs the switch as a whole shows as ignored without the feature: 1 in `tests/start/bodies.rs`,
  2 in `crossing.rs`, 6 in `intake_paths.rs`, 1 in `members.rs`, 1 in `no_result.rs`, 2 in `peer_loop.rs`, 2 in
  `session_unit.rs`, 4 in `triage_arm.rs` and 4 in `wired.rs`." They were 24 behind the change of issue 665, and later
  changes add to them.
- "The other 210 run under `agent` alone, the set that a deployment ships." They were 214 behind that change, and later
  changes add to them. The section "Checks" of `AGENTS.md` names no count, and the run itself prints it.
- "A run under `agent` alone is a part of the check of `start` and no evidence for the 23 cases that show as ignored there, so
  the check needs both lines." It stands but for the count.

In `635-tod-carry-posts-event-files-to-a-front-s-intake-and-keeps-th.md`:

- "A directory that does not read whole ends the word with no call." It does not hold for a directory whose open descriptor
  names another path, as behind a move during the walk. The walk passes over it with no line, and the counts leave out the
  files below it (`listed`, `crates/tod/src/carry.rs`).
