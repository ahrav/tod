# The limits of the service and its loop
Area: Service

These limits stand at this head, in the words of issue #209: "the spool shows a failed handle through no public
function, so a failed producer handle leaves the intake at 503 and the file `healthy` until a restart, and a
failed reader handle leaves the intake at 202 while nothing is taken in; a task behind full pages of tasks at the
restart bound waits one idle period a page; a refused line, and a write of the health file that fails, leave the
last process's file as it stands; the in-memory runner keeps each accepted run for the process's life, so memory
grows with ended runs".

Beside them:

- The record store refuses a main file with a cut page, which a kill leaves only under a file-size limit or an
  engine page larger than the kernel's write unit.
- This increment claims nothing for a power cut, and the entries of `var` and `var/tod` are not synced.
- A set-up that a kill cut or that failed leaves its staging directory, and the eighth such directory strands
  the root until a person removes one.
- A second process over one root is unguarded (CQ-17 of the catalog of `tod serve`).
- The shadow case's two observers, the descriptor table and the listing of the root outside `var/tod`, do not see
  a file written and closed outside the listed tree (CQ-18).
- A write of the health file that fails ends the process with status 1 and leaves the last file, whose `pid`
  names a dead writer.
