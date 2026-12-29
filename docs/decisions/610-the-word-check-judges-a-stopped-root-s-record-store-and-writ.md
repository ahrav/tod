# The word check judges a stopped root's record store and writes no byte
Area: Operator commands

`tod check <root>` judges a stopped root's record store and leaves the root as it found it. It runs the four reads of a
pair over every main file that a start lists, and then the walk of the record store's table and of its 14 indexes that
`609-a-reader-walks-the-record-store-s-table-and-each-index-of-a.md` describes. It answers by a status and one line.

The laying that the open does not tell is the later main file beside the earlier log, and the word is for that laying. An
outside measurement on one host at `1336a6f62aa1` took 54 copies file by file while the service ran, the log first.
`tod status` ended at status 0 on 34 of them. Each of the 34 held a leaf of the primary key's index whose keys lie outside
the bounds that its parent gives it, and 278 to 3,058 events that no seek reached. All 34 started, and 2 of them stalled.
That measurement ran `tod status` and starts. It ran no `tod check`, so it shows what this word is for and nothing of what
it finds.

The reads of `tod status` stay as built. At status 0 it says that the four reads of a pair were silent and that the stores
opened. It walks no index, and its first run at status 0 folds the logs, so a laid copy is read by `tod check` first.
`docs/runbook/a-start-refused-by-the-word-rows.md` and `docs/runbook/a-copy-of-the-data-directory.md` order it so.

## The word

`cli::line` answers the first word `check` itself, as it answers `replace-spool`: one argument behind it is the root, and
any other count prints `usage: tod check <root>` at status 2, with nothing on standard output. `cli::Command` and
`cli::parse` do not know the word, so it asks no front and the operator's endpoint refuses it. `USAGE` keeps its bytes.

## What the word does, in its order

`check` in `crates/tod/src/main.rs` runs these steps. Ahead of step 1, and so ahead of the lock and of every open, it reads
`tod_store_sqlite::READ_FLAGS`. The word's opens refuse a link and do not wait on a pipe by those flags alone. Where they are
0, the word judges no root and ends with `the stores did not open: the root: unsupported`.

1. *The mark.* It reads the entry `restoring` beside the root as given, and beside the root's resolved target.
2. *The lock.* It takes the data directory's lock through `stores::lock` and holds it until step 8 has ended.
3. *The mark and the directory again.* It reads the entry beside the root as given once more, and compares the directory
   that the root names with the one that the lock holds. Then it reads the entry beside the path that the system gives for
   the locked directory: a root given through a link has its mark there. A mark that is laid behind these reads goes unseen.
4. *The list.* It takes the main files that a start lists, from `setup::every_main_file`: the compartments', the record
   store's and the spool's. Then it opens `records` once beneath the locked directory, with `READ_FLAGS`, and that entry
   has to be a directory. From here on each file of the record store is named through that descriptor. An absent `records`
   is no end yet.
5. *The first look.* It reads the inode, the length and the time of change of the record store's main file, of its log, of
   its index file and of its rollback journal (`stores::stamps`). Then it opens each present main file, log and index file
   of each listed pair once, with `READ_FLAGS`, and closes it. An absent one is no fault here. Beside each other listed main
   file it reads the journal's name too, by one read of its metadata. The word keeps the first failure of these opens and
   reads, and answers it in step 7, behind the open of the record store's main file.
6. *The four reads.* It runs `cover`, `index`, `tail` and `rows` over each pair of the list, through
   `HostFns::read_pairs`. Where one tells, the word ends there, ahead of the walk.
7. *The walk.* It opens the record store's main file and its log for reading, with `READ_FLAGS`, which follow no link, and
   hands both to `read_trees`. Each has to be a regular file. With no log it hands over the main file alone. Where step 5
   kept a failed open, or else found an entry at a journal's name, the word ends behind the open of the main file and walks
   nothing.
8. *The second look.* It reads the four names of step 5 again. It holds the stamps of the two files that step 7 opened
   against the first look's, where a log that is absent on both sides counts as equal. And it reads that the name `records`
   still gives the directory of step 4, by device and inode. Where one moved or differs, the root is not judged.

Steps 1 to 3 are the five steps of `leased` and one read more, in a function of the word's own. The read more is the last of
step 3. `leased` needs none there, since the stores' open behind it refuses a root that is a link. `leased` drops the logs'
cached pages, opens the stores and folds their logs, and this word does none of these. `leased` keeps its bytes.

From the lock on the word opens nothing by the root's name. `Lock::path` names the locked directory by this process's
descriptor, `/proc/self/fd/<n>`, and each file is opened beneath that path. The list is the one exception in form.
`main_files` refuses a root that is a link, as that path is one, so the word takes the list at the path that the system
gives for the descriptor. It then compares that path with the locked directory, and opens each name of the list beneath the
descriptor. A directory that another program puts at that path for the time of the list alone goes unseen. Where the system
gives no path for the descriptor, as with no procfs, the word ends with
`the stores did not open: the root: <kind>`, with the kind of the failed lookup.

Behind the list two names are left. The descriptor of the lock names `records` itself and the files of `blobs` and `spool`:
a listed path has to be opened beneath the locked directory, whatever stands at the root's name by then. The descriptor of
`records` names the record store's files, so that both looks, the reads and the walk reach one directory.

A root given through a link is judged at the directory that the link names, since the lock holds that directory and every
open goes beneath it. `tod status` refuses such a root.

The lock keeps a start and each other word off, and no other program. That is what steps 5 and 8 are for. The other form
weighed was a sole write lease on each file, as the step of
`386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md` takes it. It stands in a build with the feature
`host-os` alone and needs the host's lease setting. No other store's files are compared.

What steps 4 to 8 tie, and to what:

- The two files of the walk are tied to the first look by their own stamps, read from the opened handles.
- The four reads open the files by name once more. For the record store each name goes through the descriptor of step 4, so
  they read files of the directory that the walk reads, and the second look tells a file there that moved. The word reads
  no stamp of the handles that they open.
- The tie of a directory is claimed for `records` alone. The names of `blobs` and `spool` are followed anew at each open.

None of this is a picture of the files at one moment.

## The ends

Each end is one line. The line of a whole root goes to standard output, and every other line goes to standard error with
nothing on standard output. No line holds a key or a path.

| End | Status | Line |
|---|---|---|
| whole | 0 | `check records=whole pages=<n> frames=<n> rows=<n> indexes=14` |
| torn | 1 | `tod check: records=torn tree=<tree> page=<n> class=<class> bounds=<n> order=<n> rowless=<n> unreached=<n> twice=<n> unread=<n>` |
| a pair told | 1 | `tod check: <store>: ` and the text of `stores::Error::Told`, where `<store>` is `records`, `blobs` or `spool` |
| not judged | 1 | `tod check: not judged: ` and one of `no record store`, `a rollback journal`, `page size <n>`, `layout <n>`, `the first page`, `the schema page`, `the log`, `a read failed: <kind>` and `a file changed under the walk` |
| the mark stands, or the root no longer names the locked directory | 1 | `tod check: the stores did not open` |
| the lock or the list fails | 1 | `tod check: the stores did not open: the root: <kind>` |
| a build whose `READ_FLAGS` is 0 | 1 | `tod check: the stores did not open: the root: unsupported` |
| a held root | 3 | `tod check: the root is not stopped: another process holds its lease` |
| standard output fails | 1 | `tod check: standard output failed` |
| a wrong line of words | 2 | `usage: tod check <root>` |

The lines of a whole and of a torn root are a fixed opening and members `name=value` in a fixed order. A later ticket may
add a member behind the last one. It changes none that stands.

- `pages`, `frames` and `rows` are the reader's counts: the page images read from the main file, those read from the log,
  and the table's rows that read.
- `tree` is the index's name in the reader's list, or `table` for the table `record`. `page` is the lowest faulted page.
  For the class *unreached* that is the table leaf that holds the row, and `tree` names the index. `class` is that page's
  class, and the six counts are the reader's.
- The reader's reasons `Header`, `Schema` and `Log` carry numbers. The line leaves them out, since no step of the runbook
  acts on them.
- A told pair names its store and no compartment. The text for `index` and `tail` is the longer one of
  `564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`.

A root whose walk is not judged never reads as whole. An absent main file is `no record store`, and an absent log or index
file is no fault. Any other failed open, a link at one of the three names of a listed pair among them, is
`a read failed: <kind>`. So is a directory, a pipe or a device at one of them, as `invalid input parameter`: the four reads
are silent on such a pair, and the word's own open answers ahead of the reader. The reader sees the record store's log
alone. It takes a regular file of at most 32 bytes for no log, and passes over no other log on its length alone. Every other
log, one that is no regular file too, goes to `walk`. Where that walk fails, the reader ends as `Log` with the length that
the log states: `Log(0)` for a pipe, which states none. The word refuses a log that is no regular file at its own open, so
none reaches the reader from here.

The order of these ends: a failed open of `records` in step 4 and a failed first look at the record store's four names end
the word at once, ahead of the four reads, where an absent name is no failure of either. What step 5 keeps is answered behind
the four reads. A pair that is told comes ahead of it, then `no record store`, then a failed open of the record store's main
file in step 7, by its own kind. The kept failure comes ahead of `a rollback journal`. A file that changed under the walk is
told ahead of what the walk answered.

`a rollback journal` is any entry at the name of a listed main file with `-journal` behind it, of any kind and length: the
open of each of the three stores refuses one, and the engine plays a hot one back into the main file at its first read. The
word reads the entry's metadata, and neither plays nor removes it. A told pair, `no record store` and each failed open come
ahead of this end.
A journal of the record store that appears between the two looks is a file that changed under the walk.

A link at `records` behind the list is `a read failed: <kind>`, ahead of the four reads. A directory that takes the place of
`records` behind its open and stays is a file that changed under the walk. No line holds the descriptor's number: a told pair
of the record store is named `records`.

## No other caller

The word is the one caller of `read_trees`. Neither a start nor `tod status` nor another word calls it, so no serving path
waits for a walk. A case holds this by the names in the sources: the reader's name in every crate, and the word's name in
`main.rs`. It is a search of text and no reading of the compiled calls.

## The order

No deployment publishes before this word has landed and the two pages order it ahead of a laid copy's first start. That
condition stays with the decision panel.

## The cases

They stand in `crates/tod/tests/serve.rs`, in the module `the_word_check_on_a_stopped_root`, over the built binary. Each run
of the word compares every entry of the case's directory ahead of it and behind it: its name, its mode, its length, its
times of write and of change, and its bytes. Three cases change entries while the word stands at one of its calls, under a
tracer (`stepped`). Their comparison leaves out the lengths and the times of the directories, which the case itself moves. A
change whose call never comes fails the case, and a guard ends a word that stands for 60 s under the tracer.

| Case | What it holds |
|---|---|
| `a_whole_root_ends_at_status_0_with_the_engine_s_counts_and_moves_no_entry` | a root at rest; one with a row that stands in the log alone, beside an index file; the rows and the indexes by the engine's count on a copy; a full device as standard output; no root and two roots |
| `a_torn_root_ends_at_status_1_with_its_lowest_faulted_page_and_the_six_counts` | beside a log with frames: the later image of the one leaf of `record_delivery` under the earlier main file, and six edited pages, so that each class and the table lead a line; in a root with no row and no log, a table page of 682 cells, which the class `unread` leads |
| `a_root_torn_on_two_pages_ends_with_the_lower_page_and_its_tree` | an index leaf and a table leaf of a higher page number, each with two cells exchanged: the line names the lower page and its tree |
| `a_row_with_a_link_after_its_last_overflow_page_is_torn` | a row spanning several overflow pages passes; when its last overflow page points to itself, the command reports a torn tree on standard error at status 1 |
| `a_told_pair_of_each_store_ends_with_the_landed_text_ahead_of_the_walk` | a later main file beside an earlier log that `rows` tells and in which the reader finds a fault; a compartment and the spool told by `cover` |
| `told_pairs_of_three_stores_end_with_the_name_of_the_one_a_start_lists_first` | a compartment, the record store and the spool told at once: each line names the first in a start's order |
| `a_held_a_marked_an_absent_and_a_linked_root_end_each_with_its_line` | the lock held; the mark beside the root, beside a link and beside a link's target; a whole root through a link, by the whole line; an absent root; a root that its group can write to; a link at `records`; under the tracer, a mark laid behind the lock beside a link and beside a link's target, and another root at the name behind the lock and behind the list |
| `a_root_that_is_not_judged_ends_at_status_1_with_its_reason` | each reason but the change under the walk and the rollback journal, which have cases of their own; a link and a pipe with no writer at each of the two names, a directory at the log's, and a page count one above the file's beside no log among them, each beside a control that ends at status 0; a directory that holds no store |
| `a_main_file_none_may_write_is_walked` | a main file of mode 0400 reads as whole |
| `the_word_reads_the_directory_it_opened_at_records_and_tells_what_took_its_place` | under the tracer: another store at `records` for the time of the two opens, which the word does not read; one that stays; a link behind the list; a log that stands for the time of its open alone; a log, and an index file, that appear ahead of the second look; a main file that stands for the time of its last open alone; a directory laid at `records` behind its open; another store for the time of the four reads, which still tell the first; no `records`, with and without a told spool |
| `an_entry_that_is_no_file_at_a_name_of_a_listed_store_is_a_failed_read` | a link and a directory at the name of the record store's index file; a directory at each of the three names of a compartment and of the spool, at the index file's beside a pair that `cover` tells without it; a told pair and an absent main file, each ahead of a directory at the record store's index; a link at the record store's main file, whose kind is told ahead of a compartment's earlier failure; no index file, as the control |
| `a_rollback_journal_beside_a_listed_main_file_is_not_judged` | an empty file and a link to nothing at the journal's name of the record store, of a compartment and of the spool; a journal that appears ahead of the second look, under the tracer; a told pair, an absent main file and a failed open, each ahead of a journal |
| `the_word_keeps_the_order_of_its_steps_and_is_the_reader_s_one_caller_by_the_sources` | the order and the ends of the steps; no use of the root as given behind the comparison of step 3, and none of the locked directory's own path behind the list, with each earlier use counted, so that a second name for either is told; the walk's answer used behind the second look alone; the refusal of a build whose `READ_FLAGS` is 0, by its text once and ahead of step 1; the reader's bare name in every crate's sources, which stand for the word's call and the adapter's export alone, and in the code of `trees.rs` for its definition alone, where an alias and a function value are told; the word's name in `main.rs`; eighteen wrong forms refused, each by the step or the name that it breaks |

In `crates/tod/src/stores.rs`, `a_look_reads_the_inode_length_and_time_of_change_of_each_of_the_four_names` holds what a look
reads at each name, on files whose time of write is an old one, and that a longer and a replaced file read otherwise.
`a_handle_opened_in_another_directory_reads_another_stamp_behind_equal_names` holds that a file opened while another
directory stands at the name has a stamp of its own, where the names read equal ahead of the move and behind it, and what
`stands_at` answers for each entry at the name.
`a_locks_path_names_the_locked_directory_behind_a_rename` holds the path of the lock's descriptor. In
`crates/tod/src/cli.rs`, `the_word_check_takes_one_root_and_is_no_command` holds the line of words. No case writes into a
file while the walk reads it, and none holds that a write of equal length in place moves a stamp.

## Limits

- The word does not tell a log taken as empty. Only a refusal at the open does.
- It does not see a store that answers whole older pages behind an unreported failed sync.
- It passes a whole copy of an earlier moment and a root that lacks whole files.
- It walks the record store alone. It reads no page of the spool or of a compartment beyond the four reads of each pair.
- It reads nothing across the stores and the sink: whether the blob store holds every stored event's payload, whether the
  spool's acknowledged position agrees with the stored cursor, or whether the highest receipt of a confirmed operation
  stands among the whole lines of the private sink. A copy taken under a running service can differ in each and pass. The
  two pages say so beside the word, until a later ticket adds those reads behind the walk.
- A picture of a whole volume at one moment stays outside until a row on a device stands for it.
- `read_pair` answers nothing where it cannot judge, and the word does not tell that from silence. Behind step 5 what is left
  of it is a file that opens and still gives the four reads nothing to judge, such as a read that fails behind a good open, a
  first page that states no page size, an index file whose counts do not fit the log, or a log above their bound of 2^20
  frames. An entry of the spool or of a compartment that changes between step 5 and the four reads goes unseen too, since
  the second look reads the record store's names alone.
- The comparison of steps 5 and 8 misses a write inside the clock's tick of a file's last change. It can also miss a store
  through the shared mapping of the index file, which need not move the inode, the length or the time of change.
- An empty log or index file whose mode holds no read bit for its owner is a failed read here. The record store, the blob
  store and the spool each set 0600 on an empty one of such a mode at their open
  (`280-the-record-store-s-open-sets-0600-on-an-empty-index-at-a-mas.md`,
  `280-the-spool-s-first-open-sets-0600-on-an-empty-index-and-refus.md`), so a start can admit a root that the word does not
  judge. The word changes no mode.
- The list alone reads that `blobs` and `spool` are directories. A program that puts a link or another directory at one of
  them behind the list goes unseen: step 5 and the four reads then read what stands there. A directory that takes the name
  `records` between the list and its open in step 4 is the one that the word judges.
- An entry that comes and goes between the two looks goes unseen where no open of the walk met it. So does a journal that is
  laid beside the spool's or a compartment's main file behind step 5.
- Of a rollback journal the word reads that its name holds an entry, and nothing that the journal holds.
- It passes a record log with one changed frame. It walks the trees as the log's valid frames lay them over the main file, and
  judges no frame behind the log's valid end. Where a later commit stands behind the changed frame, `tod status` refuses the
  root. Where the changed frame is the last and no index file stands, `tod status` passes it too.
- It passes a record log whose whole commits stand behind a frame that fails, for the same reason. The open of `tod status`
  refuses it by `577-an-open-of-the-record-store-refuses-a-log-with-later-commits.md`. So the first procedure and the page of
  a copy each read `tod status` behind this word.
- Where `tod_store_sqlite::READ_FLAGS` is 0, as on Android, the word refuses every root ahead of the lock. No target that the
  repository checks is one, so no case runs that end. The source case pins that the refusal stands in the text of `check`.
- The word prints nothing until it ends, and nothing bounds its time. It holds the lock for all of it, and a start waits
  for that lock by `LEASE_TRIES` pauses alone, so a start beside a long walk can be refused.
- Its memory grows with the rows. For each pair of a row and an index that owes the row an entry, the walk holds one entry of
  a map, 29 to 57 bytes by the reckoning of entry 609. That is no measurement and no bound on the process. A word that ends by
  a signal or by a failed allocation has given no verdict on the root.
- The page on a first start that raises the record store keeps its step 6 with no gate. Its row is another ticket's.
- The runbook's lines on the word are not played.
- On a mount that records access times, the word's reads can move those of the files and directories that it reads.

## The sentences of landed entries that the word narrows

Each stands whole in its own file, which keeps its bytes. What holds now stands behind it. *The word* is `check`.

`71-the-command-line-its-exit-statuses-and-its-lines.md`:

- "The binary takes `tod status <root>`, `tod pause <root>`, `tod resume <root>` and `tod cancel <root> <task id>`, parsed
  by hand in `cli::parse`, which parses the id once." It takes `tod check <root>` too, which `cli::line` answers.
- "Exit 0: the command ran, whatever states it printed." For the word status 0 is an answer: the record store is whole.
- "Exit 1: the stores did not open, the task is absent or `Done`, a verb failed, or a write to standard output failed, with
  one line on standard error that names the command and a fixed reason, with the id's text where `cancel` fails at its task
  (an absent or `Done` task, a failed walk, the read after it); the line holds no path, payload byte or engine text." For the
  word status 1 is also a torn root, a told pair and a root that is not judged.
- "Output is one record a line, in field order:". The list behind it, to which
  `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md` added three records, gains `check`.

`220-the-command-load-its-words-its-statuses-and-its-line.md`:

- "`cli::line` reads the arguments after the program's name: a first word `load` takes exactly a load's name and the word
  `--json`, in that order, and `cli::parse` takes every other line as before." A first word `check` never reaches
  `cli::parse`.
- "Every other refused line ends at status 2 with the existing usage line, the deployment's line of `serve` among them." A
  refused line of `check` reads the usage line of `check`.

`221-the-command-drill-its-words-its-statuses-and-its-line.md`:

- "In their place: a first word `drill` takes the words above and a refused line of `drill` reads the usage line of `drill`;
  every line whose first word is neither `load` nor `drill` goes to `cli::parse`, and each such refused line reads the
  existing usage line, the deployment's line of `serve` among them." Narrowed as the two above.
- "In its place: `cli::line` routes the line to one of three arms, and a drill line calls `drill::world::run`, which writes
  the drill's line." The word adds an arm.

`222-the-sentences-of-the-drill-decisions-that-kill-after-accept.md`:

- "In their place: a line whose first word is the hidden word `drill-holder` takes exactly its three arguments, as
  `222-the-holder-the-hidden-word-its-three-arguments-and-the-marke.md` states, and reads the existing usage line in every
  other form; every line whose first word is none of `load`, `drill` and `drill-holder` goes to `cli::parse`." A line whose
  first word is `check` does not.
- "`cli::line` routes the line to one of four arms, and a line of the hidden word calls `drill::kill::hold`." The word adds
  an arm.

`223-the-sentences-that-the-word-serve-ends.md`:

- "This ticket adds the variant `Serve` with its arm, beside `replace-spool` of issue 491." The variant `Check` with its arm
  joins them. The command that the file gives for the count of arms still counts them.

`305-a-root-has-one-owning-process.md`:

- "The lease binds the programs of this repository that open a root through the package `tod`'s two roads: the set-up, which
  the entry, the loads and the drills run, and the binary's four commands." The word is a further road. It takes the same
  lease and opens no store.
- "Each lock stands on the directory that its name named when the lock was asked for, and every open that follows goes by the
  name." The word's opens go beneath the lock's descriptor.
- "A root that is a link to a directory gives a lease on the target: where another process holds the target, a command ends at
  status 3, and otherwise the stores' open refuses the link as before." The word judges the target.

`370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`:

- "A word that meets a record store at a newer form level or layout names both numbers, and `tod version` prints the binary's
  numbers." The word names the layout that it finds, newer or older, and no second number. It reads no form level.
- "`cli::line` answers the first word `version` itself and routes a line to one of five arms." It answers `check` itself too.
- "`version` is a route of `cli::line`, not an operator command, and the operator's endpoint refuses it." The same holds for
  `check`.

`381-a-command-on-a-held-root-goes-through-the-named-front.md`:

- "Ended on the line's text: the lines of status 3 are this entry's two lines of no front named and of nothing sent." The
  word asks no front, and its line at status 3 is the one of `replace-spool` behind its own name.

`386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`:

- "A start is one run of `setup::set_up` or of one of the four words, from the root's lock to the opened stores." A run of the
  word is no start in this sense: it opens no store and does not run the step.
- "A compartment's log keeps its bytes until a call names that compartment, so each start and each word leases and advises it
  again until then." The word takes no lease on a file and advises nothing.

`392-a-start-and-each-operator-word-refuse-a-root-under-restore-a.md`:

- "The four words are the one place that needs the call: `tod load concurrent` and the drills reach the stores through the
  set-up alone; `tod load burst`, `growth` and `recovery` create their stores in a scratch directory of their own making; and
  the drill's holder opens a directory from its command line only where the drill's marker file stands in it." The word calls
  the function too, at one place more than `leased` does: `marked(&named)`, behind the lock, beside the locked directory's own
  path.

`429-a-word-finds-its-service-by-its-resolved-root-and-prints-the.md`:

- "The limit: on a root that no process holds, a word given through a link at the root's own name, with no `restoring` beside
  the link or its target, is refused as before, with the cause `the root: not a directory`, and a word given through a link
  above that name opens the stores of the directory it reaches." The word judges the directory that such a link names.
- "The second read stands in `leased` ahead of the lease because a word on a held root goes from the lease's answer to
  `forward::held` and opens no store, so no read behind the lease reaches it." `check` holds the same read at the same place,
  for a root given through a link, and reads there once more behind the lock.
- "Corrected: a script tries a command again at status 3 only on a root whose service is stopped, since beside a running
  service status 3 is a fault of the host or of the three names." For the word status 3 is the regular answer beside a running
  service.

`482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`:

- "`tod pause`, `tod resume` and `tod cancel` on a stopped root, and `tod status` on a root that is no service's data
  directory: each word on a stopped root reads every pair of the root that the start reads." The word reads the same pairs, in
  `check`, and opens no store behind them.
- "Each start and each word on a stopped root now also walks that log, and the spool's, which it leases and advises as well."
  The word walks both and does neither.
- "A compartment's log keeps its bytes until a call names the compartment, and the spool's until the next start opens it, so
  each word on a stopped root can walk those logs again, and each start a compartment's, up to 256 MiB for each such
  compartment." The word walks them once more, and the record store's log twice.

`491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md`:

- "Narrowed: `cli::line` answers `version` and `replace-spool` itself and routes a line to one of six arms." It answers `check`
  itself too.
- "`replace-spool` calls no front and prints a third line at status 3, `the root is not stopped: another process holds its
  lease`." The word prints the same text behind `tod check: `.
- "The four words on a stopped root are five, a root can hold retired spools and other spool left-overs beside its four parts,
  the adapter has three modules that allow `unsafe`, and each rule that an entry gives `leased` for the four words holds for
  the fifth." With `check` they are six. The sixth does not go through `leased`, so a rule for `leased` holds for it only where
  this file says so.

`493-a-start-refuses-a-record-store-whose-log-and-main-file-hold.md`:

- "A start, `tod status` and each word on a stopped root refuse a record store whose main file and log are not of one life also
  where a row of its table shows it and the three plain reads of
  `482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md` are silent." The word refuses it so, and also where the
  walk alone shows a fault.

`505-the-runbook-s-checkpoint-is-a-way-on-for-a-told-cut-alone.md`:

- "The binary gains no word: the acts are the operator's, with the host's `sqlite3`, `flock` and `cp`." Step 6 of that
  procedure now reads a laid root by `tod check` first. The word is a read: the acts stay the operator's.

`527-an-operator-s-word-opens-the-record-store-at-the-form-level.md`:

- The title: "An operator's word opens the record store at the form level it finds, and a start alone raises it". And: "*A
  word* is `status`, `pause`, `resume`, `cancel` or `replace-spool`." The word is none of these. It opens no store and reads no
  form level.
- "So each word opens the record store as found, on a service's data directory and on a root of two stores." The word opens
  files for reading alone, with no engine: in step 5 each present main file, log and index file of a listed pair, and in step
  7 the two files of the walk.
- "A word of a newer binary over a store with a pending layout step ends at status 1." So does the word, with
  `not judged: layout <n>`.

`528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`:

- "An operator's word of this binary (`status`, `pause`, `resume`, `cancel` or `replace-spool`) opens a store at level 2 as it
  finds it and leaves it at 2, by `527-an-operator-s-word-opens-the-record-store-at-the-form-level.md`." The word leaves every
  level as it stands and opens no store.

`564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md`:

- "A word on a stopped root holds the data directory's lock for the whole step." The word does not run the step. It holds the
  lock for the four reads and the walk.

`583-a-whole-copy-of-the-data-directory-is-taken-with-the-service.md`:

- "Played: the first word at status 0 changed files of the data directory." And: "Played: behind the first word the same
  command ended at status 1 on a copy that had read status 0." Both hold for the first word that opens the stores. The word
  opens none and changes no file.
- "**A copy taken under a running service is discarded, whatever `tod status` reads on it (point 5).**" It is, whatever the
  word reads on it too.
- "The stop ahead of the copy is the one guard of the copy, its flush and its read back." It stands for the taking. On a laid
  copy the word is a guard of the record store beside it, and of no other part.

`588-the-cursor-is-judged-against-the-spool-s-last-position-ahead.md`:

- "Each road of a word that judges a root passes `judge_with`: a start, and `tod status` and `tod replace-spool` on a stopped
  root." `tod check` judges a root too, does not pass `judge_with`, and compares no cursor with the spool.

`609-a-reader-walks-the-record-store-s-table-and-each-index-of-a.md`:

- "No production code calls the reader yet. The word of the binary that runs it on a stopped root is a ticket of its own."
  This is that word, and it is the one caller.
- Under "What waits": "The word of the binary that runs the reader on a stopped root and prints its answer." It waits no
  longer.

## What waits

- The reads across the stores and the sink that "Limits" names, behind the walk.
- A progress line, a walk under the mark and a root of another layout.
- A change of what the service's own surface says of a stalled root.
- A third answer of `read_pair`, told, silent or not judged, which a start and each other word would take too.
- One descriptor each for `blobs` and `spool`, as step 4 has one for `records`.
- A play of the runbook's lines on the word.
