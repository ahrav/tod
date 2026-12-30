# The reports read answers in pages, each with the totals at its walk's cutoff
Area: Service

`GET /v1/reports` answers at most 1,024 lines of the sink at a time, so the body of one answer does not grow with the
reports behind it. The bytes that a page reads of the sink and its calls at the store do not either, while the count and
the table of costs stand. "Limits" names what grows with the service: a walk's first page counts what came since the last
count, one read in each interval scans the costs, the rows of a read beside it wait for that scan, and one row can take
longer to read on a larger store. This file states the query, the page, the reads that a page makes, the table of costs,
the front's relay and the refusals.

- **A complete line** ends in a line end.
- **A boundary** is 0 or the place behind a line end.
- **A cutoff** is a count of complete lines with the sink's length through the last of them, both at one read.
- **A walk** is the pages of one cutoff.

The reason. The landed answer held every line with its facts. On one host 1,000 lines took 18 to 19 ms and 1.02 MB, and
on a root of 45,565 reports one read took 5 to 10 s and 46.7 MB. The listener serves posts and reads on the same eight
workers. On that root, with one sender and eight readers, 506 of 4,800 posts waited over 100 ms.

## The query

A number is `0`, or 1 to 20 decimal digits with no leading zero that read as an unsigned 64-bit integer. A query is one
or two pairs `name=value` joined by `&`, in either order, each name at most once: `limit` with one number, and `cursor`
with one number or with three joined by `.`.

The gate cuts the target at its first `?` and compares the path as before. It admits a query for `GET /v1/reports` alone
and hands the handler its numbers in `Admission`, as the value `Query`. A query of another form, an empty one among them,
and a query on any other pair read the gate's one refusal under the cause `Cause::Pair`. A character that the framing
refuses reads the same refusal one step earlier, under `Cause::Framing`. The gate judges the form and the handler judges
the bounds of the numbers. So a query opens no way around the gate, and a handler never sees its text.

## The page

The answer is `{"v":1,"reports":[...],"facts":[...],"cutoff":{"lines":N,"bytes":B},"next":"<cursor>"}`. The lists hold
the page's lines as the landed answer held them: each line verbatim, in file order, with one fact a line. A page holds
at most `limit` lines: 256 where the query names none, and at most 1,024.

- **A cursor of one number**, a boundary, opens a walk. The page takes the cutoff at its read and holds the lines from
  that place on. A request with no query, and a query with no `cursor`, read as `cursor=0`.
- **A cursor of three numbers**, `offset.bytes.lines`, is a page inside a walk. It holds the lines from `offset` up to
  `bytes` and states the cutoff that it carries. `lines` is carried and not counted again, and no reservation uses it.
- **`next`** is the three numbers of the next page while lines of the cutoff remain, and `null` on a walk's last page.
- **`cutoff.bytes`** is the cursor of one number that opens the next walk behind this one. A reader that keeps it reads
  what came since and nothing else.

A line appended behind a cutoff stands in no page of that walk. The service keeps no state of a walk. It reads a cursor
by the cursor's own numbers against the sink as it stands. The sink grows by appends alone, so a cursor of an earlier
walk reads the lines that it named then.

## What a page reads

The handler opens and admits the sink at each request, as landed. It then reads one byte ahead of each boundary that it
judges, and the page's lines in chunks of 64 KiB until the last of them ends. It reads one operation row a line.

The count of complete lines stands in memory with the length that it covers. A walk's first page counts from there. The
first count behind a start reads the sink once, one chunk in memory at a time. A sink with no boundary at the counted
length is counted anew. A sink that is shorter than that length is such a sink.

## The table of costs

The record store's port gives a trace entry no index, so a task's cost is found by a scan of every trace entry. The
handler keeps the result of one such scan in memory: the sum for each task with an entry, and the store's time, read
ahead of the scan. `Sink` in `crates/tod/src/serve/endpoints/reports.rs` holds this table, the count and the clock.

- **What a line reads.** A line whose operation was created ahead of the table's time reads the table's sum, and 0 where
  its task holds no entry. A line created at or behind that time, and every line while no table stands, reads
  `"cost_billionths":null` beside its `at_ms`, until a later scan covers it. One page reads one table.
- **When a read scans.** A read of a page with a line scans where no scan is in flight and the last scan's end, if any,
  lies at least 10 s back and at least twenty times that scan's length back, by a monotonic clock. Each other read takes
  the standing table. A page with no line scans nothing.
- **A failed scan** answers 503 to the read that made it, leaves the standing table and counts as the last scan. A
  failed read of the store's time and a refused reservation of the sums are such failures. A scan that panics closes its
  reader's connection, leaves the standing table and counts as the last scan by the same rule, from its own end.

The factor of twenty holds the scans under a twentieth of the time, whatever the store's size. The 10 s hold them apart
while a scan is short.

An index of trace entries by task was the other road, and decision 539 names it. It needs an index entry of the port, a
layout step of the SQLite store and a fill of the stored rows, and it adds bytes to each stored entry. "The ruling" names
the readings that bring it back.

## The front

`tod-front` relays the gateway's `queryStringParameters` for `GET` on the resource path `/v1/reports` alone. Each member
is `cursor` or `limit` in the form above, and the front writes `?cursor=..&limit=..`, `cursor` first. An absent, null or
empty object relays no query. Another member, or a value of another form, is a fault: the caller reads 502, the log one
line with `the gateway gives the query in no known form`, and no connection to the host is made. On every other pair the
member stays unread.

The form stands in the front as a copy, since the crate depends on no crate of the workspace. The file
`fixtures/listener/queries.txt` lists query texts with their verdicts, and a case of each crate reads it, so the two
copies read each listed text alike. The gate's reading is `Query::read` in `crates/tod-listener-https/src/gate.rs`, and
the front's is `query` in `crates/tod-front/src/main.rs`. A new form changes both and brings its rows to the file.

Through a deployment a repeated name reaches the front as its last value and an escape as its character, so the front
serves such a query where the value that arrives has the form above, while the gate refuses the same text when it is sent
to the host directly.

**The order of a rollout.** Replace the front and end its running copies ahead of the host. The front of an earlier build
drops the query. Behind it a host of this build answers each request with the first page, so a walk by `next` never ends
and a poll reads the oldest lines again. In the stated order the host of the earlier build refuses a query with 403 and
answers a request with no query as before.

**The order of the way back.** Replace the host ahead of the front. A front that goes back first, or goes back alone,
drops the query in front of a host of this build, and the same walks and polls repeat. Where that order cannot be held,
stop the readers that walk or poll ahead of it, and start them again behind both.

## The refusals

| Request | Answer |
|---|---|
| a query of another form, or on another pair | the gate's refusal: 403, its fixed bytes |
| `limit` of 0 or above 1,024 | 400 with 0 bytes, no store call |
| an offset that is no boundary, or lies past its cutoff | 400 with 0 bytes, no store call |
| a carried cutoff that is no boundary, or lies past the sink's length | 400 with 0 bytes, no store call |
| an unreadable sink, a failed store read, a refused reservation | 503 with 0 bytes, as landed |

Where two of them hold, the gate goes ahead of the handler, and the 503 of a sink that fails its opening or its admission
goes ahead of a 400. The handler judges `limit` behind both and ahead of the sink's first byte, so a `limit` out of its
range reads 400 over a sink whose bytes fail to read. A cursor made for another sink reads 400 where its numbers name no
boundary, and else that slice. No refusal names a path, a byte of the sink or a stored row.

What a reader does next:

- **503, or a connection that closes with no answer:** send the same request again. Behind a failed scan the next read
  takes the standing table.
- **400:** name a `limit` in its range. Where it is, drop the cursor and start at `cursor=0`.
- **A root that was laid back from an older copy:** drop every kept cursor, since the sink can be shorter than it and grow
  past it again.
- **A page that is not the one asked for:** a page asked with three numbers states the `bytes` and the `lines` of its
  cursor in `cutoff`, and its `next` is `null` or begins with a number above the offset asked. A walk that meets another
  page stops there and counts none of its lines: the query was lost on the way. This ends a walk that would repeat. It
  does not show each lost query. A poll with one number opens a walk, so it can take a first page for its own, and so can a
  walk whose pages are smaller than the page that comes back.
- **502 of the front:** it stands for a query of another form too, beside a host that does not answer and a page over the
  front's bound. Check the form, send the request again, and name a smaller `limit` where the 502 stays. Through the front
  a query on another pair is dropped.

## The readers of the whole list

No shipped program of the repository reads the reports. The repository's readers are cases. The landed cases' sinks hold
under 256 lines, so each reads its whole list from the first page, beside the two new members. Outside the repository, by
role:

- a deployment's measure of spend over the report lines walks by `next`;
- a poller of a rehearsal or of a capacity run keeps the last page's `cutoff.bytes` and asks for what came behind it.

**One answer is no longer the whole list.** A reader that asks as before and meets a longer sink gets its oldest 256 lines
with status 200, under the same `v` 1. `cutoff.lines` and `next` tell a reader so that reads them. A reader that ignores
them, as the rule on unknown members lets it, takes a part for the whole and reads no error. So each reader outside the
repository reads `next` ahead of the first host of this build whose sink passes 256 lines. An answer with no `next` is an
earlier build's and holds the whole list. A page with `next` at `null` is the whole list only where its walk began at 0.

**A cost can be missing.** `"cost_billionths":null` beside a number in `at_ms` says that no scan covers the line yet, and
never a cost of 0. A reader that needs the figure asks again behind 10 s or more, until no such `null` stands. It asks
with `cursor=<offset>.<bytes>.<lines>`: the offset that it asked this page with, or 0 where it named no cursor, and then
`cutoff.bytes` and `cutoff.lines` as the page stated them. It names the `limit` that it named for this page, and none
where it named none. So it gets those lines alone. The wait grows with the length of a scan. A measure of spend that takes
`null` as 0 reads too low.

## The ruling

The decision panel ruled on 29 December 2026 at 18:31 UTC, ahead of the build, on three forms: pages alone, pages with
one worker kept for posts, and that worker alone. It chose pages alone, two votes of two.

A worker kept for posts returns to the panel where one of these holds:

- a post waits over 100 ms beside eight readers that walk pages;
- a counted row of the capacity run shows a post behind occupied workers.

A worse wait of an ending session, or a worse resident memory, goes to the interval of the table or to an index of trace
entries.

The panel ruled on the form as built at commit `4c7b8561af03` on 29 December 2026 too. Five points are admitted as built:
the page's form with its cursor, its limit and its totals; the answer with no query; each refusal; the table's three
rules with the figures 10 s and 20; and the front's relay. A cost that reads `null` is no zero. The ruling sets what
follows:

- A session that built none of this reads the row of one sender beside eight readers that walk pages. It gives the count
  of requests in flight at each late post, so that the scan's hold of the store's one handle is told from held workers.
- Where a post of that row waits over 100 ms, the panel is asked on the worker kept for posts, and on an index of trace
  entries beside it, as a change of its own ahead of this one's merge. The merge waits for that asking and for no build,
  since the kept worker changes no line of this change.
- Where the 95th percent of a post's acknowledgement passes 250 ms under 16 senders and eight readers, the form returns
  to the panel.

## Limits

- **One read in each interval takes the scan's time,** which grows with the store's count of trace entries, and holds the
  loop's store handle for it. The other reads wait for no scan at the table. The store behind them has one handle, so
  their row reads, and a call of the loop, still wait for that handle while a scan holds it.
- **A page's rows are read one call at a time.** A page of 1,024 lines makes 1,024 calls at the handle.
- **A row can take longer to read on a larger store.** On one host, with the count and the table standing, the handler's
  median for a page of 256 lines was 1.48 ms over 9,000 reports and 1.71 ms over 45,565. No run took the row reads apart
  from the rest of the page.
- **The count holds while the sink grows by appends alone.** A sink that was cut under a running service and grew past the
  counted length again is counted anew where that place is no boundary now. Where a line ends there again, the lines
  ahead of it keep their old count. So a root is laid back while no service runs on it.
- **A charge behind a scan shows at the next one.** A reader that wants the last figure of a line reads its page again. No
  member of the answer states the time of the table, so an answer does not tell how old a figure is.
- **Two tables stand for the length of a scan** and of the reads that hold the older one: an entry for each task with a
  trace entry.
- **The front admits an answer of 4 MiB.** A page of 1,024 lines stands under it where they average under 3,900 bytes. A
  reader of longer lines names a smaller `limit`. A reader whose page is well formed and still reads 502 asks again with a
  smaller `limit`: 63 lines of the longest that a judgment gives pass. One line that is longer than that bound does not
  pass the front.
- **The host bounds a page by its lines and not by its bytes.** A page of 1,024 lines of 66 KB, the longest that a judgment
  gives, is 68 MB, which the handler holds twice while it writes the body.
- **A host clock that steps back holds new lines at `null`.** The store's time then stands still until the clock has caught
  up, and a line created at the time of a scan is not covered by it.
- **A `null` cost is no zero:** a measure that sums the costs of the lines counts the `null`s and asks again, and takes
  none of them as 0.
- **A walk's first page waits for the count of what was appended since the last count.** Behind a start that is the whole
  sink, and each first page beside it waits too.

## The sentences this changes

Each is quoted whole and keeps its bytes where it stands. Behind each stands what holds from this change on.

Of `539-the-reports-read-adds-each-line-s-time-and-its-task-s-cost.md`:

- "`GET /v1/reports` answers `{"v":1,"reports":[...],"facts":[...]}`." The answer holds the members `cutoff` and `next`
  too.
- "The list `reports` keeps its bytes: each complete line of the sink verbatim, in file order." The list holds the
  complete lines of one page, each verbatim, in file order.
- "**`cost_billionths`** is the sum of `cost` over the trace entries whose task is the operation's task: every run of that
  task, entries of the kind `fault` with a charge included, and no entry of another task." It is that sum at the start of
  the last good scan, or `null` where no scan covers the line.
- "The handler finds both figures in the record store at each request." It reads each line's time in the record store at
  each request, and the cost in the table.
- "A sink with no complete line has no fact to find, so that answer reads no row and scans nothing." The same holds for
  each page with no line.
- "**The cost is the sum at the read.**" The cost is the sum at the start of the table's scan.
- "So the figure never falls and it can rise, and a reader that wants the last figure reads again." A figure that is a
  number never falls. It rises at the next scan alone. Behind a new start a line can read `null` again until a scan ends.
- "Two lines of one task each hold that task's whole cost, so a sum over the lines counts it twice, and the answer names no
  task, so a reader cannot tell from it which lines share one." Two lines of one task that one table covers hold the same
  sum. Where the table covers the earlier line alone, the later one reads `null`.
- "The difference is exact only where no trace entry is added between the two readings." It is exact only where every line
  reads a number and no trace entry is added from the first of the two readings, or from the start of the oldest scan that
  the walk used where that is earlier, until the second reading. Two pages of one walk can read two tables.
- "The handler reads the sink, then the trace entries by one scan, then one operation row a line." It reads the page's
  lines, then the trace entries where a scan is due, then one operation row a line. The table can be older than both.
- "**One read scans every trace entry of the store.**" One read in each interval does. Each other read scans nothing.
- "Both grow with the store's count of trace entries, whatever the count of report lines." This holds for the read that
  scans.
- "An index of trace entries by task waits for a deployment whose reports read passes a stated time." It waits for
  one of the three readings that "The ruling" names for it: a post that waits over 100 ms beside eight readers, a worse
  wait of an ending session, or a worse resident memory.
- "No time is stated yet: the deployment's stress stage reads it (limit L13)." No bar is stated for the last two yet. A
  post over 100 ms brings the worker kept for posts back to the panel, with the index beside it.
- "**Up to eight reads at a time contend with the loop for the handle,** one for each worker of the listener, and the
  handle's lock keeps no order among them." They still do, by their row reads. One of them at most scans.
- "Damage in an old trace entry is such a fault: a start does not read it, and each reports read over a sink with a line
  does." A reports read that scans reads it.
- "A service that starts again over such damage ends again behind its next such read, until the row is repaired." The
  first read of a page with a line behind a start is such a read, since no table stands.
- "That covers the sink's bytes, the sums by task, the rendered facts and the final body." It covers the chunks of the
  count and of the page, the sums by task, the rendered facts and the final body.
- "A case refuses the reservations of the facts, of the final body and of the sums, each by its place in the read." The
  case turns the clock of the scans ahead of each, so that each falls on a read that scans.
- "That of the sink's bytes is checked by reading the code." The same case refuses the reservations of the count's chunk
  and of the page's.
- "The last clause holds for the list `reports`." That clause, "a later answer has every earlier one as its prefix",
  ends. The pages of one walk, one behind the other, are the list that it spoke of.

Of `217-every-refusal-is-one-answer-and-the-gate-decides-before-a-bo.md`, whose first sentence
`606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md` quotes whole:

- "The gate decides on the request head before a handler runs or the listener consumes any body bytes from the TLS
  plaintext stream, in D5's order of issue #209: an unwired gate refuses; the connection is verified; the framing holds;
  the method and the target equal, byte for byte, one of `POST /v1/intake`, `GET /v1/health`, `GET /v1/reports`,
  `POST /v1/operator`; the principal holds; the declared length is within the action's bound." The method and the path,
  which is the target up to its first `?`, equal one of them byte for byte, and what stands behind that `?` is a query of
  the form above on `GET /v1/reports` alone. The order of the steps stands.
- "The target must be an absolute path with an optional query." It holds. One pair now takes a query.
- "The pair step compares the original bytes." It compares the original bytes of the path, and reads the query's numbers
  from its original bytes.
- "The gate decodes, folds and cleans nothing." It holds. An escape in a query is a query of another form.

Of `606-one-intake-path-a-project-behind-the-gate-and-the-path-alone.md`:

- "A target is compared whole and byte for byte." The path is compared so. A target with a query on an intake path reads
  the refusal, as it did.
- "A gate built with words compares the target with each project's path first, and `Action::select` gives the other three
  pairs." It compares the target's path so.
- "`Gate::anchored`, `Gate::unwired`, `Action::select` and `Admission` keep their form." `Admission` gains the field
  `query` with its reader. The other three keep their form.

Of `217-the-seam-between-the-listener-and-the-package-tod.md`:

- "The listener's crate knows the four actions and no endpoint's behaviour; the endpoints' code stands in `tod`." The crate
  knows the fifth action of decision 606 too, and from this change on it reads the form of the query of `GET /v1/reports`.
  The bounds of the query's numbers and the page stand in `tod`.
- "A handler is called with the gate's `Admission`, which shows the action and the declared length, and with a reader of
  the body that yields at most that length, under the body's deadline: a body that ends short of the length reads
  `UnexpectedEof`, and a passed deadline reads `TimedOut` or `WouldBlock`, after which the connection closes with no HTTP
  byte whatever the handler answers." The admission shows the numbers of the query too.

Of `217-tod-listener-https-joins-the-workspace-twelve-crates.md`, in the role of the crate:

- "the TLS listener and its gate: eight worker threads that accept on one socket bound to loopback or a private address,
  one bounded request a connection under total deadlines, and a gate that selects an action by an exact pair of method and
  target and, while it holds no trust anchor, refuses every request with one answer". The pair is of method and path.

Of `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`:

- "Under `v` 1 the service may add a member to any answer and a value to `status`, `reason` and a source's `state`, and a
  reader ignores a member it does not know." It holds with two exceptions on `GET /v1/reports`. A reader reads `next`, since
  one answer holds the whole list only where its walk began at 0 and `next` is `null`. And `cost_billionths` takes a value
  that it did not take: `null` beside a number in `at_ms`, which says that no scan covers the line yet. The copy in
  `539-the-reports-read-adds-each-line-s-time-and-its-task-s-cost.md`, "The same entry lets the service add a member under
  `v` 1, and a reader ignores a member it does not know.", holds with the same two.
- "From the start of the listener's workers until the settled write of the health file succeeds, each of the two posts is
  read to its declared length and answered 503 with 0 bytes, with no append and no command run, while the two reads answer
  in that time too, `GET /v1/health` with the document of the status `starting` and `GET /v1/reports` with the sink's
  lines." The reports read answers with one page of them.
- "`GET /v1/reports` answers 200 with `{"v":1,"reports":[...]}`: every complete line of the sink in file order, each the
  line's own JSON object put into the list byte for byte, a partial last line left out; a later answer has every earlier
  one as its prefix." An answer holds one page of the complete lines, with `facts`, `cutoff` and `next`. The clause "a
  later answer has every earlier one as its prefix" ends.

Of `548-the-bounds-of-the-front-s-function.md`:

- "Two answers of the host grow with what it stores." One does: that of the operator command `status`.
- "`GET /v1/reports` gives every complete line of the sink
  (`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`), and nothing bounds the sink." It gives at most
  1,024 lines.
- "Once that body is above `ANSWER_BYTES`, each call through the front reads 502 and the log
  `the answer states <n> bytes`." A page above that bound reads so, and a smaller `limit` ends it.
- "A larger `ANSWER_BYTES` delays that, up to the platform's 6 MB on the document, and does not end it: the cursor and the
  size bound that issue #209 leaves to later work do." The cursor and the `limit` of this file are those.
- "A deployment reads the 1 MiB of the figure above on the length of these two bodies." It reads it on the answer of
  `status` and on a page. A page of 1,024 lines of 1,020 bytes with their facts is 1.17 MB, above that figure.

Of `548-the-repository-builds-the-front-s-function.md`:

- "Of what the caller sent, the body alone goes on." The body and the query of `GET /v1/reports` go on.
