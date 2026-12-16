# The command load, its words, its statuses and its line
Area: Drills and loads

The binary takes `tod load NAME --json`, where `NAME` is one of `burst`, `concurrent`, `growth` and `recovery`.
This stands beside the operator commands of `71-the-command-line-its-exit-statuses-and-its-lines.md`, whose
words, statuses, lines and usage line keep their bytes. `cli::line` reads the arguments after the program's name:
a first word `load` takes exactly a load's name and the word `--json`, in that order, and `cli::parse` takes
every other line as before. A line whose first word is `load` and that holds anything else ends at status 2 with
nothing on standard output and the usage line of `load` on standard error,
`usage: tod load burst|concurrent|growth|recovery --json`; a name outside UTF-8 is such a line. Every other refused
line ends at status 2 with the existing usage line, the deployment's line of `serve` among them.

A load writes one line to standard output, `{"v":1,"load":NAME,"figures":{...}}`, and nothing to standard
error, except where the write of that line fails or `load concurrent` meets a draw that the random device cannot
fill. `tod::load::line` prints it by hand, as the bench lines are printed, with
the figures in the order the load names them: `burst_intake` and `oldest_pending_age` for `burst`,
`oldest_pending_age` and `runs` for `concurrent`, `hot_bytes`, `bytes_per_event` and `events` for `growth`, and
`recovery_throughput` and `items` for `recovery`. A count prints as its decimal digits; a value prints by Rust's
`Display` of `f64`, which writes the shortest decimal that reads back as the same value and never an exponent, so
each figure is a JSON number. A value that is not finite and above zero, or a list of figures of another length
than the load's names, prints `"figures":{}` and `"error":"reading"` in its place. A load whose run fails prints
`"figures":{}` and one error word of a fixed set, which holds no path:

- `directory`: making or removing the load's own directory, which `load::within` makes, failed.
- `workload`: the workload, its run directory inside the load's directory, its set-up or a read of its store
  returned an error. The drivers return one text for every failure, so a failure to make or remove a driver's run
  directory reads `workload`, and so does the same failure of `load concurrent`'s run directory, a directory
  handed to `load::growth` or `load::open_on_host` that fails their check, a root that a worker stepped on or
  that holds work ahead of `load concurrent`'s first append, and a store row that stays unread through the last
  step of `load concurrent`.
- `reading`: the bench's own acceptance refused the run's reading, a value is not finite and above zero, or
  `load concurrent` read an age of 0.
- `stalled`: `load concurrent` stopped stepping while its store held fewer than 300 events `Handled` and 300
  tasks `Done`, or before 300 of its steps answered a finished run, or it ended over a spool whose acknowledged
  position or last position it could not read, or whose acknowledged position stood behind its last.

`load concurrent` gives its words in this order: a failed read of the cursor of `intake`, of the store's
pending summary or of its clock during the steps reads `workload`; then a last step that answered
`Stepped::Unread`, a failed read of the store's scope row, reads `workload`, while an absent scope row goes on
to a pass; then a failed scan of the events or the tasks reads `workload`; then counts other than 300 events
`Handled` and 300 tasks `Done`, or fewer than 300 finished runs, read `stalled`; then a failed read of the
spool's acknowledged position or of its last position, or two positions that differ, reads `stalled`; and last
an age of 0 reads `reading`. So a paused store under a store clock that stands still reads `stalled`.

The status is 0 whenever the line was written, whatever its figures, and 1 where the write to standard output
failed; the command then tries one line, `tod load: standard output failed`, on standard error, and a failed
write there leaves standard error empty. A draw of `Entropy::next_u128` on the `OsEntropy` of `load concurrent`
that the random device cannot fill panics with `tod_host_os::SHORT_READ`, as in the service: the load writes no
line, ends with the panic's status and message, and leaves its directory, while a failed open of
`OsEntropy::system` reads `workload`. The deployment's stress stage reads the figures of the last line, so a
failed workload reads as empty figures with its word on a status of 0.
