# tod status judges a service's data directory as a start does and counts the spool
Area: Operator commands

`tod status` on a service's data directory judges the root as the next start judges it, and prints two more
lines: what the spool's range has left and holds unread, with the intake route's failure, and the record store's
form level and layout. A word that meets a record store at a newer form level or layout names both numbers, and
`tod version` prints the binary's numbers. The health document's source gains `append_failure_kind` and
`append_failure_age_ms`.

## The judgment

A service's data directory is a directory that holds an entry `spool` or `sink.jsonl`: the set-up makes both,
and a store root made by `stores::create` holds `records` and `blobs` alone. `serve::layout::serves` tells the
two apart by `fs::symlink_metadata` alone: true where the path reads as a directory and an entry stands at
`spool` or at `sink.jsonl` under it. It opens and lists nothing, and `main` calls it behind the lease, so the
binary's counts of the opens and closes of a root stand. It first drops trailing separators and `.` components
from the path, so a root that is a link reads false in every spelling (`alias`, `alias/`, `alias/.`) and opens
through `stores::open`. A directory that holds neither entry reads false and opens through `stores::open` too.

The body of the set-up's open of a built root is the public function `setup::judge`, which takes the data
directory, the run's user, the store's clock, the caller's lease and the host's functions, and answers the
opened value or the refusal. The set-up's open keeps its sync of `var/tod` and hands `judge` the layout's user,
so every check keeps its order. `wire::judged`, which builds without the listener's feature, resolves the path,
reads the run's user once by `stores::run_user` (a failed read or resolution answers `stores: <data>: <the
error>`), calls `judge` over the host's own functions and the system's clock, and then checks the registration
by the start's own function with the empty publish set, as a start does. The word thereby follows every check
that a later change adds to the registration's check.

`status` on a service's data directory takes the lease first and then opens through `wire::judged` in the place
of `stores::open`. Where the judgment refuses, the word prints `tod status: the stores did not open: <refusal>`
on standard error, nothing on standard output, and ends at status 1; the refusal is the text that a start prints
behind `tod serve: `. Both commands print carriage returns and line feeds in the refusal as `\r` and `\n`,
so the diagnostic occupies one line even when the path contains a line break. Such a root prints no fleet.
`pause`, `resume` and `cancel`, and `status` on a bare store root, open as before. `main` drops its ports
ahead of the opened value, whose lease is its last field, so the
record store's file closes ahead of the lease.

What the judgment does to the files: the spool's open is the start's open, which syncs the spool's directory
and, where a log stood, rewrites it, folds it into the main file and syncs it; the sink's open reads and appends
nothing. These are writes of the kind the word already makes at the record store's open, and the word now opens
the spool and the sink.

What the judgment does not reach: `var` and `var/tod`, the mask, the leftovers, the health file and the
process's limits lie outside the directory the word is given. The word leaves out three steps that a start
takes beside the judgment: it opens no random device and skips the producer's separate shared-lock check and
second spool open. The judgment's own spool handle still locks the spool directory. The judgment keeps the
file-system check, so `tod status` on a copy of a root off XFS prints the refusal.

## A newer store and the binary's numbers

The stores' error answers its own clause for the record store's two refusals of a newer store: `the record
store's form level <found> is newer than this binary's form level <known>` and `the record store's layout
<found> is newer than this binary's layout <known>`. For these two the text ends at the clause, and the
adapter's sentence is not its source. Each of the four words prints `tod <word>: the stores did not open:
<clause>` at status 1 for such a store; every other failed open prints the line it printed before. `status` on a
service's data directory prints the same clause in the refusal's form, `tod status: the stores did not open:
stores: <data>: <clause>`, and a start prints it behind `tod serve: `.

`tod version`, with no further word, prints one line and ends at status 0:

```text
version build=0.1.0 form_level=2 records_layout=4 spool_layout=1
```

`build` is the package's version and moves with the manifest's version; `form_level` is the core's form level,
`records_layout` the record store's layout number (`tod_store_sqlite::LAYOUT`, the count of its layout steps)
and `spool_layout` the spool's (`tod_intake_spool::LAYOUT`). A further word prints `usage: tod version` at
status 2, and a failed write prints `tod version: standard output failed` at status 1. The blob store's layout
number and a commit id stay out.

## The two lines

`status` on a service's data directory, and the answer of the operator's endpoint to `status`, print two lines
behind the fleet's lines and ahead of the `service` line:

```text
spool source=intake layout=1 left=.. unread=.. range=ended|low|open append_failure_kind=.. append_failure_age_ms=..
store form_level=.. layout=..
```

- `source` is the service's one source, `intake`, and `layout` the spool's layout number.
- `left` is the spool's own figure: the positions of the source's range of 1,048,576 that no append has taken.
- `unread` is the last position less the greater of the cursor's position and the acknowledged position,
  saturating. A cursor that has taken nothing in stands at 0, under the spool's base, so the subtraction needs
  the acknowledged position; a delivery between the acknowledged position and the cursor is stored and counts as
  read. It is a figure with no alert of its own. The spool's three figures come from three separate reads, and
  under the endpoint they are read ahead of the fleet, whose cursor the loop can move in between: on a live
  source `unread` can fall short by the deliveries the loop takes in meanwhile, down to 0 with deliveries
  unread. No order of the reads of the two stores gives one instant. On a stopped root no writer moves either.
- `range` is `ended` where `left` is 0, `low` where `left` is under 524,288, one half of the range, and `open`
  otherwise. A drained root reads `unread=0`; draining does not restore capacity, so its range can be `open`,
  `low` or `ended`. A root at the end of its range reads `left=0 range=ended`. A deployment whose appends
  over its planned life stay under one half of the range never reads `low`.
- A read of the spool that fails prints `-` for its figure and `range=-`, whichever of the three it is; a fleet
  that lists no source `intake` prints `unread=-`.
- `append_failure_kind` and `append_failure_age_ms` are the route's failure below; the word on a stopped root
  holds no route and prints `-` for both.
- The `store` line prints the binary's form level and the record store's layout. A passed open makes them the
  store's, since the record store's open returns a handle only at this binary's layout and form level. `status`
  cannot show the level a store stood at ahead of the word, since the word's own open raised it.

The word reads the spool through the handle that the judgment opened, and the endpoint through the loop's
handle, which the endpoints' value holds as `spool`. The producer's handle is the wrong one: a call on it queues
behind every append that waits out a busy lock. A `status` under the endpoint therefore waits behind a call of
the loop on that handle, as it waits on the record store's. The health document gains no `left` and no
`unread`: each would add a statement on the spool to every pass, and its `accepted` already counts the range's
use.

## The route's failure

The intake's handler keeps, behind each append, the kind of the append's error in the place of a bit: none,
`unavailable`, `refused` or `outcome_unknown`, the words that `render::kind` gives and that the `source=` line's
`last_failure_kind` shares. A second value holds the store's time at which the loop first read the route failing;
the loop alone writes it. Both values stand under one lock, which the handler takes to store the kind and the
board's post takes to read the kind and set or clear the time in one step. At each post of the board, where the
kind is set, the source's `state` reads
`unreadable`, `append_failure_kind` takes the kind's word, the time takes the pass's reading of the store's time
where it holds none, and `append_failure_age_ms` is that reading less the time. Where the kind is clear the time
returns to none and both members read null. The handler reads no store and no clock. The document's source
holds the two members behind `oldest_pending_age_ms`; under `v` 1 the service may add a member to any answer.
The endpoint's `status` prints the same two values as the last two fields of the `spool` line, the age against
the status read's time.

The age counts from the first pass that read the route failing since a pass last read it clear. A success and a
new failure between two passes keep the earlier time. Until a pass records the first failure time, `status`
prints the kind with age `-`. Once recorded, `status` computes the age at its own store reading, even between
passes. A pass whose read of the store's time fails while the kind is set prints the kind with
the age null and keeps the time it holds, so the age counts from the first pass that read both the failure and
the store's time. The age of the last failed append would need a clock reading in the handler, on the
failing path of every append.

The `source=` line keeps its bytes: its `last_failure_kind` is the kernel's stored failure of a read, which a
producer's failed append is not, and a `source=` line that read `state=quiet` beside a failure kind would
contradict the kernel's rule that a cursor with a failure reads `unreadable`.

The alert for a range that runs low is not here. The kernel's alert is a closed type of five variants, each with
one fixed kind, code and text, and `raise_alerts` plans the first two alone; a variant that the service pushed
into its copy of the status would say something else under that kind, and a sixth variant is a change of the
core's alert record. The status carries the figure `left` and the word `range=low`.

## The wait at the record store's open

`tod status` on a stopped root waits on syncs at its opens, under the lease: the record store's open syncs its log
and its directory, and the judgment adds the spool's. Nothing bounds a sync, so over a volume that stalls the
word stands silent, holds the lease, and a start beside it is refused at the lease; on such a volume no word of
the binary runs beside a start. A read that makes no first-use step is a second constructor of the record store,
about 40 to 60 lines in the store's crate, which `status` could not use, since it stores an alert where one is
due.

## The sentences this entry ends or narrows

- `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`: "opens the two stores through
  `stores::open`" is narrowed: `status` on a service's data directory opens through the start's judgment. "No
  command mints an id or opens the spool" is ended for `status` there, which opens the spool and the sink.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "The binary takes `tod status <root>`, `tod pause
  <root>`, `tod resume <root>` and `tod cancel <root> <task id>`" gains the word `version`, as `load` and `drill`
  joined. "with one line on standard error that names the command and a fixed reason" and "the line holds no
  path, payload byte or engine text" are narrowed: behind the fixed reason the line holds the clause of a newer
  store, or for `status` on a service's data directory the refusal, which names an entry. The list of the
  records' forms gains `spool`, `store` and `version`.
- `219-health-reports-producer-failures.md`: "`tod status` and the health file do not read it" is ended for the
  endpoint's `status`, which reads the route for its `spool` line; the `source=` line still prints the kernel's
  verdict, and the health file reads nothing of it. "The document gains no member" is a sentence on that change,
  as the entry `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md` says; this entry adds two
  members of the document's source.
- `220-the-sentences-of-decision-71-that-the-command-load-ends.md`: "The four operator commands still draw no
  entropy, read no worker clock and open no spool" is ended for the spool: `status` on a service's data directory
  opens the spool and the sink. "An operator line takes the path that sentence names" is narrowed: `status` on a
  service's data directory opens through the start's judgment. `305-a-root-has-one-owning-process.md` quotes the
  second again, and the same narrowing holds there.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "the lines are the binary's lines for the
  same command on the same stores" is narrowed: where the route fails, the last two fields of the endpoint's
  `spool` line are this process's, and the word's read `-`.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`: "Under the bound, and for every other
  state and every other word, the binary prints the fixed line as before." is narrowed: behind the fixed line
  each of the four words prints the clause of a newer record store, and `status` on a service's data directory
  prints the judgment's refusal. The line of the leftovers beside an absent data directory stands. "Two functions
  print" gains the arm of `main` that prints a refusal behind `tod status: the stores did not open: `.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`: "Paths print by `Path::display`, as
  `tod drill: <directory> was not removed` prints one; a root whose name holds a line end breaks the one line."
  is narrowed: `Refusal::new` writes each carriage return of a refusal's text as the two bytes `\r` and each
  line feed as the two bytes `\n`, so the line of `tod status` and the line of a start stay one line for a root
  whose name holds a line end. A path that holds neither byte prints as `Path::display` prints it, as before.
- `305-a-root-has-one-owning-process.md`: "the four commands open the stores as before" is narrowed: `status` on
  a service's data directory refuses a main file with a second name, as the set-up does. `pause`, `resume`,
  `cancel` and `status` on a bare store root open as before.
- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`: "The type is read at a start alone" is
  narrowed: the built binary's `tod status` on a service's data directory reads the file-system type of `data`,
  `records/`, `blobs/` and `spool/` over the host's own functions. "so a test host on another file system runs
  every case of the service" is narrowed: a case that runs the built binary's `status` on a service's data
  directory reads the host's own file system, and a case that passes functions keeps their answers. `status`
  reads no mask.
- `222-the-sentences-of-the-drill-decisions-that-kill-after-accept.md`: "every line whose first word is none of
  `load`, `drill` and `drill-holder` goes to `cli::parse`" and "`cli::line` routes the line to one of four arms"
  are narrowed: `cli::line` answers the first word `version` itself and routes a line to one of five arms.
  `version` is a route of `cli::line`, not an operator command, and the operator's endpoint refuses it.
- `219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`: the list of the members of `sources`,
  which ends at `oldest_pending_age_ms`, gains `append_failure_kind` and `append_failure_age_ms`, null where
  none, in the document's source object.
- `219-health-reports-producer-failures.md`: "The service holds one flag for the intake route of its own
  process, `append_failed`." is narrowed: the route holds the kind of the append's error and a second value, the
  store's time of the first failing pass, which the board's post writes.
- `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "through the service's own ports" and "The
  operator's runner shares the loop's record store and blob store handles" are narrowed: the endpoint's `status`
  also reads the loop's spool handle and the route's two values.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "the directory that `stores::open` takes" is
  narrowed: `status` on a service's data directory opens through `wire::judged`.
- `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md`: "prints one more line, the last of its
  print" holds where the judgment passes. A refusal prints no fleet and no `service` line, and the `spool` and
  `store` lines stand ahead of the `service` line.
