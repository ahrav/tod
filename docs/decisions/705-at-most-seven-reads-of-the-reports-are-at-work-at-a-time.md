# At most seven reads of the reports are at work at a time
Area: Service

A read of `GET /v1/reports` takes one of seven permits ahead of its first read, of the sink or of the record store. It
gives the permit back when the handler returns. With none free the handler answers 503 with 0 bytes at once and reads
nothing. So seven reads at work leave one of the listener's eight workers for a post, an operator's call or the health
document. "Limits" names what else can hold that worker. *A page*, *the table* and *a scan* are those of
`667-the-reports-read-answers-in-pages-each-with-the-totals-at-it.md`.

The reason. A worker serves one connection at a time, and a read holds its worker while it reads the sink and the store.
The store's handle is one lock. At most once in 10 s one read scans for the table, which takes about 0.47 s on a root of
45,565 reports, and the row reads of the others wait for that lock. Where eight reads are at work in that moment, a post
waits until a worker comes free. A counted row of 30 December 2026 put one sender beside eight readers that walk all
pages, on the draft of #667. Of 4,800 posts 59 waited over 100 ms, the longest 470 ms, against a bar of none. Each of
the 59 was sent while eight reads were at work. Issue #705 also counts 13,156 posts that were sent with seven requests or
fewer at work, and none of them waited so long.

## The permit

- **The number** is `WORKERS - 1`, from the listener's own constant: `READS` in
  `crates/tod/src/serve/endpoints/reports.rs`. A change of `WORKERS` moves it, and the build fails where it would be 0.
- **The count** of the reads at work is one atomic integer, `at_work` of `Sink`, beside the table. A read takes its
  permit by one conditional addition, which holds no lock and is tried again where the count changed under it. A read
  that finds the count at seven leaves it as it stands.
- **The way back** is the end of the value `Permit`, which takes one from the count. The handler's frame owns the value,
  so each return ends it, and so does a panic that unwinds through the handler. The panic goes on to the listener, which
  closes that connection with no answer, as before.
- **The order.** The permit stands ahead of the sink's opening and of the check of `limit`. Past the seventh
  read a `limit` out of its range, or a cursor that names no boundary, reads 503, where it would read 400 with a permit.
  Both send the reader 0 bytes. The gate stands ahead of the handler, so a request that it refuses takes no permit.

The front relays this 503 as it relays each other one.

## What a reader does at a 503

**A reader that reads 503, or whose connection closes with no answer, waits one second and sends the same request
again.** This stands in the place of the sentence of #667's file on a 503. The 503 has one form and names no cause:
seven reads at work, an unreadable sink, a failed store read and a refused reservation read alike. A walk loses no line
by the wait: a page inside it names its place and its cutoff, and its first page takes the cutoff of the read that is
served.

## The ruling

The decision panel ruled on this form on 30 December 2026 at 03:14 UTC, two votes of two. A build that differs from it
goes back to the panel ahead of its landing. A worker kept for posts, an index of trace entries, a scan in parts, a
bound on the operator's calls or on one reader, and a retry header stay out. Two readings of a counted row bring a part of
that back, beside the two of #667's file that stand for the index, a worse wait of an ending session and a worse
resident memory:

- a post that waits over 100 ms in a counted row on this change brings the worker kept for posts back to the panel;
- a counted row in which one scan takes over a second brings an index of trace entries, or a scan in parts, to it.

## Limits

- **The operator's call reads the record store too.** One that waits for the handle while a scan holds it can take the
  eighth worker, and a post then waits behind it.
- **A worker is held from its accept,** ahead of the permit. A peer that sends no head holds one for up to 10 s, and a
  post whose body arrives slowly for up to 30 s, by `217-the-working-figures-of-the-listener.md`. One of them beside
  seven reads at work leaves no worker free.
- **The permit ends with the handler, and the listener writes the answer behind it.** A reader that takes its page slowly
  holds a worker and no permit, for up to 40 s from its accept. One of them beside seven reads at work leaves no worker
  free.
- **A reader that asks again with no pause pays a whole handshake a try,** on the one free worker. A post that arrives
  in that time waits for each try ahead of it: one beside eight readers, and up to N - 7 beside N. The wait of one second
  above keeps the tries of one reader apart.
- **No late post tells any longer how long a scan has grown,** since the reads that wait for a scan hold seven workers at
  most, however long it is. In a counted row the longest read of a page bounds the length of a scan from above.

## The sentences this changes

Each is quoted whole and keeps its bytes where it stands. Behind each stands what holds from this change on.

Of `667-the-reports-read-answers-in-pages-each-with-the-totals-at-it.md`:

- "The handler opens and admits the sink at each request, as landed." It does so at each request that holds a permit.
- "`Sink` in `crates/tod/src/serve/endpoints/reports.rs` holds this table, the count and the clock." It holds the count of
  the reads at work too.
- ""The ruling" names the readings that bring it back.", on the index of trace entries. The post over 100 ms is none of
  them any longer. A scan of over a second in a counted row is one, by "The ruling" of this file.
- "It reads each line's time in the record store at each request, and the cost in the table." It does so at each request
  that holds a permit.
- The table of the refusals gains one row: a read while seven are at work answers 503 with 0 bytes, with no byte of the
  sink read and no store call.
- "Where two of them hold, the gate goes ahead of the handler, and the 503 of a sink that fails its opening or its
  admission goes ahead of a 400." The gate goes first, then the 503 of a read with no permit, then the 503 of the sink's
  opening or admission, then a 400.
- "The handler judges `limit` behind both and ahead of the sink's first byte, so a `limit` out of its range reads 400 over
  a sink whose bytes fail to read." It judges `limit` behind the permit too, so such a `limit` past the seventh read
  reads 503.
- "**503, or a connection that closes with no answer:** send the same request again." Wait one second, then send the same
  request again.
- "A worker kept for posts returns to the panel where one of these holds:", with its two rows, "a post waits over 100 ms
  beside eight readers that walk pages;" and "a counted row of the capacity run shows a post behind occupied workers." It
  returned on 30 December 2026, and the panel chose the seven permits. It returns again where a post waits over 100 ms in
  a counted row on this change.
- "Where a post of that row waits over 100 ms, the panel is asked on the worker kept for posts, and on an index of trace
  entries beside it, as a change of its own ahead of this one's merge." The row was read, the panel was asked, and this
  file states what it chose.
- "It waits for one of the three readings that "The ruling" names for it: a post that waits over 100 ms beside eight
  readers, a worse wait of an ending session, or a worse resident memory." The first of the three is now a counted row
  in which one scan takes over a second. The other two stand.
- "A post over 100 ms brings the worker kept for posts back to the panel, with the index beside it." It brings the kept
  worker back alone.
- "They still do, by their row reads.", on the sentence of file 539 on up to eight reads at a time. At most seven do.

Of `539-the-reports-read-adds-each-line-s-time-and-its-task-s-cost.md`:

- "**Up to eight reads at a time contend with the loop for the handle,** one for each worker of the listener, and the
  handle's lock keeps no order among them." Up to seven do, one for each worker of the listener but one. The lock keeps
  no order, as before.
- "While eight reads run, no other request is served." At most seven run. While they do, one worker is left for the
  other requests, within the limits above.

Of `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`:

- "The handler looks the path up at each request and opens it with the flags that make an open of a named pipe return at
  once and refuse a link as the last component, on Linux on aarch64, arm, x86, x86_64 and riscv64, whose flag values the
  package knows; it reads the file where the path and the opened descriptor both name that recorded file, private to the
  run's user with one link." It does so at each request that holds a permit.
- "From the start of the listener's workers until the settled write of the health file succeeds, each of the two posts is
  read to its declared length and answered 503 with 0 bytes, with no append and no command run, while the two reads answer
  in that time too, `GET /v1/health` with the document of the status `starting` and `GET /v1/reports` with the sink's
  lines." In that time too a read of the reports while seven are at work answers 503.
- "A sink that does not read so, a target whose flag values the package does not know, or a sink whose bytes or answer
  cannot be reserved answers 503 with 0 bytes." A read while seven are at work answers so too.

Of `219-health-reports-producer-failures.md`:

- "`GET /v1/reports` looks the sink's path up at each request, as before, and reads the file where the path and the
  descriptor it opens both name that recorded file." It does so at each request that holds a permit.
