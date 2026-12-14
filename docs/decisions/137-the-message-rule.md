# The message rule
Area: Tasks, ledger and gate

The host admits an owner-bound operation only where its stored bytes carry a header for the leased task and its
scope. An operation written by this kernel's verbs passes while its task stays in the scope it was written
under; the check exists for every other writer: a fixture, an import, a migration, a host tool, a kernel of
another build on the same store. The mark establishes the header's two ids and nothing else; that the body is
stripped is the writer's property ("The hidden set, its cost and the first channel adapter's duties",
`137-the-hidden-set-its-cost-and-the-first-channel-adapter-s-duti.md`).

**The reserved id.** An effect is owner-bound where its destination id equals `tod_core::message::OWNER`, the
text `owner`, by byte equality and nothing else: `Owner`, `owner` followed by a space and `owners` are other
destinations. One function of the core, `is_owner_bound`, answers it, and the kernel calls it at two moments,
the intent and the mark, since an operation holds no effect kind. A scope's chain must grant `owner` like any
destination, with no implicit grant and no exemption, so a scope stays quiet toward the owner until a host
grants it. The limit: a deployment that reaches the owner through another id sends bytes with no header and no
strip, and the kernel cannot see it. The first channel adapter registers under `owner`. Weighed: reserved
effect kinds, which a run evades by naming another kind; a field of `Authority` or of `Operation`, each a
further change of the frozen contract.

**Format 1.** The envelope is the format number 1 as one byte; the task id's 16 bytes and the scope id's 16
bytes, each most significant first, as `to_bytes` gives them; the label as one length byte and its 1 to 64
bytes; then the body to the end, with no length of its own. A header is 35 to 98 bytes. For the task id `01 02
.. 10`, the scope id `11 12 .. 20`, the label `ops` and the body `hi` the envelope is `01`, the 32 id bytes,
`03 6f 70 73`, `68 69`: 39 bytes. The format number covers the header's bytes and the values its three types
accept; a change of any of them takes the next number, and a later reader keeps format 1 while a stored
operation that can still be sent holds one. The writer, `envelope`, takes a task id, a scope id, a `ScopeName`
and a run's bytes, strips the body, cannot fail, takes no destination, and its bytes depend on those four
inputs alone.

**The reader.** `read` returns an `Option` of a `Message`: the task id, the scope id, the label as a
`ScopeName`, and the body as the bytes behind the header, borrowed and unjudged. It returns `None` for empty
bytes, for format 0, for a format it does not know, for bytes that end inside the header and for a label that
`ScopeName` refuses, and it never panics. It judges no body: a right header before an ill-formed byte reads,
with that byte as its body.

**The label.** The label is a copy for display: the name the scope held when the intent was planned, read from
the scope row as stored, with no well-formedness judged there. No reader resolves a scope from it or compares it
with a scope's current name; the scope id names the scope. The intent's commit checks no version of the scope
row, since the planning function keeps its signature, so the label is the name the row held at that read.

**At the intent.** For an owner-bound request, the ledger's one planning function reads the scope row of the
leased task's own scope behind its two early answers (no plan for an operation past `Intended`; `OutOfRange` for
a replacement that leaves too few versions) and ahead of the payload's put, and stores the envelope of that
task's id, its scope id, the row's name and the request's bytes. `payload_hash` names the envelope, the bytes
the destination receives, and the run's own bytes are stored nowhere. The read judges no grant and no
well-formedness; it compares the row's compartment with the task's ("A scope row of another compartment",
below). An absent scope row returns `NotFound` with the scope's key and no commit, and a call of one effect, a
`request_effect` or a step that holds that effect alone, has then put no payload. A step of several effects
plans them one at a time, so a refusal of a later effect can leave the blob of an earlier one stored under no
record; planning every effect of a step ahead of its first put stands on the kernel's follow-up list, and until
that split of `plan_effect` lands a step of several effects departs from the sentence of
`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md` that within one plan every refusal the
kernel judges stands before the first blob put.
`request_effect` and a step's effects both call the function, so both paths wrap, and a request that replaces
the task, the scope or the payload of an `Intended` operation builds the envelope again from the requesting
task. An operation's id derives from its destination and its compartment, so a stored `Intended` row under the
id with another destination or another compartment is one that no verb writes. Where the stored row and the
request stand on two sides of `owner`, the replacement returns `Unavailable` before this call puts its payload,
since the wrap would follow one side and the send the other; the answer repeats on each call that reaches this
check over the same rows. A stored operation of another compartment than the
task's answers `WrongTask`, a kind a caller does not retry, in the row load that both verbs share, ahead of this
function and for every destination (`63-a-stored-operation-of-another-compartment-takes-no-intent-an.md`); the
lead ruled that kind for the row where this ticket met ticket 63's gate. The function's own comparison of an
owner row's compartment, which no verb reaches behind that load, stands on the kernel's follow-up list.
`61-the-publisher-s-rules-one-write-across-holders-unknown-as-a.md` left out a refusal inside `plan_effect`
because both callers load the row by the id they derive; this check judges the row's destination and compartment
fields under that id, which since this rule decide the payload's form and its place. A replacement where neither
side is `owner` keeps the stored row's destination, as before. For every other destination the function reads no
scope row and stores the run's bytes.

**A scope row of another compartment.** `bind` gives a task the scope and the compartment of its event, which
intake copies from the source's cursor, so a task can stand in a compartment other than its scope row's.
`payload_hash` covers the label, and the run knows every other byte of the envelope, so a hash that the run
reads would let it test guesses of a name stored in a compartment that its read set may leave out. For such a
task the planning function answers `Unavailable` behind the scope row's read and ahead of the payload's put, for
a new intent and for a replacement, through `request_effect` and through a step's effects: a call of one effect
stores no payload (a step of several can leave an earlier effect's blob, as at the intent above), no commit is
made, and the wake context lists no operation whose payload hash derives from that name. A scope row can also
leave the task's read set behind the intent, by a host's write that moves or renames it, so `Kernel::read` and
`wake_context` hand a run each operation to `owner` through one shared view that leaves `payload_hash` out, with
the hash of the empty byte string in its place, while the stored row keeps the envelope's hash: a run cannot
test a scope's name against the digest once it cannot read the scope's row. The view withholds `payload_hash`
alone and hands a run a destination's receipt as stored, so that guarantee holds where the adapter under `owner`
gives a receipt that holds no byte derived from the payload or its hash, its sixth duty in
`137-the-hidden-set-its-cost-and-the-first-channel-adapter-s-duti.md`. The view changes the wake-context rule of
`57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md`, by which the value equals a filter over
the store, and of `57-pending-event-ids-of-any-compartment-the-task-row-in-the-wak.md`, which holds that rule in
full: the operations to `owner` that `wake_context` lists differ from the stored rows in `payload_hash` alone,
and every other field of theirs and every other destination's row are listed as stored.
The view withholds the digest alone,
as the decision panel's dissenting seat measured: the operation's envelope, with the scope row's name in clear,
stays in the blob store of the task's compartment, and its send goes on. The intent's check compares the two
compartment fields and walks no chain. The kind was taken as `Unavailable` because this branch's mark then
answered it for an owner operation whose compartment differs from its task's, and the intent for a stored owner
row of another compartment. Ticket 63's gate, which landed first, answers `WrongTask` for an operation row of
another compartment at the mark and at the intent, ahead of both, so `Unavailable` names one mismatch alone,
that of a task and its scope row, and `WrongTask` names that of an operation row and its task. The limit, for
that one check of the scope row: the answer repeats
on each call that reaches this check over the same rows, since no verb moves a task or a scope row to another
compartment, and a caller that retries `Unavailable` retries it. Weighed: `Denied(Read)`, the gate's kind, which
a caller does not retry; the check compares two fields and judges no read set, so a task whose chain reads both
compartments would be answered a denial it did not earn. The check departs from the ticket's sentence that the
read judges no authority, since it judges the row's compartment: the decision panel did not hold the decline of
the review's finding on the hash.

**At the mark.** `dispatch` keeps its answers in their order through the publish check: the absent task, the
cancelled task, the fence, the absent operation, another task's operation, the state-only answers, then the
chain's denial, which loads no payload. Behind the publish check and ahead of the lookup of a send again, for an
owner-bound operation alone, it loads the payload and calls the reader. It requires the header's task id to be
the leased task's id and its scope id to be the `scope` of that task's stored row. It compares the label with
nothing and neither decodes nor judges the body. A failure returns `Denied(DenialKind::Publish)` through the
publish denial's own confirmation: the answer stands where the rows the pass read still hold their versions, and
else the pass runs again. Nothing is written, looked up or sent, for a first send and for a send again. The
bytes handed to the destination are the bytes the check loaded. With ticket 63's gate the publish check is the
gate's admission (`63-allow-block-and-defer-at-dispatch.md`): a block and a defer both answer `Denied(Publish)`
through that confirmation and load no payload, and the header check stands behind an allowed send.

**The confirmation of a send again.** A send again confirms that the rows the pass read (the task's, the
operation's and each scope's of the chain) still hold their versions behind the payload's load and the header
check and immediately ahead of its lookup; where one changed, the pass runs again and makes no lookup. So a row
that changes during the payload's read is seen before the lookup, and an absent or unreadable payload answers
`PayloadMissing` or `Unavailable` with no version check ahead of it, as for a first send. The confirmation first
stood ahead of the payload's load. There a task moved, or a grant withdrawn, during that load still reached the
lookup, and a held write then confirmed the operation over rows that no longer admitted the send. A destination
other than `owner` loads no payload ahead of its lookup and keeps its order.

**Two orders change for `owner`.** A `Dispatched` operation whose write the destination holds and whose payload
is absent or unreadable answers `PayloadMissing` or `Unavailable` where the held write confirmed it before; a
reconcile still confirms it. An operation with too few store versions left and such a payload answers those
errors where `OutOfRange` answered before. `reconcile`, `reconcile_task`, `record_receipt` and the outcome's
commit read no payload and stay as they were. These two orders change, for `owner` alone, the precedence of `dispatch`'s answers that
`11-a-send-mark-takes-three-store-versions-of-its-operation.md` records, including where `OutOfRange` stands, and
the lookup of a send again ahead of its mark and the confirmation of a held write that
`61-the-publisher-s-rules-one-write-across-holders-unknown-as-a.md` records; every other destination keeps the
order of the 11 entry, which the code holds. At the mark, an operation whose compartment differs from its
task's answers the gate's `WrongTask` where another task's operation answers, for `owner` as for every
destination (`63-two-facts-on-a-task-record-what-it-took-in-and-read-and-read.md`); this ticket's own
`Unavailable` for that row, which stood behind the publish check, left the mark where the two tickets met. The header check adds a cause behind the `Denied(Publish)` of `7-six-asserted-refusals-and-notbuilt.md`.

**The reply.** A reply binds to a task when its stored event names that task: `bind` returns the task an event
names after one read of the event's row, with no commit and no read of a task row, and the kernel's ports hold
no model port. Binding checks nothing about the task and changes no scope, task or grant. A task id is an
address and no credential: whoever can write an arrival to a source can name any task. Whether a reply is the
owner's word is decided by the source's authentication of its sender, which this increment does not build.

**What a publish denial's read leaves unexplained.** An operation to `owner` without a valid header is a cause
behind `Denied(Publish)` that rests on one operation's stored bytes, and a read of a publish denial from a task
and a destination does not take those bytes, so such a read, once the kernel holds one, does not explain this
cause.

**A task moved by a host write.** A task that a host write moves to another scope fails the check at every mark
for its `Dispatched` messages to the owner, since their headers name the scope they were written under.
`cancel_task` is the way out.

**Weighed and not built.** A comparison of the label with the scope's current name at the mark, which would
strand a dispatched operation after a rename.

**When the owner reads a host-written header before a stripped body.** A message reaches the owner with a
host-written header and a stripped body where all four hold: every owner-bound operation is written by this
kernel's verbs; the channel is wired under `owner` alone; the adapter meets its duties; and the run has no
other path to the channel.
