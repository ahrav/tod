# Two facts on a task record what it took in and read, and `read` commits them
Area: Tasks, ledger and gate

Decision 13 of the tasks, ledger and gate specification, which the decision panel ruled, gives `Task` two
facts. This entry extends "The nine records keep one plain form, frozen at the seal": `Task` gains
`exposed: bool` and `read_private: bool`, in that order, after `lease_expires_at` and before the four common
fields. `Task::new` keeps its five parameters and assigns `false` to both, so every existing constructor gives the
default that entry asks of an added field. It answers "The rules that keep stored bytes stable": the stored form is
positional and stays at level 1, and the two fields stand before the common fields, which that entry allows until
the first store that outlives a test run. A store written before this change is discarded, since neither the
stored form nor a store's open tells the two shapes apart. An older task body is refused where either of the first
two bytes of its `scope` id is neither 0 nor 1, or where its `created_at` is below 16384 ms (one or two varint
bytes); another older body can decode with its later fields shifted, as a different task. The goldens
`task_plain` and `task_full` take their new bytes beside this entry, with both fields true in the full one, and the
pinned field list of `crates/tod-core/tests/records.rs` is the test that tells the two fields apart. The record
module's text on where an added field stands says the same.

**What sets each fact.** No kernel commit lowers either: every put of an existing task starts from the row the
verb read, so a claim, a renewal, a cancel, a takeover and a settlement keep both.

- `bind` stores `exposed` true and `read_private` false on the task it creates from an event. A task that `bind`
  returns for a wait, or for an event that already names it, keeps its row.
- `read` sets the facts its served record owes. The closure of a served record is the record and, for a note,
  every row its citation walk loads. A claim's evidence and subject, a note's subjects, an event's subjects and the
  rows of the scope chain stand outside it; a scope row that a read names or a note cites counts by its own
  compartment. `exposed` is owed where the closure holds an event, of any source, kind, status or binding, or a
  claim with `untrusted_origin` true, in any state. `read_private` is owed where a closure row's `compartment`
  differs from the `compartment` of the actor's task row: private is every compartment but the task's own. Which
  data sits in which compartment stays with the repository's owner.

**The order of `read`.** One pass judges, then the versions of every row the pass read are compared, then the
facts the row lacks are committed, and only then is the record returned. The fact commit is one put of the
actor's task row under the version the pass read, beside a check of the version of each scope of the chain the
pass judged; both facts go in one put where both are new. The checks hold the chain from the judgment to the
commit, as the dispatch mark holds it for a send: an owner's commit to any scope of the chain after the judgment,
a revoke that changes the scope row alone among them, fails the fact commit, and the next pass judges the changed
chain and answers `Denied(Read)` with no fact stored where the grant is gone. The walked rows take no check, since
the version comparison before the commit holds them. A fact commit holds one put and one check for each scope, so
the deepest chain whose fact commit fits `TRANSACTION_BOUND` (64) holds 63 scopes, 63 checks; a deeper chain's
fact commit is refused as invalid, and the read answers `Unavailable` and serves and stores nothing. At 61 scopes,
the deepest chain whose dispatch mark fits (the fence, the task's check, 61 scope checks and the operation's put),
the fact commit holds 61 checks and the put. A read whose facts the
row already holds commits nothing, so a task costs two fact commits at most, and a denied read commits nothing;
the comparison of every row such a read used, each scope of the chain among them, stands between its judgment and
its answer, and a changed version starts a fresh pass.
A conflict of the fact commit starts a fresh pass and counts toward `ATTEMPTS`, after which the call returns
`Contended`; any other failure of that commit returns `Unavailable`. Neither serves the record, and neither is
`Denied(Read)`. A stored fact with no served record is legal and fails closed. The rule binds an actor in every
state, with no lease, and the new `read` loads no scope row the old one did not.

This replaces the sentence of "The reference kernel's verb bodies" on `read` where it differs: `read` now commits,
and can fail on that commit. It names the fact commit, beside the receipts and the outcome commit of a send whose
mark committed, as a commit that a lost lease does not stop: the put carries no fence, so a holder whose token a
later grant passed still commits the facts its read owes, as "The publisher's rules" already says of the gate's
unit. It also answers the open sentence of "Two refusals the integrity cases add to `dispatch` and `read`" on how
the facts are stored: in the task row, where the dispatch mark reads them. The facts do not pass to a child task
or to another task that takes over an intent, and a wait or an operation one task stores is served to another task
of its compartment with no fact; that stated limit is the specification's OQ7.

**Why a fact stands in the row.** The facts stand in the row whose version the dispatch mark checks, so a private
read committed between a dispatch's admission and its mark fails that mark, and a kernel handle keeps no fact
between calls. Trace entries were weighed and left, since `read` carries no run id.

**Two rows the gate refuses.** `read` answers `Denied(Read)` for an actor whose task row fails
`Task::is_well_formed`, one lease field set without the other, before it loads any other row, and the dispatch
mark answers `WrongTask` for an operation whose `compartment` differs from its leased task's, before any lookup
or payload read. No kernel verb writes such a row into a store that holds none: `Task::new` sets neither lease
field, `claim` sets both, `renew` moves the expiry of a row the fence passed, and `plan_effect` alone builds an
operation, in its task's compartment.
