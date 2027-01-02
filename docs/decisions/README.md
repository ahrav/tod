# Decisions

Each design decision is one file of this directory, written with its reason in the commit that makes it, so
two branches that add differently named files under listed areas merge without conflict. A later change to a
recorded decision adds a new file that names the file it replaces and says why. A file's name is
`<ticket>-<slug>.md`. `<ticket>` is the issue number of the ticket that made the decision, in decimal with no
leading zero. `<slug>` is the title with ASCII letters in lower case and every run of characters other than
`a` to `z` and `0` to `9` as one hyphen, with no hyphen at either end, cut to its first 60 bytes; a hyphen
that the cut leaves at the end is dropped. Where two decisions of one ticket would take one name, the later
one appends `-2`, or the least free suffix from `-3` on, its stem cut so the name's slug fits 60 bytes, a
hyphen at the stem's end dropped. A file keeps its name when its title is corrected, since later files cite
that name. Line 1 is `# ` and the title, line 2 `Area: ` and a listed area, line 3 empty, and the text ends
with one line end. No line of this file or of an entry file is longer than 4,096 bytes with its line end. Each
line of this file that opens with `- ` is an area:

- Workspace
- Records
- Stored form
- Ports
- Kernel verbs
- Tasks, ledger and gate
- Invariant tests
- Local blob store
- Intake spool
- SQLite record store
- Operator commands
- Measures
- Formal evidence
- Simulation rig
- Tasks scenario
- Benchmarks
- File destination
- Worker loop
- Service
- Eval rig
- Drills and loads
- Listener and gate
- Sessions
- Model access adapter
- Triage

An area is added as one line of this list, in the commit that adds its first decision; the test `decisions` of
the package `tod` reads the areas from this list. Formal evidence holds the decisions of the first formal
enrollment, which covers invariants 2, 3 and 6 with bounded proofs and a model; the model's link to the code
is a later ticket's, by the decision panel's ruling `ask:c9-link-later`, and its ledger row stays open.
Simulation rig holds the decisions of `tod-sim`, the deterministic simulation rig of milestone M1, where a
slot is one simulated worker: its own `Kernel` handle over its own `Ports` value. A mention of
`docs/DECISIONS.md` with no commit means this directory. In an entry from before the cut-over, "this file" and
"here", where they name the decision file, mean this directory; "above", "below" and "next" name an earlier, a
later and the following entry of its area in that file's last order.
