# tod spend carries a spend onto a stopped root and moves its cap
Area: Service

Ticket 666, an addition to the first deployment's service under issue #209. The stored cap is the deployment's bound on
money, and it holds for one root's record alone. A root laid from a copy counts from the copy's figures: in three plays of
such a root 133,060 billionths were charged under a cap of 90,000. A root at its cap had no way back either, since a start
whose `TOD_SPEND_CAP` differs from the stored cap is refused and no word wrote a stored spend or a stored cap. `tod spend`
now writes both on a stopped root, and each act that writes leaves one note.

*The root* is the triage root, the scope of the source `triage`. *A project* is a scope below it whose cap is its share.
*The row* is a scope's `Spend` record, *the spend* its `settled`, *the reserved sum* the sum of the amounts of its `holds`,
and *the cap* the budget stored in the scope row. `665-tod-status-prints-each-scope-s-spend-and-a-dead-call-s-charg.md`
defines the same three figures: "For a scope, *the spend* is its row's `settled`, *the reserved sum* is the sum of the
amounts of the row's `holds`, and *the cap* is the budget stored in the scope row. Each is in billionths of a dollar, as
stored. A scope with no row reads 0 and 0."

## The words

```text
tod spend <root> carry <billionths> [<owner>/<name>]
tod spend <root> cap <billionths>
```

- A figure is the decimal digits of an unsigned 64-bit number as it prints: no sign, space, fraction or leading zero, and
  no number past that range. A cap of 0 is no figure.
- A name is one `<owner>/<name>` in the form of an entry of `TOD_PROJECTS`, by the same function (`named` of
  `crates/tod/src/triage/projects.rs`). The cap word takes none.
- `cli::line` answers the first word `spend` itself. Every other form ends at status 2 with nothing on standard output and
  this line on standard error:

```text
usage: tod spend <root> carry <billionths as decimal digits> [<owner>/<name>] | tod spend <root> cap <billionths as decimal digits>
```

`cli::Command` and `cli::parse` do not know the word. So it asks no front, and the operator's endpoint refuses it.

## The road

`main` runs the word in the arm of `tod replace-spool`, through `leased`, and the endings are that word's under the name
`tod spend: `. `serve::spend::write` takes the opened root by value, so the lease is held until the answer is made.

| The root | Status | The line behind `tod spend: ` |
|---|---|---|
| another process holds it | 3 | `the root is not stopped: another process holds its lease` |
| two stores that no service made | 1 | `the root is no data directory of a service` |
| under the restore mark, of another user, or one that `tod status` refuses | 1 | `the stores did not open`, with its landed clause where one stands |

A write to standard output that fails ends the word at status 1 with `standard output failed`, also where the act was
written. `tod status` then shows what stands.

## What an act reads

Under the lease `serve::spend::write` reads the stored projects by `serve::projects::admitted`, the listing that the
registration's check and `tod status` read. Then it reads the scope row and the row of the scope that it writes for, each
with its version, and the store's clock. Where two stored projects carry one name it ends as at a failed read, as
`tod status` does. It reads no name of the environment and draws no entropy.

It ends the same way over an unsound project and over a ninth one, which the road refuses ahead of it. So it does where the
spend row stands in another compartment than its scope row: the kernel refuses each reservation on such a row, so a carry
there would leave the scope without a call. That holds for each act on the row, an equal carry and a cap among them.
`tod status` prints such a row as it stands, by file 665.

The word raises no store. Over a store below form level 3 the store refuses a put of a row, so a carry there ends with the
last line of the table below. A cap is written there, since `Scope` and `Note` stand at level 1.

## The carry

The carry sets the row's `settled` to the figure where the figure is above it, and changes nothing else of the row. Each
hold stands, and the scope's next run start settles a dead one as landed.

- A scope with no row gains one with a figure above 0 and no hold.
- A figure whose sum with the holds passes the range of a spend is refused, also where it equals the spend, since no `spend`
  line prints such a row. Any other figure equal to the spend writes nothing and ends at status 0 with `written=no`.
- **A figure above the cap is written.** The spend is a fact, and the cap then denies each call on that row. A figure above a
  project's share is written too, and the share then denies each call of that project.
- The commit checks the scope row's version, puts the row at the version read, absent where none stood, and puts the note.
- With a name, the word carries that stored project's row in the root's place, by the same arms and the same commit over the
  project's two rows. No share moves.
- **For a root that replaces another, each `spend` line that the replaced root printed is carried by one word.** The figure is
  at least that line's `settled_billionths`, with its `reserved_billionths` where calls were cut, since a hold is settled at
  most at its amount. Where the laid root holds each project of those lines, each is typed ahead of its first start. The
  carry takes the higher figure and adds nothing, so behind a start the figure also holds what the laid root charged since.
- **A hold that the laid row keeps counts on top of the carry.** The replaced root's line can hold the same call, in its spend
  or in its reserved sum. A later run start of the scope settles the hold of a dead call on top of the carried figure, and a
  hold that names no call stays reserved. So the row can end above the replaced root's spend with its reserved sum, by at
  most the reserved sum that `tod status` printed on the laid root ahead of the carry. That sum is not taken off the figure,
  since a hold can settle below its amount.
- **A project that the laid root does not hold cannot be carried ahead of that start.** A copy taken ahead of the gain of a
  project has no scope for it, and the word ends with `the root holds no project of that name`. A start that names the
  project gains it at a spend of 0. The order there is: pause, start, stop, carry, resume. A paused root makes no call while
  its projects are gained and counted from 0: the gain of a start reads no pause, and the loop of a paused store takes
  deliveries in and claims no task. The start waits for `paused=yes`, and the resume waits until the last carry has ended at
  status 0.
- **A root's spend that is carried first can refuse that gain,** since the gain asks that the shares with what the root settled
  and holds sum to at most the cap. So the gain goes ahead of every carry there, the root's among them.
- **That gain passes only where the shares fit beside what the laid root itself settled and holds.** Where they do not, the
  operator stops, and whoever owns the deployment can name a higher cap for the gain. A second cap word sets it back once
  the project stands, ahead of a carry that would stand above it. It takes a figure at or above the root's spend with its
  reserved sum and at or above the sum of the shares. `TOD_SPEND_CAP` names the stored cap at each start.

## The cap

The cap word sets the root's stored budget to the figure and changes nothing else of the scope row.

- It refuses a figure below the spend with the reserved sum, and a figure below the sum of the caps of the stored projects'
  scope rows. Both refusals stand ahead of the comparison with the stored cap.
- A figure equal to the cap that passes both writes nothing and ends with `written=no`. A lower cap that passes both is
  written.
- The commit checks the row's version, absent where none stands, puts the scope row at the version read and puts the note.
- The next start names the new value in `TOD_SPEND_CAP`. The landed refusal
  `TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>` stays, and the landed parse still holds the shares of
  `TOD_PROJECTS` to that value.
- A cap that passes both refusals, or a carry, can leave the cap below the shares with the spend. A start that gains no
  project serves there. A start that gains one is refused by the landed line of the gain.
- The scope row's new version ends a budget alert that `tod status` listed at the earlier one, since the alert's id holds
  that version.

## The note

Each act that writes leaves one note, under `Expect::Absent` in the act's own commit, so the row and its note stand together
or not at all. An act that writes nothing writes none. The text is one of these two, with the figures as the answer prints
them and 0 as the old spend of a scope with no row:

```text
tod spend v1: carry from <old> to <new>
tod spend v1: cap from <old> to <new>
```

| Member | Value |
|---|---|
| `id` | `NoteId::mint` of `created_at` and the first 16 bytes of the text's hash as a big-endian number, of which an id keeps the low 80 bits |
| `subjects` | none |
| `sources` | the key of the row that the act put, alone: `Key::Spend` behind a carry, `Key::Scope` behind a cap |
| `body` | the text's hash. The text is put into the blob store ahead of the commit |
| `scope`, `compartment` | those of the scope row that the act writes for |
| `created_at` | the store's time that the act read |

The two texts are the first that an operator's word stores in a note that is no alert's. The kernel's other notes that are
no alert's hold a kept read, which opens with `tod kept read v1`, a tool call's command or a question's text. No production
code put a `Key::Spend` into a note ahead of the carry. No record gains or loses a field and no kind is added.

**Two acts of one text at one time of the store share an id.** The second commit is refused whole, and the word ends with the
last line of the table below. That is one act made again inside one millisecond, such as a cap moved, moved back and moved
again. It is also a carry of the root and a carry of a project with the same two figures, since the id names no scope and
the two share a compartment. The store's clock gives the greater of the host's clock and the time of its last commit. So on
a host whose clock is behind that time, each word reads one time until the clock has passed it. A figure one billionth
higher makes another text.

## The answer and the refusals

An act that ends at status 0 prints one line on standard output: the `spend` line of `tod status` for the root, or for the
named project, as it stands behind the act, with two further members.

```text
spend source=triage scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n> was_billionths=<n> written=yes|no
spend source=<label> scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n> project=<name> was_billionths=<n> written=yes|no
```

`was_billionths` is the former spend behind a carry and the former cap behind a cap. `serve::status::spend` prints the part
that both words share, from a read of the row behind the commit.

A refusal of the word's own ends at status 1 with nothing on standard output and one line on standard error, which names
figures and no path. The first that holds, in this order, ends the word. A failed read of the scope's two rows or of the
clock, and a row in another compartment, stand behind the second and the third line.

| The line behind `tod spend: ` | Where |
|---|---|
| `the rows of the triage root did not read` | the listing, a row of the scope or the store's clock did not read, or a row stands as "What an act reads" says |
| `the root holds no triage root, so no spend and no cap` | |
| `the root holds no project of that name` | a carry with a name |
| `the carry <figure> is below the stored spend <spend>; a carry only raises` | |
| `the carry <figure> with the reserved sum <sum> passes the range of a spend` | |
| `the cap <figure> is below the stored spend with its reserved sum, <both> (settled <spend>, reserved <sum>)` | |
| `the cap <figure> is below the sum of the stored projects' shares, <sum>` | |
| `the text of the act's note was not stored` | the blob store's put gave an error |
| `the store's time is past the range of an id` | |
| `the commit's outcome is unknown; tod status shows what stands` | also a commit that stands, where the read behind it failed |
| `the store refused the commit, and nothing was written` | a version moved, the note stood, a row's body would pass the store's largest, or a carry over a store below form level 3 |

A refusal puts no record, the tenth aside, whose commit can stand. The last three can leave the note's text in the blob
store. So can the eighth, where the blob store's put gave an unknown outcome over a payload that it stored.

**Who runs the words.** The user that owns the stopped root, on the root's host. A word opens no listener. An answer and a
refusal of the word's own hold a scope id, a project's name and figures of money: no account, no provider and no path. A
line of the road can name a path of the root, as landed.

## Limits

- **The figure is typed.** The word knows no other root, and a carry above the true spend stands. For the root the cap word is
  the way back. For a project it is a copy of the stopped root, taken ahead of the carry and laid again ahead of the next
  start, since no word lowers a project's spend and no share moves.
- **Ahead of the laid root's first start the copy that it was laid from serves as that copy,** where it holds the project. It
  also takes back the pause, each cancel and each other `tod spend` said on the laid root, so each is said again. Behind a
  start it loses what arrived since.
- **Where the replaced root does not open, a carry is as old as the figure that it is typed from.** Such a root prints no
  `spend` line, and the deployment's record can hold an older one or none. The laid root then lacks what was charged since
  that line, and the cap bounds the two roots up to its time alone. A missing line is no spend of 0. The root stays paused
  until whoever owns the deployment has ruled on that gap.
- **The last line has four causes** and names none. `tod status` shows the two figures and the store's form level.
- **A raise stands in no trace entry.** Behind a carry the row stands above the sum of `cost` over its scope's entries by the
  raise, which the note names.
- **A copy laid later than a carry or a cap lacks it,** as it lacks each pause said since the copy.
- **No word moves a share or takes a project out.**
- **The cap bounds the root's own row, and each share its project's row,** as landed. So the root with its projects can pass
  the cap by at most the shares, and the cap word adds no third refusal.
- **A row whose body would pass the store's largest body** ends the carry with the last line of the table.
- **The text of a note can be stored with no note** behind each of the last four lines. No rule removes a blob.

## The sentences this file ends or narrows

Each landed file keeps its bytes. Behind each quoted sentence stands what holds now.

In `4-two-auxiliary-records-and-key.md`:

- "`Note` (`id`, `subjects`, `sources`, `body`) is a derived, rebuildable record that lists the records it cites by key and
  holds the hash of its text; it authorizes nothing by itself, and a read of it is checked against every record it cites and,
  through each cited note, every record that note cites, to the note chain depth; an unresolved source or a chain past the
  depth denies the read." The note of an act cannot be rebuilt: the row it cites holds the new figure alone. The rest stands.

In `71-the-command-line-its-exit-statuses-and-its-lines.md`:

- "The binary takes `tod status <root>`, `tod pause <root>`, `tod resume <root>` and `tod cancel <root> <task id>`, parsed by
  hand in `cli::parse`, which parses the id once." The binary takes `tod spend` too, parsed by hand in `cli::line`.
- "the line holds no path, payload byte or engine text." The word's own refusals hold none either. They hold figures, which
  the four commands' refusals do not.

In `71-the-binary-wires-four-in-memory-ports-beside-the-two-stores.md`:

- "No command mints an id or opens the spool". The word mints a note's id from the store's clock and the text, with no draw,
  and the judgment that it runs opens the spool.

In `79-spend-is-the-twelfth-record-kind-with-the-code-12.md`:

- "`Spend` (in `crates/tod-core/src/records/spend.rs`) holds `settled: Cost`, the sum of the charges of settled requests, and
  `holds: Vec<Hold>`, the reservations of requests in flight, followed by the four common fields (`scope`, `compartment`,
  `created_at`, `schema_version`)." Behind a carry `settled` is that sum with the raises, each named by its note.
- "The new kind also widens the values an existing body accepts: a `Note`'s `sources` may now hold `Key` variant 11, so a
  reader built before this change fails to decode a note that cites `Key::Spend`, as it fails to decode a `Spend` row." The
  carry is the first writer of such a note.
- "A row's `compartment` is the scope row's, and its `created_at` is the store's time of the plan that creates it." A row that
  a carry makes has the store's time that the carry read.
- "A charge above its hold is recorded whole, so a sum can stand above the cap after such a settle." It can also stand above
  the cap behind a carry.
- "A settle below its hold lowers the sum only while holds remain to settle, and a settle never lowers `settled`: once
  `settled` alone stands above the cap, only the owner's raise of the cap admits a reservation." No word lowers `settled`
  either. For the root the cap word is the owner's raise. For a project there is none.

The rustdoc of `Spend` in `crates/tod-core/src/records/spend.rs` also calls `settled` the sum of the charges of settled
requests, and that of `Note` in `crates/tod-core/src/records/auxiliary.rs` says that a derived note is rebuildable from what
it cites. This ticket changes no line of the core, so both keep their words. A carry can raise `settled` above that sum, each
time by the new figure less the old one, and an act's note holds the former figure, which no record that it cites holds.

In `79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`:

- "A scope's fields, its cap among them, change by the owner's commit alone, and a lowered cap reaches a reservation in flight
  through the scope row's store version, which the reservation's commit checks." It stands, and the cap word makes the
  owner's commit. The root is stopped then, so no reservation is in flight. No verb puts a `Scope`, as before.

In `79-the-budget-alert-and-the-refusal-denied-budget.md`:

- "One note stands for the refusals under one store version of the scope row, so a refusal that finds the note commits nothing,
  and a fixture commit that moves the scope row (a raised cap, a cap set back) starts a new episode with a note of its own."
  The cap word makes such a commit in production.

In `81-sandbox-and-compute-join-the-wiring-and-a-call-note-s-id-is.md`:

- "**A note's kind is told by its id.**" The note of an act is told by its text. A reader that has the
  word, the two figures and the time makes its id again.

In `223-the-sentences-that-the-word-serve-ends.md`:

- "This ticket adds the variant `Serve` with its arm, beside `replace-spool` of issue 491." The variant `Spend` joins them, in
  the arm of `replace-spool`.

In `305-a-root-has-one-owning-process.md`:

- "The lease binds the programs of this repository that open a root through the package `tod`'s two roads: the set-up, which
  the entry, the loads and the drills run, and the binary's four commands." The word takes the second of the two roads.

In `491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`:

- "`cli::line` answers `version` and `replace-spool` itself and routes a line to one of six arms." It answers `spend` itself
  too.
- "`replace-spool` calls no front and prints a third line at status 3, `the root is not stopped: another process holds its
  lease`." The word prints the same text behind `tod spend: `.
- "The four words on a stopped root are five, a root can hold retired spools and other spool left-overs beside its four parts,
  the adapter has three modules that allow `unsafe`, and each rule that an entry gives `leased` for the four words holds for
  the fifth." File 610 made them six. With `spend` they are seven, and each rule for `leased` holds for the seventh, which
  goes through it.

In `505-the-runbook-s-checkpoint-is-a-way-on-for-a-told-cut-alone.md`:

- "A whole copy loses the arrivals since it was taken, and takes back each pause, resume and cancel said since: a loss that
  the age of the copy bounds." It takes back each carry and each cap said since too.
- "The binary gains no word: the acts are the operator's, with the host's `sqlite3`, `flock` and `cp`." On a laid configured
  root one further act is a word of the binary: the carry, at the place that "The carry" gives it.

In `527-an-operator-s-word-opens-the-record-store-at-the-form-level.md`:

- "*A word* is `status`, `pause`, `resume`, `cancel` or `replace-spool`." It is also `spend`, which opens the record store as
  found.
- "Each of those kinds stands at level 1, so each word lands over a store at level 1. A later raise of one of those kinds makes
  the word's put over a lower store `Invalid`, and the change that makes it owes that word a line of its own." A carry puts
  `Spend`, which stands at level 3, so over a lower store it does not land. Its line is the last of the table above, which it
  shares with three other causes. A cap puts `Scope` and `Note` and lands there.

In `528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`:

- "An operator's word of this binary (`status`, `pause`, `resume`, `cancel` or `replace-spool`) opens a store at level 2 as it
  finds it and leaves it at 2, by `527-an-operator-s-word-opens-the-record-store-at-the-form-level.md`." So does `spend`.
- "No word puts a spend row, the one kind whose put through a handle at level 2 is `Invalid`." The carry puts one. Through a
  handle at level 2 it ends with the last line of the table above and writes nothing.

In `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`:

- "The decision panel bound when the missing leg is owed: ahead of the ready mark of the first change that touches
  `settle_applied` or `Spend::settle`, or that adds a production put of a spend row whose holds came from neither
  `Spend::admit` nor `Spend::settle`." The carry is a further production put of a spend row. It puts the holds as it read
  them and adds none, and a row that it makes holds none. Ticket 563 brought the leg.
- "`Spend::admit` keeps the ids of a row distinct and `Spend::settle` adds no hold, so no path of the kernel writes such a row:
  only a damaged or edited store holds one." It stands, for the same reason.

In `543-a-forwarded-body-is-checked-against-a-closed-form.md`:

- "The cost is held to the quote, the scope's settled spend stays at or under its cap, and the service's bill can pass both."
  Its middle clause holds of what calls charge. A carry can write a settled spend above the cap.

In `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md`:

- "The kernel posts the cost as given, and a cost above the hold would take settled spend past the cap (T1 of the
  specification in issue 239)." A carry can take it past the cap as well.

In `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`:

- "No word of the binary adds the `triage` pair to a standing root or takes it out, and none changes a cap." Its last clause
  ends: the cap word changes the root's.
- "So a way from one mode to the other needs a fresh root, in both directions, and a root keeps the cap of its first
  configured start." Its last clause ends: a root keeps that cap until a cap word moves it.
- "The start compares the stored cap with the configured one after the bind and the descriptor check." It stands. Behind a
  cap word the configured one is the new value.

In `550-the-agent-s-names-the-construction-site-and-its-working-figu.md`:

- "The root keeps that cap, so the cure is a fresh root." The cure is the cap word and a start with the new value.

In `551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`:

- "The scope's cap is the one total bound, all tasks of the source share it, and a root keeps the cap of its first start
  (limits L6 and L19 of issue 533)." Its last clause ends as above.

In `551-the-agent-s-directories-are-fixed-names-under-the-judged-roo.md`:

- "The set-up has built a fresh root by then, and that root keeps its mode and its cap." The cap word can move the cap.

In `583-a-whole-copy-of-the-data-directory-is-taken-with-the-service.md`:

- "The entry has an operator drain a scope's holds on the earlier build, and no command of `tod` settles a hold or reads one."
  It stands as file 665 has it: `spend` settles no hold either.

In `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`:

- "No word of the binary takes a project out, changes a share or changes the cap of the triage root." Its last clause ends. The
  two others stand.
- "A root restored from it holds nothing that was accepted, reported or spent since." It holds of the restored root. The
  carries bring over the spend of the lines that they are typed from, in the order and within the limits above.

In `610-the-word-check-judges-a-stopped-root-s-record-store-and-writ.md`:

- "With `check` they are six." With `spend` they are seven.

In `627-a-first-configured-start-takes-a-fresh-root-a-typed-drain-an.md`:

- "The first configured start stores `TOD_SPEND_CAP` for the life of the root, and the word prints no cap." It stores it until
  a cap word moves it. The second half ended with file 665.
- "A root that served as configured starts again only where the record of today names its unit as configured under that cap,
  with its recorded project configuration." It stands, and a cap word changes what the record has to name.
- "At another cap, at names taken out on purpose, at `unread` and at a silent record the operator stops." At another cap the
  cap word is a way on, where whoever owns the deployment names that cap and it passes both refusals.
- "The root's spend record falls back to the copy's, and the reports since the copy are absent." It stands until the carries
  are said.
- "`TOD_SPEND_CAP` is the deployment's bound on money and is meant to hold across a restore, and no operator's word prints a
  root's spend or carries it onto a laid root." Its second half ends: the carry does.
- "So the operator pauses the root, goes on to step 7 only behind status 0 with `paused=yes`, and leaves the resume to whoever
  owns the deployment: behind it the stored cap counts from the copy's spend record." Behind the carry of each line the cap
  counts from the carried figures, with each hold that the copy kept. The resume waits for the last carry too.

In `665-tod-status-prints-each-scope-s-spend-and-a-dead-call-s-charg.md`:

- "It leaves when the scope row takes a new version, since the alert's id holds that version. The word that raises a cap, a
  later ticket's, gives the root's scope row one. Until then nothing writes the scope row of a root or of a project behind its
  making: the operator's pause and resume write the store's own scope." The cap word is that word. Nothing writes the scope row
  of a project behind its making, as before.
- "The word prints the spend of a root. No word carries it onto a laid root." Its second sentence ends.
- "No command settles a hold." It stands.
- "Over calls that ended answered, cut by a stop and cut by a kill the two are equal to the unit once a start has settled the
  last." It holds of a row that no carry raised.
- "The sums still differ in six cases:" A raise by a carry is a seventh. The row stands above the record by it.

## The runbook's sentences that the words end, and the steps where a word enters

This change edits no page. The later ticket of the pages takes these.

- `a-start-refused-by-the-word-rows.md`, step 6: "No operator's word prints a root's spend or carries it onto a laid root." It
  ends. **The carry enters here,** on a laid configured root behind the pause. Ahead of it the page has the operator write down
  each `spend` line of the laid root, whose reserved sum bounds what "The carry" says of a kept hold. A cap word said on the
  replaced root since the copy is said again ahead of the first start and ahead of a carry that would refuse it. Two orders
  follow:
  - Where the laid root lists each project that the directory moved aside lists, one carry for each `spend` line of that
    directory goes ahead of step 7, of its spend with its reserved sum.
  - Where a project is absent, step 7 goes first, behind `paused=yes`, and gains it. Step 1 then stops the unit, each line is
    carried, and the unit starts again, still paused.
- The same place, for both orders: behind each carry `settled_billionths` is read against the figure typed and
  `was_billionths` against the line of the laid root, ahead of the next word. A figure typed too high is taken back as
  "Limits" says, with a new `at` for the second laying. The resume waits for the last carry at status 0.
- The same place, where the directory moved aside does not open: the deployment's record is the one source of the figures.
  "Limits" says how far such a carry holds and that the root stays paused.
- The same step: "This step loses the arrivals since the copy, and takes back each `tod pause`, `tod resume` and `tod cancel`
  said since." It takes back each `tod spend` too.
- The same step: "undone sessions can then run again, and the stored cap counts from the copy's spend record, which lacks what
  was spent since." Its second half holds only where no carry was said.
- The same step: "The root's spend record falls back to the copy's, and the reports since the copy are absent." It stands until
  the carries are said. The reports stay absent.
- The same file, step 2: "The spend record and the reports fall back to the copy's: step 6 says where both stand." The same.
- The same step: "Laying a whole copy loses the arrivals since that copy, and takes back each `tod pause`, `tod resume` and
  `tod cancel` said since: a loss that the age of the copy bounds." It takes back each `tod spend` too.
- `a-first-configured-start-on-a-fresh-root.md`, row 3 of "The refusal lines": "the root serves under its first cap alone,
  `<cap>`, by the act below". It serves under its stored cap, which a cap word can have moved. **The cap word enters here,**
  where whoever owns the deployment names another cap for the root.
- The same page: "Where the record names another cap, where the names were taken out on purpose, where it does not say, and
  where the line holds `unread` for `<cap>`, stop. Another cap needs another fresh root." Its first case and its last sentence
  end: the cap word gives the standing root another cap.
- The same page, point 8: "Where that read was not taken, or this root turns out to hold another cap, send nothing there and
  stop: a later try takes another root." The cap word can move that root's cap.
- The same page, point 1: "`TOD_SPEND_CAP` is the cap in billionths of a dollar, and "a root keeps the cap of its first
  configured start" (the entry)." And: "A start compares its cap with the root's stored one alone, and a first configured
  start stores it for the life of the root." A root keeps that cap until a cap word moves it.
- `the-way-back-from-a-configured-root.md`, "The state": "The new unit has its names, with `TOD_SPEND_CAP` as at its first
  configured start: "a root keeps the cap of its first configured start" (the entry)." The unit names the stored cap, which
  `tod status` prints.
- `a-copy-of-the-data-directory.md`: "For as long as the copy is kept, write down there each `tod pause`, `tod resume` and
  `tod cancel` said since the copy". Each `tod spend` has to be written down there too.
- The same page, point 3: the record of the deployment also takes the `spend` line of each scope with the time of its read,
  while the root answers: at an interval that the page names, by the operator's endpoint, and at each planned stop. No kept
  copy is opened for it. A line of a serving root holds the calls in flight in its reserved sum, so the figure to carry is
  its spend with its reserved sum.
- The same page, point 4: "Where both serve, an unfinished task can run in both, and each arrival, `tod pause`, `tod resume`
  and `tod cancel` behind the copy reaches one of them alone." It stands. A `tod spend` too writes the one root that it names,
  and that root has to be stopped.
- `README.md`: the last entry of the list, "No page holds this state: the service's health document reads `healthy`, and the
  service writes no report." It stands. The way on at a cap is the cap word and a start with the new value.

## The cases

A session that built none of the change added four cases. The first three stand in
`crates/tod/src/serve/projects/tests.rs` and the fourth in `crates/tod/tests/start/intake_paths.rs`.

- `a_carry_takes_the_project_whose_name_is_equal_in_each_byte`: of two projects whose names differ in the case of one letter,
  each takes its own figure, and a third spelling is refused with every row as it stood.
- `a_cap_is_held_to_the_shares_of_all_eight_projects`: with eight shares that sum to 36, a cap of 35 is refused and one of 36
  is taken.
- `a_member_that_moves_ahead_of_any_read_of_a_spend_word_stands_behind_the_word`: the row that the word puts is moved ahead of
  each of its reads in turn, the spend row under a carry and the scope row under a cap, and the moved member stands each time.
- `a_spend_word_holds_the_root_s_lease_at_each_reading_of_the_store_s_clock`: a carry holds the root's lease at each reading
  of the store's clock, and the lease is free behind it.

## The ruling

The decision panel ruled on 30 December 2026 that the form is admitted as built: both words with their notes, the carry
that only raises, and the two refusals of the cap.
