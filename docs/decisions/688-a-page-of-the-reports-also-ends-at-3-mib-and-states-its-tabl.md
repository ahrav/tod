# A page of the reports also ends at 3 MiB and states its table's time
Area: Service

A page of `GET /v1/reports` ends at 3 MiB of whole lines where that comes ahead of its `limit`, so the front admits
every page of more than one line. The answer gains one member, `costs_at_ms`, the store's time of the table that the
page's costs come from. The words page, walk, cursor, cutoff, table and scan are those of
`667-the-reports-read-answers-in-pages-each-with-the-totals-at-it.md`, and this file replaces the sentences of it that
stand at the end.

The reason. The front admits an answer of 4 MiB, and a line holds a judgment of up to 32,768 bytes in hexadecimal digits,
so it can be about 66 KB long. A page of 256 lines of 17 KB passed 4 MiB: the host read and built it whole, and the
reader got an empty 502 at each try, with no word on why. Sessions that write long judgments bring a deployment's reader
there with no change of the reader. The costs had a gap of the same kind. A line whose task was charged behind the last
scan reads too low, and the answer did not say when that scan was, so a reader who asked again could not tell whether
the second answer used a newer table.

## The page ends at a byte count too

A page holds whole lines until the first of three is met: `limit` lines, the cutoff, or 3,145,728 bytes of lines with
their line ends. The line that would pass the count opens the next page. A page holds its first line whole whatever its
length, so a walk at the host always moves on. The first of the limits below ends a walk through the front.

- **Why 3 MiB.** The facts take at most 143 bytes a line and two brackets, which is 146,434 bytes for 1,024 lines, and the
  rest of the answer takes under 300 bytes. So the body of a page of more than one line stands under 3.2 MiB, and the
  front's bound of 4 MiB holds it. `548-the-bounds-of-the-front-s-function.md` calls those 4 MiB a working figure. A
  figure that replaces it stays above 3.2 MiB, or the count here is lowered ahead of it. A case of `reports.rs` reads the
  figure from the front's source and fails where the longest such body passes it.
- **`next` alone says whether a walk goes on.** It is the three numbers of the next page while lines of the cutoff remain,
  as before. A page with fewer lines than its `limit` can have a next one, so a reader that stops at a short page misses
  the lines behind it. A poller that stops there and goes on from `cutoff.bytes` never reads them.
- **What a page reads and holds.** The handler stops reading in the chunk that brings it to the count. 3 MiB are 48 of its
  chunks, so a page reads at most 3 MiB of lines, or a longer first line and the rest of the chunk in which it ends. It
  holds what it read twice while it writes the body, and the first of the two buffers can take up to double the room that
  it fills: 4 MiB for a page of the count. A page of 1,024 lines of 66 KB was 68 MB, held twice.

The count is taken over the lines alone and not over the whole body. So a reader can add it up from the lines that it
sees, and the facts and the frame have the bound above.

## The answer states the table's time

The last member of the answer is `"costs_at_ms":<milliseconds>`, the store's time that the scan of the table read ahead
of its reads. It belongs to the one table that this page's costs come from.

- **`null`** stands on a page with no line, which reads no table, and while no table stands.
- **What the number covers.** A trace entry whose commit ended ahead of that reading is in the sum. An entry that was
  committed between the reading and the end of the scan can be in it too.
- **A number above an earlier answer's says a newer table.** A reader that wants a later figure of a line sends the same
  request again 10 s or more behind this answer, until the number has changed or a deadline of its own has passed. The
  next scan is due at the larger of 10 s and twenty times the last scan's length, counted from that scan's end, and a
  failed scan changes no number. So no single wait is sure to bring a new one. A walk by `next` needs no wait.
- **A line's cost is `null` where its `at_ms` is not under this number,** by the table's rule on a line that it does not
  cover.
- **The number gives no age.** It is a time of the store's clock, which stands ahead of the host's clock while that one is
  behind it. So a reader never compares it with its own clock.

The number stands in the table beside the sums, and a page takes both by one read. So a scan in flight, a failed scan and
a store time that has moved on change no answer's number until a new table stands.

`v` stays 1. A reader ignores a member that it does not know, and an answer with no `costs_at_ms` is an earlier build's
and leaves the table's time unknown. The front relays the body's bytes and needs no change. The order of a rollout that
the file of #667 gives stands, and this change adds no order of its own.

**Beside a host of #667's build,** ahead of the rollout or behind a way back, a page can still pass the front's bound, and
a 502 does not tell the build. So a reader whose query is well formed and still reads 502 names a smaller `limit` with the
same cursor, whatever it read before, down to `limit=1`. It waits between two tries, and longer at each. A 502 that stays
at `limit=1` is a case of the first limit below or a host that does not answer. At a host of this build the smaller
`limit` does no harm.

## The ruling

The decision panel ruled on 30 December 2026, on the form as built at `16310d0a1439`. It admitted both parts of its one
point, by two votes of two:

- The answer's new last member is `costs_at_ms`, the store's time of the scan behind the page's costs, with `null` where
  the page has no line or no table stands.
- A page also ends at 3 MiB of whole lines, so it can hold fewer lines than its `limit` with a `next` behind it.

The panel set no condition beyond two sentences: the pull request's description takes this file's rule for a reader
behind a 502, and the list for a host of this build says that such a reader does not go by it. Behind that commit, review
round 1 changed how the handler reserves the answer's tail, some test cases and some sentences of this file, and it
changed no byte of an answer, no status code and no rule of a page or of a scan.

## Limits

- **One line longer than the front's bound does not pass it.** Such a line stands alone in its page, and the front answers
  502 at each try. The front's bound counts the page's whole body, with the line's fact and the frame. The cursor behind
  the line stands only in the body that the front drops. So a walk through the front ends there, and the lines from that
  one to the cutoff stay unread, while at the host the page is whole and names its `next`. A reader whose well-formed
  request still reads 502 at `limit=1` after a few tries stops, keeps its offset and any cutoff that it holds, and reports
  both. It does not count the walk as ended. The 502 does not tell this case from a host that does not answer: for that
  request the front's log holds `the answer states <n> bytes` in this case alone. No line of today is that long: the
  longest that a judgment gives is about 66 KB.
- **The number tells the table's time and not that of a scan that failed since.** A reader whose number stands still over
  many reads cannot tell a slow interval from failing scans. The read that made a failed scan got the 503.
- **Two pages of one walk can come from two tables.** Each states its own number. A reader that adds up the costs of a
  walk sees by a changed number that the table changed. Equal numbers do not show one table, by the next limit.
- **While the host's clock stands behind the store's time, two tables state one number.** The store's time then stands
  still, and a reader asks again at the pace above until it rises or the reader's deadline has passed.
- **Behind a start a newer table can state a lower number,** where the host's clock went back and no commit followed the
  earlier reading. A lower number says a newer table where its request was sent behind the earlier answer. Of two requests
  in flight at once, the later answer can come from the older table.
- **A page of long lines still costs its row reads one at a time,** and a walk over long lines can make more requests than
  one over as many short lines. With no `limit`, 600 lines of 17,000 bytes with their line ends are four pages, and 600
  lines of 100 bytes are three.

## The sentences this changes

Each is quoted whole from `667-the-reports-read-answers-in-pages-each-with-the-totals-at-it.md` and keeps its bytes there.
Behind each stands what holds from this change on.

On what a page holds:

- "The answer is
  `{"v":1,"reports":[...],"facts":[...],"cutoff":{"lines":N,"bytes":B},"next":"<cursor>"}`." The answer is
  `{"v":1,"reports":[...],"facts":[...],"cutoff":{"lines":N,"bytes":B},"next":"<cursor>","costs_at_ms":T}`.
- "A page holds at most `limit` lines: 256 where the query names none, and at most 1,024." It holds at most that many lines
  and at most 3,145,728 bytes of them with their line ends, and a longer first line alone.
- "The page takes the cutoff at its read and holds the lines from that place on." It holds them up to the first of its three
  ends. The rest holds.
- "It holds the lines from `offset` up to `bytes` and states the cutoff that it carries." It holds them from `offset` up to
  the first of its three ends, and `bytes` is one of them. The rest holds.
- "It then reads one byte ahead of each boundary that it judges, and the page's lines in chunks of 64 KiB until the last of
  them ends." It reads the lines so until the last of them ends or the count is reached, and it reads a longer first line
  to its end.
- "A reader that asks as before and meets a longer sink gets its oldest 256 lines with status 200, under the same `v` 1."
  It gets fewer than 256 where they pass 3 MiB.
- "So each reader outside the repository reads `next` ahead of the first host of this build whose sink passes 256 lines."
  It reads `next` ahead of the first host whose sink passes 256 lines or 3 MiB.

On the front's bound, for a host of this build; a reader that sees a 502 cannot tell which build answered, so it does not
go by this list:

- "**502 of the front:** it stands for a query of another form too, beside a host that does not answer and a page over the
  front's bound." It stands for the first two, and for a page over the front's bound only where that page is one line.
- "Check the form, send the request again, and name a smaller `limit` where the 502 stays." The step stays, with the same
  cursor and down to `limit=1`, since a 502 does not tell the build. At a host of this build a smaller `limit` ends no 502
  of a page over the bound, since such a page is one line and stays whole. Behind a 502 that stays at `limit=1` a reader
  stops, by the first limit above.
- "**The front admits an answer of 4 MiB.**" It does, and each page of more than one line stands under it.
- "A page of 1,024 lines stands under it where they average under 3,900 bytes." A page of 1,024 lines holds lines of 3,072
  bytes on the average at the most, and stands under it.
- "A reader of longer lines names a smaller `limit`." It needs none ahead of a 502, since its pages end at the count.
- "A reader whose page is well formed and still reads 502 asks again with a smaller `limit`: 63 lines of the longest that a
  judgment gives pass." It still does, by the step above. At a host of this build the size of a page of more than one line
  is not the cause, and 47 of the longest lines that a judgment gives stand in a page.
- "**The host bounds a page by its lines and not by its bytes.**" It bounds a page by both.
- "A page of 1,024 lines of 66 KB, the longest that a judgment gives, is 68 MB, which the handler holds twice while it writes
  the body." No page holds that many of them. The handler holds twice at most the lines of the count, or one longer line
  with the rest of its last chunk.
- Of its words on `548-the-bounds-of-the-front-s-function.md`: "A page above that bound reads so, and a smaller `limit`
  ends it." Only a page of one line can stand above that bound, and no `limit` ends it.
- Of the same: "The cursor and the `limit` of this file are those." The cursor and the count of bytes are those.

On the time of the table:

- "No member of the answer states the time of the table, so an answer does not tell how old a figure is." `costs_at_ms`
  states that time by the store's clock. An answer still does not tell how old a figure is by a reader's clock.
- Of its words on `539-the-reports-read-adds-each-line-s-time-and-its-task-s-cost.md`: "The answer holds the members
  `cutoff` and `next` too." It holds `costs_at_ms` beside them.
- Of the same: "It covers the chunks of the count and of the page, the sums by task, the rendered facts and the final body."
  It covers the answer's text from `cutoff` to its end too.
- Of its words on `219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`: "An answer holds one page of the
  complete lines, with `facts`, `cutoff` and `next`." It holds `costs_at_ms` beside them.
