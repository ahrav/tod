# The poll suite keeps two live runs side by side
Area: Ports

`conformance_polls` starts its second `AskThenHang` run while the first one lives. Issue #76 lists the suite's
assertions one run at a time, so its sentence that one id is one run had no check: a runner whose `poll`,
`answer` or `stop` under one id reads or ends the run of another id passed the suite, since no assertion read
one run while another lived. The suite now checks that the first run polls `Idle` while the second run has
request 1 outstanding, and that this request stays outstanding through the first run's accepted answer, its
`stop`, its refused `answer` under an answered number and its second `stop`, which keeps the cause `Stopped`.
The three refused calls of the ticket's step 6, `poll`, `answer` and `stop` under an id with no accepted work,
stand before the second run's `stop`, and the suite polls the second run for request 1 after each of them, so
a refused call that reaches another run fails the suite. The `submit` under that id still follows them and
answers `New`; its run hands over request 1, polls `Idle` after answer 1 and polls `Ended(Stopped)` after its
`stop`, so a refused answer that uses up number 1 and a refused `stop` that turns the later `stop` into a call
with no effect both fail. That `submit` and the answer to its run stand before the second run's `stop`, so the
second run and the run under that id have request 1 outstanding together, and the suite requires that the
answer to the newer run leaves the older run's request outstanding. The suite keeps its parameters, its four
armed submissions in their order and every assertion the ticket lists; the start of the further run and its
first hand-over stand before the first run's `stop`. An adapter over real children holds two children at once
while the suite runs.
