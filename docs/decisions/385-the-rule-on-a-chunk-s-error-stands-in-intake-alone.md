# The rule on a chunk's error stands in intake alone
Area: Kernel verbs

`Kernel::intake` and `Kernel::intake_into` in `crates/tod-kernel/src/intake/mod.rs` each held the guard
`outcome.stored.is_empty() && outcome.duplicates == 0` for one rule: a chunk's error is the call's answer only
where the call consumed no delivery. Either guard read as `true`, or with `&&` read as `||`, changed no answer
while the other stood, so no case could judge those four forms. `intake_into` now returns each chunk's error as
`intake_chunk` returned it, and `intake` alone judges that error against the outcome. `Kernel::intake` and
`intake_chunk` keep their bytes.

**The sentence it narrows.** In `171-intake-returns-every-chunk-it-knows-committed.md`, under "The return rule":

> The loop folds each chunk into the outcome between the chunk's commit and its acknowledgement, and on an error returns `Ok` where the outcome holds a stored id or a duplicate, and the error otherwise.

After this entry the loop returns each chunk's error, and the call, `intake`, returns `Ok` where the outcome
holds a stored id or a duplicate, and the error otherwise. The return rule of that entry, its three rules and its
table of answers stand. For a call whose outcome holds a stored id or a duplicate when a chunk fails,
`intake_into` now answers that error where it answered `Ok`, and `intake` answers `Ok` with the outcome as before;
in every other case both answer as before. The worker's take-in, `crates/tod-kernel/src/worker/inbox.rs`, the one
other caller of `intake_into`, drops its result and reads the outcome alone. The commits, the outcome's writes and
the acknowledgement stand in `intake_chunk`, so no port call, commit, stored row or answer of a public verb
changes for any schedule.

**The four mutants.** Two runs of `cargo-mutants` each read these as missed, equivalent while both guards stood:

- `intake/mod.rs:60:27`: the guard read as `true` in `Kernel::intake`;
- `intake/mod.rs:60:53`: `&&` read as `||` in `Kernel::intake`;
- `intake/mod.rs:80:31`: the guard read as `true` in `Kernel::intake_into`;
- `intake/mod.rs:80:57`: `&&` read as `||` in `Kernel::intake_into`.

With one guard the two mutants of line 80 leave with their line. `cargo-mutants` 27.1.0, over the mutants of
`Kernel::intake` and `Kernel::intake_into` alone, read 4 missed of 11 viable on the code before this entry, and 0
missed of 7 viable after it: the four mutants of the one guard at line 60 (`true`, `false`, `&&` as `||`, `==` as
`!=`) and `==` as `!=` in `remaining == 0` caught, and the two mutants of the loop's end, `||` as `&&` and
`consumed == 0` as `consumed != 0`, timed out on both sides, outside the missed count. With either form, a
successful chunk that consumes no delivery while `remaining > 0` leaves `remaining` as it stood and the loop takes
another chunk; the entry `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` records the same two forms at
its own revision. That run's selector, `--re 'in Kernel::intake(_into)?$'`, reads the mutants inside the two
functions. A second run of 27.1.0 on both sides, with `--re 'replace Kernel::intake(_into)? ->'`, read the
whole-body replacements: `Kernel::intake_into` replaced by `Ok(())` caught, with
`tests::a_failed_read_stores_the_kind_and_the_detail_the_port_returned` red on each side, and `Kernel::intake`
replaced by `Ok(Default::default())` unviable. The two runs together read 4 missed of 12 viable before this entry
and 0 missed of 8 viable after it. The eight cases of #171 in
`crates/tod-kernel/tests/acceptance_p2.rs` judge the one guard, and that file keeps its bytes.

The entry `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`, which records the four as equivalent,
speaks of its own revision and stands.

**What was weighed.** Keeping the rule in the loop and having `intake` pass its answer on leaves the public verb's
`match` with a guard of its own or changes the bytes of `Kernel::intake`. One function for the guard that both
call leaves two guards whose `true` form no caller can tell. The verb is where a caller reads the answer, and the
worker drops the loop's result, so the rule stands in `intake`.
