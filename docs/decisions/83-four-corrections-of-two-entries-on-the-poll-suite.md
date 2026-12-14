# Four corrections of two entries on the poll suite
Area: Ports

This entry corrects six sentences of two entries of ticket #76 on `conformance_polls`: "The poll suite keeps two
live runs side by side" (`76-the-poll-suite-keeps-two-live-runs-side-by-side.md`) and "The poll suite checks its
last reply and answers one run beside a second asking run"
(`76-the-poll-suite-checks-its-last-reply-and-answers-one-run-bes.md`). Both files keep the bytes they landed
with, and every other line of the two entries stands. Each sentence below is given whole, as it reads with its
correction. The checks that ticket #83 adds to the suite stand in "The poll suite reads the idle run beside an
older asking run and two repeated submits"
(`83-the-poll-suite-reads-the-idle-run-beside-an-older-asking-run.md`).

The first two corrections are of "The poll suite keeps two live runs side by side".

**A refused call.** The sentence on the three refused calls reads: "The three refused calls of the ticket's
step 6, `poll`, `answer` and `stop` under an id with no accepted work, stand before the second run's `stop`, and
the suite polls the second run for request 1 after each of them, so a refused call whose effect shows in that
run's next poll fails the suite." The landed sentence ends "so a refused call that ends, answers or changes that
run fails the suite". Behind each refused call the suite reads the second run by one poll for request 1, so it
fails the effects that this poll shows. The landed words also cover an effect that leaves that poll as it was,
and such a call passes.

**What stays unseen.** The entry's last sentence reads: "A fresh `submit`, a `stop` of another run or a repeated
`submit` that ends or disturbs the idle run's peer, by an adapter whose record of that run stays `Idle`,
passes." The landed sentence names the fresh `submit` alone. Its ground, that the suite reads the idle run
through `poll` alone and that an `AskThenHang` peer shows nothing after its reply, holds the same way for the
two other calls behind which the entry has the suite poll an idle run: the `stop` of an asking run and a
repeated `submit`.

The other two corrections are of "The poll suite checks its last reply and answers one run beside a second
asking run".

**An answer that reaches another run.** Two sentences name three adapters by the run that an answer reaches,
and each adapter gains the clause that it takes that run's request out of its record. The first reads: "An
adapter that delivers an answer to the newest run with the number outstanding, and with it takes that run's
request out of its record, fails at request 2's digest, and one that delivers it to every such run, and with it
takes each such run's request out of its record, fails at the poll after the `Echo` run's end; two faults of
the unit cases' wrapper are those adapters." The second reads: "An adapter that delivers each answer to the
oldest asking run, and with it takes that run's request out of its record, passes the answers to the `Echo` run
and fails this one; one fault of the unit cases' wrapper is that adapter and fails the suite at the poll of the
older run." The landed sentences name the delivery alone. Each of the wrapper's three faults reaches a run by
an `answer` call to the inner runner under that run's id, so the run loses its request in the record as it
receives the reply. The poll after the `Echo` run's end and the poll of the older run each read the record of an
`AskThenHang` run, and by the entry's own paragraph on what stays unseen, a copy of a reply that an adapter
writes to that silent peer while its record keeps request 1 outstanding passes. So the adapters that fail at
those two polls are the ones that take the request out of the record.

**The run under the fourth id.** Two sentences name the run that the suite submits under its fourth id as "the
fourth run" in three places, and each place reads "the run under the fourth id". The first reads: "The answer to
the run under the fourth id names the newer of two: the suite submits the fourth id and reads its request 1
while the second `AskThenHang` run has request 1 outstanding, answers the run under the fourth id, and requires
the older run's request outstanding and the run under the fourth id `Idle`." The second reads: "The fourth
submission and its answer stand before the second `AskThenHang` run's `stop`, and that `stop`, the repeated
submissions of the stopped runs and the `stop` of the run under the fourth id follow." The entry counts its
`AskThenHang` runs as the first and the second, and "the fourth run" counts the runs of every script in one row
beside that count: the run under the fourth id is itself an `AskThenHang` run. The name by the id is the one
that the first of these sentences opens with, and the one that the suite's doc and the entry of ticket #83
named above use.
