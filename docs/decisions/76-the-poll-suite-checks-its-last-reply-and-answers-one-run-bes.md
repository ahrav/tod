# The poll suite checks its last reply and answers one run beside a second asking run
Area: Ports

`SuiteScript::Echo`'s peer exits after reply number `asks` only where that reply is `Correlation` with the id
of reply 1. Issue #76 has the peer exit after reply number `asks` whatever it holds, so a runner that changed
the last reply passed `conformance_polls`: the peer's requests and its end are all the suite reads through the
trait. After any other `Correlation` reply the peer asks with that id's digest, and after a reply of another
variant it stays live and idle. The suite answers request 3 with the id of reply 1. A runner that delivers
reply 1 again in place of reply 3 still passes.

`conformance_polls` starts its first `AskThenHang` run and reads its request 1 behind step 1, before the first
accepted answer to the `Echo` run, so each of the `Echo` run's three accepted answers arrives while the
`AskThenHang` run has request 1 outstanding. The `Echo` peer's requests 2 and 3 carry the digests of replies 1
and 2 and its exit follows reply 3, so the suite reads from the answered run's own peer that each reply reached
it, and after the `Echo` run's end it requires request 1 still outstanding on the `AskThenHang` run. Those
answers name the older of two asking runs. An adapter that delivers an answer to the newest run with the number
outstanding, and with it takes that run's request out of its record, fails at request 2's digest, and one that
delivers it to every such run, and with it takes each such run's request out of its record, fails at the poll
after the `Echo` run's end; two faults of the unit cases' wrapper are those adapters. The second `AskThenHang` run is
submitted after the first has its answer, as "The poll suite keeps two live runs side by side"
(`76-the-poll-suite-keeps-two-live-runs-side-by-side.md`) states, so the first run's answer arrives while no
other run asks.
The answer to the run under the fourth id names the newer of two: the suite submits the fourth id and reads its
request 1 while the second `AskThenHang` run has request 1 outstanding, answers the run under the fourth id, and requires
the older run's request outstanding and the run under the fourth id `Idle`. An adapter that delivers each answer to the
oldest asking run, and with it takes that run's request out of its record, passes the answers to the `Echo` run
and fails this one; one fault of the unit cases'
wrapper is that adapter and fails the suite at the poll of the older run. The fourth submission and its answer
stand before the second `AskThenHang` run's `stop`, and that `stop`, the repeated submissions of the stopped
runs and the `stop` of the run under the fourth id follow. The suite keeps its parameters, its four armed submissions in their
order and every assertion the ticket lists.

What stays unseen, since an `AskThenHang` peer shows nothing after a reply: for the answer that names the
newer of two asking runs, both runs are `AskThenHang`, so the suite reads the adapter's record of each id and
not which peer received the reply; and a copy of a reply that an adapter writes to the silent `AskThenHang`
peer while its record of that run keeps request 1 outstanding passes.

The overlap rule of `submits_once` starts its eight threads through the private `released_together`. The
starting thread holds a lock until every start has returned, and each started thread reads a flag under that
lock before it waits at the one `std::sync::Barrier`. After a refused start the started threads return with
no submission and the rule panics; before, they waited at the barrier and the suite hung.

The three refused calls of the ticket's step 6, `poll`, `answer` and `stop` under an id with no accepted work,
stand before the second `AskThenHang` run's `stop`, where that run has request 1 outstanding, and the suite
polls that run for request 1 after each of them. The calls are moved and stand once, so each refusal is one
assertion that one fault of the unit cases' wrapper fails at its message; the `submit` under that id still
follows them and answers `New`, as the ticket's step 6 orders. The suite then answers the fresh run's request 1
and requires `Idle`, so a refused answer that used up number 1 fails, and it polls the run after the last
`stop` for `Ended(Stopped)`, so a `stop` that returns `Ok` and keeps the run fails. `Runner::stop`'s doc holds
its sentence on a poll after `stop` to the id `run` where it holds accepted work when `stop` is called: under
an id with no accepted work `stop` is `Refused` and the id stays free. The public doc of `conformance` names
the five ids that the submit suite leaves accepted.
