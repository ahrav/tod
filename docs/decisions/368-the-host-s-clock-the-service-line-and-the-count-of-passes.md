# The host's clock, the service line and the count of passes
Area: Service

`tod status` and the health document of `GET /v1/health` each carry the host's clock beside the store's time,
`tod status` on a service's data directory prints the service's last word from the health file, and the health
document counts the passes of the loop. The health file keeps its eight members, its six reason words and its
form: it changes with the state alone (decision 216's layout and decision 219's document stand as they are).

## The host's clock beside the store's time

The status header gains two fields where the caller hands over a reading of the host's clock:

```text
status at_ms=.. paused=yes|no paused_at_ms=.. sources=N host_ms=.. store_ahead_ms=..
```

`host_ms` is the host's reading in milliseconds and `store_ahead_ms` is `at_ms` less `host_ms`, saturating at
zero, so a store level with or behind the host reads `store_ahead_ms=0`. With no reading the header keeps the
bytes it had, and `pause` and `resume` print their header as before. `operator::run_with` takes the reading as a
function in its value `Beside`; `operator::run` calls it with `Beside::default()`. `status` calls the function
once, behind the fleet read that it prints, so a store level with the host reads 0: a reading taken ahead of
that read would stand under the store's time by the run's own time. The binary hands over a read of
`tod_host_os::OsClock::system()`; the operator's endpoint hands over a read of the clock of the service's ports.
The reading travels through no port: `operator::ports` keeps its in-memory clock, `status` reads no port's clock,
and `no_command_calls_an_unused_port` counts zero calls of the clock.

The health document gains `host_ms`, a reading of the health file's own clock, which is the host's, and
`store_ahead_ms`, `at_ms` less `host_ms` saturating at zero, or null where `at_ms` is null. The figures of a pass
gain no field for it.

Inside a live service the health file's clock and the clock of the service's ports are `tod_host_os::OsClock`
values, and an `OsClock` never reads below its last reading. After a backward step of X of the system's clock,
`host_ms` of the document and of the operator's endpoint stands at the process's greatest reading until the
system's clock passes that reading again, the store's time stands with it, and `store_ahead_ms` reads 0 over that
span while each store-time age stands still. Inside a live service `store_ahead_ms` is thus the span of a store
ahead of the greatest reading the process has taken, which equals the span of a store ahead of the host while the
system's clock has not stepped back during the process's life. A reader tells the state by two reads further
apart than the idle period in which `passes` rises while `host_ms` and `at_ms` stand still. `tod status` reads a
new `OsClock`, whose one reading is the system's clock at that read.

## Which clock the ages count

Each age of the `source` lines and of the document, and each condition that raises an alert, counts the store's
time; `at_age_ms` of the `service` line is the one age that counts the host's clock. The store's clock rule
(`216-the-limits-of-the-service-and-its-loop.md`: "The store's time is the greatest
of the host clock's reading, the handle's last reading and the committed clock mark") has two consequences:

- A forward step advances store time only by the part of the step above the previous store time. If host and
  store were level, a step of X raises each existing store-time age by X. If the store was ahead by D, the
  increase is `max(0, X - D)`. An age-based condition holds when the resulting age reaches its threshold; the next commit
  keeps the resulting store time.
- A store that stands ahead of the host by X holds each store-time age still for X of host time, so no source
  turns stale, no old-work onset arrives, no alerts' period elapses and no lease expires.

`store_ahead_ms` is the span of the second, inside a live service within the limit of its `OsClock` above.

## The service line

`tod status` on a service's data directory prints one more line, the last of its print:

```text
service status=.. reason=.. pid=.. process=live|gone|- at_age_ms=..
```

`health::beside` reads the health file beside the command's root. It answers nothing, and the command prints no
line, where the resolved root does not end in `var/tod/data` or where `var/tod/health.json` is absent, so a store
root that `stores::create` made prints as before. Otherwise it opens the entry with no link followed and with no
wait on a pipe, takes a regular file of at most 4,096 bytes that holds one line, and parses its members `status`,
`reason`, `at_ms` and `pid`; an entry of another kind, a longer file, a file of more than one line or a text that
does not parse prints `service status=- reason=- pid=- process=- at_age_ms=-`. `status` and `reason` are the
file's words, escaped as the status lines escape a name, with `-` for a null reason. `at_age_ms` is the host's
reading less the file's `at_ms`, saturating at zero, or `-` where either is absent; both count the host's clock.
The line is parsed where it is one JSON object with `v` 1 and the four members, `reason` among them as a string or
null; a member the reader does not know is skipped, as under `v` 1 everywhere.

`beside` resolves the data directory on the filesystem before testing its name, so a path through `..` to the
same directory gives the same line. The health file itself is opened separately. `beside` builds no `Layout`, since
`Layout::new` reads the run's user and a read of the user opens a pipe. The reader opens the entry with the flags
of `setup::SINK_FLAGS`, which holds values for Linux on aarch64, arm, x86, x86_64 and riscv64. On every other
target the reader opens nothing and prints the line of dashes for each health file that stands, since it opens the
entry only with no link followed and no wait on a pipe; an absent health file or a root that is no data directory
prints no line there either, since `beside` judges both ahead of the open.

`process` reads `/proc/<pid>/stat` on Linux and judges the process table that the command sees. An absent entry is
`gone` where the command's own entry `/proc/self/stat` stands, and `-` where that entry is absent too, since the
table is then unreadable. A state `Z` or `X` behind the last `)` is `gone`, any other state is `live`, and any
other error or a text with no state behind its last `)` is `-`; the entry is read as bytes, so a name outside
UTF-8 reads as any other. On every other target it is `-`. A `live` reading names a process at the id at the
read; it does not name the file's writer.

- `process=gone` says that the file's writer has ended, on the process table that the command sees: the file is
  a dead process's last word, and the service is stopped whatever `status` reads. `status=unhealthy
  reason=<word>` beside it is why the last process ended; `status=starting` beside it is a start that ended ahead
  of its settled write. A reader then starts the service and reads the start's own line.
- `process=live` says that some process holds the id. The command prints only where it took the data
  directory's lease, so there it is a start still ahead of its lease, an ending process or an id that the system
  gave to a later process.

The held line of a word and the answer of the operator's endpoint carry no `service` line: under a live service
the command ends at status 3 ahead of any read, and the endpoint answers inside the live service, whose health
document gives that process's `status`, `reason` and `pid`.

## The count of passes

`Stepper` holds `passes`, 0 at its making and raised by one at the head of each `step`; the figures carry it, and
the document holds the member `passes`, a number that is never null. A reader sees 0 in the first document and in
the settled start's, since both stand ahead of the first step; n behind the nth pass; and the last pass's count
in the document of the loop's end. The count rises through a pause, through an unreadable store and while the
store stands ahead of the host, and it starts at 0 with each process. It lives in the `Stepper` and not in the
board, since the board also posts at the settled start and at the loop's end, which are no pass.

The reader's rule: a reader compares `passes` across two reads that hold the same `pid` and the same
`started_at_ms` and lie further apart than the idle period; an equal count says that the loop made no pass between
them. A change of `pid` or of `started_at_ms` between the two reads marks a new process, whose count started again
at 0, and the reader takes the later read as a new first read. The longest wait between two passes of an
idle service is one wait of `run::IDLE`, 5,000 ms, and the loop has no other wait of its own. A pass's own time is
not bounded: a store call can wait out a busy timeout of 5 s on the spool or on the record store, and a sync has
no bound.

## The user read once and the kept descriptor

`Layout` holds the run's user, which `Layout::new` reads once through `stores::run_user`; `Layout::make` and
`Layout::make_client` use it, and the set-up's open takes it from the layout. `stores::make_private_root` keeps
its signature over `stores::make_private_root_of`, which takes the user. The service's own code then reads the
user once at a start over a built root, in the place of eighteen times; the build of a first start reads it twice
more (`stores::make_new_private_dir` and `stores::create_on`), and the two store adapters read it at each of their
opens. A read of the user opens a pipe, so a write of the health file opened three pipes before this change and
opens none behind it.

`HealthFile` keeps one open descriptor of `var/tod`, taken behind `Layout::make` at a write where it holds none,
dropped directly ahead of the create of `health.json.new`, and taken again behind the close of the new file; each
take is best effort. A write then gives one slot back and takes it, and needs no free slot of the descriptor
table: a store's fault under a full table ends the service `unhealthy` with `stores`, and a settled write under a
full table settles. The descriptor takes no lock, and no file stands at the temporary name between writes, so the
listings of `var/tod` stay as they were; the process holds two descriptors of `var/tod`, the service's lock and
this one.

The limit: between the drop and the create another thread can take the slot, and between the close of the new
file and the take behind it another thread can take the slot that the close gave back. In the second case the
write succeeds and holds no kept descriptor, and the next write needs a free slot of the table, as every write
did before this change; that write takes the descriptor again at its head where a slot is free. A create, a
change of mode or a write of the new file that fails takes the descriptor again behind the close of the new file
and then returns its error. Ahead of the listener's start the
process has one thread; behind it, a listener's worker that tries a refused `accept` again can take it, and the
write then fails as a write that fails does (`216-the-limits-of-the-service-and-its-loop.md`: "A write of the
health file that fails ends the process with status 1 and leaves the last file, whose `pid` names a dead
writer.").

The health file is no witness of a full volume: a write that fails leaves the last file as it stands. The two
signals of a full volume are the free space of the root's volume and the unit's count of restarts.

## Sentences of earlier entries that this entry ends, narrows or names

Every landed entry keeps its bytes.

- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "A time is the store's milliseconds" is narrowed:
  `host_ms` of the header is the host's milliseconds. "an age is the header's time less the stored time in
  milliseconds, saturating at zero" is narrowed: `at_age_ms` of the `service` line is the host's reading less the
  file's `at_ms`. The header's line of its field list gains `host_ms=..` and `store_ahead_ms=..`, and the field
  list gains the `service` line above.
- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: "A reader compares `at_ms` across two
  reads and never against its own clock." is narrowed: the half "never against its own clock" stands, and to tell
  a live loop a reader compares `passes`, since `at_ms` stands still while the store is ahead of the host. The
  list of the document's members gains `host_ms`, `store_ahead_ms` and `passes`.
- `219-health-reports-producer-failures.md`: "The document gains no member" is a sentence on that change, and this
  entry names it so that it is not read as a rule.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "the lines are the binary's lines for the
  same command on the same stores" is narrowed: the binary's `status` on a service's data directory prints one
  line more, the `service` line, which the endpoint's answer does not carry.
- `220-the-sentences-of-decision-71-that-the-command-load-ends.md`: "The four operator commands still draw no
  entropy, read no worker clock and open no spool" stays true of the commands' ports, none of which is read.
  `main` hands `status` the read of the host's clock, outside the ports, which `status` takes once behind the
  fleet read, and the endpoint's handler hands over the read of the clock of the service's ports.
- `305-a-root-has-one-owning-process.md`: "the process holds there the lease's descriptor of the set-up directory
  itself and, through the entry, the descriptor of `var/tod` that bears the service's lock, and no other under
  `var/tod`." is narrowed: at the stop points `dropped` and `renamed` of the set-up the process also holds the
  health file's kept descriptor of `var/tod`, which takes no lock, so it holds two descriptors of `var/tod` there.
