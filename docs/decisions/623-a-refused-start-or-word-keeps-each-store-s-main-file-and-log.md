# A refused start or word keeps each store's main file and log
Area: Service

Ticket 623. A start, `tod status` and `tod replace-spool` judge a root across its stores ahead of the first write to a
store's main file, to a log that holds bytes or to the sink. Each adapter opens in two steps. A *first step* reads and
judges. A *second step* writes: it is the landed first-use step of the store. Between the two a handle or a store is
*held*: it reads, and each adapter refuses a write on it (see "The two calls of each adapter"). A root that one of
the judgments refuses keeps each main file and each log as found, whichever store's line refuses it. The one exception is
a start on a record store with a pending layout step (see "The limits"). An index (`-shm`) can change, and so can the
health document, which stands outside the data directory.

Ahead of this change each open that passed ended with its second step. A root that a line across the stores, the spool's
own open, the sink or the stored cap refused had then had its stores' files rewritten ahead of the refusal. No stored row
was lost by that, since each open plays a whole log into its main file. A copy taken behind such a refusal was no longer
the root as found.

## The order

1. As landed: the mask, the file size limit, the lease, the checks of the parts, `drop_logs` and `read_pairs`.
2. The first steps (`first_steps` of `crates/tod/src/serve/setup.rs`): the blob root and the record store, then the fault
   of the record store's handle and that of the blob root; the check of entry
   `588-the-cursor-is-judged-against-the-spool-s-last-position-ahead.md`, for `intake` and then `triage`; the spool; the
   sink's flags, its pin and its state. At a start the producer's handle then joins the spool, and the record store's
   second step runs where a layout step is pending. The check of entry 588 compares a stored cursor with the last position
   alone. It passes over a source whose cursor or root scope is absent or not well formed, and over each project.
3. The registration (`registered_in` of `crates/tod/src/serve/wire.rs`), for `triage` where the pair stands, then for each
   stored project, and then for `intake`. More than 8 projects are refused ahead of `triage`, and a scope or cursor that no
   gain writes ahead of the first project. Each source cursor that the record store holds is judged by both lines of the
   position.
4. At a start, the stored cap (`capped`). Behind it, at a start with an agent configuration, the first comparison of
   `TOD_PROJECTS` with the stored projects; see "The configured projects".
5. The writes, by two calls. `Held::sink` makes a start's repair of the sink and the open of the destination. Behind it
   `tod replace-spool` makes its own judgments (`replaceable` of `crates/tod/src/serve/replace.rs`), in this order: the
   acknowledged position of `intake` against its last, whether the stored projects read and are at most 8, the same pair of
   `triage` and of each stored project, a whole range that is left at every one of these sources, and the retired name that
   its time gives. Where one refuses, or a position
   does not read, the word ends at status 1 with its own line and `Held::write` does not run. `Held::write` makes the
   record store's `fold`, with the raise of the form level at a start; the blob store's `release`; the spool's `fold`. A
   failure is refused with the landed text of its step. That of `release` has the line of the blob of no bytes.
6. At a start, the connections writer, the client's directory, the listener and its gate, the agent's set-up with the
   second comparison of the projects, the gain of a project and the first `healthy`, as landed.

`set_up`, `set_up_named` and `judge` run points 2 and 5 for their other callers. `judge_as_found` runs them for a case of
issue 682 alone. `tod pause`, `resume` and `cancel`, and `tod status` and `tod replace-spool` on a root that is no
service's, open the record store by its two steps with the handle's fault read between them. An entry that names
`judge_with` or `judge_as_found` as the road of a start or of `tod status` now means `first_steps` and then the two calls
of point 5, and one that names `set_up_named` as the road of a start means `set_up_held`.

`tod spend` takes the road of `tod status`: points 2, 3 and 5, with no judgment of its own ahead of `Held::write`. Each
refusal of `spend::write` stands behind the writes, as landed.

**A check that a later change adds to a first-use step stands in the first step.**

The read back of `608-a-start-reads-back-the-main-file-s-blocks-that-its-log-names.md` stands in the first steps, behind
`read_pairs`. A root that a judgment of points 2 to 5 refuses has passed it. It opens the main files and the logs to read
alone and writes no byte.

Behind the refusal of `587-the-spool-s-open-refuses-a-log-with-an-answered-append-behin.md` the record store's main file
and its log stand as found, and its index stands too, with bytes that the engine can have made anew.

## The configured projects

Entry `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md` compares the stored projects with
`TOD_PROJECTS` behind the agent's set-up, so behind the writes. A configured start now makes that comparison
(`projects::compared`) twice: behind the stored cap and ahead of the first write, and at the place of entry 605.

Where the first comparison refuses, the start withholds its writes and goes on:

- It repairs no sink, runs no `Held::write` and calls no connections writer, so it raises no form level. The destination
  opens, and the stores stay held.
- The client's directory, the listener, the gate, the launcher and the descriptor check are judged as landed. Where one of
  them refuses, its line is said ahead of the project's, as before, and the root stands as found.
- At the place of entry 605 the start ends at status 1. It says the line of the second comparison, or that of the first
  where the second passes. So a start that the first comparison refuses never serves.

Each line of the comparison has a case in `crates/tod/tests/start/refused_root.rs`. Three lines come from stored rows
alone: another share, another build's label and a stored project that the name lacks. The line for a project whose scope
or cursor no gain writes is said at the registration (point 3), and its case observes that place. The line for rows that
do not read needs a change behind the registration's listing, which its case makes at `Stop::Cleared`, in the walk of
`intake`'s deliveries.

The value `unread` of the cap's line, for a scope of `triage` that does not read, needs a change at that place too, and so
does the line for a cursor of `triage` that does not read. A case makes both there. No root at rest reaches either.

The gain's own refusals (row 6 of the order in entry 605) stand behind the writes, as landed. The triage root's spend and
a failed commit are two of them. The library's `projects::gain` opens a stopped root by `wire::judged`, so each of its
refusals behind that open stands behind the writes too.

**The word and a project's source.** `tod replace-spool` refuses a project's unacknowledged delivery since entry 605.
`replaceable` judges the source of each stored project beside `intake` and `triage`, so that refusal stands ahead of
`Held::write` too. Where the stored projects do not list, `Held::write` does not run either.

## A compartment's long log and the word of an unsynced copy

By `677-a-long-pass-of-a-compartment-s-log-is-synced-in-slices-behin.md` a first use answers busy over the word at byte
132 of the index, which marks a copy with no sync. By
`682-a-stop-and-a-first-use-leave-a-compartment-s-long-log-in-pla.md` it leaves a log of 4,096 uncopied frames or more in
place. A held read (`compare_held` of `crates/tod-blob-fs/src/write.rs`) makes the judgments of that first use up to the
pass:

- It reads the index ahead of its transaction, by the function that the first use calls. A word above 0 ends it with
  `empty the compartment's log failed: busy error, code 5`, and the handle stays usable. An index that does not read ends
  it at the comparison, with the quarantine.
- It compares the frames and writes none.
- Behind its `ROLLBACK` it reads the index again. A word above 0, or an index that does not read, ends it with the busy
  line.
- It counts no frames and asks for no pass. So a long log passes the held read, and `release` leaves it in place.

The drop of a held store interrupts each connection. The close then asks for the word and not for the log's counts, since a
statement would clear the interrupt. So a log that another handle filled keeps its frames, and a log beside the word
stays.

The cases stand in `crates/tod/tests/service/refused_root.rs`, over a root whose stores closed behind a payload of
2,200,000 bytes, and in `crates/tod-blob-fs/src/tests/held.rs`:

- `a_held_judgment_over_a_long_log_passes_...`: both words and three starts end at the sink, behind the held read. Each
  main file and each log keeps its bytes, and the start behind them serves.
- `a_status_and_a_start_over_the_word_...` and `a_replacement_over_a_long_log_and_over_the_word_...`: the case holds the
  engine's lock on byte 128 of the index, so the word stands. Each line is the one that a first use outside a hold gives,
  and the word reads 1 behind the last refusal.
- `a_held_read_over_the_word_...` and `a_held_read_whose_index_does_not_read_...`: both reads of the index, each at a word
  and at an index with a second name.

## The writes that move

- The record store's second step and its raise of the form level: from ahead of the spool's open to behind the cap.
- The second step of each compartment that the registration names: from the read of its blob of no bytes to `release`.
- The spool's second step: from ahead of the sink to the end of the writes.
- The cut of the sink's part line: from ahead of the registration to behind the cap and the first comparison.
- The two connection rows and their manifests: from ahead of the cap to behind it and the first comparison.

## What a first step may write

- a store's index;
- the mode of an empty log or an empty index;
- an empty log and an index where none stood;
- a compartment's first read also removes the private name that a builder left, as landed.

It syncs a directory and an empty log. It compares the log's admitted prefix with the engine's index under the landed
`BEGIN IMMEDIATE`, with each check of the landed step, and leaves the close checkpoint off beside a log that holds bytes.
A held record store's drop runs the landed `clean_empty_log`. While the spool's entry is held, the drop of its last sole
handle runs no `TRUNCATE` pass, and a handle that joins writes nothing. While the blob store is held, a read runs the
comparison in the place of `first_use`.

An absent log and a log of 0 bytes are read as equal by the cases, and by the rows that a host owes.

## The two calls of each adapter

| Store | First step | Second step | A write on a held handle |
|---|---|---|---|
| Record store | `SqliteStore::open_held`, `open_held_as_found` | `fold` | `commit` answers `CommitError::Unavailable` |
| Spool | `IntakeSpool::open_sole_held` | `fold` | `append`, an advancing `ack` and `replacement` of each handle on the file answer `begin the write failed with code 5`, the first two as `Unavailable` |
| Blob store | `FsBlobStore::hold` | `release` | `put` and a batch of a payload answer `Unavailable`, `a held store puts nothing ahead of its release` |

**The same type, with a refusal at run time.** A held handle has the type of an open one, since landed cases pin the
signature that takes both. The refusal exists because a put on a held blob store would mark the compartment as synced
behind a comparison alone. It quarantines nothing, and the handle writes once the second step has passed. The record
store's and the blob store's refusals bind the held handle alone, and the spool's binds each handle on the file. A
`commit` on a held handle is refused ahead of the check of its transaction. A repeated `ack` and an empty batch answer
`Ok`. Code 5 is also the code of a busy write lock.

**A second step that fails** undoes no write that it or an earlier step made, and its store stays held:

- The record store's handle closes. A later `fold`, each read and `now` answer an error. So a handle has no connection
  behind a failed `fold` too, beside a rollback that left its transaction open. The `fold` can fail ahead of the raise's
  commit or behind it. On a handle with a fault it answers an error, writes nothing and leaves the handle reading.
- The spool's handle stays open, and the next `fold` runs the step again. It syncs a log of 0 bytes, which a pass leaves
  where its last sync failed. `fold` holds the file's gate, so a second `fold` and a write wait for a running one. A
  handle whose `ROLLBACK` failed closes, since its open transaction would keep the file's write lock. The file stays held,
  and the `fold` of a joined handle can pass.
- The blob store's `release` stops at the first compartment that fails. A `release` on a handle with a fault answers that
  fault and writes nothing. A held read that failed with no fault, such as a busy one, does not stop it.

A `TRUNCATE` pass that another reader holds back fails the step as busy. It can have copied frames into the main file by
then, and the log keeps its bytes. The failed handle's drop copies nothing more.

**`release` and a held read compare the root.** For each open compartment that owes its first use, `release` compares the
kept handle of the root with the entry at its path, and answers `sync the root` where they differ. A held read that owes
its comparison of the log compares the root first and answers the same. So a blob root that was replaced ahead of the
registration's read is refused there, ahead of the writes, and one replaced behind that read at `release`, each with the
line of the blob of no bytes. Every other `get` under a replaced root still answers its payload, by entry 348. The
comparison and the step are two calls.

**One comparison for each hold.** A held blob store compares a compartment's log at the first read that owes it, and
`release` compares it again.

**Where a check stands.** `prefix` of the record store and of the blob store, and `compare` of the spool, hold the checks
of the log for both steps. `compare` of the first two adds the write back and the sync alone.

**When the opened value is built.** `wire::open` builds it behind the connections writer, or over held stores where the
first comparison of the projects refuses. A start that a second step or that writer refuses drops the producer and the
stores ahead of the data directory's lease. A `tod replace-spool` that one of its own judgments refuses has an opened
value whose stores are still held, and drops it behind its line.

**No replacement of a held spool.** One function, `judged` of `crates/tod/src/serve/replace.rs`, holds the word's
judgments and their texts. `replaceable` calls it ahead of `Held::write`, and the word calls it again behind the
withheld or the passed writes, where it says its line. Where a read failed at the first call and passes at the second,
no judgment refuses there. The spool is still held, so `replacement` refuses, and the word ends at status 1 with `the
library made no replacement at spool-next-<ms>: begin the write failed with code 5`. It makes no name and exchanges
none. The spool's `fold` is the last call of `Held::write`, so an exchange follows only where every second step passed.

**When the word reads its clock.** `tod replace-spool` reads the time of its names ahead of the lease, since the judgment
of the retired name needs it. It read that time behind the stores' open before. So the names `spool-next-<ms>` and
`spool-retired-<ms>` and the new spool's range come from that slightly earlier time.

## The repairs that stay ahead of a refusal

- `drop_logs` advises the kernel to drop each log's cached pages and can cut an index to 3 bytes.
- The engine makes an index anew at a refused open.
- A store's own refusal leaves what it left.
- The cleanup of an empty log and its index.

## The two other forms

By reading the three groups of refusals that the ticket's goal counts; neither form was built or measured.

- **Judgments by readers with no engine, ahead of the opens.** They hold each row whose judgment has such a reader. The
  rows of the acknowledged position (4 copies of a running root, 139 sets of clones) need the two cursors alone. The 24
  refusals by the spool's own open and the 3 by the stored cap need the spool's open and the scope's decoder a second
  time. Each later line needs a reader of its own.
- **The order of the opens alone.** With the spool opened first, the record store's files keep their bytes at the 24 refusals of
  the spool's open. The rows of the acknowledged position and of the cap compare two stores or read an opened one, so each
  open that passed has written ahead of them.

## The landed sentences

Each landed file keeps its bytes. Each sentence stands whole, with what holds now.

### Narrowed

- `491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`: "Behind every other refusal ahead of a completed
  exchange: what `tod status` on that root leaves, whose open makes the engine's log and index beside the spool's main
  file where the judgment reaches the spool." It holds for each of those refusals but the ones that point 5 of the order
  names as the word's own. Behind those each main file and each log that holds bytes stands as found. That entry's step 4
  points to this sentence for the refusal of a whole range, and is narrowed with it.
- `583-a-whole-copy-of-the-data-directory-is-taken-with-the-service.md`: "**From the first start of the new build on, the
  root is treated as raised, whatever the start answered (point 5).**" The rule stands as the operator's safe reading. A
  start that a judgment of points 2 to 4 refuses has raised nothing where no layout step was pending.
- The same file: "By the entry a start that is refused behind the record store's open has raised the store." It holds for
  a start that is refused behind the record store's `fold`: at `release`, at the spool's `fold`, at the connections
  writer, the client's directory, the listener, the gate, the agent's set-up or the gain of a project. A start that the
  first comparison of the projects refuses runs no `fold`, so it leaves the level, also where it says the line of the
  client's directory, the listener, the gate or the agent's set-up. A start that the record store's own later
  step, `fold`, refuses can stand on either side of the raise's commit. Its line opens as a refusal of the record store's
  open does and so does not tell the store's level. The rule above, to treat the root as raised whatever the start
  answered, stays the operator's act.
- `528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`: "A start that is refused behind the record store's
  open, at the spool, the blob root or the listener, or that is killed behind the raise's commit, has raised the store, so
  the copy of the data directory is taken ahead of the first start attempt." It holds for the listener, where the first
  comparison of the projects passed, and for a kill
  behind the raise's commit. A start refused by the spool's open or by the blob root leaves the level. A start that the
  record store's own later step, `fold`, refuses can stand on either side of that commit, and its line opens as a refusal
  of the record store's open does and so does not tell the store's level. The copy is still taken ahead of the first
  start attempt.
- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: "That write stands ahead of each refusal behind
  the open, the listener's and the descriptor check's among them." It holds for the client's directory, the listener, the
  gate, the agent's set-up and the gain of a project, where the first comparison of the projects passed. The registration
  and the stored cap are judged ahead of that write.
- `550-the-agent-s-names-the-construction-site-and-its-working-figu.md`: "`wire::wire` calls it behind the bind, so the
  descriptor check reads a table that holds the stores, the spool and the listener, and ahead of the comparison of the
  stored cap." It holds up to the word "listener". The comparison of the stored cap now stands ahead of the bind.
- `456-a-sole-owner-s-last-close-empties-the-spool-s-log.md`: "The last live handle of a sole entry, dropped with a live
  connection, runs the crate's own truncating checkpoint once, taking the file's gate only if it is free, and gives its
  error to the file's mark." It holds for an entry that is not held.
- `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`: "The landed refusals of the two admitted
  connections, of the client's home, of the listener's three reads, of the bind, of the launcher, of the descriptor check
  and of the stored cap." The stored cap stands ahead of the others. The refusal of the two admitted connections stands
  behind the first comparison of the projects; the rest hold their places.
- The same file: "On a configured start alone, the comparison of the stored projects with `TOD_PROJECTS`, in this order:"
  The order of the lines holds, and each is said at that place. The start also makes the comparison ahead of its writes.
- `588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md`: "Now: it also reads the whole frames behind
  those N, once, and writes none of them." A start reads them twice, in the held read and in `release`.
- `682-a-stop-and-a-first-use-leave-a-compartment-s-long-log-in-pla.md`: "Each word on the stopped root walks the log too,
  and one that reads a payload runs the write-again: two calls of `tod status` took 2.1 s each at a log of 134 MB in the
  preview." A `tod status` or a `tod replace-spool` that a judgment ahead of the writes refuses runs none. One that passes
  reads the admitted frames once more, in the held read.
- The same file: "Now each start, and each word that reads a payload, writes the header and the admitted frames again,
  until a later copy of them is synced." It holds for a start and a word that no judgment ahead of the writes refuses.
- The same file: "Each close of a handle's connection then asks whether the main file still lacks a sync that the log makes
  up for." The close of a held store's connection asks so by the word alone. The interrupt keeps the frames of a long log.

### Ended

The first is of `588-the-cursor-is-judged-against-the-spool-s-last-position-ahead.md`. The other five are of
`550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`.

- "**A word that is refused behind the spool's open for another reason has emptied the spool's log.**" A word that a
  judgment ahead of the writes refuses keeps the spool's log.
- "The refusal also stands behind the reads of the keys, the bind and the runner's descriptor check, so a fault of one of
  them is named first." The refusal of a root of `intake` alone stands ahead of all three and is named first.
- "The start compares the stored cap with the configured one after the bind and the descriptor check." It compares them
  behind the registration and ahead of the writes.
- "Each start reads the registration's cap between the bind and `healthy`, and a configured start makes the descriptor
  check ahead of that read." Each start reads it ahead of the writes, and the descriptor check stands behind it.
- "So on a root of `intake` alone that holds no `Connection` row, the refused start has first stored those two rows." The
  refused start stores neither.
- "On a root of `intake` alone that holds no `Connection` row, a refused configured start has first stored the two
  admitted connections with their manifests, as every start does." The refused start stores neither.

### Widened

- `36-a-refused-store-keeps-its-files-as-they-were.md`: "A refused handle or connection then closes without the
  checkpoint, so the main file keeps its bytes and the log keeps every frame it held." It holds for a held handle too,
  whichever store's line refused the root.
- `347-the-first-use-step-compares-the-log-with-what-the-engine-adm.md`: "`rewrite`, the function of the second write,
  does these things in this order beside a log that holds bytes, for `open` and for `from_connection` alike, and
  `compare`, `index_header` and `rewrite_prefix` hold its comparison:" A first step runs the same comparison with each
  write answered by its length and with no sync. `fold` runs the list whole.
- `455-the-first-use-step-requires-a-whole-log-header-at-each-count.md`: "The first-use step is `compare` and
  `rewrite_prefix` of `crates/tod-store-sqlite/src/lib.rs`, `compare` of `crates/tod-intake-spool/src/lib.rs` and
  `compare` of `crates/tod-blob-fs/src/write.rs`, each under its `rewrite`'s `BEGIN IMMEDIATE`." The first step makes the
  same comparison under the same lock, by `prefix` in the record store and the blob store and by `compare` in the spool.
- `482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`: "A compartment's log keeps its bytes until a call
  names the compartment, and the spool's until the next start opens it, so each word on a stopped root can walk those logs
  again, and each start a compartment's, up to 256 MiB for each such compartment." Each log also keeps its bytes behind a
  start, a `tod status` or a `tod replace-spool` that a judgment ahead of the writes refuses, so the next one walks it
  again.

### Standing

A reader could take these for ended. They stand whole.

- `223-every-start-calls-the-connections-writer-outside-the-build-o.md`: "Every start of the service calls
  `tod::connections::store_admitted` once, with the two admitted connections `INTAKE` and `TRACKER` as their constants
  stand, under the scope of the source `intake`." and "The call stands in `serve::wire`, behind the check of the
  registration and ahead of the client's home, the three reads of referenced values, the bind and the first `healthy`."
  A start that the first comparison of the projects refuses ends without that call, as one that the registration refuses
  does.
- `577-an-open-of-the-record-store-refuses-a-log-with-later-commits.md`: "At the refusal the step has written and synced
  nothing and runs no pass."
- `482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`: "A read's refusal comes ahead of the open and is
  a clause beside those four: the line `tod <word>: the stores did not open: <refusal>`, at status 1."

## The pairs of faults whose line changes

Where one root holds both faults of a pair, another line prints first than before. There are these four pairs.

1. At a start, another cap or a root of `intake` alone, beside a fault of the connections writer, the client's directory,
   the listener, the gate or the agent's set-up: the cap's line or the fresh-root line.
2. A refused repair of the sink or a refused open of the destination, beside the producer's refusal, a line of the
   registration or the cap: that line.
3. A failed second step or raise beside a refusal that now stands ahead of it, or at a start a refused layout step beside
   a later refusal of the first steps: that refusal.
4. At a configured start, a refusal by the stored projects beside a failed repair of the sink, a failed step of
   `Held::write` or a fault of the connections writer: the project's line, or that of a refusal that stands ahead of it.

## The limits

- A start or a word that passes writes what it wrote before. `tod status` at status 0 still copies each log into its main
  file, but a compartment's long one, which entry 682 leaves in place. So do `tod cancel` of an unknown id, `tod pause` and `tod resume`, for the record store alone. The words that open
  the record store alone copy its log also where they end at status 1 behind that open, as a `tod pause` does at a line of
  a compartment's log. `tod status` on a root that serves copies each log too where it ends at status 1 behind its opens:
  its own read, an alert's record or standard output failed.
- A start that passes, and `tod status` and `tod replace-spool` on a root that serves, pay one more read of each log's
  admitted prefix and one more run of the record store's checks. `tod pause`, `resume` and `cancel`, `tod status` on a root
  that is no service's and each other open of the two stores pay both for the record store alone. The added read grows
  with the admitted prefix. In the record store, and in each compartment that a held read names, the checks can also read
  the whole frames of the log behind that prefix, so there the read can grow with the log's length. Beside an empty log
  the record store's checks run twice all the same. No bound is stated for any of these.
- None of the six measures times an open in two steps, so their readings say nothing of that cost. The time of a start and
  of `tod status` is a row that a host owes.
- A start on a record store below the binary's layout runs that store's second step ahead of the registration.
- Three kinds of the word's own lines end `tod replace-spool` at status 1 behind a write. One is a refusal by
  `IntakeSpool::replacement` and each line behind that call. The library judges the word's time against the spool's
  creation inside the call that makes the new spool, and entry 491 leaves that floor to the library. The second needs a
  fault or a change between two reads: a root that does not list, a root that is no longer the leased directory, or a
  handle that another owner shares. The third is `the root is no data directory of a service`, on a root of a record store
  and a blob store alone. As before this change, it stands behind the record store's `fold`, and no other store is
  written.
- No case makes a position or a range of the spool fail to read in the word's first judgment. A stored cursor and a
  retired name that do not read have a case each.
- A second step that fails is refused behind the writes ahead of it, the sink's first. A failed `fold` of the record store
  can have committed its own raise and layout steps ahead of the error, so the failed step's own writes can stand too. So
  a start that this step refuses can stand on either side of the raise's commit, and its line opens as a refusal of the
  record store's open does and so does not tell the store's level.
- `tod status` passes a root whose spool has no lock file, since a word opens no producer. A start refuses that root.
- A start with no agent configuration on a copy of a configured root was refused five times in a row with the unit failed,
  and changed two files of the root: the spool's index `spool/spool.db-shm` and the health document `health.json`.
- On a volume that loses writes, a first step can judge bytes that the device does not hold, since no step has synced the
  logs yet.
