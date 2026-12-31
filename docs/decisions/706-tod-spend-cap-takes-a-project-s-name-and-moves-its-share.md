# tod spend cap takes a project's name and moves its share
Area: Service

Ticket 706, an addition to the first deployment's service under issue #209. A project's share is the one bound on what its
calls may cost for as long as the root lives. Each call counts against it, and a call that a kill cuts costs its whole
reservation. So a project comes to its share at some time, and then each of its calls is denied. The triage root had a way
back since ticket 666: `tod spend <root> cap` moves its cap. No word moved a share, and a start that names another one in
`TOD_PROJECTS` is refused, since it differs from the stored cap. The cap word now takes a project's name and moves that
project's share.

*The root*, *a project*, *the row*, *the spend*, *the reserved sum* and *the cap* are those of
`666-tod-spend-carries-a-spend-onto-a-stopped-root-and-moves-its.md`, *file 666* below. *A share* is a project's stored
cap, the budget in its scope row.

## The word

```text
tod spend <root> cap <billionths> [<owner>/<name>]
```

- The name stands where the carry has it and is judged by the same function, `named` of
  `crates/tod/src/triage/projects.rs`. The figure's form is that of the root's cap, so 0 is no figure.
- `cli::line` gives a line with a name as `SpendAct::Share`, a third act beside `Carry` and `Cap`. So the two acts of file
  666 keep their form. Its landed cases keep their lines, but the case on the word's form and the usage text in
  `a_spend_word_takes_the_road_of_the_stopped_root_s_words`.
- The usage line says that both words take a name:

```text
usage: tod spend <root> carry <billionths as decimal digits> [<owner>/<name>] | tod spend <root> cap <billionths as decimal digits> [<owner>/<name>]
```

Without a name the word is that of file 666, with its answers, its refusals and its note to the byte.

## The act

The word sets the named project's stored budget to the figure and changes nothing else of its scope row. The road, the
lease, the listing of the stored projects and the read of the clock are those of file 666. The two rows that it reads and
judges are the project's, as for a carry with a name. The answer is the line that a carry with a name prints:

```text
spend source=<label> scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n> project=<name> was_billionths=<n> written=yes|no
```

`was_billionths` is the former share. A figure equal to the share that passes the refusals writes nothing and ends with
`written=no`.

## The refusals

Each ends the word at status 1 with one line and writes nothing. They stand in this order, each ahead of the comparison
with the stored share, so an equal figure that fails the second is refused. The first stands behind the listing. The
project's two rows and the clock are read ahead of the second, and the root's row ahead of the third.

| | The line behind `tod spend: ` | Where |
|---|---|---|
| 1 | `the root holds no project of that name` | as for the carry |
| 2 | `the cap <figure> is below the stored spend with its reserved sum, <both> (settled <spend>, reserved <sum>)` | the project's spend and its reserved sum, in the words of the root's cap |
| 3 | `the shares with this raise and the triage root's spend, <spent>, sum to more than its cap, <cap>` | a raise alone |

**The third is the rule that a gain of the same share meets.** It adds the shares of the stored projects, with the figure in
the place of the named project's own, to what the root itself settled and holds. Where that is above the root's cap, the
raise is refused. The words are those of the gain with `the shares with this raise` in the place of `the shares of
TOD_PROJECTS`. The stored shares can stand inside the cap where the raise is what passes it, so the line names the raise.
Where the root's spend with its reserved sum passes the range of a spend, `<spent>` reads `out of range`, as the gain
prints it. A share that a gain would not have written can therefore not come about by a raise.

- **A figure at or below the stored share passes the third whatever the sum is,** since it takes nothing from the root. A
  root whose own spend grew behind the gain stands with a sum above its cap in the ordinary course, and a rule on each
  figure would refuse to lower a share there.
- **An operator who needs both raises the root's cap first.** Where the shares were set to sum to the cap, each raise is
  refused until the root's cap rises by it and by what the root itself settled and holds. The cap of the root stays the
  deployment's one bound, and no word on a project moves it.
- **The root's row is read for a raise alone.** A row that does not read, or that stands in another compartment than its
  scope row, ends a raise with `the rows of the triage root did not read`. The gain does not judge that compartment. File
  666 judges it for each act on the row, since the kernel refuses each reservation there, so a raise is held to it too.

## The commit

One transaction checks the project's spend row at the version read, absent where none stood, puts the project's scope row
at the version read and puts one note under `Expect::Absent`. The root's two rows and the other projects' rows stand in no
check: the lease keeps every other writer out between the listing and the commit, as file 666 says of the listing.

The note is that of the root's cap, `tod spend v1: cap from <old> to <new>`, with the former and the new share. Its one
source is the key of the project's scope row, and its other members are as file 666 has them.

**Two acts of one text at one time of the store share an id,** by the rule of file 666. A cap of the root and a cap of a
project with the same two figures meet too, and so do the caps of two projects. The second is refused whole with
`the store refused the commit, and nothing was written`, and passes one millisecond of the store's clock later. The page's
act at that line is to say the word again.

## What follows the act

- The scope row's new version ends the project's budget alert in `tod status`, since the alert's id holds that version.
- The next start names the new share in `TOD_PROJECTS`. A start that names the former one is refused by the landed line
  `the share of <name> in TOD_PROJECTS differs from the stored cap, <share>`, which stays.
- A task whose run ended at the denial has no step from it, so it is claimed again. One with 8 or more grants behind its
  last step rests ahead of its next claim, at most 160 minutes behind its last lease's end (`rest_ms` of
  `crates/tod-core/src/verbs.rs`), and `tod status` lists it as `alert kind=restarts`. No word shortens that rest.
- A share lowered to exactly the spend with its reserved sum is written, and the project's next call is denied.

## Limits

- **The figure is typed,** as for the other acts. The word asks for no reason and its note holds none.
- **A share moves on a stopped root alone.** Over a running service the word ends at status 3, as each act does.
- **No word takes a project out of a root,** and none lowers a spend.
- **A raise is judged at its own time.** The root's own spend can grow behind it, as behind a gain. So the root with its
  projects can pass the cap by at most the shares, as file 666 says.
- **A copy laid later than the act lacks it,** as it lacks each cap and each carry said since the copy.

## The runbook

`docs/runbook/a-scope-at-its-cap.md` holds the procedure for a scope at its cap, the root's or a project's, and
`docs/runbook/README.md` lists it in the place of the entry that opened with "No page holds this state". The page gives no
leave to spend: whoever owns the deployment names the figure. Point 1 of `docs/runbook/a-configured-root-gains-projects.md`
said that no word and no page changes a share, and now sends the reader to this page for it. The other pages that file 666
lists for a later ticket keep their words.

## The sentences of file 666 that end

Each landed file keeps its bytes. Behind each quoted sentence stands what holds now.

In "The words":

- Old: "`tod spend <root> cap <billionths>`". New: `tod spend <root> cap <billionths> [<owner>/<name>]`.
- Old: "The cap word takes none." New: it takes one, by the same function.
- Old: "`usage: tod spend <root> carry <billionths as decimal digits> [<owner>/<name>] | tod spend <root> cap <billionths as decimal digits>`".
  New: the line of "The word" above, which ends with ` [<owner>/<name>]`.

In "What an act reads":

- Old: "Then it reads the scope row and the row of the scope that it writes for, each with its version, and the store's
  clock." New: a raise of a share then reads the root's row too.

In "The carry":

- Old: "With a name, the word carries that stored project's row in the root's place, by the same arms and the same commit over
  the project's two rows. No share moves." New: its last sentence holds of the carry alone. The cap word with a name moves
  a share.

In "The cap", whose sentences hold of the word with no name:

- Old: "The cap word sets the root's stored budget to the figure and changes nothing else of the scope row." New: with a name
  it sets the project's.
- Old: "It refuses a figure below the spend with the reserved sum, and a figure below the sum of the caps of the stored
  projects' scope rows. Both refusals stand ahead of the comparison with the stored cap." New: with a name the first is over
  the project's own row, and the third refusal above stands in the place of the second. Both stand ahead of the comparison
  too.
- Old: "The next start names the new value in `TOD_SPEND_CAP`." New: behind a share it names the new value in the project's
  entry of `TOD_PROJECTS`.

In "The note":

- Old: "It is also a carry of the root and a carry of a project with the same two figures, since the id names no scope and the
  two share a compartment." New: it is also a cap of the root and one of a project, and the caps of two projects.

In "The answer and the refusals", whose table gains the third refusal above as its eighth row:

- Old: "`was_billionths` is the former spend behind a carry and the former cap behind a cap." New: with a name it is the former
  share behind a cap.
- Old: the row "`the root holds no project of that name`" with "a carry with a name". New: a cap with a name too.
- Old: "A failed read of the scope's two rows or of the clock, and a row in another compartment, stand behind the second and
  the third line." New: the read of the root's row for a raise stands behind the second refusal of a share.
- Old: "A refusal puts no record, the tenth aside, whose commit can stand. The last three can leave the note's text in the
  blob store. So can the eighth, where the blob store's put gave an unknown outcome over a payload that it stored." New:
  the two places are the eleventh, `the commit's outcome is unknown; tod status shows what stands`, and the ninth,
  `the text of the act's note was not stored`. The new row leaves no text.

In "Limits":

- Old: "For a project it is a copy of the stopped root, taken ahead of the carry and laid again ahead of the next start, since
  no word lowers a project's spend and no share moves." New: a share moves. Where a carry was typed too high, a raise of the
  share past the carried figure lets the project's calls through again, as the cap word does for the root, where the third
  refusal leaves the room or the root's cap rises first. The copy is still the one way back to the lower spend.
- Old: "**No word moves a share or takes a project out.**" New: its first half ends. No word takes a project out.
- Old: "So the root with its projects can pass the cap by at most the shares, and the cap word adds no third refusal." New: its
  second half holds of the word with no name. With a name a raise is held to the sum of the gain.

In "The sentences this file ends or narrows" and in the part on the runbook:

- Old: "No word lowers `settled` either. For the root the cap word is the owner's raise. For a project there is none." New: its
  last sentence ends. The cap word with the project's name is the owner's raise.
- Old, on `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`: "Its last clause ends. The two others stand."
  New: of "No word of the binary takes a project out, changes a share or changes the cap of the triage root." the second
  clause ends too. The first stands.
- Old, on `665-tod-status-prints-each-scope-s-spend-and-a-dead-call-s-charg.md`: "The cap word is that word. Nothing writes the
  scope row of a project behind its making, as before." New: its second sentence ends. The cap word with a name writes it.
- Old, on `README.md`: "It stands. The way on at a cap is the cap word and a start with the new value." New: the quoted entry
  "No page holds this state" ends, and the page above holds the way on.

## The sentence of file 678 that ends

In `678-a-root-that-holds-projects-is-read-as-drained-on-every-proje.md`, under "The rules":

- Old: "No word takes a project out or changes its share, so that copy alone leads back from that gain, at the cost of every
  other project's work since." New: its second clause, "or changes its share", ends, since the cap word with the project's
  name changes it. Its first clause stands: no word takes a project out, so that copy alone leads back from that gain.

## The cases

| Case | What it holds |
|---|---|
| `a_project_at_its_share_comes_back_behind_the_cap_word_and_its_denied_task_is_done` | the alert, the word, the start under each share, and the denied task done, each session by the loop of `tod peer` under the test switch |
| `a_share_is_raised_while_the_shares_with_the_root_s_spend_stand_inside_its_cap` | the unknown name, the third refusal at its bound and one past it, an equal and a lower figure over a sum above the cap, the second refusal below its bound, and a root that another process holds |
| `a_share_at_the_spend_with_its_reserved_sum_is_written_and_denies_the_next_call` | the second refusal at its bound, where 27 is written, and one below it, where 26 is refused, and the next call denied at that share |
| `a_share_is_raised_exactly_where_a_gain_of_the_same_share_is_taken` | each figure from 2 to the cap, over four spends of the root, against a gain of that share, its line among them |
| `a_share_word_ends_at_each_failed_read_and_at_each_row_that_moves_ahead_of_its_commit` | the failed reads, a commit that fails ahead of its write and one that fails behind it, the two checked rows, and a root's row in another compartment, which an equal and a lower figure do not read |
| `each_of_eight_shares_is_raised_to_what_the_others_leave_at_the_version_first_read` | each of eight stored shares in turn, two of the names apart in one letter's case, over a root's cap of 2^64 - 1: the unknown name ahead of the sum, the sum over the seven other shares and no project's spend, the version first read, and the share with its note in one commit |
| `the_word_spend_takes_a_root_an_act_and_a_figure_as_it_prints` | the forms of the line, which gains rows |

The first three and the last stand beside the cases of file 666 in `crates/tod/tests/start/intake_paths.rs` and
`crates/tod/src/cli.rs`, the three others in `crates/tod/src/serve/projects/tests.rs`.

## The ruling

The decision panel ruled on 30 December 2026 at 09:30 UTC that the form is admitted as built: the word that moves a share,
with the sum of a gain as the bound of a raise. It asked for one row more on the page. At the line
`the store refused the commit, and nothing was written` the operator says the word again, since two words inside one
millisecond meet it.

The question on the lease has its answer. The word, a start and a gain each take the one exclusive lock on the data
directory, by `leased` in `crates/tod/src/main.rs`, by `set_up` in `crates/tod/src/serve/setup.rs` and by `gain` in
`crates/tod/src/serve/projects.rs`. So nothing moves the root's rows between the read and the commit.
