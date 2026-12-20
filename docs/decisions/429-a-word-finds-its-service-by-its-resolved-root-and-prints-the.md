# A word finds its service by its resolved root and prints the cause of a failed open or a refused store
Area: Operator commands

This entry changes three rules of the operator's four words, `status`, `pause`, `resume` and `cancel`, under the
specification "tod serve for the first deployment" (#209), behind its additions #381, #367, #370 and #386. It amends
the entries of 71, 305, 367, 370, 381, 386 and 392 at the places listed at its end; each of those entries keeps its
bytes.

## One resolution names the service

A front is named for a root where `TOD_FRONT_FOR` and the word's root resolve to one directory, links and `..`
followed on both sides. `forward::named` and `Layout::beside` both take a path through one function,
`stores::resolved`, beside `stores::resolve`, which keeps its bytes. Its three steps:

1. It answers `fs::canonicalize` of the path: links and `..` followed, a relative path taken from the working
   directory.
2. Where that answers "not found" and the path ends in a name, it answers `fs::canonicalize` of the path's parent,
   with no further step, joined with that name; an empty parent is the working directory. So a data directory
   that is absent, or that is a dangling link, resolves by the directory that holds it.
3. Every other error is answered as it stands, and a path that ends in `..` or in no name answers the error of the
   first step. The function opens no file and no directory.

`forward::named` compares the two values through it; where either does not resolve, no front is named, as before,
and its other conditions keep their bytes. `forward::held` reads the root's spelling in its one call of `named`,
so a word on a held root is forwarded in each spelling of the data directory: its plain path, through a link,
through `..`, or relative to the working directory. `forward::held` then compares the client's scratch with
`fs::canonicalize` of the root, which follows a link and resolves a relative spelling from the working directory,
so for each of these spellings it compares the scratch with the same directory that `named` compared.

`Layout::beside` takes the data directory through `stores::resolved` first, takes the layout from the resolved
path's third ancestor, and asks that the resolved path is that layout's data directory. Its two other conditions
stand: the data directory's own name is absent, so a dangling link at that name prints no clause, and the count of
leftovers is at the bound. The clause names the resolved `var/tod`, so `tod status` prints it with the same bytes
in each spelling of the same absent data directory: its plain path, through a link above its name, through `..`, or
relative.

The limit: on a root that no process holds, a word given through a link at the root's own name, with no
`restoring` beside the link or its target, is refused as before, with the cause `the root: not a directory`, and a
word given through a link above that name opens the stores of the directory it reaches. This rule changes which
front is named and which path has leftovers, and no rule of which directory a word opens.

The mark of a root under restore is read beside the root as given, and, ahead of the lease, beside
`fs::canonicalize` of the root as well, on a held root and on a free one; where `fs::canonicalize` of the root
fails, that second read is skipped and the lease's open judges the root. A word given through a link at the
root's own name whose target's `var/tod/restoring` stands ends at status 1 with the fixed line, takes no lease and
starts no client, as the plain spelling does. The second read stands in `leased` ahead of the lease because a word
on a held root goes from the lease's answer to `forward::held` and opens no store, so no read behind the lease
reaches it. The read answers for a mark that stands at the moment of the read.

## A word whose stores do not open prints the cause

A word whose stores do not open prints one line on standard error, in one write, at status 1:
`tod <word>: the stores did not open`, and behind it, by the first that applies:

1. the text of a record store of a newer form level or a newer layout, as before;
2. under `status`, the leftovers' clause where `Layout::beside` answers one, as before;
3. the cause, where an error is at hand: the error's own text, then the text of each of its sources in order, each
   joined by `: `;
4. nothing, where the return carries no error: the reads of the entry `restoring` and a lease that no longer
   stands on the root (#392) keep the fixed line. A read of `restoring` that itself fails, as under a directory
   that the user may not search, refuses the word ahead of the lease and keeps the fixed line too.

Whichever clause is printed, each carriage return of it is written as the two bytes `\r` and each line feed as the
two bytes `\n`, as `Refusal::new` writes a refusal's text, so the line stays one line where the root's path holds a
line end. That covers the leftovers' clause, whose path `Layout::beside` gives by `Path::display`.

`leased` in `crates/tod/src/main.rs` now carries a lease that fails for another reason than a holder, and a failed
listing of the main files, as `stores::Error::Root` with the error's kind, whose text is `the root: <kind>`. The
join of the cause is a function of `main`, `cause`, beside the arm that prints it: no text of `stores::Error`
changes, and the library gains no function for one caller. The arm of a held root, the arm of `status`'s refusal
and the two arms that run a word over opened stores keep their bytes.

The causes of the landed states:

| State | Cause |
|---|---|
| an absent root, or a dangling link | `the root: entity not found` |
| a root that is a link to a directory, the lease free, no `restoring` beside the link or its target | `the root: not a directory` |
| a root directory that refuses its own open, beneath directories that the user may search | `the root: permission denied` |
| an empty directory of mode 0700 | `the blob store's adapter refused the store: NotDirectory` |
| a store's main file that another process holds, its log holding bytes | `no sole lease stood on <the main file> or its log` |

On the road through `stores::main_files`, which `pause`, `resume` and `cancel` take behind their lease and `status`
takes behind its lease on a root that holds neither `spool` nor `sink.jsonl`, `the root: <kind>` also names a failed
check of the root's own mode and a failed check or listing of `records` and `blobs` under the root: a `records` or
`blobs` that is a link or no directory prints `the root: not a directory`, and a root directory that a group or
other user can write and a `blobs` that the user may not list print `the root: permission denied`. The kind names
the failure and no path, so `permission denied` stands for a root or a `blobs` that the user may not open as well
as for a root that others can write. `status` on a service's data directory takes the judgment of #370 instead,
whose refusal names the entry's path.

A cause can hold the path of a main file under the root that the operator gave, the words of an error kind, and an
adapter's own words: a variant's name with its numbers, a sentence, or a step with its class and code. It holds no
payload byte. `stores::Error` and its sources have further texts than these, and each prints as it stands.

On a word's road the step of #386 runs ahead of the stores' open, so its refusal, which printed the fixed line
alone, now prints its cause, as the last row of the table shows.

### The moved expectations

Nine landed expectations of the fixed line in five cases gain their cause; each old expectation is
`tod <word>: the stores did not open` and a line end, and each new one that line with `: ` and the cause ahead of
the line end, each an exact equality. Three of these expectations stand on an empty directory of mode 0700: the one
of `acceptance_p8.rs` stood at that mode before, and this change makes the two of `serve.rs` at it, so that the
cause is one text under every mask that the checks allow.

| Case | State | Old expectation | New expectation |
|---|---|---|---|
| `acceptance::p8::status_tells_five_states` (`acceptance_p8.rs`) | `status` on an empty directory of mode 0700 | `tod status: the stores did not open` | `tod status: the stores did not open: the blob store's adapter refused the store: NotDirectory` |
| `sv_05_setup_acts_by_what_it_finds::eight_leftovers_are_named_with_their_count` (`serve.rs`), the closure `fixed`, its first five calls | `pause`, `resume` and `cancel` on an absent data directory; `status` on an absent directory beside it; `status` on a dangling link with a trailing separator | `tod <word>: the stores did not open` | `tod <word>: the stores did not open: the root: entity not found` |
| the same case, the sixth call of `fixed` | `status` on an empty data directory, made at mode 0700 | `tod status: the stores did not open` | `tod status: the stores did not open: the blob store's adapter refused the store: NotDirectory` |
| the same case, its last line | `status` on an absent data directory beside seven leftovers | `tod status: the stores did not open` | `tod status: the stores did not open: the root: entity not found` |
| `cq_17_a_root_has_one_owning_process::a_command_meets_the_lease_of_its_own_root_alone` (`serve.rs`) | `status` through a link to the data directory, the lease free | `tod status: the stores did not open` | `tod status: the stores did not open: the root: not a directory` |
| the same case | `status` on a data directory of mode 0300, in the leg that runs where the user cannot open it | `tod status: the stores did not open` | `tod status: the stores did not open: the root: permission denied` |
| the same case | `status` on an absent directory | `tod status: the stores did not open` | `tod status: the stores did not open: the root: entity not found` |
| `cq_17_a_root_has_one_owning_process::a_command_whose_stores_do_not_open_releases_the_lease_ahead_of_its_line` (`serve.rs`), one string written twice | `status` on an empty directory of mode 0700, standard error a regular file | `tod status: the stores did not open` | `tod status: the stores did not open: the blob store's adapter refused the store: NotDirectory` |
| `the_status_judges_a_root_as_a_start_does::tod_status_through_a_link_to_a_data_directory_refuses_in_every_spelling` (`serve.rs`) | `status` through a link, in three spellings | `tod status: the stores did not open` | `tod status: the stores did not open: the root: not a directory` |

## A pause or a resume that a store refuses prints the store's own cause

`operator::set_paused`, the body of `pause` and `resume`, answers the fixed text `a store is unavailable` at four
places. At two of them the error at hand is a port's `PortError`, and there the failure's text is now the fixed
text, `: ` and the port error's text, its `Display`: the kind's word, then `: ` and the detail where it is not
empty, in one line with each control character escaped. The two places:

- the record store's clock read, `RecordStore::now`, in `pause` and in `resume`;
- the blob store's put of a pause's alert text, `BlobStore::put`, in `pause`.

One function of `operator.rs`, `unavailable`, builds that text. The failure's type, its `Display`, the one arm of
`run_with` that prints `tod <word>: <failure>`, the status 1 and the order of the acts in `set_paused` keep their
bytes, and no record is stored at either place by that attempt: within an attempt the clock read comes ahead of
the put and the commit, and the put of the alert ahead of the commit. The blob store can hold the alert's text
behind a put that answers an unknown outcome, or from an earlier attempt of the same `pause` whose commit met a
conflict at the scope key. `resume` puts no alert. The details that the two stores give at these places hold the
adapter's own words (a variant's name with its numbers, a sentence, a check, or a step with its class and code) and
no path, payload byte or engine message.

The limit. Two places keep the fixed text alone, since no port error is at hand there: the kernel's read of the
store's scope row, whose loader answers one value for three states and drops the port error inside the kernel, so
a cause there is a change of the kernel's answer; and a commit that fails other than by a conflict or an unknown
outcome, whose `CommitError` carries no port error. `cancel` keeps its lines. The line names no path: the port
error does not hold the refused file's path, and naming it would give the operator's code a second place that
knows the blob store's layout.

The state that was met: a root whose store compartment file, `blobs/ffffffffffffffffffffffffffffffff.db`, has a
second name, a hard link from a copy made by links. The blob store refuses such a file at a handle's first use of
the compartment, by `312-a-compartment-s-file-is-admitted-by-its-type-its-owner-and-i.md`. Over that root a
`pause` through the operator's endpoint now answers `exit` 1, an empty `out`, and the one `err` line

```text
tod pause: a store is unavailable: refused: the compartment's file: Unsupported { check: "refuse a linked compartment's file" }
```

where it answered `tod pause: a store is unavailable`. The way out is the one that the blob store's entry gives,
under its condition that no handle is open on the root: every name of a copy by hard links is removed, and an
independent copy is made from the original root alone.

## The places of landed entries that this entry amends

Each quoted sentence keeps its bytes in its own entry; the wording behind it is what holds from this entry on.

- `381-a-command-on-a-held-root-goes-through-the-named-front.md`, lines 50 to 53: "A front is named for a root where
  the first value and the command's root resolve by `stores::resolve` to one path, the address opens with
  `https://` and holds visible ASCII and no `@`, and the region holds visible ASCII and opens with a byte other
  than `-`." Now: a front is named for a root where the first value and the command's root resolve by
  `stores::resolved` to one directory, links and `..` followed on both sides, the address opens with `https://`
  and holds visible ASCII and no `@`, and the region holds visible ASCII and opens with a byte other than `-`.
- The same entry, lines 72 to 73: "a script runs a command again at status 3." Corrected: a script tries a command
  again at status 3 only on a root whose service is stopped, since beside a running service status 3 is a fault of
  the host or of the three names.
- The same entry, lines 167 to 168: "Narrowed: with a front named the binary's command on the data directory of a
  live service prints the endpoint's lines, which equal those of the command on the stopped root." Corrected: the
  forwarded `status` prints the endpoint's lines, and the command on the stopped root prints those and the
  `service` line of `368-the-host-s-clock-the-service-line-and-the-count-of-passes.md` beside them.
- The same entry, lines 213 to 218, `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`,
  lines 128 to 130, and `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`, lines 155 to 159,
  which quote the two clauses of decision 71 below ("with one line on standard error that names
  the command and a fixed reason" and "the line holds no path, payload byte or engine text") and narrow them: all
  three are narrowed further, as the next item gives them.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`, lines 8 to 11: "with one line on standard error that
  names the command and a fixed reason" and "the line holds no path, payload byte or engine text". Now: the line
  names the command and a fixed reason, and behind the reason the clause of this entry's order. A cause can hold
  the path of a main file under the root that the operator gave, the words of an error kind, and an adapter's own
  words: a variant's name with its numbers, a sentence, or a step with its class and code; it holds no payload
  byte. The port error's text of `pause` and `resume` holds the adapter's own words and no path, payload byte or
  engine message.
- The same entry, lines 35 to 36: "`pause` and `resume` end with exit 1 and the reason of an unavailable store".
  This state, a row at the store's scope key out of `Scope::store`'s shape or of another kind, keeps the fixed
  text; beside it the two places of this entry's third section, a refused clock read and a refused put of a
  pause's alert, print the fixed text, `: ` and the port error's text.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, lines 104 to 108: "`tod status` on a data
  directory that is absent, whose path is the `data` of a layout (`Layout::new` over the path's third ancestor
  gives the same `data()`)" and "Under the bound, and for every other state and every other word, the binary
  prints the fixed line as before." Now: the path is the `data` of a layout by its resolved form, `Layout::new`
  over the third ancestor of `stores::resolved` of the path giving that same resolved path as `data()`; and the
  fixed line alone holds where no clause of this entry's order applies, while a return with an error and no earlier
  clause prints the fixed line and its cause. `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`,
  lines 174 to 177, which narrows the second sentence, reads with this entry: behind the fixed line a word prints
  the first clause of this entry's order that applies (the clause of a newer record store, under `status` the
  leftovers' clause, then the cause where an error is at hand), and `status` on a service's data directory prints
  the judgment's refusal.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`, lines 54 to 55: "every other failed open
  prints the line it printed before." Now: every other failed open prints the fixed line and the first clause of
  this entry's order that applies, the cause where an error is at hand and no earlier clause applies.
- The same entry, lines 179 to 183: "`Refusal::new` writes each carriage return of a refusal's text as the two
  bytes `\r` and each line feed as the two bytes `\n`, so the line of `tod status` and the line of a start stay
  one line for a root whose name holds a line end." Narrowed: a refusal's text stays one line by `Refusal::new`,
  and by this entry the line of a word whose stores do not open does; a start's `root:` line (`serve::rooted`)
  prints its path as it stands.
- `305-a-root-has-one-owning-process.md`, lines 51 to 52: "Any other error of the lease, as for a root that does not
  exist, is no directory or cannot be opened for reading, reads as the refused open it was: `tod <word>: the
  stores did not open`, status 1." and lines 211 to 212: "A root whose lease cannot be taken for another reason
  reads as "the stores did not open" at exit 1." Now: the line holds the cause, `the root: <kind>`, behind the
  fixed line; `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, lines 124 to 127, which
  quotes both, reads with this entry.
- The same entry, lines 145 to 146: "A root that is a link to a directory gives a lease on the target: where another
  process holds the target, a command ends at status 3, and otherwise the stores' open refuses the link as before."
  Now: where the target's `var/tod/restoring` stands, a word ends at status 1 with the fixed line ahead of the
  lease, held or free, and forwards nothing; otherwise, where another process holds the target, a word is forwarded
  where a front is named for the target's directory and ends at status 3 as entry 381 gives it where none is; where
  the lease is free, the line holds the cause `the root: not a directory`.
- `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md`, lines 111 to 112: "under a word on the
  road through `stores::open`, `tod <word>: the stores did not open` and status 1". Now: the line holds the cause,
  as `tod <word>: the stores did not open: no sole lease stood on <the main file> or its log`.
- `392-a-start-and-each-operator-word-refuse-a-root-under-restore-a.md`, line 75: "beside 8 or more entries of any
  name it prints the clause for leftovers at their bound, and below 8 the fixed line." Now: below 8 it prints the
  fixed line and its cause, `the root: entity not found`. The error line of a root under restore, line 38 of that
  entry, keeps the fixed line, since that return carries no error.
- The same entry, lines 14 to 15: "A root that is a link is read beside the link, and the stores' open refuses such a
  root." and lines 140 to 141: "(ahead of the lease a word reads one name of the directory above its root)". Now:
  ahead of the lease a word reads the name `restoring` beside the root as given, as that entry gives it, and, where
  `fs::canonicalize` of the root succeeds, beside that resolved root as well, on a held root and on a free one, so a
  root that is a link is read beside the link and beside its target. Where either read refuses, the word ends at
  status 1 before taking the lease. It prints the fixed line, except that `status` appends the leftovers clause
  for an absent data directory with eight or more entries counted beside it. `restoring` counts as one of them.
  The read behind the lease stays beside the root as given.
