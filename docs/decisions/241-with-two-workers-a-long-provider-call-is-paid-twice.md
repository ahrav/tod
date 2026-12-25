# With two workers a long provider call is paid twice
Area: Kernel verbs

Decision D8 of the specification in issue 239. No line of `Kernel::provider_call` keeps the task's lease through the
send. The condition is one worker a store. Under it a call that outlasts the lease's term of 30,000 ms loses nothing: a
renewal judges the token and the task's state and no expiry, so the one holder renews its own expired lease.

**The limit.** With two workers on one store, a call still in flight past the lease's expiry lets the second worker claim
the task inside the call. The worker renews once 20,000 ms or less of the term remain, so a call of about 20 s can
already reach that point. The first call's output and charge are stored once, the release guard answers `LeaseLost`, and
the first run reads no byte of the answer. The second worker's session runs from the record and asks again. So the
provider request is sent twice and paid twice.

No ledger operation is dispatched twice: a fenced commit of the run that lost its lease applies nowhere. The
specification of the runner's host side (issue 72) has a takeover's successor finish from the record alone, and that
holds here: the second session takes a new run id and a new reservation, and reads nothing of the first.

The case `acceptance::p5::a_provider_answer_is_withheld_where_its_authority_ended` pins the first call's side: a claim
granted inside the send, the output and the charge once, `LeaseLost`, and the old lease refused afterwards.

**The way back.** The form that keeps the lease has the request commit put the task row with the expiry at the store's
time plus a constant term, and the verb renew behind the settle. It gives the lease's expiry a third writer and leaves a
task unclaimable for up to that term behind a host killed inside a call. It comes back with two workers on one store, or
with figures of sessions that a lost lease ended inside a call. No report gives those figures today: the service reads
that a pass ended and drops the cause. So the second condition needs a count of that cause first.
