# A project is a scope and a source cursor below the triage root
Area: Service

Ticket 605, milestone SU1 of issue #603. A project is one repository, named `owner/name`. `TOD_PROJECTS` names up to
eight of them with their shares of the cap. A configured start gains each one that its root lacks, in one commit. The
triage root is the root scope of the source `triage`. The door and worker still send and receive bundles under `triage`.
The health document and report lines keep their existing forms. `replace-spool` checks the project's source before
retiring a spool.

## The name

`TOD_PROJECTS` is the tenth value of `serve::agent::Names`. `serve::projects::judged` reads it behind
`serve::agent::judged`, whose form stays, and the parsed projects travel in `Args::projects` beside `Args::agent`.

- The text holds 1 to 8 entries split at single spaces, each `name:share`.
- A name is two parts joined by one `/`. Each part is 1 to 100 bytes of ASCII letters, digits, `-`, `_` and `.`.
- A share is the project's cap in billionths of a dollar: a decimal `u64` of 1 or more, written as the number prints. A
  sign, a space, a fraction or a leading zero is outside the form, so two texts of the name never store one cap.
- A third part of an entry is outside the form. The next milestone admits it as the path word.
- The name set on a service with no agent configuration reads the landed line of an absent needed name, or in a build
  without the feature `agent` the landed line of that build.

## The two rows

| Row | Its fields |
|---|---|
| Scope | a minted id; `name` is the label; the one alias is the name; the cap is the share; the parent is the triage root; the compartment, the authority and `goal_version` are the triage root's |
| SourceCursor | the source id is the label; the scope is the row above; the compartment is the triage root's |

**The label** is `p-` and the first 24 lowercase hexadecimal digits of `ContentHash::of` over the name's bytes, 26 bytes
in all. It is a function of the name alone: the order of the entries and the shares are no input. Its bytes stay for the
life of a root. Two guards hold that. A unit case compares the label of one made name with a literal. A `serve` start
refuses a stored label that differs from the label of its alias.

No record body changes and no form level rises. A build from before this ticket counts the cursors and refuses a root
that holds a project, at `serve`, at `tod status` and at `tod replace-spool`.

## The order of a start's refusals

1. Ahead of the first health write and of any path, at status 1: the nine names, then `TOD_PROJECTS`. Its line is
   `tod serve: agent: TOD_PROJECTS: <found>`, where `<found>` is `outside its form`, `more than 8 entries`,
   `one name twice` or `the shares sum to more than TOD_SPEND_CAP`.
2. At the registration's check, from stored rows alone, which `tod status` and `tod replace-spool` run too: more than 8
   project cursors; the landed judgment of `triage`; a project whose scope or cursor differs from the triage root's or whose cap is zero; the
   landed spool checks of each project's cursor; the landed judgment of `intake`. A project cursor is a cursor beside the
   two whose scope is a child of the triage root. Any other cursor beside the two reads the landed line on the count.
   Where the triage scope does not read as a root, no cursor counts as a project's, so a root that holds a project reads
   that line too; the landed early check compares the stored cursors of `intake` and `triage` with the spool ahead of
   this row, and a project's stored cursor is compared behind the opens.
3. The landed refusals of the two admitted connections, of the client's home, of the listener's three reads, of the bind,
   of the launcher, of the descriptor check and of the stored cap.
4. On a configured start alone, the comparison of the stored projects with `TOD_PROJECTS`, in this order:
   - One line for rows that do not read as a triage root and its projects: a read that fails, a triage scope that no
     longer reads as a root, or a cursor beside the two whose scope is no child of the triage root.
   - The line of row 2 for a project whose scope or cursor is not one that a gain writes, a zero cap included.
   - Project by project, in the order of the labels, another share and then another label. The first one ends the start.
   - The stored projects that the name lacks. One line names every one of them as `name:cap`, the form of an entry.

   The comparison reads the cursors again, so a configured start with the name absent also ends there where that read
   fails.
5. The landed refusals of the agent's directories, of the worker, of the listener's workers and of the start line's
   writer. Since the join with the default branch, a configured start also makes and opens the sandbox adapter's directory
   at that place, behind the agent's directories, with its own refusal under `stores`.
6. For a nonempty list, the gain checks the eight-entry bound and rejects duplicate names, then repeats the comparison
   in step 4. If every project matches, it returns without a
   commit. Otherwise it checks the triage scope and spend, the sum against the cap, the store time and the minted scope
   ids before committing.
7. The settled write of the health file, which no refusal of this ticket follows.

This ticket's own lines of rows 2, 4 and 6 have the form `stores: <data>/records: <found>`. `<found>` is a fixed text
that names `TOD_PROJECTS` and can hold a project's name, its stored cap, and the triage root's spend and cap. It holds no
path and no text of the engine.
The project's name comes from an alias that the check admitted in the form of a name. The landed checks keep their own
entries, such as `spool: <data>/spool: <found>` for a project's cursor that the spool does not cover.

## The gain

`serve::projects::gain` takes a stopped data directory and acquires its lease. It refuses a link at the directory's own
name, as a start and both words do. A configured start already holds that
lease. Both paths compare the stored projects with the whole list before deciding whether a commit is needed. An
omitted project, a different share or a mismatched label is an error even when no new row is needed. An exact match
writes nothing. The lease keeps another gain from adding a project between comparison and commit. To add a missing
project, the gain reads the Scope row and the Spend
row of the triage root, asks that the Scope row equal the one judged as a root, and sums every configured share with what
the Spend row has settled and holds. A sum above the triage root's cap ends the start. One commit then puts both rows of every project that
the root lacks, each `Expect::Absent`, and checks the two rows of the triage root at the versions read, an absent Spend
row as absent. It holds at most 16 puts and 2 checks. A fresh root is made as before and gains its projects by the same
commit.

Every error of the gain's commit ends the start `unhealthy` with `stores`. The start attempts the gain's commit once;
on a fresh root both source registrations and the commit of the admitted connections precede that attempt. A standing
root also commits missing connections before the gain. For
`CommitError::Unavailable` the line says that the outcome is unknown and that the root may hold the projects. A settled
write that fails leaves the gain committed and whole.

**The store's commit.** `SqliteStore::commit` runs `BEGIN IMMEDIATE`, the judgments, the puts and `COMMIT` on the calling
thread, so it leaves no work running behind its return. A busy `BEGIN IMMEDIATE` is `Unavailable` with nothing begun. A
`COMMIT` that reports an error is `Unavailable` and may stand, since its frames can be in the log. A copy of a long log
that fails behind the commit is `Unavailable` over a commit that stands. The next start opens the log under the root's
lock ahead of its first read, so it reads all rows of the gain or none, and what it reads no longer changes. The
assumption of PO-23 holds for this adapter, and no start ends at a conflict with an earlier start's gain.

**The stop points.** `Stop` gains no variant. A landed helper of `crates/tod/tests/serve_kill.rs` matches every variant
with no wildcard arm, so a new one would change a further landed test line. `Stop::Written(Status::Healthy)` stands
behind the gain's commit and ahead of the rename, and a case kills there. The limit: no case holds a start between the
bind and the gain's commit. A finding that a request in that span is answered wrongly brings a stop point back.

## What the cap bounds on a gained root

`TOD_SPEND_CAP` bounds the triage root's own spend row and the sum of the shares. It is no bound on the service's total:
a task bound under the triage root ahead of the gain spends on under that root's own cap behind it. The triage root and
the projects together can pass the cap by what those tasks spend, and by no more than the sum of the shares (SL6).

No word of the binary takes a project out, changes a share or changes the cap of the triage root.

## The way back from a gain

The way back is the copy of the data directory that is taken with the service stopped, ahead of the first start with the
name set (SL10). A root restored from it holds nothing that was accepted, reported or spent since. An earlier build is no
way back. `tod replace-spool` replaces a drained spool; it keeps the project registration. It refuses to replace a
spool with an unacknowledged delivery under any registered source, including a project. No worker in this build
acknowledges project deliveries, so restarting it cannot clear that refusal. No deployed root sets
`TOD_PROJECTS` under this build.

## Limits

- **SL1.** The projects share the triage root's compartment, so a run of one project reads the other's rows. They are
  apart for writes and spend alone.
- **SL9.** Names are compared byte for byte, so two spellings that differ in case are two projects with two labels.
- Two names whose labels collide in 96 bits have no line of their own. Where a start gains both, its commit puts one key
  twice and the store refuses it. Where one of them is stored, the gain puts the other's cursor at a key that stands, and
  the store refuses it. No case holds two such names, since none is known, and no case reaches the store's refusal of a
  collision. A planted cursor at the label of one name over the scope of another ends the gain at its comparison. A pair
  that another writer commits behind the gain's reads shows the store's refusal of a cursor key that stands.
- No worker of this build reads a project's source, so 60 seconds behind the gain `tod status` prints `state=stale` for
  each project's source of a sound root. It ends at status 0 and raises no alert for them.
- A build from before this ticket runs the registration's check at `serve`, at `tod status` and at `tod replace-spool`
  alone. Its `pause`, `resume` and `cancel` still open a stopped root that holds a project.

## The sentences this widens

The landed file and the published texts keep their bytes.

- Issue #533's companion, `docs/properties/triage-agent-deployment.md` at commit `6619c4b34906` of the branch
  `tod/tod-1/shape-98`, section 2.11: "**The registration's check** of a configured start admits exactly two cursors,
  `intake` and `triage`; an `intake` scope with an empty publish set; and a triage scope whose publish set is exactly the
  private sink's id, whose read set is its own compartment and whose cap equals the configured cap." It also admits up to
  8 project cursors, each with the one project scope that it names.
- The same companion, section 2.12: "Each name read is a row of the landed closed list of the binary's environment
  reads." It holds, and the list gains the row `TOD_PROJECTS`.
- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: "A later configured start writes no row of the
  registration." A later configured start whose `TOD_PROJECTS` names a project that the root lacks writes that project's
  two rows. It writes no row of `intake` or of `triage`.
- The same file: "`registered_in` admits two sets of source cursors: `intake` alone, and `intake` with `triage`." It also
  admits `intake`, `triage` and one cursor for each of up to 8 stored projects.
- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: "`tod replace-spool` refuses while a `triage`
  delivery stands unacknowledged, and it finds nothing to replace only where both sources have their whole range left."
  The word also lists the source cursors of the record store and refuses while a delivery of any project's source stands
  unacknowledged. It finds nothing to replace only where `intake`, `triage` and every project's source have their whole
  range left. The table of `491-tod-replace-spool-replaces-a-drained-spool-on-a-stopped-root.md` gains these texts, each
  ended by ` found=<list>`: `the positions of <label> did not read: <error>`; `deliveries of the spool's source <label>
  are not acknowledged (acknowledged=<acked> last=<last>); keep this spool until the project's deliveries are
  acknowledged`; `the source cursors did not read: <error>`; `the store holds more than 8 projects, the most that
  TOD_PROJECTS names`; `the source index held another kind of record`.
- Ticket 605: "This build's `replace-spool` reads no project's source". The built word reads each one, by the lead's
  ruling of 28 December 2026, since an exchange would retire a project's unread delivery. The readers of a project's
  source and the worker that acknowledges one stay with milestone SU2.

## The landed test lines that change

| Case or helper | Lines |
|---|---|
| `the_sources_read_the_environment_by_the_closed_list_alone`, in `serve.rs` and in `serve_parts.rs` | in each file one row is added to `READS`, its length goes from 17 to 18, and the assertion over the planted counts gains one 0 |
| `names()` of `start/configured.rs` | one added row, `None`, forced by the type's length |

## The rulings

- As specified: the decision panel ruled on 28 December 2026, by two of its three seats, that a configured start may
  write a project's two rows on a root that already holds the `triage` pair.
- As built: the decision panel ruled on 28 December 2026 that the form is admitted as built, with the six measures read
  on the bench host ahead of the ready mark.
- The replacement word: the lead ruled on 28 December 2026 that its widened check stands as built. The word reads each
  registered source's unacknowledged range ahead of the exchange and exchanges nothing while one holds a delivery.
