# A root that holds projects is read as drained on every project's own lines
Area: Service

Ticket 678. Since the change of ticket 606 a bundle that comes on a project's own path stands under that project's
source, which the row `triage` of the health document does not count. This entry decides how the runbook reads the drain
of such a root, and when it copies the data directory ahead of a gain. A root with no project keeps each landed reading,
end and command.

## The rules

- **The drain is read in one print of the operator's `status`, with the senders stopped:** `pending=0` on the source
  line of `triage` and of every project, and `unread=0` on every spool line, that of `intake` among them. The `pending`
  of `intake` is left out, since a held event gets no task and that count does not fall. A count above 0 or printed as
  `-`, a line that does not read, or a status other than 0 means that the root is not drained.
- **The document's member `projects` is no read of the drain.** It is of the loop's last pass, so a delivery that is
  answered during a provider call reads `unread` 0 there until that pass ends.
- **The way back judges branches 2 to 5 of its typed read over every project's lines.** The count of `triage` alone led
  to the branch of a drained root with a project's bundle undone, in one outside play. A spool count printed as `-` ends
  in a stop with the root paused, since no count was read.
- **A copy is taken ahead of each start that gains a project,** the later ones too. No word takes a project out or
  changes its share, so that copy alone leads back from that gain.

| State at the read | The document's row `triage` | The status word |
|---|---|---|
| a project's session inside a provider call | `pending` 0, `unread` 0 | that project's source line `state=busy pending=1`, its spool line `unread=0` |
| a project's bundle unread in the spool, while another process held the record store for 20 s | 0 and 0 | its source line `state=quiet pending=0`, its spool line alone `unread=1` |
| a held body of a project's path, unread | 0 and 0 | `spool source=intake unread=1`, both projects' own lines at 0 |
| done | 0 and 0 | every line at 0 |

The rows are outside plays of 29 December 2026 at `92e8ff88e7e2`, each one run on one host by a reader that built none
of the service, with a made provider and a test agent in the place of a session's program.

## The sentences this widens

Each is quoted whole. The landed files keep their bytes.

- `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`: "The way back is the copy of the data directory
  that is taken with the service stopped, ahead of the first start with the name set (SL10)." It is the copy taken so
  ahead of each start that gains a project.
- `628-the-way-back-from-a-configured-root-stops-at-a-compare.md`: "The drain is read on `triage` alone. At
  `1fd9b06ac0a4` the door and the worker send and receive bundles under `triage`, also on a root that holds projects
  (`605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`). A build whose door appends under a project's
  source needs that source in the drain too. No play held such a root." The build of ticket 606 is such a build, and
  plays have held such a root since. There the drain is read by the first rule above.
- The same file: "The page waits on `pending` and `unread` of `triage` in that document and replaces no spool." On a
  root that holds projects it waits on the lines of the first rule, and it still replaces no spool.
