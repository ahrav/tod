# The poll suite reads the idle run beside an older asking run and two repeated submits
Area: Ports

This entry adds to "The poll suite keeps two live runs side by side"
(`76-the-poll-suite-keeps-two-live-runs-side-by-side.md`); the checks it names come from ticket #83, which runs
`conformance_polls` over real children, and stand ahead of the adapter that the suite holds to them.

Behind the first `Idle` poll of the run under the fourth id, the suite polls that run a second time and requires
`Idle` under a message of its own, and then polls the second `AskThenHang` run for request 1 under a message of
its own. The run under the fourth id is the newer idle run beside an older asking run, where the three `Idle`
polls of the first `AskThenHang` run read an idle run beside a newer asking run. A runner that answers a
consecutive poll of an idle run with the outstanding request of an older run fails at the second poll, and a
runner that answers `Idle` to a poll of an asking run behind an `Idle` poll of a newer id fails at the poll of
the second `AskThenHang` run.

Behind those polls and ahead of the `stop` of the second `AskThenHang` run, the suite submits that asking run
again and then the exited `Echo` run, unarmed. Each answers `Duplicate`, and behind each the suite polls the run
under the fourth id for `Idle` and the repeated run for its state: request 1 for the asking run and
`Ended(Exited)` for the exited one. A runner whose repeated `submit` of a live or an ended run ends the idle
run, ends or hides the asking run or restarts the exited run fails at one of those four polls, each under its
own message. The polls read reported states, so an asking run restarted to the same request 1 polls as it was
and stays outside what these checks observe.

The unit cases' wrapper holds a control for each new message. `SecondIdlePollReadsAnOlderAsker` reads another
run's request only where that run was submitted before the polled one, so it passes the three polls of the
first `AskThenHang` run and fails the second poll of the run under the fourth id.
`IdlePollOfANewerIdHidesARequest` hides a request only where the id of the `Idle` poll before it was submitted
after the polled id, so it passes the polls behind the first `AskThenHang` run's `Idle` polls and fails the poll
behind the run under the fourth id. `RepeatBesideAnIdleRun` acts at a repeated `submit` of a run in a named
state while another run's log ends with an accepted answer: it stops the idle runs, or it stops an asking
repeated run and restarts an ended one. Its four arms over an asking and an exited run fail at the four new
messages. It has two arms over a stopped run: the one that stops the idle runs fails at the poll before the last
`stop` under the message "a stop of an asking run and the repeated submits behind it leave an idle live run
Idle", and the one that restarts the stopped run fails at the poll behind its repeated `submit` under "a
repeated submit of a stopped run restarts nothing and keeps Stopped". That second arm guards a check that stood
before these changes, so it fails the suite as it stood then as well. The
arm of `IdlePollOfAnotherIdHidesARequest` records its `Idle` answer as the latest `Idle` poll, as the wrapper
does for every `Idle` poll it returns. Each control was also run against the suite as it stood before these
checks: the controls of the five new messages pass that suite, so each new check is what turns its control red.

The two nested `stop` calls of the unit cases, inside a peer's move and inside a factory, each first require the
runner's lock to be free, under the message "the callback runs with the lock released".
