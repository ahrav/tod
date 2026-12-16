# Superseded is the predicate of one test over one recall
Area: Ports

The test `acceptance::p9::current_fact_used_changed_fact_superseded` of the kernel crate reads the contract's
sentence "Factual memory uses the current fact and supersedes a changed one" over the `Memory` port as it stands.
The earlier fact is the claim stored first, which the sentence calls the changed one; the current fact is the claim
the change writes. "Superseded" is the predicate `superseded` of the test file, and no record, enum, field or
sentence of a port changes for it. The run, `answer` of the test file, recalls the subject's claims and answers
with the statement of every `Verified` one; the keeper, `change`, writes the change.

**The predicate.** Over one recall, a claim `X` is superseded where (1) `X` is `Disputed`, and some claim `Y`
(2) has another id than `X`, (3) is `Verified`, and (4) its first evidence entry (5) stands in `X`'s evidence
behind `X`'s own first entry; (6) `X` and `Y` come from the same recall. `superseded` numbers its conjuncts so.
Neither `created_at` nor the order of ids decides: the test runs the current fact's time before, at and after the
earlier fact's, and mints each claim's id at its claim's time, so both orders of the two facts' ids occur at every
seed. The test judges three conjuncts, each by one row that the predicate without it gets wrong: a later
`Disputed` claim whose only evidence entry is the current fact's source, which (5) alone keeps from being
superseded; a later `Claimed` claim whose evidence is another source and then the current fact's source, which
(1) alone keeps from being superseded; and the predicate over the two `Disputed` claims alone, where (3) alone
keeps the earlier claim from being superseded. A weaker form of one of the three that each row still reads as the
full conjunct passes the test: (1) read as "not `Claimed`", (3) read as "not `Disputed`", or (5) read as "some
entry stands behind `X`'s first". Those forms stand on reading the source, as do conjuncts (2), (4) and (6).

**The change is two writes, in one order.** The keeper remembers the current fact as a new `Verified` claim whose
first evidence entry is its own source, then remembers the earlier claim under its own id as `Disputed` with the
current fact's source appended behind its evidence. A recall between the two writes holds two `Verified` claims of
the subject and never none. No test judges this order: the test recalls before `change` and after it, and a keeper
that marks first and writes the current fact second turns no case red. A `Memory` wrapper that recalls inside
`remember` would see the state between the two writes.

**Two duties that no type enforces.** A fact's first evidence entry is its own source, and the mark is appended
behind it. `Claim::evidence` is a list of references with no role per entry, so each writer of a fact behind the
port keeps both duties. The predicate takes both as given: it compares `Y`'s first evidence entry with the entries
of `X` behind `X`'s first, whatever each entry stands for.

**Three readers of a claim's state bind nothing here.** The record store's result index (`IndexEntry::ResultOf`,
which a `Verified` or `Disputed` claim enters), the finish's protected check in `tasks/finish.rs` (which refuses a
finish where a `Disputed` claim cites a counted link's copy as its first evidence entry, whatever stands beside
it), and the gate's rule for a flagged claim (`flagged_elsewhere` in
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
`Disputed` claim among them. Reading the newest claim as the one to answer with makes the answer depend on
`created_at`, which the scenario sets before, at and after the earlier fact's time. A new state or a successor
field would change a frozen record.
