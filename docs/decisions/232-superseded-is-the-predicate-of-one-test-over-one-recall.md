# Superseded is the predicate of one test over one recall
Area: Ports

The test `acceptance::p9::current_fact_used_changed_fact_superseded` of the kernel crate reads the contract's
sentence "Factual memory uses the current fact and supersedes a changed one" over the `Memory` port as it stands.
The earlier fact is the claim stored first, which the sentence calls the changed one; the current fact is the claim
the change writes. "Superseded" is the predicate `superseded` of the test file, and no record, enum, field or
sentence of a port changes for it.

**The predicate.** Over one recall, a claim `X` is superseded where (1) `X` is `Disputed`, and some claim `Y`
(2) has another id than `X`, (3) is `Verified`, and (4) its first evidence entry (5) stands in `X`'s evidence
behind `X`'s own first entry; (6) `X` and `Y` come from the same recall. Neither `created_at` nor the order of ids
decides, since the current fact's time may stand before, at or after the earlier fact's, and the test runs all
three. The test judges three conjuncts: a later `Disputed` claim whose only evidence entry is the current fact's
source judges (5); a later `Claimed` claim whose evidence is another source and then the current fact's source
judges (1); and the predicate over the two `Disputed` claims alone, true for neither, judges (3). Conjuncts (2),
(4) and (6) stand on reading the source.

**The change is two writes, in one order.** The keeper remembers the current fact as a new `Verified` claim whose
first evidence entry is its own source, then remembers the earlier claim under its own id as `Disputed` with the
current fact's source appended behind its evidence. A reader between the two writes recalls two current facts and
never none. No test judges this order: a keeper that marks first and writes the current fact second turns no case
red, since `Memory` gives a test no point between two writes.

**Two duties that no type enforces.** A fact's first evidence entry is its own source, and the mark is appended
behind it. `Claim::evidence` is a list of references with no role per entry, so each writer of a fact behind the
port keeps both duties. The predicate reads both: a fact whose source stands second, or a mark set first, reads
as no change.

**Three readers of a claim's state bind nothing here.** The record store's result index (`IndexEntry::ResultOf`,
which a `Verified` or `Disputed` claim enters), the finish's protected check in `tasks/finish.rs` (which refuses a
finish whose counted result is `Disputed`), and the gate's rule for a flagged claim (`flagged_elsewhere` in
`gate/mod.rs`, which denies an untrusted claim that is not `Verified` to other scopes) each give `Disputed` a
meaning for claims in the record store. This reading binds none of them. Every fixture claim of the test has an
event as each evidence entry and `untrusted_origin` false, so none has the shape the gate flags or the finish
counts.

**Five facts of `Memory` as it stands, which the reading rests on.** A claim is replaced whole by its id, with no
authority check. A recall is whole or a refusal. A recall promises no order, so the test rotates each recall
through every count below its length and every claim stands first once. The order of a claim's evidence is kept.
Two claims are written by two calls, with no atomic write of both.

**Reach.** The reading covers one change of one fact behind the `Memory` port. A chain of changes, a stored
successor on a claim and one atomic write of both claims stand outside it; each needs a port sentence or a record
field, which the decision panel rules on first.

**Courses not taken.** Reading `Disputed` alone as superseded makes every disputed claim superseded, the later
`Disputed` claim among them. Reading the newest claim as current makes the answer depend on `created_at`, which
the scenario sets before, at and after the earlier fact's time. A new state or a successor field would change a
frozen record.
