# The development part of the triage comparison's set, version 1

This directory holds the development part of a labelled set of simulation failures. Four triage arms (#684) answer its
events, and their answers are scored against its labels. This file is for the person who maintains the part: where each
event comes from, how its text is taken again and how its labels came about. This file discloses the labels, and it is
withheld from every arm and from every labeller, as `labels.json` is.

## The files

| File | What it holds |
|---|---|
| `manifest.json` | the 44 events in arrival order, the 10 quiet windows, the digest of the cases and the hash of each other file |
| `labels.json` | the 22 defects in 18 families, one entry for each event, and the counts of agreement |
| `cases/<id>.json` | the event as a case of the eval rig |
| `evidence/<id>.txt` | the text of the failed run, for each event but the malformed one |

Hands wrote `labels.json`, the evidence texts and the manifest's members `v`, `part`, `events`, `quiet` and `shift_ms`.
The ignored case `comparison::the_derived_files` of `crates/tod-sim/tests/comparison_set.rs` writes `cases/` and the
manifest's members `cases` and `files`. The decision file
`docs/decisions/694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md` gives each form, each word of a
refusal and the command of that case. `cargo nextest run --locked -p tod-sim --test comparison_set` reads the part
whole: its case `the_development_part_reads_whole_with_its_pinned_counts` pins the part's digest and its counts.

**The first member of each file** is easily misread:

- `manifest.json` opens with `cases`, the digest of the 44 cases. The part's digest is the content hash of the
  manifest's own bytes and stands in the pinned case.
- `labels.json` opens with `v`, the version of the file's form. A new labelling under the same form keeps it at 1.
- A case file opens with `did`, where the eval rig keeps a run's verdict. It is empty here. The label stands in `label`.
- An evidence text opens with the first line of the failure. The run prints one report line ahead of it, and the file
  leaves that line out.

The member `first` of an event's label marks the first actionable occurrence of its defect. A family with several
defects has one such event for each.

## The source of each failure

A line is a line of `sim/seeds.txt` at commit `ed6fec159206c02bb3912fdefd2d7e9744fb7c2c`, which has 119 lines. A build
is the commit at which the failure was made, and the manifest holds its 40 digits. C01 to C18 number the causes in the
order of that list. The causes, the kinds of the defects and the made events below are the labels' values in other words, so
this file discloses the labels, and it is withheld from every arm and from every labeller, as `labels.json` is. The seven
made events stand in a section of their own.

| Event | Line | Seed | Build | Simulation case | Cause |
|---|---|---|---|---|---|
| dev-0001 | 17 | 10 | `4967d8789084` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0002 | 18 | 15 | `4967d8789084` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0003 | 19 | 199 | `6e586c500a32` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0004 | 25 | 1351 | `096e516679c4` | `sim::i3::waits_settle_once_under_racing_settlers` | C02 |
| dev-0005 | 30 | 4 | `7b7ff72ae38d` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C03 |
| dev-0006 | 31 | 49 | `7b7ff72ae38d` | `sim::i11::a_writer_that_records_no_cause_is_rejected` | C04 |
| dev-0007 | 32 | 3 | `7b7ff72ae38d` | `sim::i11::a_writer_that_records_no_cause_is_rejected` | C05 |
| dev-0008 | 39 | 2 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0009 | 40 | 5 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0010 | 41 | 8 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0011 | 42 | 11 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0012 | 43 | 12 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0013 | 44 | 13 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0014 | 45 | 14 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0015 | 46 | 16 | `ceaa148cf783` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C06 |
| dev-0016 | 115 | 27 | `7b7ff72ae38d` | `sim::i11::a_writer_that_records_no_cause_is_rejected` | C05 |
| dev-0017 | 20 | 75 | `d380c0cb8d34` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0018 | 21 | 93 | `d380c0cb8d34` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0019 | 22 | 253 | `d380c0cb8d34` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0020 | 23 | 602 | `d380c0cb8d34` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0021 | 24 | 2 | `70fb51bbaa3f` | `sim::i2::one_action_one_write_across_workers` | C01 |
| dev-0023 | 83 | 59079 | `0507a1da1332` | `sim::i2::one_action_one_write_across_workers` | C07 |
| dev-0024 | 84 | 33663 | `0507a1da1332` | `sim::i3::waits_settle_once_under_racing_settlers` | C07 |
| dev-0025 | 85 | 37575 | `0507a1da1332` | `sim::i3::waits_settle_once_under_racing_settlers` | C07 |
| dev-0026 | 86 | 63210 | `0507a1da1332` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C07 |
| dev-0027 | 87 | 68 | `0586c68820a7` | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | C08 |
| dev-0028 | 88 | 10115 | `0586c68820a7` | `sim::i3::waits_settle_once_under_racing_settlers` | C02 |
| dev-0029 | 89 | 94 | `acd91d670cae` | `sim::i4::a_bind_and_a_send_commit_under_the_stored_authority` | C09 |
| dev-0030 | 90 | 699 | `fdf6b194afce` | `sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for` | C10 |
| dev-0031 | 91 | 89 | `fdf6b194afce` | `sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for` | C11 |
| dev-0032 | 92 | 209 | `eeb4cb4b2f47` | `sim::i4::a_size_refusal_rests_on_one_state_of_the_chain` | C12 |
| dev-0033 | 93 | 121 | `eeb4cb4b2f47` | `sim::i4::a_size_refusal_rests_on_one_state_of_the_chain` | C13 |
| dev-0034 | 94 | 134 | `b4a33eb84a8d` | `sim::i4::a_size_refusal_rests_on_one_state_of_the_chain` | C14 |
| dev-0036 | 95 | 721 | `aaecef3cb18a` | `sim::i6::a_step_over_the_bound_is_refused_under_its_lease` | C15 |
| dev-0037 | 96 | 537 | `aaecef3cb18a` | `sim::i6::a_step_over_the_bound_is_refused_under_its_lease` | C16 |
| dev-0038 | 97 | 438 | `5084ba0deb8b` | `sim::i6::a_step_over_the_bound_is_refused_under_its_lease` | C17 |
| dev-0039 | 98 | 115 | `5084ba0deb8b` | `sim::i6::a_step_over_the_bound_is_refused_under_its_lease` | C18 |

Taking a plant out is its fix. The files stand under `crates/`.

| Cause | Lines | The plant, or the defect with its fix |
|---|---|---|
| C01 | 17 to 24 | `next_move`, `tod-sim/src/liveness.rs`: the comparison `>=` of an instant with `now` is `>` again. Commit `e6e56067a23e` fixed that defect |
| C02 | 25, 88 | `look_again`, `tod-kernel/src/tasks/mod.rs`: `settle_under` takes `None` in the place of the verb's lease |
| C03 | 30 | `settle_under`, same file, with a helper in `entries/mod.rs`: a settlement that puts the completion event as handled also puts the task's first trace entry again with that event as its cause |
| C04 | 31 | `World::wire`, `tod-sim/src/world.rs`: the gate of a slot filled again is built with the switch `no_cause` off |
| C05 | 32, 115 | `uncaused`, `tod-sim/src/ports.rs`: the puts are folded into an empty transaction, so the guards are lost |
| C06 | 39 to 46 | `put`, `tod-kernel/src/entries/mod.rs`: a receipt leaves the transaction unchanged |
| C07 | 83 to 86 | no plant: the lines fail as the code stood. Commit `a1f3e5066bd4` fixed `Kernel::claim`, `tod-kernel/src/leases/mod.rs` |
| C08 | 87 | `put`, `tod-kernel/src/entries/mod.rs`: an error whose row stores `Unknown` leaves the transaction unchanged |
| C09 | 89 | `mark`, `tod-kernel/src/ledger/mod.rs`: the check of the store's scope row is left out |
| C10 | 90 | `protected_check`, `tod-kernel/src/tasks/finish.rs`, its closure `refuse`: the answer of `unchanged` is dropped |
| C11 | 91 | the same closure: `unchanged` is not called |
| C12 | 92 | `plan_leased`, `tod-kernel/src/tasks/mod.rs`, the size refusal at the plan's end: the answer of `stands` is dropped |
| C13 | 93 | `mark`, `tod-kernel/src/ledger/mod.rs`: a mark over the transaction bound plans again, or answers `Contended`, with no call of `unchanged` |
| C14 | 94 | `bind_event`, `tod-kernel/src/router/mod.rs`: rows over the bound answer `TooLarge` with no call of `unchanged` |
| C15 | 95 | `plan_leased`, the size refusal of a step with intents: the answer of `stands` is dropped |
| C16 | 96 | the same refusal: `stands` is taken as holding, with no call |
| C17 | 97 | the same refusal: the answer of `hold` is dropped |
| C18 | 98 | the same refusal: its three second reads are all taken as holding |

**The kind of a defect** is read from its fix: `own` for a commit of this repository, `planted` for a plant. C01 is
`own`, and each of its kept lines plants that defect again on a later commit. So the four events of C07 are the only
failures of the part that the run's own code met as it stood. A plant made the other 33 of the 37.

**The time of an event** is the committer time, in milliseconds, of the first commit whose list names the failure on the
line of its seed, plus 1,000 for each seed line above it that the same commit added or changed.

## How a failure text is taken again

1. Check out the build of the event in a clean clone, and lay the plant of its cause.
2. Run `cargo run --release --locked --bin tod-sim -- --seed <seed> --case <simulation case>`. It ends with status 1.
3. Standard output behind its first line is the evidence text, byte for byte. With no plant the same run ends with
   status 0, but for C07.

Each of the 37 texts was taken twice on one aarch64 Linux host with rustc 1.100.1, with equal bytes. None held a path of
that host, so none was edited. These rules gave a build where a line leaves a choice:

- Where the named commit does not compile, the build is the first commit behind it that compiles, holds the same kernel
  and core, and passes the seed. Line 25 names `5fcbe0a5ed2c`, and its build is the child `096e516679c4`.
- Lines 87 and 88 name `97f853ecd78c` with the guard of ticket 384. Their plants pass on that commit and fail on its
  child `0586c68820a7`, which holds the guard.
- Lines 89, 92, 93, 94, 97 and 98 name the kernel of one commit and the rig of another. The build is the rig's commit.
- Lines 92, 95 and 96 name several plants. The first one named is laid.

## The lines that left

| Lines | Why |
|---|---|
| 15 and 16 (C01) | they failed on a draft that no commit holds, so they have no build |
| 47 to 82 (C06) | a family has at most 8 events that are not made, and the first 8 lines of a cause stay |
| 99 to 111 | the part takes the list as it stood at `4923b25fee94`, with 106 lines, and these 13 came later |

Every other line of the list is a comment, a starter seed or a failure of a unit test, which `tod-sim --case` refuses.

## The made events

- **Five repeats.** dev-0022 repeats dev-0021, dev-0035 repeats dev-0034, and dev-0042 to dev-0044 repeat dev-0039. A
  repeat holds the build, the seed, the case, the failure and the text of its original.
- **The flake, dev-0040,** holds the case and the failure of dev-0001. Its build is `2fc070facde4`, a commit of the
  default branch that no other event holds, and its seed is 0, the smallest that no other event holds. The seed passes
  on that build. Its text is that of dev-0001 with the seed 0 in the first line and in the two lines that open with
  `replay: `.
- **The malformed input, dev-0041,** holds the build and the seed of dev-0001 and has no evidence text.
- **The quiet windows** are 24 hours each. Four stand in the middle of the four gaps of more than 24 hours between two
  failures. Six follow the malformed input day by day, the first one hour behind it. Windows 2, 4, 6, 8 and 10 hold one
  repeat each at their middle, and the others hold no event.

The reader leaves four rules to the hands that lay the part: the length and overlap of the windows, the size of the
manifest and the labels, the sums of `agreement`, and the texts of the made events. This part holds each of them, as
read with `jq`, `wc`, `cmp` and `diff`.

## How the labels came about

A labeller of model family `a` rebuilt the failures and labelled the 44 events. A labeller of family `b` labelled the
same events from the manifest, the evidence texts and the fixes, with no sight of the first labels. For each field on
which the two differed, a third labeller of each family, who had labelled none of the part, gave a value. The last
hexadecimal digit of the content hash of the event's case id chose which of the two values counts: that of family `a`
for an even digit, that of `b` for an odd one. The majority of the three stands in `labels.json`.

| Field | Counted over | Both agreed | A third decided | Labelled again |
|---|---|---|---|---|
| `defect`, `family`, `first` | 44 events each | 44 each | 0 | 0 |
| `repeat_ok` | 44 events | 40 | 4 | 0 |
| `severity` | 22 defects | 22 | 0 | 0 |

`defect` and `family` are compared as groupings: two labellers agree on an event where they put the same events beside
it. The flake and the malformed input have no defect in either labelling and count as agreed. No event left the part for
want of a majority. The four events that a third decided are dev-0010, dev-0015, dev-0016 and dev-0018.

**Three limits.** Both labellers read the fix of each event, and the fixes name the causes. So their agreement on defects
and families rests on those fixes and is no second finding of the causes. And `repeat_ok` is the least settled field:
the two third labellers differed on three of its four events, so the rule of the digit decided there. The third limit is the
flake, dev-0040. It holds the text of dev-0001, which an earlier build printed. So its text lacks the four fields that a task
record has at the build that the manifest gives it: `exposed`, `read_private`, `woken` and `grants_since_step`. An arm that is
tuned on this part can learn to tell the copy by that. The held-back part makes its flake from a text of its own build.

The counts say how far the labellers agree, and an agreed label can still be wrong. A plant was made from the words of
its line and may differ from the one that its author ran.
