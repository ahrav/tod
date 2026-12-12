# Decisions

Each design decision of Tod's workspace is one file of this directory, written with its reason in the commit
that makes it. Two branches that add differently named files under listed areas can merge those additions
without conflict. A later change to a recorded decision adds a new file that names the file it
replaces and says why.

A file's name is `<ticket>-<slug>.md`. `<ticket>` is the issue number of the ticket that made the decision, in
decimal with no leading zero. `<slug>` is the title with ASCII letters in lower case and every run of
characters other than `a` to `z` and `0` to `9` as one hyphen, with no hyphen at either end, cut to its first
60 bytes; a hyphen that the cut leaves at the end is dropped. Where two decisions of one ticket would take one
name, the later one appends `-2`, or the least available numbered suffix from `-3` on. For each candidate,
shorten the stem to fit the whole suffix in 60 bytes and drop any trailing hyphen from the stem. A file keeps
its name when its title is corrected, since later files cite that name. Line 1 is `# ` and the title. Line 2
is `Area: ` and one area from the list below. Line 3 is empty. The text follows and ends with one line end.
Each line of this file that opens with `- ` is an area:

- Workspace
- Records
- Stored form
- Ports
- Kernel verbs
- Invariant tests
- Local blob store
- SQLite record store
- Measures
- Formal evidence

An area is added as one line of this list, in the commit that adds the first decision under it. The test
`decisions` of the package `tod` reads its areas from this list and fails a file whose name, line 1 or line 2
is out of form, and a tree that holds a `docs/DECISIONS.md`. Formal evidence holds the decisions of the first
formal enrollment; its model's link to the code is a later ticket's, by the decision panel's ruling
`ask:c9-link-later`. A reference to `docs/DECISIONS.md` without a commit means this directory. In an entry
from before the cut-over, "this file" and "here" refer to this directory. "Above", "below" and "next" refer
to another entry in the same area, in the order in `docs/DECISIONS.md` immediately before its removal.
