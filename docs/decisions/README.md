# Decisions

Each design decision of Tod's workspace is one file of this directory, written with its reason in the commit
that makes it. Two branches that each add a decision under a listed area add two files of different names, so
they merge with no conflict. A later change to a recorded decision adds a new file that names the file it
replaces and says why.

A file's name is `<ticket>-<slug>.md`. `<ticket>` is the issue number of the ticket that made the decision, in
decimal with no leading zero. `<slug>` is the title with ASCII letters in lower case and every run of
characters other than `a` to `z` and `0` to `9` as one hyphen, with no hyphen at either end, cut to its first
60 bytes; a hyphen that the cut leaves at the end is dropped. Where two decisions of one ticket would take one
name, the one added later takes its slug cut to 58 bytes, a hyphen at the end dropped, with `-2` behind it, or
with the least free number from 3 on where that name is taken. A file keeps its name when its title is
corrected, since later files cite it by that name. Line 1 of a file is `# ` and the title. Line 2 is `Area: `
and one area of the list below. Line 3 is empty, and the decision's text follows it. The file ends with one
line end. Each line of this file that opens with `- ` is an area:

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
`ask:c9-link-later`. The decisions stood in the one file `docs/DECISIONS.md` until the commit that removed it.
A text that names that file with no commit beside it means this directory. Where a decision written before that
commit says "this file" or "here" of the old file, it means this directory, and "above", "below" or "next" of
