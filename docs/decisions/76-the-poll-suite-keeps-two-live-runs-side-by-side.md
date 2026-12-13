# The poll suite keeps two live runs side by side
Area: Ports

`conformance_polls` starts its second `AskThenHang` run while the first one lives. Issue #76 lists the suite's
assertions one run at a time, so its sentence that one id is one run had no check: a runner whose `poll`,
`answer` or `stop` under one id reads or ends the run of another id passed the suite, since no assertion read
one run while another lived. The first run has its answer and polls `Idle` when the second run is submitted.
The suite checks that the first run polls `Idle` again behind that fresh `submit` and the second run's first
hand-over, so a runner that ends idle live runs on a fresh `submit` fails, and that the second run's request
stays outstanding through the first run's `stop`, its refused `answer` under an answered number and its second
`stop`, which keeps the cause `Stopped`. The poll behind that hand-over is three polls in a row, each `Idle`,
so a runner that answers a consecutive poll of an idle run with another run's outstanding request fails, and
directly behind them the suite polls the second run for request 1, so a runner that answers `Idle` to a poll
of an asking run behind an `Idle` poll of another id fails.
The first `AskThenHang` run is itself submitted behind step 1, while
the `Echo` run has request 1 outstanding, and the suite requires its request 1 outstanding after the `Echo`
run's three accepted answers, its end and the calls behind that end.
The three refused calls of the ticket's step 6, `poll`, `answer` and `stop` under an id with no accepted work,
stand before the second run's `stop`, and the suite polls the second run for request 1 after each of them, so
a refused call whose effect shows in that run's next poll fails the suite. The `submit` under that id still follows them and
answers `New`; its run hands over request 1, polls `Idle` after answer 1 and polls `Ended(Stopped)` after its
`stop`, so a refused answer that uses up number 1 and a refused `stop` that turns the later `stop` into a call
with no effect both fail. That `submit` and the answer to its run stand before the second run's `stop`, so the
second run and the run under that id have request 1 outstanding together, and the suite requires that the
answer to the newer run leaves the older run's request outstanding. Directly before the `stop` under that id
the suite polls its run once more and requires `Idle`, so a runner whose `stop` of an asking run, or whose
repeated `submit` of a stopped run, ends an idle live run fails. The suite keeps its parameters, its four
armed submissions in their order and every assertion the ticket lists; the start of the further run and its
first hand-over stand before the first run's `stop`. An adapter over real children holds two children at once
while the suite runs.

What stays unseen: the suite reads the idle run through `poll` alone, and an `AskThenHang` peer shows nothing
after its reply. A fresh `submit`, a `stop` of another run or a repeated `submit` that ends or disturbs the idle
run's peer, by an adapter whose record of that run stays `Idle`, passes.
