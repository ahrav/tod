# tod replace-spool replaces a drained spool on a stopped root
Area: Operator commands

A spool issues 1,048,576 positions for a source, and each accepted delivery spends one. At the range's end every
post is refused, and `tod status` reads `range=ended`. `tod replace-spool <root>` is the cure on a stopped root,
where no process holds the lease. It asks the spool's library for a replacement of a drained, partly used spool,
brings the replacement under the name `spool` by one exchange of two names, keeps the old spool beside it as
`spool-retired-<ms>` and prints one line. The next start opens the new spool. The word removes nothing. The
replacement inside a running service stays out.

## The word

`cli::line` answers the first word `replace-spool` itself, as it answers `version`: one argument behind it is the
root, and any other count prints `usage: tod replace-spool <root>` at status 2. `cli::Command` and `cli::parse`
do not know the word, so the operator's endpoint refuses it.

The word takes its lease and its judgment from `leased` in `crates/tod/src/main.rs`, which `main` calls with
`Command::Status` over the word's root. So the word judges a service's data directory as `tod status` and a start
do, and a root that the judgment refuses is refused here with the same text. A failure prints the cause that `leased`
gives and no other clause of the status's arm. Each answer of `leased` in this table is one line on standard error
behind `tod replace-spool: `, with `\r` and `\n` escaped, and standard output stays empty:

| State | Status | Line |
|---|---|---|
| another process holds the lease | 3 | `the root is not stopped: another process holds its lease` |
| the judgment refuses | 1 | `the stores did not open: <refusal>` |
| the stores fail to open, the entry `restoring` stands, or the root no longer names the directory under the lease | 1 | `the stores did not open`, with `: <cause>` where `leased` gives one |
| a record store and a blob store with no spool and no sink | 1 | `the root is no data directory of a service` |

A held root goes through no front: the word acts on a stopped root alone.

## The steps

`serve::replace::replace` takes the root, the judgment's opened value, the time and the exchange as a function of
two paths. `serve` builds without the host adapter, so the file names nothing of it, and `main` hands the
adapter's function in. `<ms>` is the time in milliseconds. Ahead of step 1 it compares the root with the directory
that the lease holds, and refuses where they differ or the root does not read.

1. It lists the left-overs, the names under the root that open with `spool-`, sorted by their escaped spelling and
   joined by commas, or `-`. It renders UTF-8 text with `render::escape` and each invalid byte as `\xhh` using
   lowercase hex digits. A retired spool is one of the left-overs. These names stand under the data directory.
   The leftovers that `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md` bounds at eight are
   entries of `var/tod`. Each text of steps 2 to 8 and the success line of step 9 end with ` found=<list>`.
2. It takes the four handles out of their shared pointers and refuses where another owner shares one, since a
   handle that lives on could append to the retired spool. This check sees clones of the four pointers, and step 7
   meets a handle that was opened on its own. Each return of `replace` closes the lease's descriptor, a refusal
   among them, while a clone that the caller kept stays open. Then it reads the source's `left`, `last` and `acked`,
   and refuses where one does not read.
3. It refuses where `acked` differs from `last`: a delivery in the old spool that no start took in would stay
   there unread. The line gives the count, the two positions and the cure, a start that takes the spool in.
4. It refuses where the whole range is left, so a second word directly behind a first replaces nothing. Its
   judgment still leaves what "What stands under the root" gives for a refusal.
5. It refuses where an entry stands at `spool-retired-<ms>`, a link to nothing among them, or where that name does
   not read. Then it calls `IntakeSpool::replacement` on the judgment's handle with `<root>/spool-next-<ms>`, so
   the library holds the floor between the two ranges.
6. It reads the new spool's `left` and `last`, then drops the new handle and the four opened handles, the old
   spool's last, and keeps the lease. A handle names its files by the path of its open, so every handle on the
   root's spool has to be closed at the exchange. The word closes its five, and the operator keeps each other
   program that opens the spool stopped. A new spool whose positions do not read is not put into service.
7. It lists the new spool's directory, takes the lock of the directory `spool` and releases it, and compares the
   canonical root path with the lease once more. The exchange, retiring rename and sync use that canonical path so
   the exchange cannot invalidate a root argument that passes through the old spool. Then it judges the three. It
   refuses a root that is not the leased directory. It refuses unless the new spool's directory holds the main file
   and the lock file and nothing else, so it refuses an extra entry, as behind a close that left the engine's log,
   and a missing one. This check reads names alone. It refuses where the lock of `spool` was held, since that lock
   stands while a handle of the spool's library is open, or where the lock call failed. Then it exchanges `spool` and
   `spool-next-<ms>` in one call.
8. It renames `spool-next-<ms>`, which now holds the old spool, to `spool-retired-<ms>` and then syncs the root. A
   failed rename ends the step ahead of the sync, behind a completed exchange.
9. It prints `spool source=intake left_ahead=.. left_behind=.. range_ahead=.. range_behind=.. last_ahead=..
   last_behind=.. retired=spool-retired-<ms> found=<list>` at status 0. A failed write of that line prints
   `tod replace-spool: standard output failed` at status 1, behind a complete replacement.

A refusal of these steps ends at status 1 with standard output empty and one line on standard error behind
`tod replace-spool: `, with `\r` and `\n` escaped. The texts of steps 2 to 8 end with ` found=<list>`, the list of
step 1. Three texts end without it: the two ahead of that list, and the line of a failed write, which `main` prints
behind a complete replacement. No text of these steps adds the root's path. The lines of `leased` in the table under
"The word" can print it. `<entries>` is the escaped names in the new spool's directory, sorted and joined by commas,
or `-`.

| Step | Text |
|---|---|
| ahead of 1 | `the root does not read as the directory under the lease; nothing was made` |
| 1 | `the root did not list: <error>` |
| 2 | `another owner shares a handle of the root; nothing was made` |
| 2 | `the source's positions did not read` |
| 3 | `<n> deliveries of the spool are not acknowledged (acknowledged=<acked> last=<last>); start the service, stop it once it has taken the spool in and tod status reads unread=0, and say the word again` |
| 4 | `the spool's whole range is left (left=<left>); nothing is to replace` |
| 5 | `the name spool-retired-<ms> did not read: <error>; nothing was made` |
| 5 | `an entry stands at spool-retired-<ms>; nothing was made` |
| 5 | `the library made no replacement at spool-next-<ms>: <the library's text>` |
| 6 | `the replacement stands unused at spool-next-<ms>: its positions did not read` |
| 7 | `no exchange; the root does not read as the directory under the lease, and the replacement was made as spool-next-<ms>` |
| 7 | `no exchange; the entries of spool-next-<ms> did not list: <error>` |
| 7 | `no exchange; the replacement stands unused at spool-next-<ms> with the entries <entries>` |
| 7 | `no exchange; the replacement stands unused at spool-next-<ms>: another open handle holds the spool` |
| 7 | `no exchange; the replacement stands unused at spool-next-<ms>: the spool did not lock: <error>` |
| 7 | `no exchange; the replacement stands unused at spool-next-<ms>: <error>` |
| 8 | `the new spool stands under its name, and the old one's retiring to spool-retired-<ms> did not end: <error>` |

## The exchange

`tod_host_os::exchange` is a new module of the host adapter under its own `#[allow(unsafe_code)]`, as `cache` and
`nowait` stand. Its one public function is `names`. On Linux it makes one `renameat2` call with
`libc::RENAME_EXCHANGE`; on other operating systems it answers `Unsupported`. GNU and musl targets use
`libc::renameat2` and require the C library to export that symbol: glibc does from 2.28 and musl from 1.2.6.
On Rust's built-in Linux uClibc targets the `libc` crate exposes the syscall number but no wrapper, so the adapter
calls `libc::syscall` with `libc::SYS_renameat2`. The exchange tests ran on glibc. The adapter passed a compile
check on ARMv7 uClibc; neither uClibc nor musl was linked or run. The adapter's role, which
`427-the-status-1-line-is-written-on-the-calling-thread-to-a-pipe.md` gives as its manifest's description, gains
the exchange of two names. The one call is the reason for the module: two plain renames
leave an instant with no entry `spool`, and a kill there leaves a root that no start opens. With the exchange a
whole spool stands under the name at every instant, the old one or the new one.

## What stands under the root

- Behind a passed word: the new spool under `spool`, its main file and its lock file alone, and the old spool as
  `spool-retired-<ms>`. A start reads the root's parts by their names, so a retired spool and every other left-over
  do not stop it.
- Behind a refusal ahead of the judgment, a held root or the entry `restoring`: every name and byte as it was.
- Behind every other refusal ahead of a completed exchange: what `tod status` on that root leaves, whose open makes
  the engine's log and index beside the spool's main file where the judgment reaches the spool. The word's own steps
  ahead of the exchange make, rename and remove no entry, but for the `spool-next-<ms>` that a refusal of step 6 or 7
  or a failed call of the library can leave.
- Behind the refusal of step 8 and behind a failed write of the line of step 9, both at status 1: the new spool under
  `spool`. The old spool stands as `spool-next-<ms>` where the rename failed, and as `spool-retired-<ms>` where the
  root's sync or the write failed. So status 1 alone does not say that nothing was replaced.

## The host's order on a stopped root

The word is the stopped-root form of the host's order of
`162-replace-a-spool-through-one-checked-call-on-its-handle.md`. The service that ran drained the spool. The lease
holds off each program that takes it, so no service runs beside the word. A program that appends through a spool
handle of its own passes the lease by, and the operator keeps each such producer stopped from before the word until
it ends. The word calls `replacement` on the handle of the spool under
the spool's name, and the next start opens its producer and its kernel over that name.

The word leaves two readings as they are. The health document's `accepted` reads the spool in place, so it starts
again at 0. The stored cursor stays at the old range's last position, below the new range, until a start commits its
first take-in, which moves the cursor to the new spool's base where the spool holds no delivery and to the last
position it took otherwise. The start's comparison runs ahead of that take-in and admits the old cursor, since the
new spool has acknowledged nothing (`covered` in `crates/tod/src/serve/wire.rs`). `tod status` ahead of the word and behind it is the proof of a replacement.

## The limits

- A kill inside the word leaves the old spool whole under its name ahead of the exchange and the new one behind it.
  Between the exchange and the retiring rename it leaves the old spool as `spool-next-<ms>`, so a left-over of that
  name is an unused replacement or an old spool. The next word names it in `found=`. An operator removes a left-over
  behind the next start that reads healthy, by the runbook's lines, which wait.
- `tod status` can read `unread=0` ahead of the drained state: behind a kill between a chunk's commit and its
  acknowledgement `acked` differs from `last` while the cursor stands at `last`
  (`417-the-health-document-counts-the-spool-s-unread-deliveries.md`, lines 90 to 92). The word refuses there until
  a start has made its first take-in, which acknowledges through the cursor; the line of step 3 names that take-in.
- No case of the repository observes the root's sync, the hand-over of the time in `main`, a new spool whose
  positions do not read, a retired name that does not read, a spool whose lock call fails with an error, a refusal of
  the library other than the one for its time, a file system that refuses the exchange, the answer off Linux, a word
  on a range that reads `low`, or a name with a comma, which prints as two. A unit case alone observes two checks of
  step 7, the one on the new spool's entries and the one on the lease. The cases show the names that moved and their
  order, and no case shows that the exchange is atomic. A power cut lies outside the specification's claims.
- The steps act by the root's path. The two comparisons with the lease refuse a root that names another directory at
  the start of the steps or directly ahead of the exchange. They do not pin the path: a directory that takes the
  root's name between a comparison and a later step is acted on unjudged. The operator keeps the data directory in
  place while the word runs, as `305-a-root-has-one-owning-process.md` asks for each process that holds a root. Three
  more checks have the same bound and hold against a program that takes the lease: the one of `spool-retired-<ms>`,
  the drained reading of step 3, and the one on the new spool's entries, which reads no entry's kind.
- A delivery can still be retired unread where a program opens the spool without the lease. The judgment's handle
  holds a sole lock on the spool's directory until step 6, which keeps a handle of the library in another process
  out. Step 7 then refuses where a handle of the library is open, one that the word's own process opened beside the
  judgment's among them. A program that appends and closes its handle between those two steps is not seen, nor is one
  that opens the spool behind the look of step 7. So the look narrows that time and does not close it. The word
  releases the lock ahead of the exchange, where the lease's descriptor is its only one under the root.
- From the word until the new spool acknowledges a delivery above its base, `covered` admits every stored cursor at
  or below that base. So the cursor's check passes a record store put back alone from a copy whose cursor stands
  below the retired spool's acknowledged position, which it refused while the old spool stood. The other checks of a
  start still apply. A later acknowledgement neither finds nor repairs a store put back in that time. The rule of
  `67-one-host-one-user-the-three-stores-restore-as-one-unit.md` stands: the three stores restore as one unit.
- These wait, each for a ticket or a round of its own: the replacement inside a running service; an alert of the
  status and a word of the health document at the range's end; a word or a rule that removes a retired spool or an
  unused replacement; the runbook's lines.

## The sentences of landed entries that this entry ends or narrows

Each is quoted word for word with its lines at commit `4d528f4c`, and with how it stands now for a root that the
word replaces. The landed entries keep their bytes, and the host's order of issue 162 stands as written for a host
that replaces a spool while it runs. The rustdoc of `IntakeSpool::replacement` states the same order and rules, and
the narrowings of the entry of issue 162 hold for its sentences too.

`162-replace-a-spool-through-one-checked-call-on-its-handle.md`:

- Lines 31 to 40: "The host's order, stated in the rustdoc of `replacement` and here in full: (1) the host watches
  `left` of each source it feeds, or meets a producer's `EXHAUSTED`, or meets a refusal of `append` that lasts
  because of the file's size; (2) it calls `replacement` on a handle of the newest spool; (3) it points every
  producer at the new spool, and each producer appends its kept arrival there under the same key, so that every
  later append goes to the new spool; (4) the kernel drains the old spool with its `intake` verb, which acknowledges
  each chunk after that chunk's events and cursor commit, until `acked` equals `last` for each source the host feeds;
  (5) once every append made through any handle of the old spool has returned and a reading taken after those returns
  shows `acked` equal to `last` for each source the host feeds, the host stops scheduling intake on the old spool,
  waits for the old kernel's running `intake` call to return, and builds a new kernel value over a handle on the new
  spool." Narrowed: under the word the drain of step (4) and the stop of step (5) come first, by the service that ran
  and its end; the word reads `acked` equal to `last` and then takes step (2); and the next start takes step (3) and
  the rest of step (5) together. The word watches nothing: an operator reads `left` and `range` in `tod status`.
- Lines 46 to 48: "The handle `replacement` returns serves one party: the host gives it to one producer, each further
  producer opens a handle of its own on the new spool's directory, and the kernel of step (5) opens its own."
  Narrowed: the word reads two positions through that handle and drops it ahead of the exchange, and the next
  start's producer and kernel each open their own.
- Lines 48 to 50: "Producers move first because an exhausted producer holds an arrival it can append nowhere else; the
  floor keeps the two spools' positions apart while both hold deliveries, and the kernel stays on the old spool until
  step (5)." Narrowed: under the word the operator keeps every producer stopped, a refused event stays with its
  sender, and one start moves the producer and the kernel. On that condition the old spool holds no unread delivery at
  the word, and the new one holds none.
- Lines 56 to 57: "Each spool has one replacement, made on a handle of the newest spool: two calls on one old handle
  less than two milliseconds apart give equal or adjacent position ranges." Narrowed: a spool whose word was
  refused at the exchange or killed ahead of it has an unused replacement, and the next word makes another one of the
  same spool. One of them comes under the name `spool`, and no producer has had the path of an unused one, so no two
  of them issue a position.
- Lines 57 to 58: "The host names every source it feeds: a source it does not name is not watched, and steps (4) and
  (5) do not wait for it." Narrowed: the word names the service's one source, `intake`, and reads no other.
- Lines 58 to 60: "After a call that failed past its two refusals, the host takes a new path and a time at least two
  milliseconds after the failed call's, and leaves the directory the failed call made unused; a path that existed
  before the call keeps its use." Narrowed: the word makes one call and ends. The next word takes its path and its
  time from its own reading of the system's clock and compares that time with no failed call's; it leaves the
  directory of the failed call unused, and `found=` names it.
- Lines 75 to 77: "`67-reserve-a-separate-position-range-for-each-creation-time.md` and
  `67-one-host-one-user-the-three-stores-restore-as-one-unit.md`: their sentences that have producers resume only
  after the old spool is drained are replaced by the host's order above, in which producers move first." Narrowed: on
  a root that the word replaces, producers resume only after the old spool is drained.

`420-the-spool-s-acknowledgement-commits-with-no-sync-of-its-own.md`:

- Line 220: "No line of `crates/tod` calls `replacement`, so its refusal meets no road of the service." Its first half
  is false now: `crates/tod/src/serve/replace.rs` calls it once. Its second half holds: the word is a process of its
  own, no road of the running service calls it, and the word prints the refusal as the line of step 5.
- Lines 49 to 54: "The drained reading of a replaced spool, `acked` equal to `last`, and the start's count of recovered
  deliveries rest on an acknowledgement that a power loss can now undo until a synced commit or a checkpoint of that
  file covers it (`162-replace-a-spool-through-one-checked-call-on-its-handle.md` lines 36 to 40, step 5, and
  `369-a-start-compares-the-stored-cursor-with-the-spool-whole-and.md` lines 64 to 66): a retired spool can read as
  undrained again behind a power loss, and a start on the active spool can count more than one commit's deliveries
  above `acked`, each of them at or below the stored cursor." Narrowed for a spool that the word retires: the
  judgment opens it first, and that open copies a log that holds bytes into the main file by a truncating checkpoint
  ahead of the word's reading. The clause on the active spool stands.

`369-a-start-compares-the-stored-cursor-with-the-spool-whole-and.md`:

- Lines 79 to 80: "Three restores pass the check". Narrowed: on a root that the word replaced, a fourth passes until
  the new spool acknowledges a delivery above its base, the record store that "The limits" names.

`370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`:

- Line 195: "`cli::line` answers the first word `version` itself and routes a line to one of five arms." Narrowed:
  `cli::line` answers `version` and `replace-spool` itself and routes a line to one of six arms.

`381-a-command-on-a-held-root-goes-through-the-named-front.md`:

- Line 171: "the lines of status 3 are this entry's two lines of no front named and of nothing sent." Narrowed: they
  are the lines of the four operator words. `replace-spool` calls no front and prints a third line at status 3, `the
  root is not stopped: another process holds its lease`.

`429-a-word-finds-its-service-by-its-resolved-root-and-prints-the.md`:

- Lines 168 to 170: "a script tries a command again at status 3 only on a root whose service is stopped, since beside
  a running service status 3 is a fault of the host or of the three names." Narrowed: this holds for the four
  operator words. For `replace-spool` status 3 is the regular answer beside a running service.

`427-the-status-1-line-is-written-on-the-calling-thread-to-a-pipe.md`:

- Lines 231 to 232: "`crates/tod-host-os/src/nowait.rs` holds `unsafe` too, one block, the third library file of the
  workspace that does." Narrowed: `crates/tod-host-os/src/exchange.rs` holds one block too, so four library files of
  the workspace hold `unsafe`, three of them modules of the host adapter.

`219-the-health-document-is-built-by-the-loop-from-its-last-pass.md`:

- Lines 35 to 37: "`accepted`, the appends that the spool took for the source, repeats included, read as the source's
  last position less the spool's base on the loop's handle, which holds across a kill of the process and a start on
  the same root". Narrowed: it holds while the root keeps its spool. A new spool counts from 0 as it accepts
  deliveries.

These entries count the binary's words, the root's entries or the adapter's modules:
`71-the-command-line-its-exit-statuses-and-its-lines.md`, `305-a-root-has-one-owning-process.md`,
`216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`, and the entries of issues 369, 370, 427 and
429 above. The four words on a stopped root are five, a root can hold retired spools and other spool left-overs beside
its four parts, the adapter has three modules that allow `unsafe`, and each rule that an entry gives `leased` for the
four words holds for the fifth. That last clause also covers the sentences on the four words, their lease and their
road to the judgment in `382-a-start-waits-for-the-lease-of-its-data-directory.md`,
`386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`,
`392-a-start-and-each-operator-word-refuse-a-root-under-restore-a.md` and
`428-a-start-whose-check-walks-its-range-says-so-in-the-health-fi.md`. The count of four commands in
`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md` stands, since no endpoint takes the fifth word.
