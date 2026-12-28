# A seeking pass spares the commit of a fresh good check
Area: Worker loop

A seeking pass is a pass of a worker that holds no run. It takes in from each source ahead of its claim. Where a source
held nothing unread, that take-in still committed the source's cursor: the position unchanged and `checked_at` new, one
synced commit a pass over the SQLite store (#589). A search outside the repository read 94 such commits a second while a
recovery ran; the ticket names no commit of the repository for that reading. Such a take-in now spares the commit while
the stored check is fresh.

## The rule

The bound is the cursor's `stale_after_ms / 64` in whole milliseconds, 937 ms at the service's 60,000. A stored
`checked_at` is a fresh check where it is at most the bound older than the store's reading in that chunk. A check exactly
at the bound is fresh, and one millisecond past it is not. A cursor whose `stale_after_ms` is under 64 has a bound of 0,
so only a check of the same millisecond is fresh.

A chunk of a seeking pass's take-in returns with no commit where all of these hold:

- its read gave no arrival;
- the position did not move;
- the cursor holds no stored failure;
- the stored `checked_at` stands and is a fresh check, by the store's reading and never by the worker's clock.

In every other case the chunk commits as before. The code tests the position alone for the first two: `take_chunk`
answers `Unavailable` to a batch that holds an arrival and ends where it started, so a batch that passed that check and
ends at the stored position holds no arrival. Behind a spared commit the take-in acknowledges through the stored
position, so an acknowledgement lost to a crash is still made again by the next pass.

The seeking pass alone marks its chunks, through `Taking::seeking`. The verb `intake` and the take-in beside a held run
commit every chunk as before. A test in the chunk's plan for every caller was weighed and set aside: it turns the sealed
case `invariant::i1::cursor_after_durable_intake` red, which counts one applied commit for each call of the verb.

## What `checked_at` means now

`checked_at` is the store's time of the last stored good check. When a seeking chunk spares its commit, that time can
be up to the bound older than the chunk's good read. A successful chunk that advances the position or clears a stored
failure records its own check time even inside the bound. A stored check ahead of the chunk's clock reading is not
fresh, so a successful chunk records its own time in that case too. No stored shape, enum or record kind changes.

The stale-intake alert and `intake_health` read the stored `checked_at` as before. Behind seeking passes with nothing
unread the stored check is at most the bound older than the last pass, so both read as before for as long as the loop
takes in at least once in `stale_after_ms` less the bound. Three readings differ:

1. A loop that stops straight behind passes inside the bound reads `Stale` sooner, by at most the bound: 937 ms of
   60,000.
2. The status word's `last_good_check_age_ms` reads up to the bound more.
3. With two workers, a failed read that one worker dated inside the bound is stored where a peer's good check kept it
   out before. It also stays stored where the peer read the cursor ahead of the failure's commit: before, the peer's own
   commit met the moved version, planned again and cleared it. The status word then reads `unreadable` until the next
   pass, which commits and clears the failure.

Each difference is on the safe side: the stored evidence is older than before and never newer.

## Why the bound is `stale_after_ms / 64`

Three readings set it, each at the service's `stale_after_ms` of 60,000 ms:

- 937 ms lies under both of the service's take-in periods: the 1,000 ms between two take-ins beside a held run
  (`TAKE_IN_MS`) and the 5,000 ms wait behind an idle pass (`serve::run::IDLE`). A pass behind a whole idle wait commits
  as before, and the spare acts only where passes follow each other faster.
- At 94 passes a second a source with nothing unread takes about one commit in 940 ms in the place of 94 a second. By
  arithmetic that keeps about 158 of the 160 s that the search laid to these commits. The 160 s is arithmetic too: the
  search laid it to a recovery of 86,400 events at an earlier commit. No measured row holds this form, so the saving is
  unmeasured. Two readings on base and head would confirm it, both while seeking passes with nothing unread follow each
  other inside the bound: the cursor's commits a second, and the time of that recovery.
- `stale` can lose at most 937 of its 60,000 ms.

## Why no test of a dated prefix

The form that the search measured also tested that the chunk holds no dated prefix, the date that a short read ahead of a
refused arrival keeps (rule R7 of `173-a-refused-arrival-is-a-stored-failure-and-its-prefix-is-take.md`). This form does
not. Under the intake port's contract a read at an unmoved position that gives no arrival meets no dated prefix, since
the prefix's arrivals still stand unread there. Where an adapter breaks that contract, the spared chunk consumes nothing,
so the pass closes the source's slot and drops the prefix with it, and the next pass's plan dates the events anew.

## The landed cases that change

Three cases under the judged prefix `acceptance::p5::` gain fixture lines and keep every comparison and every assertion:
`take_in_beside_a_run::held_run_takes_in_at_its_bound_and_in_no_pass_before`,
`take_in_beside_a_run::held_run_stores_a_delivery_within_its_take_in_bound` and
`poll_and_claim_faults_keep_or_end_the_work`. Each takes in at the store instant of the seeking pass that it then reads,
so that pass would spare its commit. The fixture clears the cursor's stored `checked_at` ahead of that pass, through
`Fixture::clear_check`, and the pass commits as the case was written to see.

| Case outside a judged prefix | Old | New | Reason |
|---|---|---|---|
| `roles::worker::tests::a_seeking_round_and_a_run_s_start_make_the_port_calls_of_the_liveness_terms` of `tod-sim`, "behind a clock move" | 14 port calls, `PER_SEEK - 2` | 12, `PER_SEEK - 4` | the spared chunk makes neither its commit nor its second clock reading |
| `engine::tests::passes::two_slots_that_each_pass_an_idle_worker_end_at_the_liveness_bound` of `tod-sim` | the store's clock stands between the idle passes | the clock moves 1,000 ms on ahead of each | each pass stores a new check, the change that the case spins on |
| `the_status_judges_a_root_as_a_start_does::s9_a_start_and_two_words_refuse_a_newer_record_store_file_beside_an_older_log` of `tod` | the later start runs at the first start's store time | it runs 60,000 ms later | the later start commits the cursor's row again |

## The sentences this entry narrows

Each file named here keeps its bytes. In `276-a-held-run-s-pass-takes-in-at-a-bound-of-1-000-ms.md`:

> The cursor's row moves by one version with a new last good check where nothing is new, and by one more for each chunk of
> arrivals that the take-in stores.

It stands for the take-in beside a held run, of which it speaks. A seeking pass's take-in moves no version where it
spares its commit.

> A host registers a cursor whose `stale_after_ms` stands above 1,000 ms plus three of its longest store times between
> two passes of a worker, seeking passes included, plus the longest time one pass spends inside its port calls.

The count can now start from a check that is up to the bound older than the claiming pass. So that sum has to lie under
`stale_after_ms` less the bound. The service keeps the rule: at 5,000 ms between two passes the sum is 16,000 ms plus
its longest pass, and 60,000 ms less the bound of 937 ms leaves that pass up to 43,063 ms.

In `473-a-listed-case-steps-the-kernel-s-worker-over-the-plan-s-rows.md`:

> 16 is a seeking pass with nothing to take: the pass's clock read, 1; the empty chunk's cursor read, source read, two
> clock reads, commit and acknowledgement, 6; the pending summary and page, 2; the due page with its clock read, 2; the
> open-call walk's clock read, scope row and page, 3; and the claimable page with its clock read, 2.

`PER_SEEK` stays 16, and the sentence now holds for the pass whose chunk commits. A spared chunk makes 4 calls in the
place of 6: the cursor read, the source read, one clock read and the acknowledgement.

> An empty chunk makes 6 port calls and holds one read, which would earn 16.

This holds for an empty chunk that commits; a spared one earns the same.

> Two slots that pass an idle worker lift each other's rest, since each idle pass commits the cursor, which is a change
> outside the other slot.

This now holds where each idle pass stands past the bound. An idle pass inside the bound changes no record, so the round
reads as unchanged and the liveness phase ends at quiescence with no failure.

> One worker a case: an idle pass commits the source's cursor, so two would wake each other.

The first clause holds for an idle pass past the bound. The rule of one worker a case stands.

In `480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md`:

> The kernel sets that position behind the chunk's commit and ahead of its acknowledgement, so a chunk that commits while
> its acknowledgement fails counts as reached. A take that reports no commit reads `Position::START`.

A spared chunk sets the stored position with no commit, also ahead of its acknowledgement. Its take therefore counts as
reached at that position, also where the acknowledgement fails, and a due wait is timed out behind it as behind a commit.
`Position::START` now stands for a take in which no chunk reported a position. The doc of `Worker::reached` in
`crates/tod-kernel/src/worker/mod.rs` speaks of a take that committed no chunk, and this exception holds for it too.

These entries stand as written, since the verb and the drill `stop-intake` commit as before: 171, 173 and 221, and 10 and
11 of the reference kernel.
