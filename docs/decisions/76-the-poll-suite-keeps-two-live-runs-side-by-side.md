# The poll suite keeps two live runs side by side
Area: Ports

`conformance_polls` starts its second `AskThenHang` run while the first one lives. Issue #76 lists the suite's
assertions one run at a time, so its sentence that one id is one run had no check: a runner whose `poll`,
`answer` or `stop` under one id reads or ends the run of another id passed the suite, since no assertion read
one run while another lived. The suite now checks that the first run polls `Idle` while the second run has
request 1 outstanding, and that this request stays outstanding through the first run's `stop`, its refused
`answer` under an answered number and its second `stop`, which keeps the cause `Stopped`. The suite keeps its
parameters, its four armed submissions in their order and every assertion the ticket lists; the start of the
further run and its first hand-over stand before the first run's `stop`. An adapter over real children holds
two children at once while the suite runs.
