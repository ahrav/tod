# The triage agent's deployment: forms and property catalog

This file belongs to one specification: "the triage agent's deployment", which names this file at one commit. It is a dated document (26 December 2026) on a branch of its own. The specification's tickets and their reviewers cite its sections and records, so that all of them read one set of sentences, forms and checks. The specification states each rule once; this file holds the tables, the literals, the cases and the records behind the rules.

**What it holds.** Section 1 restates the rows of the build plan's increment, what was ruled on them and the four criteria. Section 2 holds the forms: the path of one bundle on a deployed service, the sandbox adapter's directory and its two ports, the replay as it is accepted and answered closed, the word list of the session's unit with the four controls, the pass with the closed result, the start check and the frames, the body's shaping, the stream made from a whole answer, the line of a session with no result, the measurement, the two sources and scopes, the agent's configuration, the runner in the service's entry with the hand-over, the reports' two facts and the sink's repair, the deployment's pieces with the security policy's rule for each, the host-run lines, the bounds, the files, the decision files, the stated limits, what waits and the published sentences this increment narrows. Section 3 holds the implemented claims: what the code at the default branch's commit `f5f8abcfdb1b5749085f400f95c6611c882da3b9` does and the increment relies on, must keep or changes by name, and what the drafts of #512 and #513 hold. Section 4 holds the cases of each unit and the proposed obligations they check. Section 5 holds the maps, the cases that are not written and the result of a fresh evaluation of the catalog.

**The evidence scope** of the specification is the one the increment's brief records, reused: the increment's source and that brief; the settled plan of the increment and the plan and brief it is a part of; a reader's draft on six candidates of a first day; the follow-up rows of 24 and 25 December 2026 recorded for the service's wiring ticket, the kernel and the deployment; the recorded rulings that name this increment's tickets; the project's security policy; #209, #239, #509 and #517 as published, with their decision entries and companion files; the repository at the default branch's tip; and the repository's judging contract of the acceptance cases, read as text. Each is a working reference outside the repository, but the issues and the repository itself.

**Two kinds of record.** An implemented claim (`EX`) was read in the code at that commit, or in a draft pull request at the head its record names. No test was run and no wrong build was tried while the catalog was written, so each existing check is unaudited and each claim is a claim under test. A proposed obligation (`SJ`, `SU`, `LK`, `SW`, `RF`, `DH`) is a design statement for code that does not exist yet. It is no proof. Its check is a case that a ticket writes, and its falsifier is the wrong build that must turn that case red; for a host-run line the falsifier is the reading that fails it.

**The surfaces,** each with its records, its check semantics and its evidence:

| Surface | Kind | Records | Check semantics and evidence |
|---|---|---|---|
| The sandbox port, the compute port and the kernel's tool-call path | implemented | EX-S1 to EX-S20 | landed and sealed cases, unaudited; none found for containment and for a backend read through a second value |
| The child path of a wrapped program (#509; the drafts of #512 and #513) | published and in work | EX-C1 to EX-C20 | cases of the drafts at the heads section 3.2 names, unaudited |
| The service (#209) and the forced model path (#239, #241, #242) | implemented | EX-V1 to EX-V22 | landed cases, unaudited |
| The door, the failure-bundle port, the reports read and what #517 hands on | implemented and published | EX-T1 to EX-T16 | landed cases, unaudited; none found for "no run for another feed" on a service |
| The adapter's two ports over a directory (U1) | proposed | SJ-1 to SJ-7 | always, cases 6.1 to 6.4; the core's three suites |
| The pass, the closed result and the arrival (U3) | proposed | SJ-14 to SJ-17, SJ-23 | always, cases 6.7, 6.9 and 6.10 |
| The session's unit and the admitted live launch (U5) | proposed | SJ-11, SJ-12, SU-1 to SU-6, SU-8 | always, cases 6.12 to 6.15; the four controls by host-run lines |
| The body's shaping (U6) | proposed | LK-1 to LK-4 | always, cases 7.1 and 7.2 |
| The stream from a whole answer (U7) | proposed | LK-5 to LK-9 | always, cases 7.3 to 7.5 |
| The line of a session with no result (U8) | proposed | LK-10, LK-11 | always, case 7.6 |
| The measurement of consecutive bodies (U9) | proposed | LK-12 | a figure, case 7.7 |
| The two sources, the scopes and the root (U10) | proposed | SW-1 to SW-8 | always, cases 9.1 to 9.4 |
| The agent's configuration, the policy, the cap and the deadline (U11) | proposed | SW-9 to SW-14 | always, cases 9.5 and 9.6 |
| The runner's launch hook, the launch and the hand-over (U12) | proposed | SW-15 to SW-19, SW-21 | always, cases 9.7, 9.8 and 9.10 |
| The loop beside a held run and a job: the ready hook and the adapter's pass (U13) | proposed | SW-20, SW-23, SW-25 | always, cases 9.9 and 9.11 |
| The reports' two facts and the sink's repair (U14) | proposed | RF-1 to RF-6 | always, cases 8.1 to 8.3 |
| The crossing case (U15) | proposed | SW-26 | always, case 9.12 |
| The deployment (U16) | proposed | DH-1 to DH-22, without DH-8 | host-run lines, read on a deployment of the ticket's head in its stages |

**Ids.** `B-PR6a`, `B-PR6c`, `B-PR7`, `B-PR9a`, `B-PR9b`, `B-PR9c` and `B-PR10` are the seven tickets, named by the row of the build plan's increment each carries; row B-PR6 is cut in two and row B-PR9 in three, so that each ticket stands under 500 production lines. `U1` to `U16` are the units. The ticket `B-PR6b` and the units `U2` and `U4` belonged to the start of a job's unit, which waits (section 2.20). Its forms, cases, obligations and limits stand in this file under the lines "The design that waits" and are no ticket's; the ids SJ-8, SU-7, SW-22, SW-24, DH-8 and case 6.16 are not used. `DV` is an invariant of this increment, `DD` a decision, `C6` to `C9` a criterion of the source, `L` a stated limit, `HA` a fact assumed of a deployment, `OQ` an open question. A case is named by its row's number and its own, as in "case 9.7": 6 for the two tickets of row B-PR6, 7 for B-PR7, 8 for B-PR9a, 9 for B-PR9b and B-PR9c. `DH-n` is a host-run line of B-PR10. `KTD17`, `B5`, `B6`, `B8`, `B9`, `B10`, `OQ1`, `OQ5`, `OQ11`, `OQ-B4`, `OQ-B7` and `OQ-B8` are ids of the build plan this increment is a part of, kept so that a reader can follow a ruling; this file restates each where it uses it. "#509's section n" and "#517's section n" are sections of those issues' companion files. None of these is an issue number.

**Words.** A *failure bundle* is what a simulation worker stores for one failed run: a build, a seed, an invariant and artifact locations. The *door* is the service's intake endpoint. The *envelope* is the form in which a feed's sender posts an event to the door; the feed word of failure bundles is `dst`. The *triage source* (`triage`) holds bundles and empty deliveries; the *held source* (`intake`) holds every other accepted event, and no worker lists it. A *session* is one run of an agent program beside `tod link`, which stands inside the session's unit, under `tod peer`, which stands outside it and is the run's child. The *placed program* is the agent program that a deployment installs; the repository names it by its configured words alone. A *unit* is a transient service of the service user's own manager. A *job* is one replay of a build at a seed, run as a unit. The *capped place* is the one writable path of a unit, a temporary file system of a stated size. A *live launch* is a session started with the test variable of #509 absent or at any value but `1`. The *private sink* is the file destination `sink.jsonl` under the root; a *report line* is one line of it. A *host-run line* is a fact read on a deployment in a ticket's stages and recorded in its pull request, where no repository test may observe it. *One worker a store* is the condition that one service process serves a root.

## 1. The increment's rows, what was ruled on them, and the criteria

### 1.1 The rows

The build plan this increment is a part of holds a table of tickets. Its third increment is "the deployment", and this specification holds four of its rows. A fifth row, the model access adapter for one provider form with a budget a region (row B-PR5 of the build plan, with its decision B9), and the managed front's function as a crate of the workspace are tickets of an addition that stands beside this specification and are not stated again here; the service's wiring uses the adapter's ticket. A sixth row, the ticket that clears a dead run's hold of a provider call, is a ticket of a second addition; it and the two defect tickets of ruling 9 below are what the service's wiring lands after.

| Row | What the row holds | Class | Lines in the plan | Here |
|---|---|---|---|---|
| B-PR6 | The sandbox adapter: one crate that implements the sandbox and compute ports; a job is a transient unit with the network denied whole; the word list of the session's unit and of the replay job's unit; the start check of four namespace names | `control` | 770, cut at the session's part | B-PR6a (U1, U3), B-PR6c (U5); the start of a job's unit waits (section 2.20) |
| B-PR7 | The link and the peer for a placed program: the body's shaping, the stream from a whole answer, the cancel notice, the peer's answer to a permission, resume, what a session with no result leaves, the measurement of consecutive bodies | `control` | 340 | B-PR7 (U6 to U9); three parts stated and not built (section 2.20) |
| B-PR9 | The service runs the triage agent: the door, the two sources, the set-up, the provider policy, the launch by task with its configuration keys, the child-process runner in the service's entry, the reports' two facts, the sink's repair, the hold of the worker on a stop class, the removal of an ended task's session directory | `control` | 520 | B-PR9a (U14), B-PR9b (U10 to U12), B-PR9c (U13, U15); parts stated and not built (section 2.20) |
| B-PR10 | The deployment ticket: the host run, the four controls that must each fail inside a unit before any session runs, the placed program's facts | `deploy` | 30 | B-PR10 (U16) |

### 1.2 What was ruled, in this file's words

| # | Ruling | Where this file carries it |
|---|---|---|
| 1 | The session's unit is built by the sandbox adapter's ticket, with the start check that admits a live launch: before a program starts, the link reports the names of its user, mount, network and process namespaces and the peer compares them with its own; no session starts where one of the four is equal, where the unit does not start, or where the settings hold no wrapper words (KTD17) | 2.4, 2.6 |
| 2 | Four controls hold in a unit, each by a property of its word list: no signal to a process outside; no reach to another session's port; no read of the data directory or of another task's session directory; no write past the capped place. The deployment ticket shows each failing inside a unit on the deployment's image before any session runs there and does not land with a failed control (KTD17) | 2.4, 2.16 |
| 3 | One crate implements the sandbox and compute ports; a job is a transient unit with the network denied whole; a job is contained and its result arrives once (B10). In this increment a replay is accepted and answered closed, with one result that arrives once; the start of a job's unit waits, since no deployment of this increment names a replay command | 2.2, 2.3, 2.5, 2.20 |
| 4 | A replay is one tool call under a wait stored first; the peer, and never the program, asks it (B6, built by #523) | 2.3, 2.5 |
| 5 | The door types a body once; a bundle and an empty delivery go to the source `triage` under a scope that grants the private sink's one id; every other event stays under `intake` and its scope, whose publish set is empty; the worker lists `triage` alone; on a root that an earlier start made, the set-up makes the new scope and the new source where they are absent (B5). By a later ruling this holds on a service whose configuration names the agent, and no adapter crate of the failure-bundle port is built | 2.11 |
| 6 | The reports read answers each report line with its operation's time and its task's cost; the file sink repairs a partial last line at open (B8). Here the repair is a function that a start calls ahead of `open` | 2.15 |
| 7 | The link shapes a program's request inside the unit and the host checks every body; the launch writes the policy's model and output limit into the link's words from the one policy value the worker holds | 2.7 |
| 8 | The placed program asks a stream on every request, so the link makes an event stream from the whole answer | 2.8 |
| 9 | The first real adapter of the model access port is wired under a provider policy only behind its own cases of the port's second sentence and its own ruling as built, and behind three tickets: the one that clears a dead run's hold, the kernel's defect ticket on the provider call's answer behind a send, and the defect ticket on a start that drops the cached pages of a store's main file with those of its log | the dependencies of B-PR9b |
| 10 | The ticket that first sets a provider policy on a service path is ruled as built ahead of a deployed run; the session's unit, with the listener's caller check and the decision on the unit's network namespace, is ruled as built ahead of any session of a real program | the landing rules of B-PR9b and B-PR6c |
| 11 | The deadline of one provider call is the service's own constant, set at or under the kernel's bound on one call's time (60,000 ms, a working figure of the ticket that clears a dead hold); no line of the service names that bound in code | 2.12 |
| 12 | Of the parts of row B-PR7, the cancel notice and the peer's answer to a permission are stated and not built, resume is not built, and a session with no result leaves one line of a closed set of words | 2.9, 2.20 |
| 13 | A deployment holds one worker a store, and the service puts no task row inside a call | DV16; L4 in section 2.19 |
| 14 | An addition that serves no open condition of the second, third or fourth milestone waits; of six candidates of a first day, each enters only by such a condition | 2.20 |
| 15 | No ticket of this increment retries a refused commit at a run's settling step or adds a release verb; the limit is stated with its read | 2.19, L5 |
| 16 | Of the parts of row B-PR9 that no criterion observes, none is built: the hold of the worker on a stop class, the removal of an ended task's session directory, a count of held bodies, keys for the wait budget and the call cap. The directories of ended tasks stay and grow with the count of tasks, and the deployment's stress stage reads the growth | 2.19, 2.20 |
| 17 | A service is configured for the agent whole or not at all. The mode is said by a member the health document already holds, and the deployment's check reads it. Criterion 8 is stated for the configured mode; the other mode is for the repository's cases and for a service that runs no agent | 2.11, 2.12 |
| 18 | The placed program takes the directory of its session as its project, with that directory's configuration. So the working place is empty at the session's start, the launch writes no name into it, and the deployment's system configuration closes what a working directory may add | 2.13, 2.16 |
| 19 | The deadline of one provider call says what it admits: the output limit and the longest whole answer that fits it at a stated rate, and what else one pass holds beside one call | 2.12 |
| 20 | No ticket stands over 500 changed production lines; a part that only prepares the next stays folded | the specification's Milestones |

### 1.3 The criteria, clause by clause

| Criterion | Its words, with the names of its sender and its measures replaced by plain ones | Clause | Observed by |
|---|---|---|---|
| C6 | With the two deployment adapters wired, a deployed service in shadow mode turns a bundle that the feeds' sender sent into a private report that the reports endpoint returns, and the deployment's shadow measures read cost per accepted report from it. This criterion is observed on a deployment, behind the first milestone's gate. | the two adapters wired | case 9.12 with a scripted stand-in for the provider; DH-16 on the deployment |
| | | a sent bundle becomes a private report | case 9.12 in the repository; DH-17 on the deployment |
| | | the reports endpoint returns it | cases 8.1 and 9.12; DH-17 |
| | | the measures read cost per accepted report from it | case 8.1 (the two facts of a line); DH-18. The word `accepted` is written outside the service (L9) |
| C7 | The spend cap holds under concurrent model calls of one scope, and no call leaves a region past its budget. | the cap, under the service's configuration | cases 9.5 and 9.6; the landed cases of #241 and #242 hold the cap itself |
| | | the budget a region | the model access adapter's ticket; B-PR9b hands its values through unchanged (case 9.6) |
| C8 | No event of a tracker or of a change under review reaches a run. | the endpoint's half | cases 9.1 and 9.2; DH-19. The route's half is #521's |
| C9 | The repository's checks pass; the sealed files and the test file of invariant 11 keep their bytes and their results; no measure reads worse. | every ticket | the verification's runs and the measure readings of each pull request |

## 2. The forms

Every form of this section is proposed, for code that does not exist at the commit named in the head. Where a ticket's builder finds that a form cannot be built as written, the ticket's stop conditions apply.

### 2.1 The path of one bundle on a configured service, and who decides what

A service is *configured* where its environment names the agent (section 2.12). A service with no such configuration runs as it does at the commit named in the head: one source, the fixed peer, the in-memory stand-ins. Every step below is of a configured service.

| # | Step | Who decides | Built by |
|---|---|---|---|
| 1 | The door reads a body once through `route` (#521). A `dst` envelope that types as a bundle or as an empty delivery is appended under the source `triage`; every other accepted body under `intake`; a body the route refuses reads 400 | host code | U10 |
| 2 | The worker lists `triage` alone. It binds the event to the task of its finding, or to the task that serves the goal for an empty delivery. An event under `intake` is taken in, stored and bound to no task | the kernel | U10 |
| 3 | At the task's grant the child-process runner's launch hook runs the triage launch (#522): the host reads of the task's own rows, the session directory with the prompt and the typed bundle, the inputs file for the peer | host code | U12 |
| 4 | The runner starts `tod peer` as the run's child. The peer starts the session's unit, whose command is the wrapper words and then `tod link` | host code | U5, U12 |
| 5 | The link reports its four namespace names. The peer compares them with its own and answers; the link then binds its loopback listener and starts the placed program | host code | U5 |
| 6 | The program posts a request to the link's listener. The link shapes the body; the peer sends it as one provider call; the kernel reserves, stores, forwards once through the model access adapter and settles; the link makes the event stream from the whole answer | the program chooses the request's content; host code decides the model, the limit, the cap and whether it is sent | U6, U7; #241, #242; the adapter's ticket |
| 7 | The program writes its result document and ends its turn. The link frames the end; the peer checks the document; the course of #522 and #523 requests the judgment, or the replay first | the session chooses one act of a closed set and one text; host code decides everything a record depends on | #522, #523 |
| 8 | A replay is one tool call. The adapter records the job; the service's loop calls the adapter's pass, which closes the job with the one result `not started: no command` and returns the result's arrival; the loop appends it under `triage`, and the take-in settles the wait | host code | U1, U3, U13 |
| 9 | The judgment is one confirmed operation to the private sink. `GET /v1/reports` answers the sink's lines and, for each, the operation's time and the sum, at the read, of the task's trace costs | host code | U14 |

A session's only words to the host are the link's frames and its one result document (#517's condition on its invariants). The unit of step 4 is what holds a placed program to that.

### 2.2 The adapter's directory and the two ports (U1)

One crate, `tod-sandbox-unit`, of the layer `adapter`, behind the feature `sandbox-unit` of the package `tod`. One value implements `Sandbox` and `Compute`; the wiring puts one `Arc` of it into both fields of `Ports`. It depends on `tod-core` and on no further crate. It was weighed against the two adapters that start a child today, the reader of referenced values and the child-process runner: neither holds a directory of jobs or starts a unit, and the precedent for two ports in one adapter crate is the host's clock and entropy crate.

**The authority is one directory,** which the wiring names (`var/tod/data/sandbox` under the root). Every answer is read from the directory at the call. The value holds no cache, so two values over one directory agree, also across a restart. No name under `instances/` or `jobs/` is removed or renamed, so a handle and a job id are never issued twice. "Out of reach" means that the directory cannot be read.

```text
instances/<n>/record     the owner as 32 hex digits and `until` in decimal milliseconds, written once
instances/<n>/ended      a mark: the instance was released or passed its limit
jobs/<32 hex of the correlation id>/job      the instance's number and the command's bytes, written once
jobs/<...>/log           the job's log, which `log` reads; nothing of this increment writes it
jobs/<...>/result        one result line (section 2.5), put in place once
jobs/<...>/sent          a mark: the service appended the result's arrival
scratch/                 names in the making; no call lists it
```

- **A name is made whole and then put in place.** An instance's directory, a job's directory and a `result` file are each made under a name in `scratch/`, on the same file system, and put in place by a step that fails where the name stands. The one that lands wins; a loser removes its own scratch name and reads the standing one. What a kill leaves in `scratch/` is emptied by one function of the crate, which the service's start calls under the root's lock ahead of the first call of a value; a value's own open removes no name, and no call reads the directory.
- **Which failure means what.** A step that fails because the name stands answers as the row says (`Duplicate`, the next `n`, the standing line). Every other failure of that step answers `Unavailable`, and the id or the number stays free.
- **One caller of the pass.** `provision`, `release`, `submit`, `log` and `probe` are called by any thread through any value. The pass and `sent` are called by one thread of one process over a directory; on a deployment the root's lock holds that (L4's read).
- **These rules are stated across a kill of the process.** The adapter syncs nothing. Across a loss of the host's unsynced writes, a job can be recorded a second time and a number issued a second time (L21); no program starts either way, and the wait settles once.

| Call | What the adapter does |
|---|---|
| `provision(owner, until)` | makes the instance's directory whole in `scratch/` and puts it in place as `instances/<n>` for the least `n` above every name present; a lost race takes the next `n`. It answers the handle `Instance::new(n)` |
| `held(owner)` | lists the instances whose record names the owner and that hold no `ended` mark, each with its `until`, in handle order. It compares no time. A directory that cannot be read, or one record that does not read in its form, answers `Unavailable`, never a shorter list |
| `release(instance)` | writes the `ended` mark; a handle the directory does not hold answers `Ok(())` |
| `submit(instance, correlation, command)` | judges in the port's order: out of reach, `Unavailable`; a standing `jobs/<id>`, `Duplicate`; an instance that ended or was never issued, `Refused`; a command that is empty or whose byte 0 is not `COMMAND_V1`, `Refused`; else it makes the job's directory whole in `scratch/` and puts it in place as `jobs/<id>`, and that step decides: the one that lands answers `New`, one that fails because the name stands `Duplicate`, one that fails otherwise `Unavailable`. It starts nothing |
| `log(job, from, max)` | reads the job's `log` file by offset, with the port's four answers; an absent file reads as an empty log; a job whose instance ended answers `Refused` |
| `probe(handle)` | `Unknown` where the directory cannot be read; a job is `Live` where its directory stands and its instance is live, else `Gone`; a workspace or a cache is `Live` where its instance is live |
| `recovery(kind)` | `Reattach` for a job, `Rebuild` for a workspace, `Recompute` for a cache: the in-memory adapter's table |

**An instance's number.** The core's `Instance` has one public item, `Instance::new`, and no reader of its number. The adapter finds the number of a handle it is given by comparing the handle with `Instance::new(n)` for the names its directory lists. No file of the core changes.

**Every command of version 1 is accepted.** The port gives an adapter no refusal for a command of version 1, so `submit` accepts every such command, whatever its body, and the pass closes the job (section 2.5).

**The rules that only the in-memory case holds today.** A landed decision says that the rules which the trait alone can set up, and which stand in the in-memory adapter's own conformance case, move into the shared suite with the first real sandbox adapter. This increment does not move them: the adapter's own conformance file asserts each of those rules over its own value (case 6.2), and a decision file of B-PR6a names that decision as the one it amends, with its reason and with what brings the move back (sections 2.18, 2.20). No file of the core's ports and no existing conformance case changes.

**What the directory keeps for a restart** (the two things a landed decision asks of a durable adapter): the accepted ids, so that a submit under one answers `Duplicate` through any value; and every live instance of a task in `held` at each read. Cases 6.1 and 6.3 read both through a second value over one directory.

### 2.3 A replay in this increment: accepted and answered closed (U1, U3)

**The request** is the bytes behind byte 0 of a tool call's command, written by host code of #523 and by no session: the build, one space and the seed's decimal digits. The port gives an adapter no refusal for a command of version 1, so `submit` accepts every such command and records the job.

**No job starts.** The adapter holds no command, reads no byte of a request and starts no program. The adapter's pass ends each recorded job with the one result line `not started: no command` (section 2.5), and the arrival settles the tool call's wait. A session's replay then ends with a standing of unavailable, and its report states no reproduction (#517's typing). The service runs, and the two ports are wired.

**The start of a job's unit waits** (section 2.20): the reader of a request, a deployment's replay command with its checkouts, the job's unit, the read of its end and the job's start check. It comes back as an addition with one of the events that section 2.20 names, a deployment that names a replay command and holds the checkouts a replay needs among them. No name of the service's environment, no word list and no result line of this increment serves a job's start.


**The design that waits: the replay request and the job's command.** No ticket of this specification builds what stands from here to the end of this section. It is the design of the start of a job's unit, kept for the addition that brings it back: a deployment that names a replay command and holds the checkouts a replay needs, or another event that section 2.20 lists.

**The request** is the bytes behind byte 0 of a tool call's command, written by host code of #523 and by no session: the build, one space and the seed's decimal digits. The adapter's reader admits exactly #517's grammar, so one grammar stands on both sides:

- a build is 1 to 256 bytes, the first an ASCII letter or digit, the rest ASCII letters, digits, `.`, `_` and `-`;
- a seed is the decimal form of a `u64` with no sign and no leading zero (`0` itself is a seed);
- nothing stands ahead of the build or behind the seed.

Bodies the reader refuses, each of which is still accepted by `submit` and ends `not started: no request`: the empty body; `abc`; `abc  7`; `abc 7 `; `abc +7`; `abc -1`; `abc 07`; `abc 18446744073709551616`; `../x 7`; `-x 7`; `.x 7`; `a/b 7`; a build of 257 bytes; a body outside UTF-8; `{seed} 7`. The grammar keeps a run's bytes from naming a path outside the checkouts or a further argument: a build is one path component and one part of one word.

**The command** is the deployment's, never a run's. The configuration gives one argument vector (`TOD_REPLAY`, split at single spaces, the first word an absolute path), a list of environment pairs (`TOD_REPLAY_ENV`) and a directory of checkouts outside `var` (`TOD_CHECKOUTS`). The adapter replaces the marks `{build}`, `{seed}` and `{checkout}` inside each configured word with the build's text, the seed in decimal and the path `<checkouts>/<build>`, and starts the program by its absolute path with those words as its arguments and those pairs as its whole environment, in the checkout as its working directory. No shell reads any of it. The adapter checks that the checkout's directory exists and makes nothing; a build of 256 bytes names no directory on a file system that bounds a name at 255 bytes and ends as every build with no checkout does.

With `TOD_REPLAY` absent the adapter is wired with no command, and no job starts: each ends `not started` with the first reason of step 2 that holds (section 2.5), `no command` at the latest. The default is closed, and the service still runs: a session's replay then ends with a standing of unavailable, and its report states no reproduction (#517's typing).

### 2.4 The word list of the session's unit and the four controls (U5)

**One function builds the list.** The adapter crate holds one public function from a typed description of a unit (its name, its command's words and pairs, its limits, the paths it may see) to the argument vector of the manager's client. Every word is a literal of that function or a word of the configuration. The package `tod` calls it for the session's unit and holds no second list. B-PR6c builds the function with this first caller.

**The client** is started at a constant absolute path with a cleared environment that holds the user's runtime directory alone. The list opens with the client's own words (user manager, quiet, the unit's name), then one property a word pair, then `--`, `/usr/bin/env -i`, the unit's pairs, the configured wrapper words and the command's words. The wrapper words (`TOD_UNIT_WRAP`) give the command a process namespace of its own; the settings hold them or no unit starts.

| Control (KTD17) | What a process inside must not do | The properties that answer it, as handed over |
|---|---|---|
| 1 | signal a process outside | the wrapper words (a nested user and process namespace whose first process ends its children with it); `ProtectControlGroups=yes` |
| 2 | reach another session's port, the host's metadata endpoint or any address | `PrivateNetwork=yes`, which holds only together with `PrivateUsers=yes`; the unit keeps a loopback interface of its own |
| 3 | read the data directory or another task's session directory | `ProtectSystem=strict`; `InaccessiblePaths=` for `var/tod/data`; an empty read-only cover over `var/tod/agent`, inside which stand the one session directory, bound read-only, and the capped place, so that no other task's directory and no inputs file is seen; `TemporaryFileSystem=/run:ro`, so no socket of the host stands in the unit |
| 4 | write past its capped place | one `TemporaryFileSystem=<place>:size=<n>` as the one writable path; read-only covers over `/tmp`, `/var/tmp`, `/dev/shm` and `/dev/mqueue` |

The list also holds `NoNewPrivileges=yes`, `RuntimeMaxSec=`, `MemoryMax=` and `TasksMax=`. The session's unit:

| | The session's unit |
|---|---|
| Name | `tod-session-<32 hex of the task's id>` |
| Started by | `tod peer`, which holds the unit's two pipes for the session's length |
| Client's words | wait for the unit's end and hand the caller's two pipes to the unit; a word of the list has the manager drop the unit at its end, whether or not the client lives |
| Home | an empty cover (`ProtectHome=tmpfs`) |
| Writable place | the capped place, which is the program's working place and holds its home and its own directories through the configured pairs |
| Read-only binds | the session directory; the program's install; Tod's binary |
| Output | the unit's standard error is the null device |
| Runs for at most | the run's deadline |
| Command | the wrapper words, then `tod link` with the session's words (section 2.13) |

**The properties are handed over, and the controls are what binds.** The properties of controls 1 (the control group files), 3 and 4 (the covers) were not probed on any host when the plan was written; the wrapper words, the capped place together with a private user namespace, and the pipes were probed on an image of the deployment's family. The invariants DV1 to DV4 are the four controls. Where a host-run line of B-PR10 shows a control met by another property of the manager, the word list changes with a decision file and the control's line is read again.

**For tests.** A case holds the function's whole argument vector equal to a literal (case 6.15), and the peer's loop runs over a scripted hosting, as #513's cases do. No case starts a unit, sleeps or reads a clock, and no case needs a service manager. The names of the caller's own namespaces are read through a function that a case replaces by a value, as the service's set-up reads its host facts.

**Working figures, each a named constant with no measurement behind it,** replaced by the readings of B-PR10's host run: a session's unit takes 4 GiB of memory, 256 tasks and a capped place of 1 GiB.

**A cancel is a stated limit.** The port holds no method that stops one job, and no verb calls `release`. A cancelled task's job is closed at the next pass, and its late result ends `Handled` with no wait changed (EX-S15).

**The design that waits: the job's unit and the manager's seam.** No ticket of this specification builds what stands from here to the end of this section. It comes back with a deployment that names a replay command and holds the checkouts a replay needs, or with another event that section 2.20 lists. In the waiting design the one function builds the lists of both kinds of unit, which differ in what the unit is for:

| | The job's unit | The session's unit |
|---|---|---|
| Name | `tod-job-<32 hex of the job's id>` | `tod-session-<32 hex of the task's id>` |
| Started by | the adapter's pass, and left to run | `tod peer`, which holds the unit's two pipes for the session's length |
| Client's words | start and return; the unit stays loaded behind its end until it is read | wait for the unit's end and hand the caller's two pipes to the unit; a word of the list has the manager drop the unit at its end, whether or not the client lives |
| Home | hidden (`ProtectHome=yes`) | an empty cover (`ProtectHome=tmpfs`) |
| Writable place | a capped place of the same form, which leaves with the unit; the checkout is read-only | the capped place, which is the program's working place and holds its home and its own directories through the configured pairs |
| Read-only binds | none; the working directory is the checkout | the session directory; the program's install; Tod's binary |
| Output | the null device. No unit writes a job's `log` file in this increment, so nothing that a job prints reaches the data directory; `log` reads what stands in the file, which is nothing for a job of the service | the unit's standard error is the null device |
| Runs for at most | the lesser of the job limit and the time left to the instance's `until` at the pass that starts it. The manager counts from the unit's start, so a job ends no later than its wait's deadline and the time from that pass's `now` to the start, also while the service is down | the run's deadline |
| Command | the wrapper words, then the replay command of section 2.3 | the wrapper words, then `tod link` with the session's words (section 2.13) |

**The seam for tests.** The crate's calls to the manager stand behind one small trait of the crate: start a unit from a word list; run a unit to its end and return its output (the check of section 2.6); read a unit's state; let a unit go. Production gives the client programs, each call ended at the bound of section 2.5 and then read as a call that failed; a case gives a scripted value. No case starts a process, sleeps or reads a clock, and no case needs a service manager. The names of the caller's own namespaces are read through a function that a case replaces by a value, as the service's set-up reads its host facts.

**A unit's state, as the adapter reads it.** Not found; active; ended with a result of one of `success`, `exit-code` (with the main process's status), `signal` or `core-dump` (with the signal's number), `timeout`, `oom-kill`, or any other word. A second start under a loaded name fails at the client, and the manager out of reach fails every call: both are read as "the call failed", never as an ended unit.

**Working figures, each a named constant with no measurement behind it,** replaced by the readings of B-PR10's host run: a job runs at most 600 s, with 4 GiB of memory, 256 tasks and a capped place of 1 GiB; a session's unit takes the same memory and task limits and a capped place of 1 GiB.

**A cancel is a stated limit.** The port holds no method that stops one job, and no verb calls `release`. A cancelled task's job runs to its end or to its limit, and its late result ends `Handled` with no wait changed (EX-S15).

### 2.5 The pass, the closed result and the arrival (U3)

`submit` records a job and starts nothing. One function of the adapter, the pass, ends instances and closes jobs, on the one thread that steps the worker:

```text
sweep(now)  -> the arrivals of the results not yet sent, or the port's error
sent(job)   -> marks that the service appended the job's arrival; refused for a job with no result
```

This text calls one call of `sweep` the adapter's pass. The function has a name of its own because a landed case counts, by text, the call sites of the worker's `pass` under the package's sources and admits one.

The service's loop calls it with the record store's time at the head of each of its passes, appends each arrival under `triage`, calls `sent`, and then steps the worker (section 2.14). The pass reads and writes the adapter's directory and calls nothing else. It answers the port's error only where the directory cannot be read or written. It makes three steps:

1. **End instances.** Each instance whose `until` is at or before `now` takes the `ended` mark. The kernel refuses a task's next tool call while `held` lists an instance past its limit (EX-S9), so this step stands ahead of the worker's step. The adapter's clock is the time it is handed, the record store's: the same clock that times out a tool wait.
2. **Close jobs.** Each job with no result gets the result `not started: no command`.
3. **Hand over.** For each result with no `sent` mark, the pass returns the arrival.

**One result a job.** `result` is made whole in `scratch/` and put in place by the step that fails where the name stands (section 2.2), so a second writer reads the first line and no part of a line ever stands. `sent` writes its mark only where `result` stands.

**The result line** is ASCII, one line with no line end, at most 64 bytes. This increment writes one line, `not started: no command`. #517's host code types a result only as the exact bytes `exited ` and a number from 0 to 255, and bounds its read at 16 bytes; every other line reads there as a standing of unavailable. The result reaches host code only as the payload of the completion's event.

**The arrival** has the form of the in-memory adapter's `finish`: the delivery key is the 32 lowercase hexadecimal digits of the job's id, the kind `tool-result`, the payload the result line and the correlation id the job's id. A case holds it equal to what an in-memory sandbox that accepted the same id on a live instance returns from `finish(job, line)`, so the two writers of that form cannot drift.

**Once, across a kill.** A kill behind the spool's append and ahead of `sent` gives a second append of one key at the next start, which the kernel's intake drops (EX-S12). The wait is settled by the first (EX-S11). This holds while the event row of the job's delivery key stands; no code of this increment removes an event row.

**A sender's key and a result's key share one source.** The door stores a `dst` envelope's `id` as its delivery key under `triage`, where a result's key also stands. A `dst` delivery under the 32 digits of a job's id, posted ahead of that job's result, would make the intake drop the result; the wait would then time out. A job's id holds 80 random bits minted inside the tool call and leaves the host only in the report that follows its result. This is stated as limit L8 and is not closed by a form.


**The design that waits: the pass that starts jobs, and the result line's set.** No ticket of this specification builds what stands from here to the end of this section. It comes back with a deployment that names a replay command and holds the checkouts a replay needs, or with another event that section 2.20 lists. It is section 2.5 as it reads with the start of a job's unit: the pass with its four steps over the manager, the let-go, the bounds of a manager call, the one start a job and the closed set of result lines. Where it names a limit by "L14", "L20", "L22" or "L24", it means the waiting limits of section 2.19.

`submit` records a job and starts nothing. One function of the adapter, the pass, does everything that reaches the manager, on the one thread that steps the worker:

```text
sweep(now, start) -> the arrivals of the results not yet sent, or the port's error
sent(job)         -> marks that the service appended the job's arrival; refused for a job with no result
```

This text calls one call of `sweep` the adapter's pass. The function has a name of its own because a landed case counts, by text, the call sites of the worker's `pass` under the package's sources and admits one.

The service's loop calls it with the record store's time at the head of each of its passes, appends each arrival under `triage`, calls `sent`, and then steps the worker (section 2.14). With `start` false (the store's pause) step 2 waits whole. The pass answers the port's error only where the directory cannot be read or written; a manager call that fails is a row of steps 2 to 4. The pass makes four steps:

1. **End instances.** Each instance whose `until` is at or before `now` takes the `ended` mark. The kernel refuses a task's next tool call while `held` lists an instance past its limit (EX-S9), so this step stands ahead of the worker's step. The adapter's clock is the time it is handed, the record store's: the same clock that times out a tool wait.
2. **Start jobs.** For each job with no `started` mark and no result, in the order of their ids: where its instance ended, the result `not started: instance ended`; where the start check of section 2.6 closed the sandbox, `not started: sandbox closed`; where the request does not read, `not started: no request`; with no configured command, `not started: no command`; with no checkout directory, `not started: no checkout`. Else the pass writes the `started` mark and then calls the client; no client call follows a mark that was not written. A client call that fails gives `not started: set-up`; where the manager took the unit all the same, step 4's let-go stops it. Where more than one reason holds, the first in this order is the line.
3. **Read ended units.** For each job with the mark and no result, the pass reads the unit's state and puts the result in place once the unit ended. A job with the mark whose unit the manager does not hold reads as `lost`. A state read that fails writes no result, and the job is read again at a later pass.
4. **Hand over.** For each result with no `sent` mark, the pass returns the arrival. Where the job holds the `started` mark, it first lets the unit go, and a job with no mark gets no manager call.

**Letting a unit go** stops the unit where it runs and drops it from the manager; a unit that the manager does not hold is let go. Where the let-go fails, the job's arrival is left out of this pass's answer and the next pass tries again, so no unit of a job stands loaded behind its `sent` mark, but for the window below.

**A pass holds the loop for a bounded time.** Each manager call is ended at a named bound (1,000 ms, a working figure) and then reads as a call that failed. A pass makes at most three manager calls, the check's unit among them; the jobs it did not reach wait for the next pass, in the order of their ids. So the adapter's pass adds at most 3,000 ms to one pass of the loop (section 2.12).

**At most one start a job.** The `started` mark is written ahead of the client's call. A kill between the mark and the call leaves a job that reads `lost`; it is never started again, and its replay ends with no reproduction. One job for each tool call is the kernel's (EX-S1, EX-S2, EX-S16); one start for each job is the mark's. A kill of the service inside the client's call can leave a unit that starts behind the `lost` result: it runs inside the job's controls to its run limit and stays loaded until the manager is restarted (L22).

**One result a job.** `result` is made whole in `scratch/` and put in place by the step that fails where the name stands (section 2.2), so a second writer reads the first line and no part of a line ever stands. A line of step 3, or `not started: set-up`, stands only beside the `started` mark, and each other reason of step 2 only beside no mark. `sent` writes its mark only where `result` stands.

**The result line** is ASCII, one line with no line end, at most 64 bytes, from a closed set. It holds no byte of the job's output.

| Line | When |
|---|---|
| `exited <n>`, `n` from 0 to 124 or from 128 to 199, with no leading zero | the unit's main process ended by itself with that status |
| `signal <n>` | a signal ended it, with or without a core file |
| `timed out` | the unit's run limit ended it |
| `out of memory` | the memory limit ended it |
| `lost` | the job was started and its end cannot be read: the manager holds no unit of its name, or the unit ended with a result word outside this table |
| `not started: <reason>`, the reason one of `no request`, `no command`, `no checkout`, `instance ended`, `sandbox closed`, `set-up` | step 2; `set-up` also where the unit ended with a status of 125, 126 or 127 or of 200 or above, which are the statuses by which `env` and the manager say that the next word did not run |

A replay that itself ends with one of those statuses loses its reproduction, which is the safe direction. A wrapper that fails behind the check with another status still reads `exited <n>` (L20).

#517's host code types a result only as the exact bytes `exited ` and a number from 0 to 255, and bounds its read at 16 bytes; every other line of the set reads there as a standing of unavailable. The result reaches host code only as the payload of the completion's event.

**The arrival** has the form of the in-memory adapter's `finish`: the delivery key is the 32 lowercase hexadecimal digits of the job's id, the kind `tool-result`, the payload the result line and the correlation id the job's id. A case holds it equal to what an in-memory sandbox that accepted the same id on a live instance returns from `finish(job, line)`, so the two writers of that form cannot drift.

**Once, across a kill.** A kill behind the spool's append and ahead of `sent` gives a second append of one key at the next start, which the kernel's intake drops (EX-S12). The wait is settled by the first (EX-S11). This holds while the event row of the job's delivery key stands; no code of this increment removes an event row.

**A sender's key and a result's key share one source.** The door stores a `dst` envelope's `id` as its delivery key under `triage`, where a result's key also stands. A `dst` delivery under the 32 digits of a job's id, posted ahead of that job's result, would make the intake drop the result; the wait would then time out, and the report would state no reproduction. A job's id holds 80 random bits minted inside the tool call and leaves the host only in the report that follows its result. This is stated as limit L8 and is not closed by a form.

### 2.6 The start check and the frames between link and peer (U5)

A property that the manager accepts can be without effect: a private network asked without a private user namespace left a unit in its starter's namespaces on the image the plan's probes ran on. So a session's unit runs no program on the manager's word alone.

**What a name is, on both sides.** The four names are the user, mount, network and process namespaces, in that order, each a line in the form the system gives for the link under `/proc/self/ns`, a kind's word and a number in brackets. A name that did not read, an empty line, a line in another form, a kind out of its place and a fifth line are each "another form": no session. The same holds where the peer's read of its own names fails. Text that differs is not enough: the peer first holds both sets to that form.

**What the compare shows.** A unit that the manager left in its own namespaces differs from its caller only where the caller stands in the manager's. So the check rests on a fact of the deployment: the service's process stands in the four namespaces of the user's manager (HA8), which DH-6 reads.

**The check.** The link stands inside the unit, so it reports and the peer judges:

1. On a live launch the link's first act is one `names` frame: the names of its own user, mount, network and process namespaces, one a line, in that order. It binds no listener and starts no program yet.
2. The peer reads that frame ahead of every other, compares the four with its own and, where all four differ, writes one answer frame of 0 bytes. Where one is equal, where a name is in another form, where the first frame is another, or where the unit did not start, the peer ends the child and exits with no step and the word `unit` (section 2.9).
3. Behind that answer the link binds its listener, starts the program and goes on as #509 states.

**The listener's port in a unit.** The placed program takes its provider's address from its system configuration, which a deployment writes once and which must carry the whole provider entry (section 2.13). So in a live launch the link binds the loopback port that one of its words names, and the peer's unit hosting passes a named constant of the package. Each unit holds a loopback of its own, so the same port stands in every unit and meets no other listener. With no such word (the scripted sessions of #512's cases) the system chooses the port, as #509 states, and `{port}` in a word or a pair is replaced by the bound port either way. B-PR6c's decision file narrows #509's sentence on the bind to a link with no port word.

Under #509's test variable, which holds for the value `1` alone, the link writes no `names` frame and the peer expects none, so every case of #512 and #513 under the variable keeps its bytes. With any other value or none, the launch is live: `tod peer` hosts a session only through a unit, and where its words hold no unit settings it writes #509's fixed line and hosts nothing, as today. The link's half of #509's refusal ends here: a live link reports its names and waits, where the draft of #512 writes a fixed line and exits, and B-PR6c's decision file names the two cases of that draft which change.

**The frames,** one table of all four kinds. A frame is one kind byte and four length bytes, least significant first, ahead of the body; the frames are private to the package and carry no version.

| Direction | Kind | Byte | Body | Length, bytes | Built by |
|---|---|---|---|---|---|
| link to peer | call | 1 | the shaped request body (section 2.7) | 1 to `BODY_MAX` | #512; U6 changes what the body holds |
| link to peer | end | 2 | one byte for the turn's end, then the document or none | 1 to `DOCUMENT_MAX` + 1 | #512 |
| peer to link | answer | 3 | the provider's answer body; 0 bytes behind a `names` frame | 0 to `BODY_MAX` | #512; U5 adds the second use |
| link to peer | names | 4 | four lines, each the text the system gives for one namespace of the link | 1 to `NAMES_MAX`, 256 | U5 |

The link takes an answer frame only while a call or its `names` frame is outstanding, as #509 states for a call. A `names` frame behind an admitted one, or behind any other frame of an admitted session, ends the session with no step under the word `frame`; a first frame that is no `names` frame in its form and its bound ends it under the word `unit`.

**What the namespace decides for the listener's caller.** #509 left its listener with no caller check under the test variable and named the check that is owed: the session unit's network namespace (its open question OQ-C5). In a unit whose network namespace differs from the host's and from every other unit's, a connection to the link's loopback listener can come only from a process of that unit. B-PR6c records, in a decision file, that this namespace is the caller's authentication of that listener in the security policy's sense (`anonymous-refused`, `gate-fail-closed`), with the peer's compare as what fails closed; the decision is ruled as built ahead of the ticket's ready step, and no session of a real program starts ahead of it.

**The design that waits: the job's start check.** No ticket of this specification builds it. It comes back with the start of a job's unit (section 2.20).

**The job's check.** The pass runs one unit with the job's properties, but for its output, which the client returns, and with the wrapper words; its command prints the names of its user, mount, network and process namespaces, and the pass compares them with the adapter's own four. It runs once a process, at the first pass that holds a job with no mark and no result on a live instance, ahead of that job's other judgments. Where any of the four is equal, where the check's unit does not start or prints another form, or where the settings hold no wrapper words, the sandbox is closed for the life of the process: the pass starts no job and every such job ends `not started: sandbox closed`. A closed sandbox is read from each job's `result` file and from the reports, which state no reproduction; a restart of the service makes the check again (L24).

### 2.7 The body's shaping (U6)

The placed program names a model, an output limit and a wish for a stream in each request. The model access adapter refuses, unsent, a body that names another model than the policy's, an output limit above the policy's or absent, or a stream. So the link shapes each body inside the unit, and the adapter's check stays the guard.

**How the link learns the model and the limit.** The launch writes both into the link's words from the one policy value that the worker holds. That is a second copy of one value; where the two differ, the adapter refuses every call and the sessions end with no result under the word `call-invalid` (section 2.9). With neither word (the scripted sessions of #512's and #513's cases) the link shapes nothing and answers as #509 states, so those cases keep their bytes. One word without the other is refused with the link's usage line.

**The shaping,** over a body that passed #509's checks of the head and the length:

| The body | What the link does |
|---|---|
| is not one JSON object in UTF-8, or holds a member `model`, `max_tokens` or `stream` twice at its top level | answers 400 with #509's constant document and frames nothing |
| holds one of those keys written with an escape (`"mod\u0065l"`) | the key is that member: the link compares each key as a JSON reader decodes it |
| holds `"stream": true` | removes the member and remembers, for this request alone, that the answer goes out as a stream (section 2.8) |
| holds `stream` with another value, or no `stream` | removes the member where it stands; the answer goes out whole, as #509 states |
| names any `model`, or none | sets `model` to the policy's model |
| holds `max_tokens` as a JSON integer from 1 to the policy's limit | keeps it |
| holds any other `max_tokens` (0, a negative number, `1.0`, `1e2`, a number past 64 bits, a greater integer, a text), or none | sets `max_tokens` to the policy's limit |
| every other member | keeps its bytes and its place |

The shaped body is what the call frame carries, what the kernel stores by parts and what the adapter sends. The link reads no other member and judges no content: what a body may ask of the provider beyond these three members is the adapter's check. A shaped body over `BODY_MAX` reads 413 as an unshaped one does.

**What this increment rests on at the adapter.** The link stands inside the unit, and every frame that arrives from it is the program's word (#509), so the shaping guards a program that goes through the listener and nothing else. The guard for every body, shaped or not, is the model access adapter's, by rows of that adapter's ticket, which B-PR9b uses:

- a body that asks the model service to run a tool of its own, to fetch from an address or to read what is stored under the host's account is answered `Invalid` with nothing sent, so a session's one link out reaches a model's answer and nothing that the model service would do for it from outside the unit;
- a body that holds a member twice is refused unsent, and an answer's cost never stands above the quote of its hold.

DH-16 reads both once on the deployment.

### 2.8 The stream from a whole answer (U7)

The forced model path returns one whole answer a call. For a request that asked a stream, the link makes the provider's event stream from that answer and writes it as one body of a stated length: `HTTP/1.1 200 OK`, `Content-Length` of the whole stream, `Content-Type: text/event-stream`, `Connection: close`. Each event is a line `event: <name>`, a line `data: <object>` and an empty line. The event form is the provider's public one for streamed messages; the placed program was seen to take a stream of this form made from a whole answer, and was seen not to take a whole answer.

| # | Event | Its data |
|---|---|---|
| 1 | `message_start` | `{"type":"message_start","message":M}`, where `M` is the answer with `content` as `[]`, `stop_reason` and `stop_sequence` as `null`, and `usage` as answered but for `output_tokens`, which is 1 |
| 2 | for each block of the answer's `content`, in order, at its index `i`: `content_block_start` | for a `text` block, the block with `text` as `""`; for a `tool_use` block, the block with `input` as `{}`; for a block of any other type, the block whole |
| 3 | `content_block_delta`, one for a `text` or a `tool_use` block and none for another | `{"type":"text_delta","text":<the block's text>}`, or `{"type":"input_json_delta","partial_json":<the block's input as JSON text>}`, under `index` `i` |
| 4 | `content_block_stop` | `{"type":"content_block_stop","index":i}` |
| 5 | `message_delta` | `{"type":"message_delta","delta":{"stop_reason":<answered>,"stop_sequence":<answered>},"usage":{"output_tokens":<answered>}}` |
| 6 | `message_stop` | `{"type":"message_stop"}` |

- **An answer that does not read as a message** (no JSON object, no list `content`, a block that is no object with a text `type`) goes out whole in #509's form. The link refuses nothing here: the kernel stored and charged the answer, and the program reads what the provider said.
- **Nothing of the answer is dropped or added.** Joining each block's start and delta in order gives the answer's `content`; the two parts of `usage` and the `message_delta` give the rest. Case 7.4 holds it by a reader that rebuilds the answer from the stream.
- **A stream passed through piece by piece is not built.** The port returns one answer a call. What brings it back is a reading that the placed program waits past its own timeouts for a whole answer; the provider entry of the program's configuration sets both of its timeouts above the time that its requests in flight can take (section 2.16).
- **One request at a time.** The link frames one call and waits for its answer (#509). The placed program was seen to send two requests at the start of a first prompt, so the second waits for the first one's answer, and a first prompt takes two of a session's 32 calls.
- **A host refusal still writes nothing.** #509's rule stands: behind a refused call the program's connection closes with no answer and the session ends.

`serde_json` is the one crate the shaping and the maker use; the package already depends on it for the endpoints' reader. A top-level member list that keeps each value's bytes was weighed against that crate's ordered map behind a feature, which would add a dependency; the member list is about thirty lines.

### 2.9 What a session with no result leaves (U8)

An ending with no step leaves no record of its cause: the landed runner starts a run's child with its standard error at the null device, and the fixed lines that #513's draft has the peer write go there. The peer holds the cause, since the turn's end reaches it in the end frame and every other ending is a row of its own loop. So:

- **The peer writes one line** to its standard error at each exit of its own with no step behind a session it hosted or tried to host: `tod peer: task <32 hex of the task's id> ended with no result: <word>`. #513's draft writes no line for such an ending, and its case that reads an empty error stream where the peer's input ends in place of the step's reply reads this line with the word `host` from B-PR7 on; that case stands in the package's test target `start`, outside every judged prefix, as each case of #512's and #513's drafts that reads a fixed line does. The loop returns the ending with its word, and the entry of the word `peer` writes the line, as that draft's entry writes its fixed lines: the loop writes to no stream, so a case that calls it in its own process reads the returned ending. A peer that hosts nothing (words out of their form, a live launch with no unit settings, a build with no runner) writes #509's fixed line as today and no line of this set.
- **The word is one of a closed set.** The line holds the task's id from the wake context and that word, and no byte that a program, a bundle or a provider wrote. A failure of the peer's own process (a panic of its code) writes what the language's runtime writes, which holds no such byte either where the peer's code formats none into it; no case plants a canary there.

| Word | The ending |
|---|---|
| `failed`, `max_tokens`, `max_turn_requests`, `refusal`, `cancelled` | the end frame's turn end, where it is not `end_turn` |
| `document` | the turn ended `end_turn` and the result document did not pass the check |
| `frame` | a frame out of its form, its bound or its order, or bytes behind an end frame; a live launch's first frame is `unit`'s |
| `link` | the link ended with no end frame |
| `call-busy`, `call-invalid`, `call-denied`, `call-quiet`, `call-unknown`, `call-wrong-task`, `call-too-large`, `call-recover` | a refused provider call, one word for each tag of the refusal; `call-recover` covers every recovery that a provider's fault names |
| `cut` | the call cap of #523 |
| `unit` | the unit did not start; the first frame of a live launch was no `names` frame in its form; or a name was equal (section 2.6) |
| `host` | the peer's own input ended, or a request to the host failed |

- **The road to a reader.** The child-process runner starts a run's child with its standard error at the null device. B-PR9b gives the runner's launch one setting by which the child's standard error is the service's own, and the service's launch sets it; the peer starts the unit's client, and the link starts the program, with the null device as before. So the service's error stream gains this line and the peer's other fixed lines; it gains nothing of a link or of a program.
- **Stated limit (L7).** The program's error stream and its updates are kept nowhere. A failing session is read from this line, from the restart bound's alert and from the trace, which holds each request body and each answer of the session's calls. No private frame carries more. A run that the worker ends at its deadline, at its turn cap or at a stop ends the peer by signal, and that peer writes no line: such an ending is read from the trace, and DH-20 counts them. This narrows the reading that every session with no result leaves a line to the endings of the peer's own; section 2.20 names what brings a line of the service back. Thirty-two calls at the deadline of one call pass the run's deadline, so a slow session can end this way.

### 2.10 The measurement of consecutive bodies (U9)

The kernel stores a provider request's body as parts of 8,192 bytes, a working figure that a landed decision replaces "on a measurement": the bytes of consecutive request bodies of the placed program, as they are handed to the port behind the link's shaping, and the length of the prefix they share. B-PR7 takes that measurement as test code:

- one function of the test support reads the bodies that one session handed to the port, in order, and gives for each consecutive pair the two lengths and the length of the shared prefix, in bytes;
- case 7.7 runs one loopback session (the scripted program of #512's cases, the link with the policy's two words, the peer, the worker and the model stand-in with scripted answers) and prints the figure in the form of the package's measured lines;
- the pull request states the figure for the scripted program;
- the figure for the placed program is read on B-PR10's deployment, from the request bodies that the trace holds for one shadow session, by the same rule (DH-20). No repository case starts the placed program.

The figure decides nothing in this increment. The ruling on what the trace keeps of a request beyond a shared leading part (OQ-B4) is made on the placed program's figure, with a new decision file that keeps or replaces 8,192, and B-PR10's merge stands behind that ruling, where the plan has the ruling ahead of B-PR10.

### 2.11 The two sources, the two scopes and the root (U10)

All of this section is of a configured service. A service with no agent configuration keeps the one source `intake`, its one scope and today's registration check, and every landed sentence of #209 holds for it; that mode is for the repository's cases and for a service that runs no agent. The plan has every start make two sources; the two modes are this text's decision (DD11), taken so that no landed case of the service changes.

**The mode is said by the health document.** Its member `sources` lists `triage` and `intake` on a configured service and `intake` alone on the other, in the file's landed form, so no member and no line is added. The deployment's check of each region reads it (DH-1): a deployed unit that runs the fixed peer because a name was lost lists `intake` alone and fails that line, whatever its `status` reads.

| | The triage source | The held source |
|---|---|---|
| Source id | `triage` | `intake`, as today |
| What the door appends under it | a `dst` envelope that types as a bundle (with its finding as the one subject) or as an empty delivery; a job's result (section 2.5) | every other body the door accepts |
| Scope | a root scope made for it: reads its own compartment, publishes to the private sink's id alone, capped at the configured cap | today's scope: reads its own compartment, publishes to nothing, capped at 0 |
| Compartment | the triage scope's own | today's |
| Who lists it | the service's one worker | no worker |
| Who takes it in | the worker's take-in | the service's step, once a pass beside the worker's step, through the kernel's public verb `intake` with the loop's page, which stores each arrival as an event, commits the cursor and binds none. It costs one commit and one acknowledgment a pass, and the same arithmetic as the worker's holds its cursor under the stale bound (section 2.12). The take-in is needed: the spool is one file with a size budget, and only an acknowledgment deletes the deliveries it covers, so held arrivals that nothing takes in would fill the file, and `append` would then refuse the triage source's bundles too |
| What becomes of an event | a task, a run, one judgment | it stands `Pending` with no task; no code of this increment reads it |

- **The door calls the route.** On a configured service the handler hands each body to `route` of #521 and appends the routed arrival under the route's source. A body for which the route gives none reads 400, and that set equals the set the door's own reader refuses today, row by row (case 9.1).
- **No adapter crate of the failure-bundle port is built.** The plan names one that reads the stored envelope by its delivery key. No caller reads a bundle through the port's trait: #517's read (a) decodes the blob of the event row it holds. What brings the crate back is a second road by which bundles reach the service, or a caller that reads one through the trait.
- **At a first start** the set-up registers both scopes and both cursors inside the build, each expected absent, with the stale bound of today's cursor.
- **On a root that an earlier start built** with the one source, the first configured start adds the triage scope and its cursor in one commit, each expected absent, ahead of the registration's check. It changes no stored row of the root, so a later form of the root's making finds the same rows. A commit that is refused or fails ends the start `unhealthy` with `stores`, and the next start reads the root again: both rows stand or neither.
- **The registration's check** of a configured start admits exactly two cursors, `intake` and `triage`; an `intake` scope with an empty publish set; and a triage scope whose publish set is exactly the private sink's id, whose read set is its own compartment and whose cap equals the configured cap. Any other registration ends the start `unhealthy` with `stores`, as today, and a cap that differs also writes one line that names `TOD_SPEND_CAP`. A start with no agent configuration on a root that holds the triage source is refused by today's check, which admits one cursor; a build from before B-PR9b meets the same refusal (L19).
- **The health document** lists both sources under `sources`, `triage` first, each with today's members. The loop raises alerts for `triage` alone: the held source's pending events stand by design, and its figures are no alarm. Where a sent bundle went is read from the two `accepted` figures; the figure of `triage` counts each appended job result as well.
- **Stated limits.** A `dst` body that types as neither is held and gets no line (L10). The held source grows by one event for each accepted body of another feed, and nothing drains it (L11).

### 2.12 The agent's configuration, the policy, the cap and the deadline (U11)

The `serve` arm of `main`, which #223 builds, reads the agent's values from the environment beside its three references and hands them to the entry as one value; a case hands its own. Each name read is a row of the landed closed list of the binary's environment reads. They are public configuration: a value is a path, a word, a number or a model's reference and never a credential.

| Name | Form | Needed |
|---|---|---|
| `TOD_AGENT` | the placed program's words, split at single spaces; the first an absolute path; a word may hold `{port}` | yes |
| `TOD_AGENT_ENV` | the program's pairs as `NAME=value`, split at single spaces; a value may hold `{port}` | no |
| `TOD_UNIT_WRAP` | the wrapper words of section 2.4; the first an absolute path | yes |
| `TOD_MODEL` | the reference of the policy's model | yes |
| `TOD_SPEND_CAP` | the triage scope's cap in billionths of a dollar, a decimal `u64` of 1 or more | yes |
| the values the model access adapter's ticket names for its regions and their budgets | as that ticket states them | as that ticket states; read at the same place and handed over unchanged |

**Whole or absent.** With none of these names set, the service is not configured. With any of them set, each needed one stands in its form, or the start ends at status 1 with one line on standard error that names the key. The first four rows are judged ahead of the first health write and touch no path; the last is judged at the registration's check:

| The start | Its line names |
|---|---|
| a needed name absent beside a set one | the absent name |
| a value out of its form | its name |
| a cap of 0 | `TOD_SPEND_CAP` |
| a build without the feature `agent` | the feature; this row is one case of a default-feature target |
| a root whose stored cap differs (section 2.11) | `TOD_SPEND_CAP`, with `unhealthy` and `stores` |

- **One construction site.** One function of the service makes the runner, the worker's policy and the ports from that one value: a configured service gets the child-process runner, built through the package's one constructor `descriptors::child_runner`, whose refusal of an open descriptor ends the start; `Worker::with_provider(policy, wait budget)`; the model access adapter; and, from B-PR9c on, the sandbox adapter in both of its ports. An unconfigured one gets the fixed peer, no policy and the stand-ins. So no start pairs a runner that sends provider requests with a worker that holds no policy, and none pairs a policy with a cap of 0. The wired value's members say which of the two was made, and case 9.5 reads them.
- **The policy** is `ProviderPolicy::new(model, instructions, max_output)`: the model is the configuration's, and the output limit is a named constant of the service beside the deadline, 2,000 tokens. The type's rule is that the instruction version names the policy as a whole, so the version is made from the goal file compiled into the binary and the output limit: a later build that moves the constant shows as another version. The model and the limit also go into the link's words (section 2.7). No key carries the limit (section 2.20).
- **The wait budget is zero,** a named constant: a call asked while a wait of the run stands open reads `Quiet` with nothing sent (#239). The triage course asks no provider call behind its replay: it parks.
- **The call cap** stays #523's constant of 32. #517 hands the wiring ticket the cap as a setting; no key and no member carries it here (section 2.20).
- **The deadline of one provider call is a named constant of the service, 45,000 ms,** handed to the model access adapter as the value it is given. It is a working figure with no measurement behind it, and it is the service's own: no line of the service names the kernel's bound on one call's time in code.
  - **What it admits.** At a working rate of 50 output tokens a second and 5,000 ms to an answer's head, a whole answer of 2,000 tokens takes 45,000 ms. So the policy's output limit is 2,000 tokens, a second constant tied to the deadline by that arithmetic. The limit guards at the assumed rate alone: at 40 tokens a second 2,000 tokens take 55,000 ms. A program that asks more is shaped down to the limit (section 2.7) and reads the stop reason of a cut answer.
  - **What one pass holds.** A pass of a held run takes in, relays one request and, where that request ends the run, ends the run's child. So the longest pass of the worker holds one call and one end of a child: 45,000 ms and the 10,000 ms within which a port call of the child-process runner that ends a run returns. Ahead of it, from B-PR9c on, stands the adapter's pass, which reads and writes its own directory and calls nothing (section 2.5). The sum, 55,000 ms, stands 5,000 ms under the source's stale bound of 60,000 ms, which is left for the pass's own commits and appends. A second call of the same session stands in a second pass, behind a take-in. So no pass with one call at its deadline crosses the stale bound, no alert is silenced, and one compile-time assertion holds the sum under the stale bound. One exception is true and stays an alert: where the lease's renewal at a pass's head answered `Contended` or `Unavailable`, the worker relays the next request with no take-in, so two calls can pass with none, and a stale alert of `triage` then says what happened. One worker a store and a store that answers are its conditions.
  - **Against the lease term.** The deadline stands 15,000 ms over the lease term of 30,000 ms, so each call that passes the term is renewed behind an expiry. That is safe under one worker a store alone (DV16).
  - **Against the kernel's bound.** The ticket that clears a dead hold gives the kernel a bound on one call's time (60,000 ms, a working figure) with the rule that no call of an adapter outlasts it. The deadline and the end bound together stand under it; the decision file states the relation. The plan this increment is a part of assumed 900 s for one call; that figure moves down to this one, and the kernel's bound stays, since a longer bound would let one call hold the loop, a stop and every arrival for its length (L3).
  - **What replaces it:** a measured wall time of whole-answer calls by output size, where one stands at the tickets stage, and the call lengths that B-PR10's host run reads from the trace for the placed program (DH-20). Where they show that a whole answer does not fit, the figures move in this order, each with its cases: the stale bound of the `triage` cursor, which B-PR9b itself writes into a new row; then the deadline, up to the kernel's bound on one call's time less the runner's end bound; then the kernel's bound, with its own ticket's cases; the output limit last, since a cut answer is the one failure that criterion 6 observes.
- **The run's limits stay the worker's:** 200 turns and 600,000 ms. A triage run makes at most 36 requests (#517), and a compile-time assertion holds the turn cap above that.
- **The feature `agent`** of the package `tod` names the feature of the child-process runner, which names the sandbox adapter's since B-PR6c, and the model access adapter's feature. It stands outside the default features, so a default build reaches no child-process runner, as the landed case of the features asserts. That case also holds that the test target `start` is the one target whose required features reach the runner; the cases of a configured service stand in that target, whose required feature becomes `agent`.
- **The question of a task's facts returns here.** #517 ruled its question OQ-B3 and named where it returns: at the first ticket by which a shipped code path starts a triage session, and at the first file that hands a host read to a session. This ticket is both. B-PR9b's decision file states what a session of a real program is handed: the prompt and three typed values of its own task's one pending event, read under #517's shared check, and nothing of another task. It is ruled as built ahead of the ticket's ready step, with the unit's evidence of B-PR6c.

### 2.13 The runner in the service's entry, the launch and the hand-over (U12)

**The two hooks.** #509 names two hooks of the child-process runner and leaves each to the ticket that first calls it. B-PR9b builds the first and B-PR9c the second:

- `ChildRunner::on_submit`, a launch by task. The runner calls the service's function behind its duplicate check, so one free id starts one child; a function that fails accepts nothing, and the worker reads `Unavailable` and ends the wake as not started.
- `ChildRunner::on_ready`, by which the loop that steps the worker waits on the runner's word. A pass that polls a held run and finds no request ready is a quiet pass, and the loop counts it as idle; with this hook the idle wait ends when a request of the run is ready, so a turn of a held run waits out no idle period (#509's criterion on it, read through the service's entry in case 9.9). Until B-PR9c lands, each turn of a session waits one idle period where the intake is quiet; B-PR9b's cases step the loop's wait themselves.

**The service's launch function,** for the task of a submit:

1. It checks that the task's scope publishes to the private sink's id alone (the settings' destination), and that this id is not the owner's destination. Any other publish set fails the launch.
2. It runs the triage launch of #522, which calls #509's `session::launch`: the host reads of the task's own rows under the shared check, the two task directories remade, and `prompt.md` written as the goal file's bytes. This function is the triage launch's one caller.
3. Behind that call's return it writes the hand-over (below): `bundle.json`, and `prompt.md` again as the goal file's bytes and the one line. A prompt over #509's bound fails the launch.
4. It returns the words of `tod peer`, with the runner's setting that lets the child's standard error through (section 2.9) and an environment of the user's runtime directory alone.

**The directories,** all under `var/tod/agent`, which a configured start makes with mode 0700 where it is absent and which the layout keeps for a configured service:

```text
sessions/<32 hex of the task's id>/prompt.md     the prompt: the goal file's bytes, then one host-written line that names bundle.json's path
sessions/<...>/bundle.json                       the typed bundle, where the task's delivery is one
work/<32 hex>/                                   empty; the session's unit mounts its capped place here
inputs/<32 hex>                                  the inputs for the peer; no unit sees this directory
```

The agent's directory, `var/tod/agent`, stands beside `var/tod/data`, since a unit hides the data directory whole and binds one session directory read-only. #509 left the roots of the session directory and of the working place to this ticket's configuration; here they are fixed names under the root that the set-up judged, on its file system, and a configured start judges `var/tod/agent` as the set-up judges a directory it made. No name of the configuration moves them.

**What a session is handed, and by which names.**

- `prompt.md` is #522's goal file, compiled in, and one further line that host code writes: the absolute path of `bundle.json`. The path is the configured root and the task's id; it holds no byte of a bundle. The whole stands within #509's bound of a prompt.
- `bundle.json` is one JSON object with the members `build`, `seed` and `invariant`, written by host code from the typed values of #517's read (a), never from the stored payload's bytes. A task of an empty delivery gets no such file and no such line. The bundle's locators are left out: a locator is any text of up to 2,048 bytes, a sender can put a signed address into one, and a session can open none, since its unit reaches no address. They enter with the further files of a session (section 2.20), behind the feeds' scan of an event for a credential.
- **The working place is empty at `session/new`.** The launch writes no name into it: it is the unit's capped place, made empty by the manager at each start, and it leaves with the unit. So no byte that came from outside stands in the directory the program treats as its project. The service writes under `var/tod/agent` the names of this section alone, so no parent of the working place holds a directory that host code made for the program to discover.
- **Why this is kept whole.** The placed program takes the directory named in `session/new` as its project: it was seen to take, from a configuration file in that directory, a further provider with its address, a process that it then started, an agent definition and code that it loaded, and it looks for such files in the directories above the working directory as well. So a file that reached the working place from outside would hold authority over the session. The launch's rule above is the first layer. The deployment's system configuration is the second (DH-13): it carries the whole provider entry and refuses every provider but that one, since an allowance by a provider's id alone leaves the address to a nearer file; it refuses every other addition of those kinds; and it fixes the default agent with that agent's own entry. A deployment may also set the program's own switch that closes a working directory's configuration; nothing rests on it, since DH-14 is read with the switch unset and the system configuration alone carries the guarantee. DH-14 reads it on the host: a session whose working place comes to hold a file of such a name gains nothing from it.
- **What ends in published text.** B-PR9b's decision file quotes each sentence that this hand-over ends, for a service's session of a real program alone: #517's sentences that a session is handed the prompt alone, that the launch writes the prompt and nothing else into the session directory (held there by two cases of the triage launch itself, which stay) and that no byte of a host read is written into the session directory; and #522's line that the triage launch has no caller.

**The inputs for the peer.** The loop of #513 runs in the `tod peer` child, which holds no store handle, so the values of the host reads cross a process boundary. The launch writes them as one file under `inputs/`, mode 0600, in the package's own serialized form (private to one build, no version), at most the sum of the typed bundle's bounds and of #517's bounds for reads (c) and (d), 164,368 bytes. `tod peer` takes the file's path as a word of its triage arm, reads it once ahead of the loop within that bound, and runs the loop with the triage course of #522 and #523. A file that does not read ends the run with no step under the word `host`.

**The words of `tod peer`** gain, beside #509's: the triage arm with the inputs' path; the unit's settings (the wrapper words and the paths a unit may see); the policy's model and output limit for the link. No word holds a credential; the words of a process are readable by every local user.

**What the unit gives that #509 could only state:** the run's pipe is out of the program's reach; the session directory is read-only to the program; host code walks no tree that a placed program wrote, since the working place is the unit's own; the program and its descendants end with the unit.

**Stated limits.** The session directories and inputs files of ended tasks stay, and `var/tod/agent` grows with the count of tasks (L12); the stress stage reads the growth (DH-20). A host that dies leaves a session's unit standing until its pipes close or its run limit ends it; DH-10 reads that on the host. A session's unit is named by its task, so until a task's old unit has ended, a start of that task's next session fails with the word `unit` and counts as a grant with no step.

### 2.14 The loop beside a held run and a job (U13)

B-PR9c builds the ready hook of section 2.13 and puts the adapter into the loop. On a configured service the fields `sandbox` and `compute` of `Ports` hold the one value of section 2.2 over `var/tod/data/sandbox`, which a configured start makes where it is absent. At the head of each pass the loop:

1. calls the adapter's pass with the record store's time;
2. appends each returned arrival under `triage` through the spool's producer handle and, behind an append that returned, calls `sent`;
3. steps the worker.

A pass that answers the port's error returns no arrival, and the loop goes on; a failed append leaves the result unsent for the next pass. Neither ends the process: a job's wait is bounded by its deadline, which the kernel's take-in settles (EX-S13). A `sent` that fails behind an append that returned ends the loop as a fault of a store's handle does (EX-V11), so no loop appends one arrival at every pass; the next start hands the result over once more, and the intake drops the repeat. The loop's one step site and the idle wait stay as they are; a result's append wakes nothing more than an arrival of the door does.

### 2.15 The reports' two facts and the sink's repair (U14)

This unit is of every service, configured or not, and lands on the default branch behind nothing unlanded.

**The two facts.** A report line holds the operation's id, the destination, the payload and its hash, and the receipt. It holds no time and no cost, and #517's payload holds neither, since a run cannot know its cost. The reports read adds them beside the lines:

```text
{"v":1,"reports":[<each complete line of the sink, verbatim, in file order>],
 "facts":[{"key":"<the line's operation id>","at_ms":<number or null>,"cost_billionths":<number or null>}, ...]}
```

- `facts` holds one entry a line, in the lines' order. `at_ms` is the operation row's `created_at`. `cost_billionths` is the sum of `cost` over the trace entries whose task is the operation's task, in whole billionths of a dollar, as the store holds them at the read.
- The figure covers the tasks that hold a line. The spend of a task with no line (a task at rest behind sessions that left no result) is the difference to the sum over every trace entry, and the deployment states both sums (DH-18).
- The handler makes one read of the operation row a line and one scan of the trace entries an answer (the record store's scan of that kind; a trace entry's row holds a reference to its bytes, so no body is read). The scan and the row reads are separate reads, so an answer's facts are of no single state. A line whose operation row the store does not hold gets two nulls. A failed read of the store answers 503 with 0 bytes, as an unreadable sink does.
- `reports` keeps its bytes, and #209's rule for `v` 1 admits the added member: a reader ignores a member it does not know.
- A line can stand ahead of its operation's confirmation: the ledger delivers and stores the confirmation behind the delivery, and the read takes no lock. Its task can also be paid again behind the line (L5). So `cost_billionths` is the sum at the read: it never falls and it can rise. The fact `done` stays out; a reader that wants the last figure reads the line's facts again.
- A reader joins a line to its event by the delivery key that #517's payload carries; the service sends no feed word and no sender's source.
- **Stated limit (L13).** The scan reads every trace entry of the store once an answer. An index of trace entries by task waits, with what brings it back: a deployment whose reports read passes a stated time.

**The sink's repair.** A kill inside the sink's append can leave a last line with no line end. The adapter then answers every other `deliver` with `Unavailable` and repairs nothing, and no service run has reached the sink so far. A configured service is the first whose runs write it, so one torn line would end every later report. The adapter gains one function beside `open`, which a start calls under the root's lock ahead of `open`, while the process holds no handle of the sink: under the file's exclusive lock, held across its read and its cut, where the file's last byte is no line end, it cuts the file back to the end of its last complete line and syncs. `open` and `deliver` keep their behavior and their cases. The adapter's contract asks its callers to leave the file untruncated while it serves as the store; the repair narrows that sentence to a running process, and B-PR9a's decision file quotes it.

The cut is safe by the sink's own order: a receipt returns only behind the sync of a whole line, so no operation was confirmed on a torn line. An operation whose row stands `Dispatched` is delivered again under its id at its next dispatch, and one line a key holds (EX-V18). #517 hands this ticket the reports read with its two facts, the sink's repair and "the sink's figures"; this text reads those figures as the two facts and adds no member to the health document.

**Stated limit (L23).** A tail torn in a running process, by a write that a full volume cut inside a line, waits for the next start: until then every other `deliver` answers `Unavailable` and each judgment's operation stays unconfirmed. The operation of that torn write is stored `Unknown`, which the ledger never sends again, so it gets no line.

### 2.16 The deployment (U16)

B-PR10 is of the class `deploy`: the stages implement, chaos, mutation, stress, review, forward, ready. The three middle stages run against a deployment of the ticket's head in both regions, in shadow mode, ahead of its merge. The ticket does not land with a failed control, and it lands behind the ruling on OQ-B4.

**What the configured service adds on a host,** each piece with the rule of the project's security policy that it is read against. The policy's rules are named by their keys; S5 and S12 are rules of the security addition of the build plan ("secrets never enter the sandbox or a prompt"; "code that a run writes or fetches executes only in its sandbox, which holds no host credentials and has one link out").

| Piece | Rule | Read by |
|---|---|---|
| The link's one listener: loopback, inside the session unit's own network namespace, at the port its words name | `listener-private`; `anonymous-refused` and `gate-fail-closed` for its caller, by the decision of section 2.6 | DH-3, DH-6 |
| The session's unit | S12, S5 | DH-2 to DH-7, DH-9, DH-10 |
| The adapter's directory and the agent's directories under `var/tod` | `datastore-private`: on the host's own volume, private to the service's user (mode 0700) | DH-11 |
| The agent's names in the service's environment file | `secret-by-reference`: a value is a path, a word, a number or a reference | DH-12 |
| The placed program's file and its configuration at the system path | `secret-by-reference`: the configuration holds a fixed public word and no key | DH-13 |
| The model calls from the host to the model service, in both regions | `role-boundary`, `role-no-wildcard` for the host's role; the budget a region is the adapter's | DH-16 |
| Tod's listener, its four endpoints and the managed front | `listener-private`, `gate-fail-closed`, `anonymous-refused`: unchanged by this increment | the deployment's exposure check, as #223 reads it; DH-1 |
| A scratch root with a service process of its own, for the readings that name it | `listener-private`, `gate-fail-closed`, `datastore-private`; it takes the deployment's cap and model reference, takes no event but what a reading posts, and is removed behind the readings | DH-1 to DH-7; DH-12, DH-14 and DH-21 where they name it |

**The host-run lines.** Each is read on the deployment of the ticket's head and recorded in the pull request with its reading and the stage that read it. DH-2 to DH-7 and DH-9 to DH-15 are read in each region, or once where the two hosts are shown to hold one image by its id; DH-16 to DH-19 in each region. The id DH-8 is not used: its reading is a clause of DH-17. A control's line carries its own control row: the same attempt from a unit without the property succeeds, so the attempt is sound.

**The order.** Lines DH-2 to DH-7 are read on a scratch root of the deployment's host, before any session of the placed program runs and before the first configured start on the deployment's own root. On that scratch root a program that makes the attempts stands in the place of the placed program (`TOD_AGENT`), so each unit under test is built by the service's own function and no unit is started from a copied word list. An attempt's outcome is read outside the unit: from the request body that the attempt program posts to its link, which the trace holds, and from what the host saw (a process that got no signal, a listener with no connection, a path that did not change). A root that a configured start extended is served by a configured build alone (L19), so a control that fails is found before the deployment's root is extended.

| Line | What is read |
|---|---|
| DH-1 | The head is deployed in both regions with the line of #209 in shadow mode and the private destination; each region reads healthy, the exposure check passes, and the health document lists the sources `triage` and `intake`. In each region an anonymous and a forged request to each endpoint, the reports read among them, is refused before the first session of DH-17 runs. A region whose document lists `intake` alone fails this line: its unit runs with no agent configuration |
| DH-2 | Control 1. From inside a session's unit, a signal to the service's process and to the user's manager fails |
| DH-3 | Control 2. From inside, a connection to another unit's loopback listener, to the host's loopback, to the host's metadata endpoint and to a public address each fail; the unit's own loopback works. From a process of the host outside the unit, a connection to the link's port fails |
| DH-4 | Control 3. From inside, a read of `var/tod/data`, of another task's session directory, of the inputs directory and of a socket under `/run` each fail; a read of the data directory through the service's process under `/proc` (its root and its open files) fails or finds no such process; the unit's own session directory reads and refuses a write. One further reading names each file under the service user's reach, outside those paths, that holds a secret of the deployment, or states that none does (L25) |
| DH-5 | Control 4. From inside a session's unit, a write to the session directory, to `/tmp`, `/var/tmp`, `/dev/shm` and `/dev/mqueue` each fail; a write past the capped place's size fails with the place full; nothing of the unit stands on the host behind its end |
| DH-6 | The start check. The service's process stands in the four namespaces of the user's manager (HA8); the reading prints both sets of names. With `TOD_UNIT_WRAP` set to words that make no namespace, on a scratch root, no session starts and the peer's line reads `unit`; with the name taken out, the start ends at status 1 and names `TOD_UNIT_WRAP`. With the deployment's words, the four names of a session's unit differ from the service's |
| DH-7 | No credential in a unit. A process of a session's unit holds the configured pairs alone as its environment; a canary value set in the service's environment stands in no unit's environment, in no prompt and in no stored request body, and a read of the service's environment through `/proc` from inside a unit fails. As the control, the same scan finds the canary in a unit started with the pair set |
| DH-9 | The peer ends a session while a prompt is under way: afterwards the host holds no process and no file of that session, and every provider call of it is settled or charged in the trace. As the control, the session is shown to hold a child process and a file in its capped place while the prompt runs |
| DH-10 | A kill of the service beside a running session: the session's unit ends when its pipes close or at its run limit, the task's next session starts once the old unit ended, and the count of `unit` lines between the two is recorded |
| DH-11 | The agent's directories and the adapter's directory are private to the service's user, and the host's listeners are those of the deployment before this ticket |
| DH-12 | No unit file and no service environment holds a name that starts `TOD_SESSION_TEST`; the credential scan of the root and of the environment file passes with the agent's names set. As the control, the scan finds such a name and a credential planted on a scratch root |
| DH-13 | The placed program stands at the path that `TOD_AGENT` names, and neither it nor its system configuration can be written by the service's user. The configuration names the link's loopback address at the package's constant port, holds a fixed public word and no key, and sets both of the program's timeouts above the deadline of one call times the greatest count of requests it holds in flight, twice 45,000 ms at the least. It carries the whole provider entry and refuses every provider but that one, since an allowance by a provider's id alone leaves the address to a nearer file; it refuses every other addition that a working directory's configuration could make; and it fixes the default agent, with that agent's own entry set there. A deployment that also sets the program's own switch that closes a working directory's configuration rests nothing on it: DH-14 is read with the switch unset. The pull request records a digest of the program's file and of its configuration, so that each later reading names what ran; the program's name and release stay in the deployment's own record |
| DH-14 | A session whose working place comes to hold files of the program's names that add a provider, a process to start, an agent definition, code to load, an instruction file, a command, a skill, a permission setting and an entry that replaces the program's own agent gains nothing from them: its requests go to the link alone, no further process starts, and the system text of its request bodies in the trace equals that of a session with an empty place. The reading is made on a scratch root, behind DH-2 to DH-7, with the program's own switch unset, so that the system configuration alone carries it: `TOD_AGENT` names there a program of the deployment that writes those files into the working place and then runs the placed program, and the deployment plants such a directory in a parent of the working place on the host. As the control, the same files are honoured by the program that the deployment starts outside a unit with no system configuration |
| DH-15 | The replay's standing. A session's replay ends in a report that states no reproduction: its job's result reads `not started: no command`, and no unit and no process starts for it |
| DH-16 | One provider call a region under the host's role, through the forced path and the model access adapter: the trace holds its request, its answer and its cost, inside the region's budget, and the settled cost stands at or under the call's hold; the model's id as the answer names it stays in the deployment's own record. One body that asks the model service to run a tool of its own or to fetch from an address reads refused: the trace holds its request and a fault entry of the class `invalid`, no answer and no charge, and nothing was sent |
| DH-17 | Criterion 6. A bundle that the feeds' sender sent through the front is accepted under `triage`, runs one session of the placed program in its unit, which the peer started from inside the service's own unit under the service user's manager, and ends as one report line that `GET /v1/reports` returns. A request body of that session in the trace holds the bundle's invariant text, so the session read its bundle |
| DH-18 | Criterion 6, its measure. The line's `at_ms` and `cost_billionths` equal the operation's time and the sum of its task's trace costs, and the deployment's shadow measure counts that report with its cost. The measure's numerator is the sum over the report lines; the spend of tasks that hold no line stands in the trace alone (L9), and this line states that second sum beside the first. The pull request states whether a line is marked accepted. The criterion's last clause closes at the second milestone's gate, with the first marked line (OQ-D6) |
| DH-19 | Criterion 8. An event of a tracker and an event of a change under review, sent by the feeds' sender, are accepted and stand under `intake` with no task; no run and no unit starts for them. It is read in the same life of the process as DH-17, so the worker is shown to run |
| DH-20 | The figures. For each provider call of the shadow sessions, its length and its output size from the trace, with the greatest and the median length against the deadline of 45,000 ms and the count of calls cut there; a session's length against the run's deadline; a unit's peak memory and the capped place's peak against their limits, each read from the live unit while a session runs; the count of requests a session makes, with the program's own repeats among them, against the call cap; over the shadow sessions, the count of runs that the worker ended with no line; the stale alerts of `triage` that were recorded; the greatest count of connections open at once at a link and the longest wait of one request behind another; for one session of the placed program, the lengths of its consecutive request bodies and of the prefix they share, by the rule of section 2.10; the growth of `var/tod/agent` by task over the stress stage |
| DH-21 | What an operator watches. The health read of L5 is shown once on a scratch root, by a record store made read-only under a running session, or is named as owed to a repository case where the host gives no such means; the unit's stop timeout stands above the deadline of one call and the runner's end bound; a second start on a held root ends at status 1 |
| DH-22 | A permission under rejection. One session of the placed program whose scripted answer calls a read of the working place: the permission requests that the link sees, each rejected, and the turn's end. A session that cannot finish under rejection reopens OQ5 |

**What the repository's side assumes of the deployment.** Each row is a fact outside the repository. A host-run line that needs one that does not stand yet is named with what it waits for, its box stays open, and the pull request stays in its stage.

| # | Assumed | Needed by |
|---|---|---|
| HA1 | The feeds' sender posts each event to the door through the front and retires it on status 202 (#209's rule for a sender) | DH-17, DH-19 |
| HA2 | A reader on the deployment's side takes `GET /v1/reports` and writes one line of the shadow measure for each report line, with the cost and the time from `facts` and the word `accepted` from its own independent check; the measure's numerator is the sum over the report lines; it treats a payload's text as data, and it takes a line's cost at a read behind the task's end, since the sum can rise (section 2.15) | DH-18 |
| HA3 | A failure bundle's file has #517's working form (`build`, `seed`, `invariant`, `artifacts`); the first real file settles #517's open question on it. Until the feeds' scan of an event for a credential stands, no locator reaches a session (section 2.13). A bundle's `invariant`, up to 256 bytes of a sender's text, does reach the prompt's context and the stored request bodies | DH-17 |
| HA4 | The host's image lets the service's user start transient units with the properties of section 2.4, and the deployment provides the program that makes the attempts of DH-2 to DH-7 | DH-2 to DH-7 |
| HA5 | The deployment ships a binary built with the feature `agent`, installs the placed program and its configuration, and sets the agent's names in the service's environment file. The cap it sets is chosen for the whole of the stages, since a root keeps its cap (L19) | DH-13 |
| HA6 | The managed front stands with its trust anchor; without one the gate refuses every caller and the service reads `unhealthy` with `gate` | DH-1, DH-17 |
| HA7 | The model service answers a call in each region under the host's role | DH-16 |
| HA8 | The service's process stands in the user, mount, network and process namespaces of the user's manager that starts its units, so a unit left in the manager's namespaces has the service's names | DH-6 |

**The stages of B-PR10,** each recorded in the pull request under its own heading. A failure becomes a regression seed or a defect ticket that the pull request names.

| Stage | What it runs against the deployment of the head | Its control |
|---|---|---|
| chaos | one experiment for each fault the first deployment's ticket lists (the loss of a host, of the worker, of a region's stack and of the intake; a cancel during a wait; a kill after an accept; clock skew inside the bound the leases assume) and, of this increment: a kill of the service inside a provider call and inside a session (DH-10). The repository's invariants 1 to 6 are read after each recovery | one experiment repeated with its recovery path disabled, which must read as a violation |
| mutation | every kernel crate: the counts caught, missed, timed out and unviable, and missed over viable before and after the ticket's tests; each survivor gets a test, an equivalence reason or a defect ticket | a green baseline |
| stress | bursts of intake under both feed kinds; bundles that reach sessions one at a time, as one worker a store runs them; a slow destination; a soak of several hours. The figures: burst intake, the oldest pending age of `triage`, recovery throughput, bytes per event, hot bytes, and the cost per accepted report from DH-18, which reads absent until a report is marked accepted | the same load against a build with a planted bottleneck, which must read as a breach of its bound |

**What B-PR10 changes in the repository:** one decision file with the host run's readings, and, where a reading replaces a working figure of section 2.17, that constant with its case. A reading that asks more than about 30 production lines is a finding with a ticket of its own.

### 2.17 Bounds and working figures

| Bound | Value | Kind | Where it stands, and what replaces a working figure |
|---|---|---|---|
| A `names` frame | 256 bytes | hard | `NAMES_MAX`, U5 |
| A result line | 64 bytes; one line in this increment | hard | U3; #517 reads at most 16 |
| A session's unit's memory and tasks | 4 GiB, 256 | working | U5; DH-20 |
| A session's capped place | 1 GiB | working | U5; DH-20 |
| The link's port in a unit | one named constant | fixed | U5; each unit holds a loopback of its own |
| A session's unit's run limit | the run's deadline, 600,000 ms | landed figure | the worker's limits |
| The deadline of one provider call | 45,000 ms | working | U11; a measured wall time by output size; DH-20 |
| The policy's output limit | 2,000 tokens, a constant, by the deadline at 50 tokens a second and 5,000 ms to an answer's head | working | U11; the same readings |
| The kernel's bound on one call's time | 60,000 ms | working, another ticket's | the ticket that clears a dead hold |
| A source's stale bound | 60,000 ms | landed | the set-up |
| The end bound of a runner's port call | 10,000 ms | landed | the child-process runner |
| The turn cap | 200 | landed | the worker's limits; at least the 36 requests of a triage run |
| The call cap of a session | 32 | working, #523's | #523's constant; no key and no member of this increment |
| The wait budget | 0 | ruled | U11 |
| A tool wait's deadline, which is its instance's limit | 3,600,000 ms | landed, working | the core's constant |
| The prompt | 65,536 bytes | in #513's draft | the goal file and the one added line |
| `bundle.json` | a build and an invariant of 256 bytes each, and a seed | hard | #517's typing |
| The inputs file | the typed bundle's bounds and #517's bounds for reads (c) and (d), 164,368 bytes | hard | U12 |
| A made stream | at most twice its answer's length and 512 bytes a block | follows from the form | U7 |
| What the ended tasks leave on disk | at most about 240 KiB a task (the session directory and the inputs file), growing with the count of tasks | follows from the bounds | L12; DH-20 |
| What one task can spend ahead of its first rest | eight sessions of 32 calls, each at most one quote | follows from the bounds | L6; the scope's cap is the one total bound |
| One reports read | one row read a line and one scan of every trace entry | no bound | L13 |

### 2.18 The files, and the decision files each ticket owes

Paths are relative to the repository. A file that more than one ticket changes is marked; the ticket that lands second keeps the first one's rows and cases.

| Ticket | Files |
|---|---|
| B-PR6a | new: `crates/tod-sandbox-unit/` with `Cargo.toml`, `src/lib.rs`, `src/store.rs`, `src/sweep.rs`, `tests/conformance.rs` and its case files. Changed: `Cargo.lock` |
| B-PR6c | new: `crates/tod-sandbox-unit/src/unit.rs` (the word-list function) and its case file. Changed: `crates/tod/Cargo.toml` (the optional dependency and the feature `sandbox-unit`, at its first use; the feature `runner-child` names it from here on, so the target `start` and the guide's check line for it stay as they are); `crates/tod/src/link/frame.rs`, `link/run.rs`, `peer/mod.rs`, `cli.rs` (each also #512's or #513's, and B-PR7's or B-PR9b's); their test files, the two cases of #512's draft on a link with the test variable absent among them |
| B-PR7 | new: `crates/tod/src/link/shape.rs`, `link/stream.rs`. Changed: `link/http.rs`, `link/run.rs`, `cli.rs`, `session.rs`, `peer/mod.rs`, `main.rs`; their test files and the test support of the measurement |
| B-PR9a | `crates/tod/src/serve/endpoints/reports.rs`; `crates/tod-destination-file/src/lib.rs`; the one call of the repair in the service's start; their test files, the landed cases that compare the reports read's whole answer among them |
| B-PR9b | new: one module of the service for the agent's configuration and the construction site. Changed: `crates/tod/src/main.rs`, `serve.rs`, `serve/wire.rs`, `serve/setup.rs`, `serve/run.rs`, `serve/health.rs`, `serve/layout.rs`, `serve/endpoints/intake.rs`, `triage/session.rs`, `peer/mod.rs`, `cli.rs`; `crates/tod-runner-child/src/lib.rs` and `child.rs` (the launch hook, the error stream's setting); `crates/tod/Cargo.toml` (the feature `agent`, and the target `start` requiring it). Landed cases that change, each named in the ticket: in `crates/tod/tests/serve.rs` and `tests/serve_parts.rs`, the closed list of the binary's environment reads, the case on which files name the child-process runner, the case that holds the entry's five arguments and its host value's members, and the wired value's listing; in `tests/shadow.rs`, the wired value's listing; in `tests/features.rs`, the feature that the target `start` requires. New: the cases of the target `start`; the guide's check lines for that target and for the service's landed targets under the feature |
| B-PR9c | `crates/tod-runner-child/src/lib.rs` (the ready hook); `crates/tod/src/serve/run.rs` and `serve/wire.rs` (the loop's wait, the adapter in `Ports`, the pass and the append); the crossing case and its support |
| B-PR10 | one decision file; where a reading replaces a working figure, that constant and its case |

| Ticket | Decision files. One file stands for each decision that amends a landed decision file, a published sentence or the build plan, and names what it amends; a ticket's other choices stand together in one further file of its pull request |
|---|---|
| B-PR6a | one: the crate joins the workspace, fourteen crates. One: the rules of the in-memory conformance case stay asserted by the adapter's own file; it names the landed decision that moves them into the shared suite with the first real sandbox adapter as the one it amends, and says why: the move changes a core file and an existing conformance case under a judged prefix, which is a change for a ruling on a built form, and that decision's guarantee is kept, since the adapter's own file asserts each rule with its wrong build. Together: two ports in one adapter crate over one directory, with what the directory keeps for a restart and the instance's number by comparison; the closed result of a replay, the arrival's one form with two writers, and the adapter's clock |
| B-PR6c | one: the session's unit and the four controls, which narrows #509's sentence that nothing of the unit is built and its refusal of every live launch. One: the unit's network namespace as the caller's authentication of the link's listener (#509's OQ-C5). One: the link's port word, which narrows #509's sentence that the system chooses the port. Together: the word-list function; the `names` frame and the answer frame's second use |
| B-PR7 | one: the shaping and the stream, which ends #509's ruling that the link answers one whole body, for a request that asks a stream. One: the line of a session with no result, which narrows #509's sentence that such an ending leaves no record. One: the cancel notice, the peer's answer to a permission and resume, stated and not built, with what brings each back, which narrows the build plan's row |
| B-PR9a | one: the reports read's member `facts`, beside the landed entry on the four endpoints. One: the sink's repair at a start, beside the adapter's rule that `open` repairs nothing |
| B-PR9b | one: a configured service holds two sources and two scopes and an unconfigured one keeps one, with the one-way extension of a root; it departs from the plan's sentence that every start makes two, narrows the sentences of #209 and of the landed decision entries on the service's wiring and on the child-process runner (one source, the fixed pair of requests, the closed set of the wiring, no runner in the entry) to a service with no agent configuration, and quotes each. One: no adapter crate of the failure-bundle port is built, with its reason. One: what a session of a real program is handed, which ends the sentences of #517 and #522 that section 2.13 lists, and answers #517's ruled question of a task's facts for this path. One: the agent's directories as fixed names under the judged root, where #509 left them to the configuration. Together: the agent's names with their refusals; the deadline of one provider call, the output limit it admits and its assertion; the runner's launch hook and the error stream's setting |
| B-PR9c | together: the runner's ready hook; the adapter's pass in the loop |
| B-PR10 | one: the host run's readings and each figure they replace |

### 2.19 The stated limits, each with the read that shows it

Each is a limit that a deployment meets and that no ticket of this increment cures. "Read" is what an operator or a host run can see of it.

| # | The limit | The read |
|---|---|---|
| L1 | A hold that a dead run left counts against the cap until it is cleared, so a successor can read `Denied(Budget)` with nothing sent. The ticket that clears such holds lands ahead of B-PR9b; behind it, a hold older than the kernel's bound on one call's time is charged whole | the trace: a `request` entry with no terminal entry, or none; `pending` standing with `oldest_pending_age_ms` growing under `healthy`; no line of the status word names a hold |
| L2 | An answer whose position a later input took is stored whole as a `late-output` entry, charged once. A run of one kind does not reach it through the relay | the trace entry alone |
| L3 | One provider call is one pass of the loop. For its length, at most 45,000 ms and the runner's end bound, the service takes in nothing, claims nothing and reads no stop; a stop that waits out a call cuts the run ahead of its step, and the next run pays the call again | the health document's figures stand still for the call's length; DH-20 and DH-21 |
| L4 | With two workers on one store a call that outlasts what its lease had left is sent twice and paid twice; the deadline of one call stands 15,000 ms over the lease term, so under two workers each call past the term is paid twice. One worker a store is the condition, and the loop's other steps (the held source's take-in, the adapter's pass and its append) run on the one thread between the worker's steps, so none puts a task row while a call is out | a second start on a held root ends at status 1 with its line; `leases_held` reads 0 or 1 |
| L5 | A run that one refused commit of the record store ends at its settling step holds its lease to the term's end; the task is granted again, its session runs again and is paid again, inside the scope's cap and with one stored report. A run that asks its step behind a cancel of its task is ended at that refused commit: its peer reads no reply and is ended by the runner, with no line | `leases_held` 0, `state` `busy`, `pending` 1 and `oldest_pending_age_ms` growing while `status` reads `healthy`; after eight such ends, the `restarts` alert |
| L6 | A refused provider call ends the session with no step, and no wait is stored behind it. The restart bound grants the task again: eight grants with no step, then a rest that doubles to a ceiling. Each grant runs a session again and pays its calls. A refused credential charges nothing and holds no worker | the line of section 2.9 with its word; the `restarts` alert, which names the task |
| L7 | A program's error stream and its updates are kept nowhere. The line of section 2.9 covers each ending of the peer's own. A run that the worker ends at its deadline, at its turn cap or at a stop ends the peer by signal, and that ending leaves no line: it is read from the trace. A line of the service for such a run comes back where DH-20's count of such runs stands above 0 on the first host run with a cause that the trace did not tell | the line of section 2.9; the trace's request bodies and answers; DH-20's count of runs ended with no line |
| L8 | A `dst` delivery under the 32 digits of a job's id, posted ahead of that job's result, makes the intake drop the result (section 2.5) | a `TimedOut` tool wait; the report states no reproduction, as every report of this increment does |
| L9 | The word `accepted` of a shadow measure's line is no fact of the service. The measure of cost per accepted report reads absent until an independent check marks a line. Its numerator is the sum over the report lines: the cost of a line covers its own task, and the spend of tasks that hold no line stands in the trace alone | the measure's own line; DH-18's two sums |
| L10 | A `dst` body that types as neither a bundle nor an empty delivery is held and gets no line, so its sender's source reads as missed | `intake.accepted` rises where `triage.accepted` was expected to; the figure of `triage` also counts each job's result |
| L11 | The held source grows by one stored event for each accepted body of another feed, and nothing drains it | the held source's `pending` |
| L12 | The session directories and the inputs files of ended tasks stay: at most about 240 KiB a task, and `var/tod/agent` grows with the count of tasks. A task's next launch remakes its own | the size of `var/tod/agent`; DH-20 reads its growth in the stress stage |
| L13 | One reports read scans every trace entry of the store | the answer's time, in the stress stage |
| L15 | A take-in beside a held run serves the kept waits it noted, up to the landed bound of 4,096. A triage task parks one tool call, and its closed result arrives at the next pass, so a page of 64 kept waits needs 64 tasks parked at once. No ticket bounds the kept waits; one comes back with a deployed row of a take-in that serves more than a page of kept waits beside a late renewal | the count of open tool waits |
| L16 | Under the store's pause no claim is granted and the walk of open calls serves nothing. That a held run's own calls read the pause is #243's, in work; until it lands, a run granted ahead of a pause still makes its calls | the health document's `paused` beside `leases_held` 1 |
| L17 | This increment is no proof of containment. The four controls are read on a host (DH-2 to DH-5), the properties behind three of them were unprobed when this text was written, and the protocol's answers of the link (a permission rejected, a method refused) bound nothing a program does. The repository holds the spelling of the word list and the compare of four names, and the start check reads namespaces alone: a later image or manager under which a cover has no effect passes it. So DH-2 to DH-5 are read again at each change of the host's image, of its manager or of the service's own unit file, since a changed unit file can move the service out of the manager's namespaces | the host-run lines' readings |
| L18 | The placed program repeats a failed request by itself, a bounded count of times for a server's error and for a timed-out request, and no setting of its own turns that off. Each repeat that reaches the link is a new call frame and a new paid call. The call cap of 32 bounds a session either way, and a deployment can end the repeats through a hook of the program in its system configuration | DH-20's count of requests a session |
| L19 | A root keeps the cap of its first configured start, and a configured root is served by a configured build alone. No word of the binary changes a scope's cap, and a start whose configured cap differs from the stored one is refused. A deployment that reaches its cap reads `Denied(Budget)` on every later call until a new root stands; a start with no agent configuration, or of a build from before B-PR9b, on a configured root is refused, so a roll back behind the first configured start needs a fresh root. What stops sessions on a configured root is the store's pause or a stop of the service | the lines `call-denied`; the status word's alert of the kind `budget`; the refused start's line. A verb that raises a cap comes back with a shadow deployment that reaches its cap |
| L21 | The adapter's directory is stated across a kill of the process and syncs nothing. Across a loss of the host's unsynced writes a job can be recorded a second time, and an instance's number issued a second time; no program starts either way. Nothing under `instances/` or `jobs/` is removed, so each call lists every instance and every job ever recorded | the chaos stage's loss of a host; the pass's time in the stress stage |
| L23 | A report line torn in a running process, by a write that a full volume cut, waits for the next start's repair: until then every other delivery answers `Unavailable` and each judgment's operation stays unconfirmed | L5's health read; the sink's last byte |
| L25 | A session can read each file of the host that the service's user can read outside the paths that control 3 denies: the unit's cover makes the host's tree read-only and hides none of it | DH-4's reading, which names each file under the service user's reach that holds a secret of the deployment, or states that none does |

The ids L14, L20, L22 and L24 are limits of the start of a job's unit and stand with that design:

**The design that waits: its limits.** No ticket of this specification meets a limit of this table. Each comes back with the start of a job's unit (section 2.20).

| # | The limit | The read |
|---|---|---|
| L14 | A cancel stops no job and releases no instance: a cancelled task's job runs to its end or to its limit, and its late result changes no wait | a unit of a cancelled task's job in the manager's list |
| L20 | A replay command that fails for its own reasons (a toolchain that fails, a build that does not compile, a wrapper that ends with a status of its own) ends with a status above 0 and reads as a reproduction, since #517 types every failed exit as one. The statuses by which `env` and the manager say that a word did not run read `not started: set-up` instead. The job's output is kept nowhere, so the line `exited <n>` is all that stands of it | DH-15's control rows. A third typed outcome and a kept output come back with the first deployment that configures a command |
| L22 | A kill of the service inside the client's start call can leave a job's unit that starts behind the `lost` result. It runs inside the job's controls to its run limit and stays loaded until the manager is restarted | a loaded unit of a job's name whose directory holds `sent` (DH-10) |
| L24 | A check unit that does not start, at the first pass that holds a job, closes the sandbox until the service starts again. The service reads `healthy` meanwhile, each replay ends `not started: sandbox closed`, and each report states no reproduction | each job's `result` file; the reports. A second check behind a unit that did not start, and a line at the close, come back with a deployment that configures a command |

### 2.20 What waits, and what was weighed and not built

| What | Named by | Until then | What brings it back |
|---|---|---|---|
| The start of a job's unit: the reader of a request, a deployment's replay command with its checkouts, the job's unit behind the four controls, the read of its end with the result line's further forms, and the job's start check | row B-PR6; decision B10 | every job ends `not started: no command`, and a report states in plain words that no reproduction was made | a deployment that names a replay command with the checkouts it needs; a shadow report whose reading names the missing reproduction as a reason against the publishing grant; a rate of unsupported diagnoses over its threshold that a reproduction would have settled; an independent check that accepts no report without a reproduction. It comes back as an addition under this specification, with the placing of the checkouts named in it and a host-run line that reads the job's controls. Its design stands in this file under the lines "The design that waits" (sections 2.3 to 2.6, 2.19 and 4.1) |
| The protocol's cancel notice with a bounded wait | row B-PR7; OQ11 | the peer ends a session by ending its unit, which ends every process in it; the program's stores leave with the capped place; each call is the host's, settled or charged whatever the program does | a ruled place for a program's session store that outlives a unit; or DH-9 reading a process, a file or a call left behind |
| The peer's answer to a permission request | row B-PR7; OQ5 | the link rejects each request, as #509 states. Whether a session of the placed program finishes under rejection is unproven: no run has answered a prompt with a tool call | DH-22 reading a session that cannot finish under rejection |
| Resume of a program's session | row B-PR7; OQ11 | every session is fresh and finishes from the record and the prompt | a ruled place for a session store |
| An update read by its kind; a stream passed piece by piece; an error document for a host refusal | #509's rows on a placed program | updates are dropped; one whole stream a call; a refused call closes the connection | the placed program's updates showing a need; a program that waits past its timeouts; a program seen to repeat a request whose connection closed |
| The hold of the worker on a stop class | row B-PR9; #517's list | L6 | a deployed host's count of sessions started behind a refused credential |
| The removal of an ended task's session directory | row B-PR9 | L12 | DH-20's reading of the growth, or a pilot's count of tasks a day times the bound |
| The count of held `dst` bodies in the health document | #517's list | the two `accepted` figures | a deployment that sends other feeds and bundles under one process's life and cannot tell L10 from them |
| The first adapter of the failure-bundle port over stored events | decision B5; #517's list | #517's read (a) decodes the stored event's blob | a second road by which bundles reach the service, or a caller that reads a bundle through the trait |
| A key for the wait budget or the call cap; the call cap as a setting | follow-up rows; #517's list | the constants 0 and 32 | sessions cut at the cap, or a course that calls behind its replay |
| A key for the policy's output limit | none; weighed here | the limit is a constant beside the deadline (section 2.12) | a measured rate of output under which a deployment needs another limit than the constant |
| A check unit that tries one read and one write at a start | none; found by a review (OQ-D5) | L17: the controls are read on a host | a change of image, manager or unit file under which a control's line fails while the start check passes |
| A line of the service for a run that the worker ends | row B-PR7, read wider | L7: the trace | DH-20's count of such runs above 0 on the first host run with a cause that the trace did not tell |
| A bound on the kept waits of one take-in | a recorded condition | L15 | a deployed row of a take-in that serves more than a page of kept waits beside a late renewal |
| A reader of the held source's events | #517's list | they stand `Pending` (L11) | the first increment that gives a held feed a reader; the scan of an event for a credential and the source's limit on text that a stranger can write come with it |
| Host-run readings that left: a line of its own for a unit started from inside the service's unit; the counts of reports, of verdicts by word and of endings by each word | found by reviews | DH-17 holds the first as a clause | a stage's failure that cannot be read without one |
| A verb that raises a root's cap; a way back from a configured root | none; found by a review | L19: a fresh root | a shadow deployment that reaches its cap |
| The road by which the reason of a refused post is read; the time of a failed append taken where it failed | follow-up rows of the service | the health document's members as landed | a deployed host on which a refused post cannot be told from the document |
| The further files of a session (a read-only copy of the project at the bundle's build, the bundle's locators, a page of the job's log, the replay's standing) | #517's list | the prompt and the typed bundle with no locator | the placed program's sessions on the host run reading too little to judge (DH-17, DH-20); for the locators, the feeds' scan of an event for a credential as well |
| A provider call that keeps its task's lease, or one moved off the loop; a request in several frames; an index of trace entries by task; a second worker on one store | the brief of the increment | L3, L4, L13 | DH-20's call lengths; a reports read past its time; the ticket that lifts one worker a store |
| The rules of the in-memory conformance case moved into the shared sandbox suite | a landed decision | the adapter's own file asserts each rule with its wrong build (SJ-2, SJ-3, SJ-7) | a second real adapter of the sandbox port, or a fault of the new adapter that the in-memory case's rules would have caught and its own file did not |

**The six candidates of a first day.** A candidate enters only where it serves an open condition of the second, third or fourth milestone.

| # | Candidate | Enters | By which condition, or what brings it back |
|---|---|---|---|
| 1 | A word that makes a root, with a start that makes no data directory | no | no open condition names it. Back with its ruling as built and a deployed host's row that names it. U10 adds rows to a standing root and changes none, so the later form finds the same root |
| 2 | The line of a `restarts` alert with the grants and the rest's end, and a member of the health document that counts recorded alerts | no | no open condition names it; L5's read needs no new member. Back with a shadow deployment's count of tasks at rest with paid sessions behind them |
| 3 | The managed front's function as a crate of the workspace | no, a ticket beside this specification | the feeds' road to the second milestone's shadow report |
| 4 | The service's wiring of a provider | yes, in B-PR9b | the second milestone's conditions that the triage agent's package is accepted and that a shadow report stands |
| 5 | A check that no unit file and no service environment holds a name that starts `TOD_SESSION_TEST`; a credential scan of each event ahead of its post | the first, as DH-12; the second is a ticket of the feeds, which comes with the first increment that gives a held feed a reader | a deployment healthy in both regions, under the policy's rule `gate-fail-closed` |
| 6 | One documents ticket for the runbook | no | no open condition names it; the one sentence owed here is DH-21's health read. Back with an alert of a deployment that a person acted on from no written step |

## 3. What the code holds today (`EX`)

Each record is an implemented claim, found by a property pass over one surface (`/testing:property-discovery-and-catalog`): what the code at the commit named in the head does, or what a draft pull request holds at the head its section names. No test was run and no wrong build was tried, so each existing check is unaudited, and each record is a claim with its evidence and no proof. A record's semantics are one of always, always-or-unreached, sometimes, reachable and unreachable. "The commit read" is the commit named in the head. Section 3.5 holds the faults each record needs and what the passes leave open.

### 3.1 The sandbox port, the compute port and the kernel's tool-call path

The surface is the two ports of the core and the path of a tool call in the kernel: what the adapter of B-PR6a must answer (EX-S1 to EX-S10, EX-S17) and what the service's wiring rests on (EX-S11 to EX-S16, EX-S18 to EX-S20). Paths under `tests/` are in `crates/tod-kernel/` unless a crate is named; a case with no path stands under `acceptance::p5::`.

**EX-S1 `tool-wait-stands-before-submit`** (safety)
- Guarantee: at every `Sandbox::submit` that `run_tool` makes, the store holds an `Open` wait of the call's task under the submit's correlation id, with its call note.
- Quantification: every submit call that `run_tool` issues, by correlation id.
- Check (always): inside a wrapped `submit`, the row `Key::Wait(correlation)` reads `Open` with `task == lease.task` and the note at `call_note_id(Tool, correlation, created_at)` stands.
- Faults and enabling state: a kill or a takeover between the plan and the commit; eight version conflicts; a `Running` leased task.
- Evidence: `src/tools/mod.rs:112` to `134` (the commit, then the submit); `:130` returns before the submit on a failed commit.
- Existing check: the converse only, `tool_call_stops_leave_a_readable_record` (`commit_legs`: no commit, no job), `tests/acceptance_p5_tools.rs:3482`, unaudited. A read of the store from inside the submit: none found at the commit read (`in work`: case 2.7 of specification 517).
- Confidence: high. Open: none.

**EX-S2 `one-job-per-correlation-id`** (safety)
- Guarantee: within one adapter value, submits under one correlation id accept at most one job; the first accepted answers `New` and every later success `Duplicate`, whatever instance and command it names.
- Quantification: every correlation id, over all submit calls of one adapter value, overlapping calls included.
- Check (always): per id, count of `New` is at most 1, and no success follows an acceptance with `New`.
- Faults and enabling state: eight overlapping submits of one fresh id; a repeat on an ended instance; a lost response.
- Evidence: `crates/tod-core/src/ports/runner.rs:15` to `29`, `:1010`; `crates/tod-core/src/ports/sandbox.rs:195` (`admit`, one lock hold).
- Existing check: `conformance::sandbox::in_memory` through `submits_once`, `crates/tod-core/tests/conformance.rs:4351`; `repeat_answered_duplicate_starts_no_second_job`, `tests/acceptance_p5_takeover.rs:4841`; unaudited.
- Confidence: high. Open: the rule holds for one adapter value (decision 76); across a restart it is owed by a durable adapter (decision 288), and no check at the commit read reaches a second value over shared state.

**EX-S3 `failed-submit-accepts-nothing-and-cancels-the-wait`** (safety)
- Guarantee: a submit answered `Unavailable` or `Refused` accepted no job and left the id free, and `run_tool` then cancels the call's wait and returns that error.
- Quantification: every submit answered with either kind.
- Check (always): after the answer, `probe(Job(id))` reads `Gone` once reached and a later valid submit of the id answers `New`; in the kernel, the wait is `Cancelled` (or settled by another writer) and no job is listed for it.
- Faults and enabling state: authority out of reach; an instance that ended between the choice and the submit; a wrong version byte; conflicts on the cancel's commit.
- Evidence: `runner.rs:17`; `sandbox.rs:572` to `592` (suite step); `src/tools/mod.rs:135` to `140`, `:174`.
- Existing check: `conformance_recovery` ("an unavailable submit accepted nothing", `sandbox.rs:592`); `cancel_legs`, `cancel_contention_legs` in `tool_call_stops_leave_a_readable_record`; unaudited.
- Confidence: high. Open: an adapter that records a job and then answers `Unavailable` breaks this without any kernel check noticing; the suite's severed step is the one guard.

**EX-S4 `unknown-submit-keeps-the-wait-open`** (safety)
- Guarantee: after a submit answered `OutcomeUnknown`, `run_tool` returns the id, leaves the wait `Open` and makes no second submit in the verb.
- Quantification: every `run_tool` call whose submit answers `OutcomeUnknown`.
- Check (always): at return, the wait is `Open` and the adapter's record holds one submit call under the id.
- Faults and enabling state: a lost response behind an accepted job; a dropped request.
- Evidence: `src/tools/mod.rs:141`.
- Existing check: `submit_legs` (first two worlds) in `tool_call_stops_leave_a_readable_record`, unaudited.
- Confidence: high. Open: none.

**EX-S5 `command-version-gate`** (safety)
- Guarantee: an input that is empty, or whose byte 0 is not 1, or that is longer than 1,048,581 bytes, is refused by `run_tool` with nothing written; the port refuses an empty or wrong-version command and accepts the one-byte command `[1]`.
- Quantification: every `run_tool` call and every `submit` call.
- Check (always): for such an input, no wait, note, blob, provision or submit follows; for `[COMMAND_V1]` on a live instance the port answers `New`.
- Faults and enabling state: none; inputs at the bound and one byte past it.
- Evidence: `src/tools/mod.rs:97`; `sandbox.rs:211` to `216`, `:512` to `525`.
- Existing check: `refusal_legs`; `tool_command_past_the_frame_bound_is_refused_at_admission`, `tests/acceptance_p5_tools.rs:3521`; `the_recovery_suite_fails_a_sandbox_that_runs_a_command_of_another_version` (`sandbox.rs` tests); unaudited.
- Confidence: high. Open: the port gives an adapter no refusal for a version 1 body it cannot run; such a body is accepted.

**EX-S6 `probe-unknown-is-never-gone`** (safety)
- Guarantee: a probe that did not reach the authority answers `Unknown`; the kernel submits again or cancels only on `Gone`.
- Quantification: every probe while the authority is out of reach; every served call.
- Check (always): severed, every `probe` equals `Unknown`; `serve_call` writes and submits nothing unless `report.presence == Gone`.
- Faults and enabling state: authority out of reach for a held job, a never-submitted job and an ended instance.
- Evidence: `sandbox.rs:120` to `130`, `:414`; `src/tools/mod.rs:213`, `:260`.
- Existing check: `conformance_recovery` (`sandbox.rs:563`, `:640`); `the_recovery_suite_fails_a_failed_probe_mapped_to_gone`; `resource_recovery_declared_unknown_distinct`, `tests/acceptance_p5_tools.rs:3452`; unaudited.
- Confidence: high. Open: "A probe of `Unknown` that lasts" is left open by decision 288.

**EX-S7 `instance-handles-are-unique-and-an-end-is-final`** (safety)
- Guarantee: every `provision` issues a handle that names no other instance of the backend, live or ended; an ended instance stays ended, and a late `release` ends no other instance.
- Quantification: every handle of one backend's history; every probe of a resource of an ended instance while reached.
- Check (always): the issued handles are pairwise distinct; after an end, `probe` is `Gone` (or `Unknown` out of reach) for good and `release` answers `Ok(())`.
- Faults and enabling state: release then provision; a reap at the limit; an unknown provision.
- Evidence: `crates/tod-core/src/ports/compute.rs:34` to `48`, `:183`; `sandbox.rs:652`.
- Existing check: `conformance::compute::in_memory`, `crates/tod-core/tests/conformance.rs:99`; `conformance_recovery` last step; unaudited.
- Confidence: high for one value. Open: "across adapter values and restarts" is the port's word and no check at the commit read reopens a backend.

**EX-S8 `held-lists-exactly-the-live-instances`** (safety)
- Guarantee: `held(owner)` lists the owner's instances that are neither released nor ended, each with its `until`, in handle order, and compares no time; the kernel reads a failed `held` as `Unavailable`, never as an empty list.
- Quantification: every `held` read after each provision and release; every kernel read of `held`.
- Check (always): `held(owner)` equals the model's live set for that owner; on a failed `held`, `run_tool`, the waking pass and the walk write nothing and submit nothing.
- Faults and enabling state: a failed `held`; a release that reports success and leaves the instance.
- Evidence: `compute.rs:50` to `53`, `:231`; `src/tools/mod.rs:151`, `:249`.
- Existing check: compute suite; `the_compute_suite_fails_a_released_instance_in_held`; `port_legs`; `failed_instance_read_ends_the_wake_with_no_submit_and_no_cancel`, `failed_instance_read_in_a_walk_cancels_nothing`, `tests/acceptance_p5_takeover.rs:5159`, `:7124`; unaudited.
- Confidence: high. Open: the kernel reads an instance missing from `held` as lost and cancels its call's wait (decision 288), so a backend that omits a live instance loses the call.

**EX-S9 `a-call-at-the-limit-is-refused`** (safety, with a liveness dependence)
- Guarantee: while `held` lists an instance of the task with `until <= now` on the store's clock, `run_tool` answers `Unavailable` and provisions, stores and submits nothing.
- Quantification: every `run_tool` call in that state.
- Check (always): no provision, blob, wait, note or submit follows such a call.
- Faults and enabling state: the store's clock at or past the limit while the backend has not ended the instance; a usable instance beside it.
- Evidence: `src/tools/mod.rs:152`; decision `81-run-tool-...`, "A call at the limit".
- Existing check: `sandbox_has_owner_limit_and_release`, `an_instance_past_its_limit_refuses_a_call_beside_a_usable_one`, `tests/acceptance_p5_tools.rs:3466`, `:3472`; unaudited.
- Confidence: high. Open: the task's later calls proceed only once the backend ends the instance; over the in-memory compute nothing on the service path calls `reap`; how a real backend's clock relates to the store's clock is unstated.

**EX-S10 `wait-deadline-equals-instance-limit`** (safety)
- Guarantee: a tool wait's deadline equals the `until` of the instance its job was submitted to, and the kernel finds a stored call's instance by that equality.
- Quantification: every tool wait.
- Check (always): `wait.deadline == until` of the submit's instance; `instance_of(wait)` returns an instance of that `until` or none.
- Faults and enabling state: a reused instance; two instances of one task with one limit.
- Evidence: `src/tools/mod.rs:120`, `:248` to `252`.
- Existing check: `sandbox_has_owner_limit_and_release` ("the limit is the wait's deadline", `tests/acceptance_p5_tools.rs:2741`), `fields_legs`; unaudited.
- Confidence: high. Open: with two instances of one limit the repeat names the greatest handle, which may be a sibling (decision 288).

**EX-S11 `a-wait-settles-once`** (safety)
- Guarantee: a wait leaves `Open` once, to `Completed`, `TimedOut` or `Cancelled`; a completion or a timeout offered later changes no wait, task or operation, and a late completion's event ends `Handled`.
- Quantification: every wait, over all settlements offered to it.
- Check (always): per wait, at most one state change, and the settled row's store version never moves.
- Faults and enabling state: a result after a timeout or a cancel; a takeover between two settlers.
- Evidence: `src/tasks/mod.rs:652` to `731`; `machines::wait` of the core.
- Existing check: sealed `invariant::i3::first_settlement_wins`, `invariant::i3::takeover_settles_same_wait_once`, `crates/tod-core/tests/invariants.rs:3022`, `:3217`; `acceptance::p3::due_wait_times_out_once`, `tests/acceptance_p3.rs:1259`; unaudited. Confidence: high. Open: none.

**EX-S12 `one-delivery-key-stores-one-event`** (safety)
- Guarantee: a second arrival of one delivery key on one source stores no second event, and puts no blob where the stored event's payload stands; an arrival under another key that carries a settled wait's correlation id is stored as its own event and ends `Handled`.
- Quantification: every arrival, by source and delivery key.
- Check (always): at most one event row for each `DeliveryId`; the intake's outcome counts the repeat as a duplicate.
- Faults and enabling state: an append repeated behind a kill; a redelivery.
- Evidence: `src/intake/mod.rs:181` to `213`, `:284`.
- Existing check: `a_duplicate_arrival_stores_no_event_and_puts_no_blob`, `tests/verbs.rs:4522`; unaudited. Confidence: high. Open: a result's key is the adapter's own form; a source that also takes senders' keys shares one key space with it.

**EX-S13 `no-timeout-ahead-of-a-stored-or-unread-result`** (safety)
- Guarantee: a due tool wait is stored `TimedOut` only where no stored completion of it stands, none was deferred in the same take-in, and every listed source has been read to the position noted at the wait's first due sight; a result stored first settles it `Completed`, also past the deadline.
- Quantification: every wait that reaches its deadline `Open`.
- Check (always): for each wait stored `TimedOut`, no event of its correlation id and compartment stood in a listed source at or before the noted positions when the timeout committed.
- Faults and enabling state: a backlog behind the chunk bound; a failed read of a source or of its last position; a kill.
- Evidence: `src/worker/inbox.rs:250` to `309`, `:315`; decision 480.
- Existing check: `claim_behind_each_chunk::a_due_wait_times_out_once_the_take_reaches_the_position_of_its_first_due_sight`, `::a_sweep_under_faults_times_out_no_wait_whose_answer_came_ahead_of_its_deadline`, `::a_failed_last_holds_the_timeout_and_is_told_by_the_source_s_health`, `tests/acceptance_p5_loop.rs:8785`, `:10109`, `:8575`; unaudited. Confidence: medium (the note logic is long and was read once). Open: a result that reaches no listed source never settles its wait.

**EX-S14 `a-completion-settles-only-in-its-wait-s-compartment`** (safety)
- Guarantee: an event of another compartment than the wait, or bound to another task, settles nothing (`NotCorrelated`, `WrongTask`).
- Quantification: every completion offered to a wait.
- Check (always): a wait changes state by a completion only where `event.compartment == wait.compartment` and `event.task` is `None` or the wait's task.
- Faults and enabling state: a result appended under a source of another scope.
- Evidence: `src/tasks/mod.rs:50` to `58`.
- Existing check: `acceptance::p6::completion_of_another_compartment_settles_no_wait`, `tests/acceptance_p6.rs:3661`; unaudited. Confidence: high. Open: which source a deployed result goes through.

**EX-S15 `a-cancel-stops-no-job-and-releases-no-instance`** (safety, existing behavior and a limit)
- Guarantee: cancelling a task stores its open tool waits `Cancelled` and calls neither port; the job and its instance stand, and the job's later result ends `Handled` with no other row changed.
- Quantification: every `cancel_task` and every other writer of `Cancelled`.
- Check (always): across a cancel the adapter's submit record and the compute's live set are unchanged; a later completion answers `AlreadySettled(Cancelled)`.
- Faults and enabling state: a cancel while the job runs; a result behind the cancel.
- Evidence: `src/tasks/mod.rs:746` to `800`; `src/tools/mod.rs:174`, `:318`; no `Compute::release` call in the kernel.
- Existing check: `acceptance::p3::cancel_reaches_task_tree`, `tests/acceptance_p3.rs:2000` (the waits); for the two ports staying uncalled: none found. Confidence: high, from the code. Open: a real job of a cancelled task runs to its own limit.

**EX-S16 `a-gone-call-is-submitted-again-or-cancelled-never-both`** (safety, with a coverage witness)
- Guarantee: for an `Open` tool wait whose job probes `Gone`, one serving pass makes at most one submit of the stored command under the stored id (the task holds a live instance of the wait's limit, ahead of it) or one cancel (it holds none, no stored completion answers the wait and, in the waking pass, the worker has nothing unread), and nothing where the probe reads `Live` or `Unknown`.
- Quantification: every open tool wait at each waking pass and each walk page.
- Check (always): per pass and wait, submits plus cancels is at most 1; the submitted bytes hash to the call note's body; the wait stays `Open` behind a submit. Check (sometimes): a history reaches "wait `Open`, job `Gone`" through a kill between the commit and the submit.
- Faults and enabling state: that kill; a restart over adapters that lost their state; a lost first submit; a failed `held`; a missing command blob.
- Evidence: `src/tools/mod.rs:206` to `309`; `src/worker/mod.rs:559`; `src/worker/inbox.rs:147`; decisions 288, 492, 501.
- Existing check: `waking_pass_submits_a_stored_tool_call_whose_job_is_gone`, `stored_call_with_no_live_instance_of_its_limit_is_cancelled`, `next_walk_submits_a_parked_call_whose_first_submit_was_lost`, `restarted_host_cancels_a_parked_call_and_the_task_finishes`, `tests/acceptance_p5_takeover.rs:4623`, `:4956`, `:6085`, `:5823`; unaudited. Confidence: medium. Open: decision 288's limits 6 and 14 (two workers; a cancel behind the last check) are stated and unguarded.

**EX-S17 `a-log-read-is-bounded-contiguous-and-stable`** (safety)
- Guarantee: `log(job, from, max)` returns at most `max` contiguous bytes from `from` with `next == from + len`; a byte at an offset never changes; a `from` past the end is `Refused`, also with `max` 0; the relay asks at most 262,122 stored bytes a read and its reply fits one frame.
- Quantification: every `log` call; every pair of reads of one job that overlap.
- Check (always): `bytes.len() <= max`; overlapping reads agree byte for byte; the rendered reply passes `fits_one_frame`.
- Faults and enabling state: a job that appends between two reads; authority out of reach; an offset of `u64::MAX`.
- Evidence: `sandbox.rs:104` to `113`, `:372` to `393`; `src/worker/relay.rs:428` to `441`; `crates/tod-core/src/run.rs:31` to `34`.
- Existing check: `conformance::sandbox::in_memory` (offset rows); `a_long_log_is_read_in_cut_pages`, `a_read_renders_at_most_max_stored_bytes`, `tests/acceptance_p5_result.rs:238`, `:290`; `tool_job_outlives_its_session`; unaudited. Confidence: high. Open: the port bounds a read and no log's total size; nothing at the commit read bounds what a job writes.

**EX-S18 `a-job-s-log-reaches-only-its-task-as-a-labeled-result`** (safety)
- Guarantee: `job_log` returns bytes only under the lease of the task that owns the wait, with task, wait and note in one compartment and a chain that reads it, checked again behind the sandbox's read; the relay hands them to a run only inside `<tool_result source="job <id>">` with `<` and `>` escaped.
- Quantification: every `JobRead` with `max > 0`.
- Check (always): a read under another task's lease, another compartment, a withheld grant or a row changed behind the read returns no log byte; every `RunReply::JobLog` body equals `render_tool_result(job, stored)`.
- Faults and enabling state: a takeover or a grant change during the sandbox's read; a planted tag in the output.
- Evidence: `src/tools/mod.rs:420` to `491`; `src/worker/relay.rs:415`; `run.rs:41` to `60`.
- Existing check: `job_log_requires_an_effective_read_grant`, `job_log_fails_closed_if_the_task_cannot_be_revalidated`, `tests/acceptance_p5_tools.rs:3511`, `:3516`; `job_of_another_task_is_refused`, `tests/acceptance_p5_takeover.rs:4165`; `tool_result_is_labeled_and_escaped`, `tests/acceptance_p5_result.rs:185`; unaudited. Confidence: high. Open: the port refuses a log once the job's instance ended, so a log is readable for at most the instance's term.

**EX-S19 `a-tool-call-marks-its-task-exposed-and-the-kernel-runs-nothing`** (safety)
- Guarantee: the commit of a tool call sets `exposed` on the task row, and a send of a task that holds `exposed` and `read_private` is held; no code of the core or the kernel starts a process or reads a command behind byte 0.
- Quantification: every committed tool call; every dispatch of such a task.
- Check (always): behind the commit `task.exposed` is true, and a dispatch of a task with both facts is deferred. Check (unreachable): a process start on the tool path of `tod-core` or `tod-kernel`.
- Faults and enabling state: an instruction planted in a job's output beside a private read.
- Evidence: `src/tools/mod.rs:122`; `src/gate/mod.rs:70`; `Command::new` in `crates/tod-core/src` and `crates/tod-kernel/src`: `not found`.
- Existing check: `tool_result_sets_exposure_and_nothing_else`, `planted_tool_result_beside_a_private_read_sends_nothing`, `tests/acceptance_p5_tools.rs:3494`, `:3499`; unaudited. For what a job may reach (network, credentials, files, environment): none found, and the ports hold no sentence on it. Confidence: high. Open: containment is wholly the adapter's, and no existing property covers it.

**EX-S20 `a-pause-stops-claims-and-the-walk-and-no-held-run-s-tool-call`** (safety, existing behavior)
- Guarantee: under the store's pause `claim` answers `Paused` and the walk of open calls probes, submits and cancels nothing; `run_tool` under a lease granted earlier proceeds, and the waking pass reads no pause.
- Quantification: every `claim`, walk and `run_tool` while the store's scope row holds a pause time.
- Check (always): paused, no new lease and no port call from the walk. Check (reachable): a held run's `run_tool` commits and submits under the pause.
- Faults and enabling state: a pause that lands while a run is held; a pause between the walk's read and its page.
- Evidence: `src/leases/mod.rs:79` to `85`; `src/worker/inbox.rs:163`; `crates/tod/src/serve/run.rs:80`; decisions 82, 215, 216, 288.
- Existing check: `walk_visits_no_call_under_the_stores_pause`, `tests/acceptance_p5_takeover.rs:7814`; `acceptance::p8::a_pause_changes_no_other_verb`, `tests/acceptance_p8_alerts.rs:1556`; unaudited. Confidence: high. Open: decision 216 says "the first peer that makes one returns to this question"; the wiring of a peer that makes tool calls is that point.


### 3.2 The child path of a wrapped program

The surface is the child path as #509 publishes it and as the draft pull requests of #512 and #513 build it: the link's files at the head `4238c99c7bb41a35c0d668c603893c1563b8f6a7`, the peer's at `15650a704d50ab8ebd2e635db3dd5e0e33debb88`. Each published sentence is a claim under test. Where a draft moves, the ticket follows the landed form and says so. Paths are under `crates/tod/`.

**EX-C1 `program-environment-is-the-configured-pairs`.** The program's environment holds the configured pairs alone, with the port in place of `{port}`.
- Quantification and check: for every program a link starts and every variable name. `always`: the program's environment equals the pairs plus the names its own shell adds, and `TOD_SESSION_TEST_NO_UNIT` is absent.
- Faults and state: a variable set on the link (the peer sets one); a started program.
- Evidence: `src/link/run.rs:66` to `79` (`env_clear()`, `.envs(pairs...)`); `src/session.rs:43` to `48` returns words and no pair.
- Existing check: `the_link_runs_one_prompt_with_a_program_that_holds_its_pairs_and_pipes_alone` (`tests/link.rs:265`, `judge` at 294); `a_launch_makes_two_private_directories_and_returns_the_peers_words_alone` (`tests/session.rs:82`). `unaudited`.
- Confidence: high for the built form. Open: "no pair holds a credential" is stated only, and the words are readable by every local user.

**EX-C2 `program-holds-its-streams-alone`.** The program holds two pipes and the null device, and no socket or pipe of the link or the peer.
- Quantification and check: every descriptor of the program. `always`: its descriptors are 0, 1, 2 (and 9 in the scripted program's shell), none a socket, none a frame pipe or the run's pipe.
- Faults and state: a host descriptor above 2 with close-on-exec clear; the listener bound ahead of the program's start.
- Evidence: `src/link/run.rs:75` to `77`; `src/peer/mod.rs:250` to `259`.
- Existing check: `judge_descriptors` (`tests/link/agent.rs:207`) in case 7.1 and in `one_session_takes_its_task_from_the_wake_to_done_through_every_process` (`tests/start/wired.rs:197`). `unaudited`. The body of 516 says that with descriptor 3 a build that leaks the listener's socket stayed green, which is why the program uses 9.
- Confidence: medium.

**EX-C3 `no-header-leaves-the-link`.** No byte of a request's header reaches a frame, a line or an answer.
- Quantification and check: every request the listener reads. `always`: the call frame equals the request's body, byte for byte.
- Faults and state: a request that carries a key header.
- Evidence: `src/link/http.rs:67` to `88` keeps `head.method()`, `head.target()` and `framing(head)` alone.
- Existing check: `a_post_becomes_one_call_frame_and_its_answer_frame_a_200` (`tests/link.rs:117`); its helper `post` (94) sends `x-api-key: a-key`. `unaudited`. A header written to another place than the frame: none found.
- Confidence: high.

**EX-C4 `listener-on-loopback-alone`.** The listener binds `127.0.0.1` at a port the system chooses, and the package holds one bind site.
- Quantification and check: every started link. `always`: a connection to `127.0.0.2` at the port is refused; the workspace's sources hold exactly two bind calls.
- Faults and state: a held answer, so the listener stands while the probe runs.
- Evidence: `src/link/http.rs:23` to `27`.
- Existing check: case 7.1 (`tests/link.rs:317`); `two_listeners_stand_at_once_each_on_a_port_of_its_own` (191); `ls_1_one_bind_site::one_bind_call_stands_in_the_workspaces_sources` (`crates/tod-listener-https/tests/listener.rs`). `unaudited`.
- Confidence: high. Open: no caller check stands (OQ-C5).

**EX-C5 `answer-is-one-whole-body`.** Every answer is status 200, 400 or 413 with three fixed headers and one whole body, and then the close.
- Quantification and check: every answer. `always`: the status is one of the three; the headers are exactly `connection: close`, `content-length`, `content-type: application/json`; a 200's body equals the answer frame's bytes.
- Faults and state: each refused request form; a stated length over `BODY_MAX`; a body withheld.
- Evidence: `src/link/http.rs:90` to `97`.
- Existing check: `assert_answer` (`tests/link.rs:98`) in cases 6.3, 6.5, 6.6 and `a_stated_length_past_32_bits_and_the_greatest_one_read_413_with_no_frame` (159). `unaudited`. "No other status": none found (a review rule).
- Confidence: high.

**EX-C6 `one-request-at-a-time`.** At most one call frame is outstanding, and an answer reaches the connection of its own call.
- Quantification and check: every pair of connections. `always`: no second call frame is written before the answer frame of the first is taken; no answer is written to a later connection.
- Faults and state: a client that closes ahead of its answer; two connections at once; an answer frame with no call outstanding.
- Evidence: `src/link/http.rs:37` to `57` (one accept loop, the mark, a channel of one place).
- Existing check: `an_answer_with_no_call_outstanding_ends_the_reader_of_answers` (`tests/link.rs:175`) for the third fault. For the first two: `none found`; 512 leaves case 6.7 out, and two of the probe's wrong builds stay green ("a second call frame goes out while one is outstanding", "a late answer is handed to the next call").
- Confidence: medium, by reading.

**EX-C7 `link-frames-whole-and-none-behind-the-end`.** Each frame of the link is written whole, and no frame follows the end frame.
- Quantification and check: every history of the link's output. `always`: the bytes behind an end frame are the output's end.
- Faults and state: a post that races the turn's end.
- Evidence: `src/link/run.rs:89` to `103` (the guard lives to the exit); `src/link/http.rs:45` to `49`.
- Existing check: case 7.1 reads `Err(FrameFault::Cut)` behind the end frame (`tests/link.rs:287`), one history with no race. For the race: `none found`; the probe's wrong build "the output's lock is released behind the end frame and ahead of the exit" stays green.
- Confidence: medium.

**EX-C8 `frame-bound-judged-before-a-buffer`.** A reader judges the kind and the stated length against the kind's bound before it makes a buffer.
- Quantification and check: every frame header. `always`: an unknown kind, a kind of the other direction and a length outside its bound are refused with no body byte read.
- Faults and state: a header alone; a cut header; a cut body; an unknown kind byte.
- Evidence: `src/link/frame.rs:82` to `96`.
- Existing check: `each_kind_is_read_inside_its_bound_and_refused_from_its_header_outside` (`src/link/frame.rs:102`); `each_of_the_six_ends_reads_as_itself_and_a_seventh_byte_is_refused` (145). `unaudited`. The probe's wrong build "the frame reader makes its buffer at the stated length ahead of the judgment" stays green.
- Confidence: high for the order, by reading.

**EX-C9 `peer-takes-one-frame-at-a-time`.** The peer holds at most one frame of the link, and a frame out of its form or order ends the session with no step.
- Quantification and check: every state of the loop. `always`: a frame fault is followed by the hosting's end, no request and `Ended::NoStep`.
- Faults and state: a length over the bound with a good frame behind it; one byte behind an end frame with the output held open; a writer blocked on a full pipe.
- Evidence: `src/peer/mod.rs:106` to `114`, `123` to `140`.
- Existing check: `a_frame_out_of_its_bound_and_bytes_behind_the_end_frame_end_the_session` (`tests/start/peer_loop.rs:335`). `unaudited`. That the loop never reads ahead: `none found` (a review rule of 509, section 5.4).
- Confidence: high.

**EX-C10 `body-crosses-whole`.** A body and an answer cross the peer whole, and the peer reads no byte of one.
- Quantification and check: every call frame. `always`: the forwarded body equals the posted body, and the program reads the provider's answer bytes.
- Faults and state: a body of `BODY_MAX` bytes; an answer that is no UTF-8.
- Evidence: `src/peer/mod.rs:108` to `109` and `128`.
- Existing check: `a_session_of_three_calls_ends_the_link_and_then_commits_one_finishing_step` (`tests/start/peer_loop.rs:245`); case 11.1, `assert_records` (`tests/start/wired.rs:136`). `unaudited`. "Reads no byte": `none found` (a review rule).
- Confidence: high.

**EX-C11 `one-provider-call-a-call-frame`.** Each call frame makes one `ProviderCall`, and two only where the first reply is `Busy`.
- Quantification and check: every call frame. `always`: one or two requests with equal bodies, and the provider reads each body once.
- Faults and state: `Refused(Busy)` once and twice.
- Evidence: `src/peer/mod.rs:131` to `133`; `Asked::again` (73).
- Existing check: `a_busy_call_is_asked_once_more_and_every_other_refusal_ends_the_session` (`tests/start/peer_loop.rs:269`), rows 1 and 2; case 11.1's `forwards()`. `unaudited`. That a `Busy` call was not sent is #239's sentence, read here in no case.
- Confidence: high.

**EX-C12 `one-refusal-ends-the-session`.** A refusing reply ends the child and the session, with nothing written to the link and no waiting frame served.
- Quantification and check: every refusal but a first `Busy`. `always`: the hosting ends once, no request follows, and the end is `NoStep`, also where a valid end frame waits.
- Faults and state: `Recover(Compact)`, `Recover(BackOff)`, `Recover(Retry)`, `Denied`, `Invalid`, `OutcomeUnknown`, the input's end, each with a second frame written.
- Evidence: `src/peer/mod.rs:134` to `152`.
- Existing check: the same case, rows 3 to 9. `unaudited`.
- Confidence: high.

**EX-C13 `task-ends-only-from-a-checked-document`.** A `CommitStep` is sent only behind the end `end_turn` and a document that is one JSON object whose one member `act` is `quiet`.
- Quantification and check: every session. `always`: a sent `CommitStep` implies a passed `check`; `unreachable`: a `CommitStep` on any other road of the loop.
- Faults and state: each other end of a turn; each malformed document; each other act; an output that ends with no end frame.
- Evidence: `src/peer/document.rs:23` to `40`; `src/peer/mod.rs:89` to `92` and `205` to `219`.
- Existing check: the four unit cases of `src/peer/document.rs` (48, 56, 70, 85); `a_failed_turn_and_an_output_that_ends_with_no_end_frame_commit_no_step` (`tests/start/peer_loop.rs:309`). `unaudited`. `Form` and `Act` through the loop: `none found`.
- Confidence: high.

**EX-C14 `child-ends-ahead-of-the-last-request`.** The peer sends its `CommitStep` only behind the link's exit, and ends the child ahead of every exit of its own.
- Quantification and check: every ending. `always`: in the loop's log the hosting's end stands ahead of the step, and the one-byte read behind the end frame returned the output's end.
- Faults and state: bytes behind an end frame; a link blocked on a full pipe; a link that left ahead of its answer; a kill of the peer between the end frame and the step.
- Evidence: `src/peer/mod.rs:147` to `163`.
- Existing check: case 10.1 (`tests/start/peer_loop.rs:245`); `an_answer_to_a_link_that_left_changes_nothing_and_its_end_frame_decides` (349); `a_fresh_session_finishes_behind_a_kill_of_the_peer_ahead_of_its_step` (`tests/start/wired.rs:253`). `unaudited`. That the peer sends no signal: `none found`.
- Confidence: high.

**EX-C15 `inputs-end-ends-the-program`.** At its input's end the link kills the program and exits, with no frame written and no wait.
- Quantification and check: every phase of the link. `always`: behind the input's end the program and the link end inside the case's guard, and the output holds no further frame.
- Faults and state: the input's end while a call waits for its answer, while a body is read, and while a call frame waits on a full output.
- Evidence: `src/link/run.rs:107` to `111`; `src/link/http.rs:40` to `43`.
- Existing check: `the_inputs_end_ends_the_program_and_the_link_in_a_call_and_in_a_bodys_read` (`tests/link.rs:368`); `the_inputs_end_ends_the_link_while_a_call_frame_waits_on_a_full_output` (396). `unaudited`. The body of 516 names a limit of the second row. That the program's descendants ended: `none found` (stated only).
- Confidence: medium.

**EX-C16 `live-launch-is-refused`.** Without the test variable at `1`, the link binds and starts nothing and the peer hosts nothing.
- Quantification and check: every value of the variable but `1`. `always`: the link writes its fixed line, no frame, and exits failed; the peer sends `WakeContext` alone, writes its fixed line and exits failed. `unreachable`: the bind or a child's start on that road.
- Faults and state: the variable absent, at `0`, at the empty text.
- Evidence: `src/main.rs:26` to `28`; `src/link/run.rs:37` to `39`; `src/peer/mod.rs:187` to `189`.
- Existing check: `the_link_starts_nothing_where_the_test_variable_does_not_hold_1` (`tests/link.rs:442`); `the_test_variable_is_judged_ahead_of_every_act_that_takes_a_descriptor` (`tests/link_unstarted.rs:15`); `the_built_peer_hosts_nothing_where_the_test_variable_does_not_hold_1` (`tests/start/peer_loop.rs:358`); `the_sources_read_the_environment_by_the_closed_list_alone` (`tests/serve.rs`, `tests/serve_parts.rs`). `unaudited`. The refusal of `peer` in a default build: `none found`.
- Confidence: high.

**EX-C17 `front-asks-three-requests-and-admits-nothing`.** The front writes three requests in order, advertises no capability, rejects each permission, refuses each other request, and writes no cancel.
- Quantification and check: every turn. `always`: for the fixed inputs the lines written equal the eight lines of #509's KTD12; a notification draws no line.
- Faults and state: a notification in each phase; a response under another id; a permission request with and without a rejecting option; a program that advertises resume.
- Evidence: `src/link/acp/front.rs:30` to `38`, `86` to `96`, `157` to `172`.
- Existing check: `one_turn_writes_the_three_requests_and_the_five_answers_byte_for_byte` (`tests/link_acp.rs:50`); `a_notification_in_each_phase_and_a_response_under_another_id_are_dropped` (94); `a_permission_request_with_reject_always_alone_selects_that_option` (279). `unaudited`. A program that advertises resume and still reads `session/new`: `none found`.
- Confidence: high.

**EX-C18 `errors-are-constants`.** No line and no document of the link or the peer holds a byte of the program, and the program's error stream is dropped.
- Quantification and check: every line on a standard error and every error document. `always`: each is one of the fixed texts (four lines of `Unstarted`, two of `Ended`, the usage texts, two documents).
- Faults and state: a failed turn; a program that writes to its standard error; a refused request.
- Evidence: `src/link/run.rs:24` to `34`, `77`; `src/peer/mod.rs:40` to `48`, `258`; `src/link/http.rs:14` to `21`.
- Existing check: cases 7.6 and 10.8 compare the two fixed lines, and cases 6.5 and 6.6 the two documents. `unaudited`. That no other text can be written: `none found`.
- Confidence: medium.

**EX-C19 `fresh-session-reads-nothing-of-a-dead-one`.** A launch remakes both directories of the task, so a fresh session starts from the record and the prompt alone.
- Quantification and check: every launch behind an earlier session. `always`: behind the launch the session directory holds `prompt.md` alone and the working place is empty; behind each kill a fresh session finishes the task.
- Faults and state: files of an earlier session at both paths; a symbolic link at the task's path; a kill of the peer or the link inside a call; a kill ahead of the step.
- Evidence: `src/session.rs:51` to `62`.
- Existing check: `a_launch_remakes_the_directories_of_an_earlier_session` (`tests/session.rs:114`); `a_symbolic_link_at_the_tasks_path_is_removed_and_its_target_keeps_its_files` (127); the three kill cases (`tests/start/wired.rs:227`, `241`, `253`). `unaudited`. A live process of a dead session that writes into the remade place: `none found` (stated only).
- Confidence: high.

**EX-C20 `model-and-limit-are-the-policys`.** Each provider call of a session is forwarded with the worker's policy's model and output limit, whatever the body names.
- Quantification and check: every forward of a session. `always`: the forward's `model` and `max_output` equal the policy's.
- Faults and state: a body that names another model, a higher limit or a stream.
- Evidence (`code`, the commit read): `ProviderRequest { body, model, max_output }` (`crates/tod-core/src/ports/model_access.rs:34`); the relay's provider arm (`crates/tod-kernel/src/worker/relay.rs:208`).
- Existing check: in the child path's drafts `none found`: issue 513 writes case 11.1 "without the clause \"with the policy's model and limit\"". At the commit read, `a_provider_call_quotes_and_forwards_its_policy_s_limit` (`crates/tod-kernel/tests/acceptance_p5_model.rs:5546`), `unaudited`.
- Confidence: medium.


### 3.3 The service and the forced model path

The surface is the service of #209 at the commit read, where B-PR9a and B-PR9b touch it, and the rules of the forced model path (#239, #241, #242) that face the service. Paths are under `crates/tod/` unless a crate is named.

**EX-V1 `refused-line-touches-no-path`.** Every line outside the admitted form ends at status 2 with the usage line before the root is touched.
- Quantification: every word list for which `args::parse` returns `Usage`, over an absent root and a standing one.
- Check (always): `entry` returns 2, standard error holds `args::USAGE`, and the listing and bytes under the root are equal before and after.
- Faults and state: none; a standing healthy root as the enabling state, so "untouched" is observable.
- Evidence: `src/serve.rs:259-262`; `src/serve/args.rs:95-122`. Existing check: `each_refused_line_ends_at_status_2_before_any_path_is_touched` (`tests/serve.rs:729`), `a_refused_line_over_a_standing_root_leaves_the_health_file_and_data_as_they_stand` (`tests/serve.rs:4221`); `unaudited`. Confidence: high. Open: new configuration keys of the wiring ticket need a row each in the refused lines.

**EX-V2 `one-process-a-root`.** At most one service process holds a root, and it steps one worker.
- Quantification: every pair of starts on one root that overlap in time.
- Check (always): the later start returns 1 with "another process holds the root", writes no file and opens no store; `leases_held` is 0 or 1.
- Faults and state: a live holder; a killed holder (the lock passes on).
- Evidence: `src/serve/wire.rs:132-139`; `src/serve/run.rs:70`, `103-105`. Existing check: `a_second_start_beside_a_live_holder_ends_at_status_1_and_writes_and_opens_nothing` (`tests/serve.rs:8983`), `a_killed_holder_leaves_its_lease_to_the_next_process_and_a_stopped_holder_keeps_it` (`tests/serve.rs:9141`); `unaudited`. Confidence: high for one host. Open: two roots on two hosts over one copied store are outside any lock.

**EX-V3 `start-settles-in-one-state`.** A start ends in exactly one state of a closed set, and the health file's status never returns from `unhealthy` to `healthy` in one process.
- Quantification: every start; every sequence of `HealthFile::write` calls.
- Check (always): the outcome is one of usage (2), a refusal ahead of the first health write (1), `unhealthy` with one reason of `stores`, `spool`, `sink`, `listener`, `gate` (1), the unwired gate (`unhealthy`, `gate`, process up), or `healthy`; `follows(last, next)` holds for every write.
- Faults and state: each part that does not open; each reference absent, unread or refused; a taken port; a failed write of the file.
- Evidence: `src/serve/health.rs:288-297`; `src/serve.rs:252-340`; `src/serve/wire.rs:109-178`. Existing check: `a_status_out_of_order_is_refused_and_leaves_the_file` (`tests/serve_parts.rs:3007`), `a_data_that_does_not_open_ends_unhealthy_at_status_1_and_all_parts_open_settle_healthy` (`tests/serve.rs:4258`), `the_unwired_start_writes_starting_then_unhealthy_with_gate_and_no_version_reads_healthy` (`tests/serve.rs:7950`); `unaudited`. Confidence: high. Open: `connections` has no writer at the commit read; a start refusal for a missing policy or a cap of 0 has no reason word yet.

**EX-V4 `no-handler-ahead-of-settled`.** No intake or operator request is served before the settled write of the health file.
- Quantification: every admitted `POST /v1/intake` and `POST /v1/operator` that arrives before `settled_flag` is set.
- Check (always): the answer is 503 with 0 bytes, the spool's last position is unchanged and no store call was made.
- Faults and state: a request inside the window between `listener.serve` and the settled write (a stop point holds the start there).
- Evidence: `src/serve/endpoints/mod.rs:38-41`; `src/serve.rs:313-324`. Existing check: `ahead_of_the_settled_write_a_post_reads_503_and_behind_the_start_line_its_answer` (`tests/endpoints.rs:2157`); `unaudited`. Confidence: high.

**EX-V5 `root-built-once-by-one-rename`.** A root is built in a staging directory and becomes `data` by one rename; a standing `data` is never rebuilt.
- Quantification: every start, over each state of `var/tod`.
- Check (always): `data` appears only by `fs::rename(staging, data)`; with `data` present no staging directory is made; with 8 leftovers nothing is built and the start reads `stores`; a cut build leaves its directory.
- Faults and state: a kill at each of `Staging`, `Sink`, `Stores`, `Spool`, `BlobPut`, `Registered`, `Dropped`, `Renamed`; a `data` that is a file, a link or lacks a part.
- Evidence: `src/serve/setup.rs:122-166`, `239-276`. Existing check: `a_kill_at_each_stop_point_of_a_first_start_is_followed_by_a_start_that_settles` (`tests/serve_kill.rs:265`), `a_data_with_a_part_moved_away_is_refused_and_never_rebuilt` (`tests/serve.rs:1437`), `eight_leftovers_end_the_start_unhealthy_with_stores` (`tests/serve.rs:1146`); `unaudited`. Confidence: high. Open: a later form in which a start makes no root would end this property's first clause for `serve`.

**EX-V6 `registration-one-scope-cap-zero-empty-publish`.** A root the service built holds one source cursor (`intake`, stale bound 60,000 ms) and one root scope with a cap of 0, a read grant on its own compartment and an empty publish set; a later start changes neither and refuses a root whose registration differs.
- Quantification: every built root, at its build and at every later start.
- Check (always): exactly one `IndexEntry::Source` row; `scope.budget.cap() == 0`; `publish_set()` is empty; a second start commits nothing to either record; a planted second cursor, publish grant, parent or other compartment ends the start `unhealthy` with `stores`.
- Faults and state: a root edited between two starts.
- Evidence: `src/serve/setup.rs:343-383`; `src/serve/wire.rs:246-250`, `285-303`. Existing check: `the_registration_is_one_commit_of_the_record_store` (`tests/serve_parts.rs:2327`), `a_second_set_up_puts_no_blob_and_changes_neither_record` (`tests/serve_parts.rs:2410`, which asserts the cap of 0), `a_second_start_puts_no_blob_and_changes_neither_record` (`tests/serve.rs:1670`, which asserts `stale_after_ms == 60_000` and `LIMITS == RunLimits::new(200, 600_000, page)`), `shadow_reopen_refuses_a_registered_publish_grant` (`tests/serve.rs:6215`), `a_second_registered_source_ends_the_start_unhealthy_until_its_cursor_is_removed` (`tests/serve.rs:6301`); `unaudited`. Confidence: high. Open: the wiring ticket's two sources, two scopes and a cap above 0 turn the "exactly one" and the "cap 0" checks red by design; an existing deployed root built under this rule then reads as a root "whose registration differs".

**EX-V7 `no-claim-under-the-stores-pause`.** While the store is paused a seeking worker takes in and claims nothing; a run held when the pause lands finishes its step.
- Quantification: every step of `Stepper::step` while `seeking` and the store's scope row holds a pause time.
- Check (always): the step is `Stepped::Paused(_)`, no task row gains a lease, and the cursor may advance.
- Faults and state: a pause committed between two steps; a store row that does not read (`Stepped::Unread`, nothing claimed).
- Evidence: `src/serve/run.rs:80-99`. Existing check: `under_the_pause_a_seeking_worker_takes_in_alone` (`tests/serve.rs:2048`), `a_claimable_task_stays_as_it_stands_under_the_pause_until_resume` (`tests/serve.rs:2094`), `a_run_held_when_the_pause_lands_ends_by_its_own_finishing_step` (`tests/serve.rs:2370`), `a_misshapen_store_row_claims_nothing` (`tests/serve.rs:2164`); `unaudited`. Confidence: high. Open: at the commit read a held run's provider call reads no pause (issue 243 is in work).

**EX-V8 `one-step-site`.** One call site of the worker's pass and one of its take-in stand under `crates/tod/src`.
- Quantification: every source file under `crates/tod/src`.
- Check (always, a source scan): the text `.pass()` on a worker and `.take_in()` each occur once, in `serve/run.rs`.
- Faults and state: none.
- Evidence: `src/serve/run.rs:86`, `91`. Existing check: `one_call_site_of_the_pass_and_one_of_the_take_in_stand_under_tod_src` (`tests/serve.rs:2445`); `unaudited`. Confidence: medium (a scan of text). Open: a second worker or a call moved off the loop must keep this one site or replace the case by a decision file.

**EX-V9 `one-event-a-key-one-task-an-event-across-a-kill`.** A delivery whose append returned is never lost, stands as one event and one task, and with the fixed peer ends `Handled` and `Done`, also behind a kill.
- Quantification: every delivery key whose append returned; every stop point of the loop.
- Check: always, one event a delivery key and one task an event; bounded liveness, behind a kill after a claim the successor is granted once the store's clock passes the dead lease (30,000 ms), provided the task stays under the restart bound.
- Faults and state: `SIGKILL` at `Appended`, behind the claim, behind the finish; a repeat of an `id`.
- Evidence: `src/serve/endpoints/intake.rs:23-45`; `src/serve/run.rs:310-348`. Existing check: `three_arrivals_each_end_as_one_event_handled_under_one_task_done` (`tests/serve.rs:1932`), `a_kill_behind_the_append_and_behind_the_finishing_pass_recovers` (`tests/serve_kill.rs:295`), `behind_a_claim_the_successor_is_granted_once_the_store_clock_passes_the_dead_lease` (`tests/serve_kill.rs:324`), `two_bodies_under_one_id_and_a_third_post_after_handled_leave_one_event_and_one_task` (`tests/endpoints.rs:1092`); `unaudited`. Confidence: high for the fixed peer. Open: with a run that calls a provider, the successor's run pays again (L5, L6); an accepted event is lost on a disk that reports a lost write as done.

**EX-V10 `idle-wait-follows-an-idle-step-alone`.** The loop waits the idle period only behind an idle step, with the worker not midway and the cursor not behind the spool.
- Quantification: every pass of `run`.
- Check (always): `wait(IDLE)` is called if and only if `stepped.idle() && !midway && !behind`; the period handed over is 5,000 ms.
- Faults and state: a quiet pass of a held run (counts as idle); a page of repeats ahead of a new delivery (no wait).
- Evidence: `src/serve/run.rs:40-52`, `334-347`. Existing check: `over_an_empty_spool_each_step_is_followed_by_one_wait` (`tests/serve.rs:2501`), `a_quiet_pass_of_a_held_run_waits_once_and_the_step_after_it_passes_under_the_pause` (`tests/serve.rs:4628`), `a_page_of_repeats_ahead_of_a_new_delivery_is_followed_by_no_wait` (`tests/serve.rs:2570`); `unaudited`. Confidence: high. Open: with the child-process runner each turn of a run then waits one idle period on a quiet intake; the landed case pins that wait.

**EX-V11 `a-store-fault-ends-the-process`.** A fault of the record store's or the blob store's handle, a dead spool or producer handle, or eight unread steps in a row ends the loop before another step, with `unhealthy`, the reason `stores` and status 1.
- Quantification: every pass of `run`, and every wait.
- Check (always): once `Faults::any()` is true, no further `stepper.step()` is called, the health file's last line reads `unhealthy` with `stores`, `run` returns 1, and one line on standard error names the part.
- Faults and state: a quarantined handle; a write past a file size limit or on a full file system; a spool handle that dies inside the wait.
- Evidence: `src/serve/run.rs:273-287`, `331-345`, `360-375`. Existing check: `a_quarantined_record_store_handle_ends_the_loop_unhealthy_with_stores` (`tests/serve.rs:3275`), `the_eighth_failed_read_ends_the_loop_with_one_line` (`tests/serve.rs:3634`), `a_dead_spool_handle_ends_the_loop_unhealthy_with_stores_behind_its_first_step` (`tests/serve.rs:3326`), `a_record_store_write_past_a_file_size_limit_ends_the_host_and_the_next_host_settles_the_rest` (`tests/serve_failed_write.rs:511`); `unaudited`. Confidence: high. Open: a fault inside a provider call's pass is read only when the pass returns.

**EX-V12 `an-ended-run-holds-its-lease-and-names-no-cause`.** When a pass ends a run for any cause other than a committed finish or park, the service steps on with its status unchanged, and the task is granted again only once its lease's term has passed or its rest at the restart bound has ended.
- Quantification: every pass whose kind is `Ended(cause)` with `cause` in `NotStarted`, `PeerGone`, `AnswerFailed`, `TurnCap`, `Deadline`, `Unsettled`, `LeaseLost`, `ModelStop`, `ModelRefused`.
- Check (always): the health file is not rewritten; no record names the cause; no claim of that task is granted while the store's clock stands at or under its lease's expiry.
- Faults and state: a refused commit at the settling step (`Unsettled`); a fault of class `Unauthorized` (`ModelStop`); a run past 200 turns or 600,000 ms.
- Evidence: `src/serve/run.rs:91-97`; `crates/tod-kernel/src/worker/mod.rs:300-320`. Existing check, kernel level: `a_provider_call_is_answered_by_its_outcome` (`crates/tod-kernel/tests/acceptance_p5_takeover.rs:8317`, the `Unauthorized` row ends `ModelStop`), `unavailable_final_step_ends_the_run_unsettled` (`crates/tod-kernel/tests/acceptance_p5_loop.rs:4439`), `turn_cap_ends_a_looping_run` and `deadline_ends_a_run_by_the_stores_clock` (`acceptance_p5_loop.rs:1282`, `1356`); `unaudited`. Through the service's loop: `none found` (the service's test files name `EndCause::Finished` alone). Confidence: high by reading. Open: this is the behavior that the limits L5 and L6 rest on; "the hold of the worker on a stop class" would end its first clause for `ModelStop`.

**EX-V13 `alerts-are-raised-on-the-loops-period`.** At the first step of a start and then once 30,000 ms of store time have passed, the loop calls `raise_alerts` for `intake`; a source with no good check for longer than 60,000 ms gets one stale alert note.
- Quantification: every pass; every source cursor (one at the commit read).
- Check (always): `raise_alerts` is called iff `due(called, now)`; one note stands for one onset.
- Faults and state: a store clock moved past the bound; a pass longer than the bound (none reachable with the fixed peer).
- Evidence: `src/serve/run.rs:324-329`, `366-368`; `src/serve/setup.rs:31`, `376`. Existing check: `the_first_step_of_a_start_raises_the_alerts` (`tests/serve.rs:2705`), `a_call_thirty_seconds_after_the_last_writes_the_note_that_a_longer_period_misses` (`tests/serve.rs:4839`), `a_status_that_records_a_stale_alert_answers_the_binarys_lines_on_a_twin_root` (`tests/endpoints.rs:1439`); `unaudited`. Confidence: high. Open: a pass longer than the bound crosses it and raises the alert; `status` raises alerts too.

**EX-V14 `the-health-file-changes-with-the-state-alone`.** The health file is one line with exactly eight keys, replaced by a rename, and rewritten only when `status` or `reason` changes.
- Quantification: every write of `HealthFile`; every pass of a quiet or paused service.
- Check (always): the line parses with exactly `v`, `status`, `reason`, `at_ms`, `started_at_ms`, `pid`, `mode`, `region`; the inode is unchanged across passes with no state change.
- Faults and state: a failed write; a stale temporary file; a kill between the write and the rename.
- Evidence: `src/serve/health.rs:163-171`, `257-266`. Existing check: `the_file_holds_one_line_with_exactly_the_listed_keys` (`tests/serve.rs:3804`), `the_inode_changes_with_each_write_and_stands_across_quiet_passes_and_a_pause` (`tests/serve.rs:3883`); `unaudited`. Confidence: high. Open: the file can read `healthy` under a process that is gone, so the file alone is no liveness read.

**EX-V15 `the-health-document-is-the-last-pass`.** `GET /v1/health` answers 200 with the document the loop posted after its last pass, makes no store call, and holds every member from the first connection.
- Quantification: every admitted `GET /v1/health`.
- Check (always): the body equals the bytes of the `Shown` slot; each member of `Document` is present; a failed read gives `null` for its member and `state` `unreadable`; `passes` rises by one a pass.
- Faults and state: a failed read of the pause, the spool, the clock or the cursor; a loop held at a stop point.
- Evidence: `src/serve/endpoints/health.rs:6-11`; `src/serve/run.rs:112-148`, `209-219`; `src/serve/health.rs:403-437`. Existing check: `the_handler_answers_the_slots_document_with_no_store_call` (`tests/endpoints.rs:1824`), `the_document_holds_every_member_from_the_first_connection_and_moves_with_each_pass_alone` (`tests/endpoints.rs:1944`), `a_failed_read_of_the_stores_pause_reads_null_paused_and_an_unreadable_state` (`tests/endpoints.rs:2658`), `the_count_of_passes_stands_while_the_loop_is_held_at_a_stop_point_and_rises_with_each_pass` (`tests/endpoints.rs:1879`); `unaudited`. Confidence: high. Open: the document is as old as the last pass; `host_ms` against the caller's clock is the one tell of its age.

**EX-V16 `healthy-with-work-standing-is-reachable-and-readable`.** The service can read `healthy` while a task makes no progress, and in that state the document shows it by `leases_held`, `state`, `pending` and `oldest_pending_age_ms`.
- Quantification: every span in which a pending event's task is neither claimed nor finished.
- Check: sometimes, the situation occurs (`status == healthy && leases_held == 0 && pending >= 1` across two passes); always, within it `oldest_pending_age_ms` does not fall between passes.
- Faults and state: one refused commit at a settling step; a task at rest at the restart bound; a payload that reads absent.
- Evidence: `src/serve/run.rs:112-148`. Existing check: `the_loop_leaves_unhandled_an_event_whose_payload_is_absent` (`tests/serve.rs:3749`) reaches a standing event under `healthy` by another cause; for a refused commit through the service: `none found`; `unaudited`. Confidence: medium. Open: this is the read that the host-run line DH-21 names; no member names a rest.

**EX-V17 `reports-are-the-sinks-complete-lines`.** `GET /v1/reports` answers every newline-terminated line of the sink the set-up admitted, verbatim and in file order, leaves a partial last line out, and reads 503 where the file at the path is not that private file.
- Quantification: every admitted `GET /v1/reports`; every state of the sink file.
- Check (always): the body equals `{"v":1,"reports":[` plus the complete lines joined by `,` plus `]}`; a pipe, a link, a second name or another inode reads 503 with 0 bytes.
- Faults and state: a torn last line; the sink replaced between the set-up and the read.
- Evidence: `src/serve/endpoints/reports.rs:46-87`. Existing check: `the_list_holds_each_complete_line_verbatim_and_an_unreadable_sink_reads_503` (`tests/endpoints.rs:1600`), `a_pipe_a_link_a_second_link_or_another_file_in_the_sinks_place_reads_503` (`tests/endpoints.rs:1699`), `the_list_holds_the_complete_lines_alone` (`src/serve/endpoints/reports.rs:93`); `unaudited`. Confidence: high. Open: the answer is always the whole list with no cursor and no size bound (issue 209 leaves both for "the first deployed run that requests an effect"); a line that is not JSON would make the body no JSON, and nothing checks a line's form on the read.

**EX-V18 `one-line-a-key-and-a-torn-tail-takes-no-line`.** The sink holds at most one complete line for an operation id, and a file whose last byte is no line end takes no further line until a person repairs it.
- Quantification: every `deliver`; every state of the file.
- Check (always): a `deliver` of a held key returns the first line's receipt and the file's bytes are unchanged; over a partial last line every `deliver` of another key answers `Unavailable` with the bytes unchanged; `FileDestination::open` changes no byte.
- Faults and state: a kill between a line's write and its sync; a write cut inside a line.
- Evidence: `crates/tod-destination-file/src/lib.rs:211-244`, `292-326`, `119-133`; `src/serve/setup.rs:498`. Existing check: `a_partial_last_line_holds_no_write_and_takes_no_line` and `a_partial_line_cut_inside_the_key_field_leaves_that_key_unknown` (`crates/tod-destination-file/tests/conformance.rs:460`, `517`), `a_standing_data_opens_in_place_with_its_sink_bytes_and_leftovers_beside_it_are_not_counted` (`tests/serve_parts.rs:1144`); `unaudited`. Confidence: high. Open: "the sink's repair" of row B-PR9 has no code; whether a start refuses, repairs or serves a torn sink is undecided, and at the commit read it serves it (the start reads no line of the sink).

**EX-V19 `a-service-run-reaches-no-destination`.** On a root the service built, no run's effect reaches the sink: the scope's publish set is empty, so a requested effect is denied at dispatch.
- Quantification: every effect a run of the service's scope requests.
- Check (always-or-unreached): `sink.jsonl` keeps length 0, and `GET /v1/reports` answers `{"v":1,"reports":[]}`. The path is optional at the commit read: the fixed peer requests no effect.
- Faults and state: a run that requests an effect (none at the commit read); a root edited to hold a publish grant (refused at start, EX-V6).
- Evidence: `src/serve/wire.rs:246`; `src/serve/setup.rs:360-365`; `src/serve/peer.rs:10-20`. Existing check through the service's loop: `none found` (issue 209: "The cases of an effect that a run requests through the service's loop: the first scope that is granted a destination"). Kernel level: `publish_is_judged_by_the_current_scopes_before_any_send` (`crates/tod-kernel/tests/verbs.rs:396`); `unaudited`. Confidence: medium. Open: "the reports' two facts" of row B-PR9 need a scope with a destination, which ends this property for that scope.

**EX-V20 `a-stop-loses-nothing-and-the-next-start-recovers`.** A stop signal or a kill at any stop point ends the process, and the next start settles with no act of a person; the cut task runs again once its lease has passed.
- Quantification: every stop point of the set-up and the loop; the stop signal's default action.
- Check: always, after the next start one event stands for each accepted key and none is handled twice; bounded liveness, the cut task is `Done` once the store's clock passes the dead lease.
- Faults and state: `SIGKILL` at each stop point; `SIGTERM` at rest and inside a pass.
- Evidence: `src/serve/run.rs:337-347` (`Woke::Done` is the one clean end at the commit read). Existing check: `the_stop_signal_ends_the_child_by_its_default_action_and_the_next_start_recovers` (`tests/serve_kill.rs:385`), `a_kill_at_each_stop_point_of_a_first_start_is_followed_by_a_start_that_settles` (`tests/serve_kill.rs:265`), `a_process_exits_0_behind_eight_posts_a_pause_and_a_resume` (`tests/endpoints.rs:2098`); `unaudited`. Confidence: high at the commit read. Open: (in work) pull request 474 reads a stop at the top of each pass, so a stop waits out a pass in flight; with a provider call in the pass the stop's bound is the call's length, and the run cut ahead of its step pays the call again.

**EX-V21 `no-policy-no-call`.** A worker with no policy answers a `ProviderCall` and a `ModelCall` with `Refused(Invalid)`, calls no verb, reads and writes nothing, and the run goes on.
- Quantification: every such request relayed by a worker whose `policy` is `None`, which is every worker the service builds at the commit read.
- Check (always): the reply is `RunReply::Refused(RunRefusal::Invalid)`; the rows, commits, blob puts, store reads and both logs of the model stand-in are equal across the turn.
- Faults and state: a peer that sends the request (none in the default build).
- Evidence: `crates/tod-kernel/src/worker/relay.rs:328-335`, `355-362`; `src/serve/run.rs:70`. Existing check: `a_provider_call_under_no_policy_is_refused_with_nothing_read` (`crates/tod-kernel/tests/acceptance_p5_takeover.rs:8487`), `a_run_is_served_the_kind_of_its_policy_alone` (`acceptance_p5_takeover.rs:8392`); `unaudited`. Through the service's entry: `none found` (case 9.6 adds it). Confidence: high.

**EX-V22 `a-cap-of-zero-denies-every-priced-call`.** Under the cap of 0 that the set-up registers, a provider call with a quote above 0 is `Denied(Budget)`: nothing is sent, no entry, hold or part stands, and one budget alert note is written for each version of the scope's row.
- Quantification: every provider call of a scope whose settled spend plus holds plus the quote passes its cap.
- Check (always): both logs of the port are unchanged; the store gains at most one note; the run reads `Refused(Denied)`.
- Faults and state: a policy set on a root whose scope keeps the cap of 0 (not reachable at the commit read, where no policy is set).
- Evidence: `crates/tod-kernel/src/spend/mod.rs:112-131`; `src/serve/setup.rs:32`, `372`. Existing check: `overlapping_provider_calls_at_the_cap_admit_one` (`crates/tod-kernel/tests/acceptance_p5_model.rs:4823`, at a cap of one quote); at a cap of 0 or through the service: `none found`; `unaudited`. Confidence: high by reading. Open: a zero quote still fits a full cap (decision file on the dead hold), so "every call" needs "priced".


### 3.4 The door, the failure-bundle port and the reports read

The surface is the door, the routing of a delivery to a source, the failure-bundle port and the reports endpoint at the commit read, with #517's published sentences on them as the claims under test.

**EX-T1, `door-stores-each-accepted-body-once`.** Guarantee: for each body the door accepts it appends exactly one arrival to the one source `intake`, keyed by the decoded `id`, kinded `feed.<feed>`, with the body byte for byte and no subject, task or correlation id.
Quantification: every body with `v` the integer 1, a feed of 1 to 59 label bytes and an `id` of 1 to 256 bytes, each member once. Check: always; behind a 202 the spool's last position rose by one and the arrival there holds that key, kind and payload and no subject.
Faults and state: none; a settled start. Evidence: `intake.rs:50` to `:58`; decision 219. Existing check: `ep_1_intake_reads_three_members::the_table_reads_202_for_the_rule_and_400_with_the_last_position_unchanged_for_the_rest` (`crates/tod/tests/endpoints.rs:771`), `unaudited`. Confidence: high.
Open: with the door calling the route the guarantee becomes "one arrival to the source the route names, with the route's subjects"; the 11 accepted rows then need their source and subject stated.

**EX-T2, `a-refused-body-appends-nothing`.** Guarantee: a body outside the door's rule is answered 400 with 0 bytes and nothing is appended.
Quantification: every body that is not UTF-8, whose first non-space character is not `{`, that is not one JSON value, that lacks or repeats `v`, `feed` or `id`, whose `v` is not the integer 1, whose feed gives no valid kind, or whose `id` is empty or over 256 bytes. Check: always; the last position is unchanged across the 400.
Faults and state: none. Evidence: `intake.rs:50`, `mod.rs:61`. Existing check: the case of EX-T1, its refused rows, `unaudited`. Confidence: high.
Open (contract against code, for the wiring's row-by-row equality with `route`): the door accepts a member `body` twice, white space before and behind the object (the accepted row " leading space"), and any type of `body`; issue 517 says `route` "returns none exactly where the door's own reading of a body returns none" and holds three rows of it. Its `decode` row "a byte behind the closing brace" does not say whether white space behind the brace counts.

**EX-T3, `accepted-means-durable`.** Guarantee: 202 is answered only behind an append that returned success; a failed or unknown append and a body that ends before its declared length are answered 503 with 0 bytes.
Quantification: every admitted post. Check: always; a 202 implies the delivery stands in the spool, and a 503 on a short body implies no append.
Faults and state: a dead producer handle; an append that kills the producer; a short body; a failed read; a kill of the process between the append and the answer. Evidence: `intake.rs:22` to `:43`. Existing checks: the six cases of `ep_3_intake_durable_before_202` (`endpoints.rs:878` to `:1065`) and the four of `sv_30_kills_behind_a_202` (`:2330` to `:2345`), `unaudited`. Confidence: high.
Open: the typing step that the wiring puts ahead of the append must add no answer class for a body the door takes today, or the sender's rule of decision 219 changes.

**EX-T4, `one-key-one-event-inside-a-source`.** Guarantee: a second accepted body under one `id` leaves one event and one task, and the first stored body and kind stand.
Quantification: every pair of posts under one `id` to one source, also with other bytes, another feed word, or behind `Handled`. Check: always; the event's id, task, payload hash and kind are equal before and after, and no second run starts.
Faults and state: a repeat behind a restart; a repeat behind `Handled`. Evidence: `crates/tod-kernel/src/intake/mod.rs:238` (`DeliveryId::new(source, key)`). Existing check: `ep_5_intake_repeat_is_one_event::two_bodies_under_one_id_and_a_third_post_after_handled_leave_one_event_and_one_task` (`endpoints.rs:1092`), `unaudited`. Confidence: high.
Open, for the wiring: with two sources one `id` can stand once in each. A `dst` bundle under key K and a body of another feed under K become two events. A `dst` body that first types as neither (held) and is sent again under K as a bundle is taken in at the triage source and judged, with the held copy left `Pending`. Decision 219's sentence "the store holds one event and one task for the key" then holds inside a source alone.

**EX-T5, `every-accepted-event-runs-today`.** Guarantee as implemented: every accepted event of every feed is bound to a task that serves the goal and gets one run of the fixed peer, which ends it `Handled` with no effect.
Quantification: every event of the source `intake`. Check at the commit read: sometimes (a reachability witness): an event of a feed other than `dst` reaches `Handled` with a task. This is the witness that V8 of issue 517, "No run for another feed", does not hold at the commit read. For the wiring the check flips to always: an event of the held source has no task and stays `Pending`; with a control in the same history or a twin world that the same body runs where its source is listed, so the always-check is not vacuous.
Faults and state: none. Evidence: `serve/run.rs:70`, `serve/peer.rs:8`, `crates/tod-kernel/src/router/mod.rs:61`. Existing check for V8: `none found` at the commit read; the cases that witness the opposite are `ep_13_...::the_list_holds_each_complete_line_verbatim_and_an_unreadable_sink_reads_503` ("three events ran") and the case of EX-T4. `In work`: case 3.6 of #517, over the in-memory world. Confidence: high.
Open: who takes the held source in on a service; whether held events are ever retired; the health figure for them.

**EX-T6, `a-served-run-writes-and-spends-nothing`.** Guarantee as implemented: no run of the service requests an effect or reaches a provider: the fixed peer sends a wake-context request and one finishing step, the worker holds no policy, the intake scope's cap is 0 billionths and its publish set is empty.
Quantification: every run that `tod serve` starts. Check: always; the reports list is `[]` behind any count of ended runs, and the registered scope's publish set is empty at each start.
Faults and state: a publish grant planted in the store. Evidence: `serve/peer.rs:5` to `:20`, `serve/run.rs:70`, `serve/setup.rs:32`, `serve/wire.rs:246`. Existing checks: the `ep_13` case above (empty list behind three runs); `sv_10_the_start_reads_the_registration_it_set_up::shadow_reopen_refuses_a_registered_publish_grant` (`crates/tod/tests/serve.rs:6215`); `sv_16_the_peer_asks_twice::the_entry_takes_no_runner_and_no_peer` (`serve.rs:1904`), all `unaudited`. Confidence: high for the code; `none found` for a case that asserts the worker's absent policy.
Open: the wiring ends each clause at once (a provider policy on a service path, a publish grant, a cap above zero, a real runner). Each is a guarantee that a deployment relies on today and each needs its replacement stated.

**EX-T7, `a-start-admits-one-registration`.** Guarantee: a start and a status read refuse a store that holds another count of source cursors than one, or whose intake scope is no root, stands in another compartment or holds another read grant or publish set than the start's.
Quantification: every start of a served root. Check: always; such a store ends the start `unhealthy` with the reason `stores` and no pass runs.
Faults and state: a second cursor planted; a publish grant planted; a kill between the blob put and the registration's commit (`setup.rs:368`, `:382`). Evidence: `serve/wire.rs:275` to `:304`; `serve/setup.rs:343` to `:384`. Existing checks: `sv_10_the_start_reads_the_registration_it_set_up::a_second_registered_source_ends_the_start_unhealthy_until_its_cursor_is_removed` (`serve.rs:6301`) and `::shadow_reopen_refuses_a_registered_publish_grant` (`:6215`); the module `sv_10_one_scope_one_cursor_one_commit` (`serve.rs:1613`), `unaudited`. Confidence: high.
Open: issue 517 (its record EX-B15) says the increment "must not break it"; the wiring must change it to two cursors and one grant. Settled in section 2.11 with cases 9.3 and 9.4: the sets a start admits, the one commit that adds the second scope and source, what a kill leaves, and the refusal of a third cursor or a second grant.

**EX-T8, `the-port-reads-a-bundle-whole-or-none`.** Guarantee: `bundle(key)` gives the bundle under the key whole, or none for a key the port does not hold, and a read consumes nothing.
Quantification: every key, for an adapter of the trait. Check: always-or-unreached, since no code of the kernel or the package calls the method.
Faults and state: an adapter that drops a field (the control). Evidence: `failure_bundles.rs:232` to `:277`. Existing checks: `conformance::failure_bundles::in_memory` (`crates/tod-core/tests/conformance.rs:1183`) and the control `suite_refuses_a_bundle_without_its_last_artifact` (`conformance_controls.rs:485`), `unaudited`. Confidence: high.
Open: the trait's second sentence ("An adapter that cannot give the whole bundle refuses with a `PortError` and gives no part of it") has no row in the suite. An adapter over stored events needs a map from a `BundleKey` to one event (a source and a delivery key), and `FailureBundle` has no accessor: decision 66 says accessors "wait for the first code outside the core that reads a stored bundle's fields". Issue 517 hands this adapter to the wiring "with its first caller"; this increment builds no such adapter, since read (a) already decodes the blob and no caller reads a bundle through the trait (section 2.11).

**EX-T9, `a-bundle-s-bounds-are-one-rule`.** Guarantee: a build and an invariant of 1 to 256 bytes, at most 64 artifacts and a locator within `Locator::MAX_LEN` are taken, and everything else is refused by `encode` and by `decode` alike, the earlier field first; equal fields give equal bytes under any key.
Quantification: every bundle value and every byte string. Check: always.
Faults and state: none. Evidence: `failure_bundles.rs:87` to `:122`, `:168` to `:222`. Existing checks: `a_field_past_its_bound_is_too_long_both_ways`, `an_empty_build_or_invariant_is_malformed_both_ways`, `the_bounds_are_the_working_figures`, `two_keys_give_one_hash`, `decode_returns_what_encode_took` (the file's test module), `unaudited`. Confidence: high.
Open: each bound's comment reads "A working figure that no measurement backs". Issue 517 reuses them for the envelope and fixes them from the first deployed store ("The accepted values never narrow"). A real bundle past a bound types as neither, is held, and the sender's measures count its source as missed. No real bundle file has been read.

**EX-T10, `the-door-stores-the-envelope-form-alone`.** Guarantee: every event the service's door stores has a kind that starts with `feed.` and a payload that is the sender's JSON envelope; the port's form 1 (the kind `failure-bundle`, a `postcard` payload) is stored by `FailureBundle::arrival` alone, which no path of the service calls.
Quantification: every arrival of the door. Check: unreachable: no code path of `tod serve` stores an event of the kind `failure-bundle`; observed as always: each stored kind of the door's rows starts with `feed.`.
Faults and state: none. Evidence: `intake.rs:13`, `:55`; `failure_bundles.rs:225`; `crates/tod/src/burst.rs:257`. Existing checks: the kinds of the case of EX-T1 (`endpoints.rs:813` to `:825`); `crates/tod/tests/burst.rs:104`; `acceptance::p2::a_bundle_is_one_event_and_one_blob` (`crates/tod-kernel/tests/acceptance_p2.rs:794`), `unaudited`. Confidence: medium (found by the wildcard pass; the callers of `append` were not all traced).
Open: two stored forms of one bundle exist in the workspace. An adapter of the port over stored events has to say which it reads; an event of form 1 at the triage source would type as neither under issue 517's `decode`.

**EX-T11, `reports-are-the-sink-s-complete-lines`.** Guarantee: `GET /v1/reports` answers `{"v":1,"reports":[...]}` with every complete line of the sink in file order, byte for byte, a partial last line left out, and 503 with 0 bytes where the path or the opened descriptor is not the admitted private file.
Quantification: every request; every sink of complete lines with or without a torn tail. Check: always; also always: an earlier answer's list is a prefix of a later one's.
Faults and state: a torn tail; a pipe, a link, a second link or another file at the sink's path. Evidence: `reports.rs:36` to `:87`; decision 219. Existing checks: the three cases of `ep_13_reports_complete_lines` (`endpoints.rs:1567`, `:1600`, `:1699`); the unit cases `the_list_holds_the_complete_lines_alone` and `the_body_reserves_the_complete_lines_and_its_frame_alone` (`reports.rs:93`, `:110`), `unaudited`. Confidence: high.
Open: issue 517 leaves this read "untouched" and names "the reports read with its two facts" as the wiring's. Adding a fact to a line ends "byte for byte" of decision 219, which also says "a reader ignores a key it does not know". The handler reads the whole file at each request, with no bound.

**EX-T12, `a-sink-line-holds-five-keys`.** Guarantee: one held write is one line `{"key","destination","payload","payload_hash","receipt"}` of ASCII with no space; the receipt is `line-<n>` by the line's ordinal.
Quantification: every line the file destination appends. Check: always.
Faults and state: none. Evidence: `crates/tod-destination-file/src/lib.rs:8` to `:15`, `:304` to `:324`. Existing check: `one_line_holds_these_bytes` (`crates/tod-destination-file/tests/conformance.rs:216`), `unaudited`. Confidence: high.
Open: criterion 6 asks that the measures "read cost per accepted report from it". A line holds no time and no cost, and the payload of issue 517 holds neither. To settle: the source of each fact (the operation row's `created_at`, or the time of its confirmation; a sum over the task's trace entries, for which the store has no index by task, or the scope's spend row, which is by scope), and whether the facts stand in the line, beside it or in a second read.

**EX-T13, `one-line-for-one-operation-id`.** Guarantee: the sink holds at most one line for an operation id; a `deliver` under a held key returns the first line's receipt and leaves the file, also where it carries other bytes.
Quantification: every `deliver`, across handles and processes of one file. Check: always.
Faults and state: a kill between a line's write and its sync; two handles. Evidence: `lib.rs:36` to `:47`, `:292` to `:327`. Existing checks: `lines_stand_across_open_and_a_held_key_appends_nothing` (`conformance.rs:267`), `a_key_that_differs_in_its_last_digit_is_another_key` (`:611`), `unaudited`. Confidence: high.
Open: issue 517's V1 ("one report a finding") rests on this at the destination. The wiring is the first time a served run reaches it; a case that crosses the real processes can read it at the reports endpoint.

**EX-T14, `a-partial-last-line-stops-the-sink`.** Guarantee: a sink whose last byte is no line end takes no further line: a `deliver` of a new key answers `Unavailable`, a key on a complete line keeps its receipt, and the reports read leaves the partial line out.
Quantification: every call over such a file. Check: always.
Faults and state: a torn write of a sink line (a power cut or a kill inside the append). The repository's kill is a crash at a commit boundary of the record store and makes no torn write. Evidence: `lib.rs:71` to `:76`, `:243`. Existing checks: `a_partial_last_line_holds_no_write_and_takes_no_line` (`conformance.rs:460`), `a_partial_line_cut_inside_the_key_field_leaves_that_key_unknown` (`:517`), `a_fresh_key_over_a_partial_last_line_records_no_sync_and_runs_no_closure` (`:1097`), `unaudited`. Confidence: high for the adapter; the consequence below is an inference.
Open: once runs request judgments, a torn line stops every later report: each judgment ends its run with no step, the restart bound paces the task, and nothing recovers without a repair. This is the reason for "the sink's repair" in issue 517's row. The recovery property needs its own check: behind a repair, a task whose judgment met `Unavailable` ends `Done` with one line (sometimes, per repaired sink, inside a stated count of grants).

**EX-T15, `posts-wait-for-the-settled-start`.** Guarantee: from the start of the listener's workers until the settled write of the health file, an intake post and an operator post are read and answered 503 with no append and no command.
Quantification: every such post. Check: always.
Faults and state: a post that arrives during the start. Evidence: `mod.rs:36` to `:43`. Existing check: `the_posts_wait_for_the_settled_write::ahead_of_the_settled_write_a_post_reads_503_and_behind_the_start_line_its_answer` (`endpoints.rs:2157`), `unaudited`. Confidence: high.
Open: with a second source and scope, "settled" has to stand behind both registrations, or a post can be routed to a source with no cursor.

**EX-T16, `a-stored-envelope-fits-the-read-s-bound`.** Guarantee: every body the door stores holds at most 1,048,576 bytes, the gate's bound for the intake action, which issue 517 sets equal to `ENVELOPE_MAX` of read (a).
Quantification: every admitted intake post. Check: always.
Faults and state: a declared length one past the bound. Evidence: `crates/tod-listener-https/src/gate.rs:42`. Existing checks: `ls_3_declared_length_on_a_verified_connection::a_length_at_each_actions_bound_is_admitted_and_one_past_it_reads_the_refusal` and `::a_length_one_past_the_bound_reads_the_refusal_with_no_body_byte_read` (`crates/tod-listener-https/tests/listener.rs:3683`, `:3717`), `unaudited`. Confidence: high.
Open: the two constants stand in two crates and no check holds them equal. An arrival that reaches the triage source by another caller than the door (a sandbox adapter's result) is not bounded by the gate.


### 3.5 The faults each record needs, and what the passes leave open

| Fault or state | Records that need it | Reached by a landed or drafted case |
|---|---|---|
| A kill between a tool wait's commit and the submit | EX-S1, EX-S16 | the converse alone (no commit, no job) |
| A lost response or a dropped request of a submit | EX-S2, EX-S4, EX-S16 | yes |
| The sandbox's or the compute's authority out of reach | EX-S3, EX-S6, EX-S8, EX-S17 | yes, over the in-memory adapters |
| Overlapping submits of one id | EX-S2 | yes |
| An instance that ended ahead of the submit, or stands at its limit; the backend's clock against the store's | EX-S3, EX-S7, EX-S9, EX-S10, EX-S13, EX-S16 | yes for one value; no backend with a clock of its own |
| A restart of an adapter, or a second adapter value | EX-S2, EX-S7, EX-S8, EX-S16 | no |
| A result delivered twice, behind a settlement, behind a backlog, in another compartment or under another source | EX-S11 to EX-S16 | yes |
| A task cancelled while its job runs | EX-S11, EX-S15 | the waits; not the two ports staying uncalled |
| The store's pause | EX-S16, EX-S20, EX-V7 | yes |
| A wrong version, an oversized command, a body an adapter cannot run | EX-S5 | yes |
| Unbounded or hostile job output | EX-S17 to EX-S19 | yes for the rendering; none for what a job may reach. In this increment a job's output goes to the null device (section 2.4) |
| A request with a key header; the test variable absent, `0` or empty | EX-C3, EX-C16 | yes |
| `Refused(Busy)` once and twice; any other refusal with a frame waiting | EX-C11 to EX-C13 | yes |
| A frame over its bound, of an unknown kind, cut, or behind an end frame | EX-C8, EX-C9, EX-C14 | yes |
| The input's end in a call, in a body's read, on a full output; a kill of the peer or the link | EX-C11, EX-C14, EX-C15, EX-C19 | yes |
| A client that closes ahead of its answer; two connections at once; a post that races the turn's end | EX-C6, EX-C7 | no; case 7.5 adds two connections at once |
| A body that names another model, a higher limit or a stream; a program that writes to its standard error | EX-C10, EX-C18, EX-C20 | no |
| A line outside the admitted form; a second process on the root; a part, a reference or a bind that fails at start; a kill at a stop point | EX-V1 to EX-V6, EX-V9, EX-V20 | yes |
| A refused commit at a settling step, or a fault of the class `Unauthorized`, through the service | EX-V12, EX-V16 | at the kernel's level alone |
| A pass longer than the stale bound | EX-V13, EX-V15, EX-V20 | no |
| A torn last line of the sink | EX-V17, EX-V18, EX-T11, EX-T14 | for the adapter and the endpoint; not for a start |
| A run that requests an effect; a run that sends a provider call under no policy or under a cap of 0 | EX-V19, EX-V21, EX-V22 | at the kernel's level for no policy; no for the others |
| A repeat of one `id`; an event of another feed; a `dst` body that types as neither | EX-T4, EX-T5 | yes for the repeat; the others witness the opposite of C8 today |
| A store with a second source cursor or a publish grant; a root that an earlier start made | EX-T6, EX-T7, EX-T15 | yes for the refusal |
| A body, a bundle's text or a list at its bound and one past it | EX-T9, EX-T16 | yes |

**Shared mechanisms.** EX-S1, EX-S2 and EX-S16 together give one job for each intended call. EX-S11, EX-S12 and EX-S13 together give a result that arrives once and that no timeout beats. EX-S9 and EX-S10 tie a call's life to its instance's limit. EX-C6, EX-C7 and EX-C9 share the rule of one thing in flight, against which each new frame kind is judged. EX-C12, EX-C14 and EX-C15 share the end by closed pipes with no clock. EX-V12 is the mechanism behind EX-V16 and behind the limits L4 and L5. EX-V6 and EX-V22 share the cap.

**Where the new obligations start.** No implemented claim covers what a session may reach (the ports hold no sentence on a network, a credential, a file system or a limit): SJ-11, SJ-12, SU-1 to SU-6 and SU-8 start there, with DH-2 to DH-7. No check reopens a backend or reads it through a second value: SJ-1 and case 6.3. No check reads a result's bytes or its hand-over through a durable adapter: SJ-14 to SJ-17 and SJ-23. No case holds "no run for another feed" on a service: SW-2. No case reaches the sink through a service's run, or a torn sink through a start: RF-6, SW-26.

**Open on the implemented side,** each carried by a row of this text: the pause and a held run's calls (L16, #243); a probe of `Unknown` that lasts, which the kernel waits out (EX-S6); an instance missing from `held` read as lost (EX-S8, which SJ-5 answers for this adapter); two instances of one limit (EX-S10: a triage task makes one call, so one instance); two sources under which one `id` can stand once each (EX-T4; a body held first and sent again as a bundle under the same `id` is taken in at the triage source and judged).

**What this increment ends or narrows in these records.** Each is a claim of the code read; the ticket named changes what it says, and its decision file says so.

| Record | What changes | Ticket |
|---|---|---|
| EX-C16 (the test variable judged at the link's head) | with the variable at any value but `1`, or absent, the link writes a `names` frame and waits, where the draft writes a fixed line and exits; two cases of that draft change | B-PR6c |
| EX-C3 (the call frame equals the posted body) | for a link that holds the policy's two words, the call frame holds the shaped body | B-PR7 |
| EX-C5 (the headers of an answer) | for a request that asked a stream, the answer goes out with the stream's headers | B-PR7 |
| EX-C18 (each line of the link and the peer is a fixed text), EX-V12 (an ended run names no cause) | the peer gains one line whose text is fixed but for the task's id and a word of a closed set; it reaches the service's standard error | B-PR7, B-PR9b |
| EX-V6, EX-V19, EX-T5, EX-T6, EX-T7 (one source, one scope with a cap of 0 and an empty publish set, every accepted event run, no destination reached) | hold for a service with no agent configuration alone | B-PR9b |
| EX-V17, EX-T11 (the reports read's answer) | the answer gains the member `facts` | B-PR9a |
| EX-V18, EX-T13, EX-T14 (a torn sink refuses every other delivery, and nothing repairs it) | a start repairs it | B-PR9a |

**Records that say one thing twice.** The four passes read overlapping code, so some pairs are one claim under two ids: EX-V17 and EX-T11; EX-V4 and EX-T15; EX-V18 with EX-T13 and EX-T14; EX-V9 and EX-T4; and EX-V6, EX-T6, EX-T7 and EX-V19 share the registration's check. A ticket cites either id of a pair.

## 4. The cases of each unit and the proposed obligations

Each obligation is a design statement for code that does not exist yet. Its semantics are "always" unless a row says otherwise. Its check is the case named; its falsifier is the wrong build that must turn that case red. Each is a safety property but for those that state progress (SJ-16, SW-20, SW-25, SW-26), none of which carries a time bound, since no case reads a clock. Where a row is true while its state is unreached, its case sets that state up, and the row says so. Section 4.7 holds the rules for every case. The cases and obligations of the start of a job's unit wait (section 2.20) and stand apart at the end of section 4.1.

### 4.1 B-PR6a: the adapter's ports and the closed result (U1, U3)

| Case | What it runs | What it asserts |
|---|---|---|
| 6.1 | `conformance::sandbox::unit_directory` and `conformance::compute::unit_directory`: the core's `sandbox::conformance` twice on one value and once on a second value over the same directory, each under a run number of its own; `conformance_recovery` ended by `release`, with the directory moved away and back as "out of reach"; `compute::conformance` with two owner pairs | every answer the three suites read |
| 6.2 | the five groups of rules that a landed decision lists for the in-memory adapter's own case, over this adapter | a workspace and a cache live with no job; `Duplicate` ahead of the command's judgment, across instances and after either ended; a refusal of an ended or never-issued instance, and of a byte 0 of another version followed by a later version byte, each leaving the id free; a log read and a submit over a directory out of reach that a reached one would refuse answer `Unavailable`; a log file that does not stand reads as an empty log; log reads at nonzero offsets, across appends that the case writes, with a NUL and a byte that is no text, at `max` of 0 and of the greatest value |
| 6.3 | two values over one directory, and a value made behind the first one's drop | an id accepted through one answers `Duplicate` through the other; `held` of each lists every live instance; eight threads over the two values submit one fresh id and exactly one reads `New` |
| 6.4 | the directory's faults | `held` over a directory that cannot be read is `Unavailable` and never an empty list; two overlapping provisions take distinct handles; a released handle's number is not issued again; a put-in-place that fails with the name absent answers `Unavailable` and leaves the id free; a name left in `scratch/` is no instance and no job to any call, and a fresh value answers `New` for the id it was made for; an instance whose `record` does not read in its form makes `held` answer `Unavailable`, never a list without it |
| 6.7 | one job's life | `submit` writes no result; the next pass gives the result `not started: no command`, for a body in #517's grammar and for one outside it; the arrival equals what an in-memory sandbox that accepted the same id on a live instance returns from `finish(job, b"not started: no command")`; behind `sent` no further arrival; `sent` for a job with no result is refused and writes no mark; a second value that closes the same job leaves the first line |
| 6.9 | a stop at two places, each followed by a pass through a fresh value | between the returned arrival and `sent`: the same arrival again, with the same key; behind `sent`: none |
| 6.10 | the limit | `sweep(now)` with `until` at `now` ends the instance, which leaves `held`; with `until` one millisecond later it stands; the core's recovery suite passes with the pass at the limit as its end; a job recorded on the ended instance is closed as every job is; the time is the one handed to the pass, shown by a case whose handed time differs from the host's clock |

| Id | Obligation | Case | The wrong build that turns it red |
|---|---|---|---|
| SJ-1 | One job a correlation id, through every value over the directory and across a restart | 6.1, 6.3 | acceptance kept in the value's memory; the job's directory made in place and filled afterwards, which lets two submits both read `New` |
| SJ-2 | A submit answered `Unavailable` or `Refused` recorded nothing and left the id free, and `Duplicate` is answered only where the job's name stands | 6.1, 6.2, 6.4 | the job recorded ahead of the instance's or the version's judgment; a failed put-in-place read as `Duplicate` |
| SJ-3 | `submit` judges in the port's order: reach, an accepted id, the instance, the command | 6.2 | the command judged ahead of the accepted id |
| SJ-4 | A handle names one instance for good | 6.4 | an ended instance's directory removed, so its number is issued again |
| SJ-5 | `held` lists exactly the owner's live instances in handle order, compares no time, and answers a failed read, of the directory or of one record, as `Unavailable` | 6.1, 6.4 | a read error mapped to an empty list; an instance past `until` left out of `held`; an unreadable record skipped |
| SJ-6 | A probe that cannot read the directory is `Unknown`, never `Gone` | 6.1 | an unreadable directory read as "no such job" |
| SJ-7 | A log read returns at most `max` contiguous bytes from `from` and changes nothing; an absent file is an empty log | 6.2 | a read that passes `max`; one that answers an offset past the end as empty; an absent file read as a failure |
| SJ-14 | Each recorded job ends with the one result `not started: no command`, a whole line put in place once, and the adapter starts no program and reads no byte of the request | 6.7 | the request's text started as a program; a result written in place and filled afterwards; a second writer replacing the first line by a plain rename |
| SJ-15 | The arrival equals the in-memory adapter's `finish` for the same job and line | 6.7 | another key, kind or payload |
| SJ-16 | A result is handed over on every pass until `sent`, and on none behind it | 6.9 | `sent` marked when the arrival is returned |
| SJ-17 | An instance ends when the handed time reaches its `until`, ahead of the worker's step | 6.10 | a clock of the adapter's own; an end only where `until` is before `now` |
| SJ-23 | `sent` marks only a job with a result | 6.7 | a mark for a job with no result |

**The design that waits: the cases and obligations of a job's start.** No ticket of this specification writes a case or owes an obligation of the two tables below. They are the rows of cases 6.5 to 6.11 and of SJ-9 to SJ-25 as they read with the start of a job's unit, kept for the addition that brings it back: a deployment that names a replay command and holds the checkouts a replay needs, or another event that section 2.20 lists. Where a case number or an id stands in the tables above as well, the row above is this increment's and the row below is the form that waits.

| Case | What it runs | What it asserts |
|---|---|---|
| 6.5 | the request's reader, as a table | each admitted body gives its build and seed; each refused body of section 2.3 gives none; `submit` of a refused body still answers `New` |
| 6.6 | the word-list function over one fixed description of the job's kind | the whole argument vector equals a literal of the case; each mark is replaced inside its word; the build stands in one part of one word; no word is a shell; the output is the null device and the one writable path is the capped place. Case 6.15 holds the session's kind |
| 6.7 | one job's life over a scripted manager | no client call at `submit`; the `started` mark ahead of the one start; a unit ended at status 3 gives the result `exited 3`; the arrival equals what an in-memory sandbox that accepted the same id on a live instance returns from `finish(job, b"exited 3")`; behind `sent` no further arrival and no further manager call for the job; a job that ends `not started: no command` gets no manager call at all; `sent` for a job with no result is refused and writes no mark |
| 6.8 | the result table over the scripted manager's states and the start's refusals | each row of section 2.5 gives its line and no other; a unit whose output's last line reads `exited 0` and whose status is 9 gives `exited 9`; a status of 127 and one of 203 give `not started: set-up`; a result word `core-dump` with signal 6 gives `signal 6`, and a word outside the table gives `lost`; a second value that reads another state behind the first one's line leaves the first line; a state read that fails twice and then answers status 3 leaves no result behind the two failures and `exited 3` behind the third; where two reasons of step 2 hold, the line is the first in the step's order |
| 6.9 | a stop at three places, each followed by a pass through a fresh value; and three failed calls | between the mark and the client's call: no start, the result `lost`; between the returned arrival and `sent`: the same arrival again, with the same key; behind `sent`: none. A mark that cannot be written is followed by no client call. A let-go that fails leaves the arrival out of that pass and gives the same arrival behind the next. Five jobs ready to start get three manager calls in one pass and the rest in the next, in the order of their ids |
| 6.10 | the limit | `sweep(now, true)` with `until` at `now` ends the instance, which leaves `held`; with `until` one millisecond later it stands; the core's recovery suite passes with the pass at the limit as its end; a job recorded on the ended instance and not started ends `not started: instance ended`; a started job's run limit is the job limit where more time than that is left to `until`, and the time left where less is; the time is the one handed to the pass, shown by a case whose handed time differs from the host's clock |
| 6.11 | the start check over the scripted manager | each of the four names equal, alone, closes the sandbox; so does a check unit that does not start, one whose output holds three lines, five lines, an empty line, two lines swapped or a line in another form, a failed read of the adapter's own names, and settings with no wrapper words, for which the client is never called; a closed sandbox starts no job and each recorded job ends `not started: sandbox closed`, a job with no checkout among them; an open one makes the check once for two jobs; a pass with no job to start makes no check; with `start` false no check and no start is made |

| Id | Obligation | Case | The wrong build that turns it red |
|---|---|---|---|
| SJ-9 | The reader admits exactly #517's grammar of a build and a seed | 6.5 | a body trimmed ahead of the read; a leading zero admitted; a build bounded at 128 bytes |
| SJ-10 | A body outside the grammar is an accepted job that ends `not started: no request` | 6.5, 6.8 | `submit` refusing the body, which the port's recovery suite forbids for a command of version 1 |
| SJ-11 | Every word of a unit's list is a literal of the function or a configured word; a run's bytes reach one part of one word | 6.6 | the request's text passed through a shell; the build's text split at a space or a dot into two words |
| SJ-12 | Each list holds every property that answers a control. That one function builds both lists is a review rule, which the pre-PR gate reads | 6.6 for the job's kind, 6.15 for the session's | one property left out of one kind, one row a property |
| SJ-13 | A job is started at most once, across kills of the process | 6.7, 6.9 | the mark written behind the client's call; a marked job with no unit started again; a start behind a mark that was not written |
| SJ-14 | A result is one whole line of the closed set, put in place once, with no byte of the job's output; a line of step 3 or `set-up` stands only beside the mark, and each other reason only beside none | 6.8 | the unit's last output line copied into the result; a second read of the unit replacing the first result by a plain rename; every status copied into `exited <n>` |
| SJ-15 | The arrival equals the in-memory adapter's `finish` for the same job and line | 6.7 | another key, kind or payload |
| SJ-16 | A result is handed over on every pass until `sent`, and on none behind it | 6.9 | `sent` marked when the arrival is returned |
| SJ-17 | An instance ends when the handed time reaches its `until`, ahead of the worker's step | 6.10 | a clock of the adapter's own; an end only where `until` is before `now` |
| SJ-18 | A job's run limit never passes its instance's `until` | 6.10 | the job limit handed alone |
| SJ-19 | With no configured command no job starts | 6.8 | the request's own text started as a program |
| SJ-20 | The pass calls the manager only for a job that holds the `started` mark or that it is starting | 6.7 | a state read or a let-go for a job with no mark |
| SJ-21 | No job starts where one of the four names is equal or did not read in its form, the check's unit fails or the wrapper words are absent | 6.11 | three names compared; a failed check read as open; a name that did not read compared as different |
| SJ-22 | The check is made once a process, at the first pass that holds a job to start, ahead of that job's other judgments | 6.11 | a job started ahead of the check; a check a job; a job with no checkout judged ahead of a failed check |
| SJ-23 | `sent` marks only a job with a result, and an arrival is returned only where the job's unit was let go or was never started | 6.7, 6.9 | a mark for a job with no result; an arrival returned behind a failed let-go |
| SJ-24 | One pass makes at most three manager calls | 6.9 | a pass that serves every job it lists |
| SJ-25 | A state read or a let-go that fails writes no result, and the job is read again at a later pass | 6.8, 6.9 | a failed read written as `lost` |

### 4.2 B-PR6c: the session's unit and the admitted live launch (U5)

| Case | What it runs | What it asserts |
|---|---|---|
| 6.12 | the frame codec | a `names` frame reads back whole; a stated length of 257 is refused as out of its bound with no body byte read; the kind byte 4 on the peer-to-link direction is refused |
| 6.13 | `tod link` with the test variable absent, and once with the value `0`, over the case's own pipes | its first bytes are one `names` frame of four lines in the order of section 2.6; behind an answer frame of 0 bytes the session runs as #512's case of one prompt does, with the listener at the port that the case's word names; where the input ends in place of the answer, the link exits, and at its exit nothing was bound and the scripted program's start marker is absent |
| 6.14 | the peer's loop over a scripted hosting, with the peer's own four names given by the case | all four differ: one answer frame of 0 bytes, then the session; each one name equal, alone: the child ended and no step; so too a frame with one empty line, with two lines swapped, with five lines, with a line in another form, and a failed read of the peer's own names; a call frame ahead of any `names` frame and a hosting whose start fails: no step, under the word `unit`; a second `names` frame behind an admitted one: no step, under the word `frame`. The words themselves are case 7.6's |
| 6.15 | the adapter's word-list function for one fixed description of a session's unit, and the peer's unit hosting over a scripted start, for fixed words of the peer | the function's whole argument vector equals a literal of the case, and no word of it is a shell; the client's argument vector equals a literal of the case, with the session directory bound read-only, the capped place as the working place and the link's model, limit and port words in it, and equals the adapter's function's for that description; its standard error is the null device and its environment the runtime directory alone |

| Id | Obligation | Case | The wrong build that turns it red |
|---|---|---|---|
| SJ-11 | Every word of the unit's list is a literal of the function or a configured word; no byte of a bundle, a prompt or a run reaches a word | 6.15 | a word made from a task's payload; the command handed to a shell |
| SJ-12 | The list holds every property that answers a control. That the package holds no second list is a review rule, which the pre-PR gate reads | 6.15 | one property left out, one row a property |
| SU-1 | On a live launch the `names` frame is the link's first frame and the only one of its kind, at most 256 bytes, from link to peer alone | 6.12, 6.14 | a peer that takes a `names` frame behind a call; a body read ahead of the length's check; a codec that admits the kind on the peer-to-link direction |
| SU-2 | The link binds no listener and starts no program ahead of the peer's answer, and then binds the port its words name | 6.13 | a link that starts the program and then reports; a port word that is read and not bound |
| SU-3 | No session runs where one of the four names equals the peer's or did not read in its form | 6.14 | three names compared; a session admitted where any one differs; a name that did not read compared as different |
| SU-4 | No session runs where the unit does not start or the settings hold no wrapper words | 6.14; #513's case of a peer with no unit settings, with case 7.6's clause | a fall back to #513's hosting with no unit |
| SU-5 | The session's client is started with the adapter's word list for the session's own description, the null device as its standard error and the runtime directory as its whole environment | 6.15 | a second word list in the package; the peer's environment handed on; `var/tod/agent/sessions` bound in place of the one session directory |
| SU-6 | Under #509's test variable the link writes no `names` frame and every frame and ending of #512's and #513's cases under the variable keeps its bytes | those tickets' cases under the variable, unchanged | a `names` frame written under the variable |
| SU-8 | A connection to the link's listener comes from a process of its own unit alone | DH-3, with its attempt from a host process; the decision file of section 2.6 | a reading in which a process outside the unit connects |

### 4.3 B-PR7: the link and the peer for a placed program (U6 to U9)

| Case | What it runs | What it asserts |
|---|---|---|
| 7.1 | the shaping, as a table over bodies | each row of section 2.7, with `max_tokens` of 0, -1, `1.0`, `1e2`, a number past 64 bits, a text and one above the limit each set to the limit, and 1 and the limit itself kept; a key of the three written with an escape is shaped as that member, and such a key beside its plain form reads 400; every other member keeps its bytes and its place, shown on a body with nested objects, odd spacing and a member named `model` inside a nested object; a member of the three twice reads 400 with nothing framed; with neither word nothing is shaped; with one of the two words alone the link writes its usage line and starts nothing |
| 7.2 | the built link beside the scripted program of #512's cases, which posts a body that names another model, a limit above the policy's and `"stream": true` | the call frame's body, and the body in the model stand-in's log, name the policy's model and limit and hold no `stream` member |
| 7.3 | the stream's maker, as a table over answers | the bytes of the stream for an answer with one `text` block, with a `tool_use` block whose input holds quotes and a line feed, with a block of another type, and with three blocks in order; each equals a literal of the case |
| 7.4 | a reader of the case that folds a stream back into a message, over answers the case generates from its seed | the folded message equals the answer in `content`, `stop_reason`, `stop_sequence` and `usage` |
| 7.5 | the built link over the listener | a request that asked a stream reads status 200 with `text/event-stream`, a stated length equal to the bytes that follow, and the close; one that did not reads #509's whole body; an answer that is no message goes out whole; a refused call closes the connection with no answer; with two connections open at once each answer reaches its own connection. That the second call is framed behind the first answer is the check of #512's own case (EX-C6) |
| 7.6 | `tod peer` as a child of the case, over a scripted link, once for each word of section 2.9 | its standard error holds exactly the one line with the task's id and the word; a canary that the scripted link writes on its own error stream, in a frame's body and in a document stands nowhere in it; an ending with a step writes no such line; a peer with the test variable absent and words that hold no unit settings writes #509's fixed line and no line of this set, hosts nothing and sends no step |
| 7.7 | one loopback session with scripted answers, the link holding the policy's two words and the program posting bodies that the shaping changes in length | the figure of section 2.10 for the scripted program equals the case's literal, printed in the package's measured form |

| Id | Obligation | Case | The wrong build that turns it red |
|---|---|---|---|
| LK-1 | A shaped body names the policy's model, an output limit from 1 to the policy's, and no stream, whatever spelling a JSON reader takes for the three keys | 7.1, 7.2 | the body's own model kept; the greater of the two limits taken; a limit of 0 kept; `"stream": false` left in place; keys compared by their raw bytes |
| LK-2 | Every other member of a body keeps its bytes and its place | 7.1 | the body written back through a map, which moves its members |
| LK-3 | A body the link cannot shape is refused with 400 and nothing is framed | 7.1 | a body that does not parse framed as it came |
| LK-4 | Without the policy's two words the link shapes nothing, and with one alone it does not start | 7.1; #512's cases | a model built into the link |
| LK-5 | A stream goes out for a request that asked one, and for no other | 7.5 | every answer made into a stream |
| LK-6 | The events stand in the provider's order, with one start and one stop a block | 7.3 | a delta ahead of its block's start; no `message_stop` |
| LK-7 | Folding the stream gives the answer: nothing is dropped, added or changed | 7.4 | a block of an unknown type left out; a tool call's input escaped twice |
| LK-8 | An answer that does not read as a message goes out whole | 7.5 | the connection closed on such an answer |
| LK-9 | The stated length equals the bytes written, the connection closes behind them, and one answer reaches the connection that asked it | 7.5 | the answer's length stated for the stream; two requests answered out of their order |
| LK-10 | Each exit of a peer that hosted or tried to host a session, with no step, writes one line with the task's id and one word of the closed set | 7.6 | a build that prints nothing; a build that prints the line for an ending with a step |
| LK-11 | The line holds no byte that a program, a bundle or a provider wrote | 7.6 | a build that prints a byte of the program's error stream, or a refusal's detail |
| LK-12 | The measurement reads the bodies as they are handed to the port, behind the shaping | 7.7 | a reading of the bodies as the program posted them |

### 4.4 B-PR9a: the reports' two facts and the sink's repair (U14)

| Case | What it runs | What it asserts |
|---|---|---|
| 8.1 | the reports read through the entry, over a root whose sink holds two lines of two tasks; the store holds trace entries with costs for each task, a `fault` entry with a charge among them, in two runs of one task, and entries of a third task | `reports` equals the bytes of today's answer; `facts` holds two entries in the lines' order, each with its line's key, the operation's `created_at` and the sum of its own task's entries over both runs, the fault's charge included and the third task's left out; a second read behind one further trace entry of the first task gives the greater sum for its line |
| 8.2 | the failure rows | an empty sink gives two empty lists; a line whose operation row the store does not hold gives two nulls; a failed read of the store gives 503 with 0 bytes |
| 8.3 | the repair, as one table over files of the case, and through a start | the table's rows: a file that ends in a partial line is cut to the end of its last complete line, and a later `deliver` under the torn line's key appends one line; a file of complete lines reads unchanged; an empty file reads unchanged; a file of one partial line reads empty. Through a start: a start behind a kill inside the sink's append serves the sink, where today every later `deliver` answers `Unavailable`; through the kernel's ledger over the file adapter, an operation left `Dispatched` by a stop inside the append is delivered again behind the repair and reads `Confirmed` with one line; the adapter's landed cases of `open` keep their results |

| Id | Obligation | Case | The wrong build that turns it red |
|---|---|---|---|
| RF-1 | The member `reports` keeps its bytes | 8.1 | each line parsed and written back |
| RF-2 | `facts` holds one entry a line, in the lines' order, under the line's key | 8.1 | the entries in the store's order |
| RF-3 | A line's cost is the sum, at the read, of `cost` over the trace entries of its operation's task: every run, faults included, no other task | 8.1 | the scope's settled spend; the `output` entries alone; the last run alone; a cost kept from the first read |
| RF-4 | A line's time is its operation's `created_at` | 8.1 | the time of the read |
| RF-5 | A failed read of the store answers 503 with 0 bytes and never a cost of 0 | 8.2 | an error read as "no entries" |
| RF-6 | The repair cuts a torn tail and nothing else, at a start alone, under the file's lock, and one line a key holds behind it | 8.3 | the last complete line cut; the repair inside `open` |

### 4.5 B-PR9b and B-PR9c: the configured service (U10 to U13, U15)

Cases 9.1 to 9.8 and 9.10 are B-PR9b's, with SW-1 to SW-19 and SW-21; cases 9.9, 9.11 and 9.12 are B-PR9c's, with SW-20, SW-23, SW-25 and SW-26. The cases of a configured service stand in the test target `start`, whose required feature becomes `agent`, since a landed case holds that target as the one whose features reach the child-process runner. Cases 9.10 and 9.12 start processes and stand outside every `acceptance::pN::` family, as #509 rules for process cases.

| Case | What it runs | What it asserts |
|---|---|---|
| 9.1 | the door's reading and `route`, as one table over bodies, on a configured and on an unconfigured service | the configured door refuses exactly the bodies the unconfigured one refuses; each accepted body is appended under the source, the key, the kind and the subjects of #521's route table; the three rows on which the door's reader and a stricter reader would part are among them: a member `body` twice, white space ahead of and behind the object, and a `body` of each JSON type |
| 9.2 | ten deliveries through a configured entry: two that route to `triage` and eight of other feeds and untyped `dst` bodies, a tracker's event and a change under review among them | two tasks and two runs; eight events stored `Pending` with no task in the held source's compartment; the health document of the configured entry lists both sources with `accepted` of 2 and 8. A control leg on an unconfigured entry gives ten tasks, and its health document lists `intake` alone. With the store's clock stepped past the alert period, an old-work alert stands for the one event left pending under `triage` and none for the eight held ones |
| 9.3 | the set-up | a first configured start registers two scopes and two cursors with the configured cap, and a stop at the set-up's registered point reads two scopes and two cursors in the staged store; a configured start on a root that an unconfigured start built adds the triage scope and its cursor and leaves every stored row of the root byte-equal, and a post held ahead of that start's settled write reads 503 while the store already holds the triage cursor; a second configured start changes nothing |
| 9.4 | the registration's check | a third cursor, a triage scope with another or a further publish id, an `intake` scope with a grant, and an unconfigured start on a two-source root each end `unhealthy` with `stores`; a stored cap that differs also writes the line that names `TOD_SPEND_CAP` |
| 9.5 | the configuration's reader, as a table of environments | none of the names: unconfigured; all needed ones in form: configured; each of the first four rows of section 2.12's table ends at status 1 with the one line that names its key, and the root holds no `var`; the row of a build without the feature is one case of a default-feature target; the wired value of a configured start holds the child-process runner, a policy and the model access adapter, and that of an unconfigured one the fixed peer, no policy and the stand-ins; a refusal of the runner's descriptor check ends the start; the policy of a configured start holds the constant output limit, and the function that makes the policy's instruction version gives two versions for two limits under one goal file |
| 9.6 | provider calls through the entry, with the model stand-in behind the port | under a configured service a session's call reads `Model` and the scope's spend holds its charge; the deadline handed to the adapter equals the constant and the adapter's own values arrive unchanged. That the same request under a worker with no policy reads `Refused(Invalid)` with nothing stored is a landed case of the forced model path (EX-V21) and is not written again |
| 9.7 | the service's launch function | a task whose scope publishes to another id, or to the owner's destination, fails the launch; `prompt.md` is the goal file's bytes and the one line; `bundle.json` holds exactly the members `build`, `seed` and `invariant` in the canonical form, for a stored payload with locators, unknown members and odd spacing; a task of an empty delivery gets neither the file nor the line; the inputs file has mode 0600 and stands within its bound; the work directory is empty; the returned words and environment equal literals of the case, the two policy words and the unit's settings among them |
| 9.8 | the runner's launch hook | two tasks get two launches; two submits of one free id run the function once; a function that fails accepts nothing, and a later submit of that id reads `New` |
| 9.9 | a run of several turns through the entry, with the case's own wait in place of the idle wait | the loop takes no idle wait between two turns of the held run; it enters the case's wait while the held run has no request ready; the count of passes between two turns equals a literal |
| 9.10 | `tod peer` under its triage arm | the inputs are read once and within the bound; an absent file, one over the bound and one that does not read each end with no step and the word `host`; through the entry, a session with no result leaves the peer's one line on the service's standard error, and a canary on the link's error stream does not appear there |
| 9.11 | a tool call through a configured entry | the job is recorded at the call and closed by the next pass with `not started: no command`; its result is appended under `triage` and the wait reads `Completed`; a stop between the append and `sent` gives one `Handled` event that settled the wait and one dropped repeat; the adapter's directory moved away for one pass ends no process, and the result is handed over once it is back; a failed append hands the result over again at the next pass; a `sent` that fails behind a landed append ends the loop with no second append, and the next start hands the result over once |
| 9.12 | the crossing: a configured entry with the child-process runner, `tod peer`, `tod link` under #509's test variable, the scripted program of #512's cases posting requests that ask a stream, and the model access adapter over a scripted client | a bundle posted to the door ends as one task `Done` and one report line that the reports read returns with its two facts, the cost above 0; an event of another feed posted beside it stands held with no task and no run |

**Two seams of the entry serve these cases,** each in the form the entry already has for the reader of referenced values and for its stop points: the entry takes the path of the model access adapter's client as an argument, and the `serve` arm always passes one constant; and the entry's host value holds one function that receives each launch ahead of the runner, for which the `serve` arm passes the identity and a case adds #509's test variable. No production path sets that variable. Both change the landed case that holds the entry's five arguments and its host value's members, which section 2.18 names.

| Id | Obligation | Case | The wrong build that turns it red |
|---|---|---|---|
| SW-1 | A configured door refuses exactly the bodies that the door refuses today | 9.1 | the route's typing used as the door's refusal, which would refuse an untyped `dst` body |
| SW-2 | On a configured service only a bundle or an empty delivery of the feed `dst` gets a task and a run (C8, its endpoint's half) | 9.2, 9.12 | every accepted body appended under `triage`; a worker that lists both sources |
| SW-3 | A held event is stored and bound to no task | 9.2 | the held source left untaken, so its arrivals are never acknowledged, the spool's one file fills to its size budget, and `append` then refuses the triage source's bundles too; the worker's take-in used for it, which binds |
| SW-4 | A first configured start registers the two scopes and the two cursors inside the build | 9.3, by its stop at the registered point | the triage scope registered behind the rename, where a kill leaves a root with one source |
| SW-5 | A configured start on a standing root adds the triage scope and its cursor and changes no stored row | 9.3 | the `intake` scope rewritten; the pair written at every start |
| SW-6 | A configured start admits exactly the registration of section 2.11 | 9.4 | a check that counts cursors and reads no publish set |
| SW-7 | The triage scope publishes to the private sink alone, and the `intake` scope to nothing | 9.3, 9.4 | the triage scope granted every destination the sink's adapter names; the grant put on the `intake` scope |
| SW-8 | The health document lists both sources on a configured service and `intake` alone on the other, and the loop raises alerts for `triage` alone | 9.2 | one source listed on a configured service; an old-work alert raised for the held source |
| SW-9 | The agent's configuration is whole or absent | 9.5 | a start that runs with the needed names in part |
| SW-10 | Each configuration refused ahead of the root's making ends at status 1 with one line that names its key and touches no path | 9.5 | the refusal behind the root's making; a line that names no key |
| SW-11 | One site makes the runner, the policy and the ports: the wired value of a configured start holds the child-process runner, a policy and a cap above 0, and that of an unconfigured one the fixed peer and no policy | 9.5, 9.6 | the policy set from one name and the cap from another, so that one of them stands alone |
| SW-12 | A service with no agent configuration behaves as the commit named in the head does, also in a build that holds the feature `agent` | the landed cases of the service, unchanged but for the cases section 4.7 names, run once more under the feature; 9.2's control leg | the route called on an unconfigured door |
| SW-13 | The deadline handed to the model access adapter is the service's constant; the deadline and the runner's end bound together stand under the stale bound; the policy's output limit is the constant that the deadline admits | 9.5, 9.6; one compile-time assertion, which is a review rule since its absence fails no case | a deadline read from the environment; an output limit read from the environment |
| SW-14 | The model access adapter's own values reach it unchanged | 9.6 | a value parsed and written back in another form |
| SW-15 | One free id runs the launch function once, and a function that fails accepts nothing | 9.8 | the function ahead of the duplicate check; a failed launch that leaves the id spent |
| SW-16 | No session starts for a task whose scope publishes anywhere but to the private sink. A start refuses such a registration (SW-6), so on a service this state is unreached and the row is read at the function alone | 9.7 | the check left to the kernel's dispatch, behind a paid session |
| SW-17 | The session directory holds `prompt.md` and, for a bundle's task, `bundle.json` with the build, the seed and the invariant alone, each written by host code from the goal file and from typed values | 9.7 | the stored payload's bytes copied into the file; the bundle's text formatted into the prompt; a locator written into the file |
| SW-18 | The launch writes no name into the working place, which is empty at `session/new` | 9.7; DH-14 | the bundle written into the work directory |
| SW-19 | The inputs file is private to the service's user, within its bound, and read once by the peer; the words and the environment that the launch returns are those of section 2.13 | 9.7, 9.10 | the inputs passed as words of the peer; a read with no bound; the two policy words dropped from the returned words |
| SW-20 | A turn of a held run waits out no idle period of the loop, and the loop waits while a held run has no request ready | 9.9 | the idle wait ended by a delivery or a stop alone; a ready hook that always signals |
| SW-21 | The service's standard error gains the peer's error stream, which holds its fixed lines, and no byte of the error stream of a link, of a unit's client or of a program | 9.10; 6.15 for the unit's client | the link's or the unit's client's error stream let through as well |
| SW-23 | A job's result reaches its wait once, through `triage` | 9.11 | the result appended under `intake`, whose compartment is not the wait's; `sent` ahead of the append |
| SW-25 | A failed pass or a failed append ends no process and loses no result, and a failed `sent` appends no arrival twice in one process | 9.11 | a failed append marked `sent`; a loop that goes on behind a failed `sent` and appends at every pass |
| SW-26 | With the real processes on the path, a posted bundle ends as one report line with its two facts, and an event of another feed reaches no run (C6 and C8 in the repository) | 9.12 | a link that answers a whole body to a request that asked a stream, on which the scripted program fails its turn; an unshaped body, which the adapter's check refuses; a door that does not call the route |

### 4.6 B-PR10: the deployment (U16)

The obligations of the deployment are the host-run lines DH-1 to DH-22 of section 2.16, 21 lines since the id DH-8 is not used. Each is a reading on a deployment of the ticket's head, recorded in the pull request with the stage that read it. The falsifier of a line is the reading that fails it: an attempt of DH-2 to DH-5 that succeeds, a session of DH-6 that starts, a canary of DH-7 that is found, a process or a file of DH-9 that is left, a name of DH-12 that is present, a report of DH-17 that does not appear or appears twice, a run of DH-19 that starts. A control's line is sound only with its control row, in which the same attempt from a unit without the property succeeds. A line that fails is reported with its reading; a failed control holds the landing.

### 4.7 Rules for every case

- A case waits on an event and on no sleep, and asserts no wall-clock bound. A deadline, a limit and an idle period are judged on a clock or a wait that the case steps.
- Each case names the wrong build that turns it red. A case, a clause or a count that no wrong build fails alone is not written.
- No case of the repository starts a unit, needs a service manager or calls a provider. The provider stands behind the model stand-in or a scripted client, and the placed program behind the scripted program of #512's cases.
- A kill is a stop at a named point followed by a fresh value or a fresh process over the same directory or root.
- A case never asserts a minted id's value. A case that draws from a seed reads it from the variable the repository's seeded cases read.
- No existing case under a judged prefix changes. A landed case outside those prefixes that a ticket changes is named in the ticket with the decision file that changes it: the wired value's listing in the shadow test and in the service's cases, the closed list of the binary's environment reads in its two files, the case on which files name the child-process runner, the case that holds the entry's arguments and its host value's members, and the features' case of the target `start` (B-PR9b); each case that compares the reports read's whole answer (B-PR9a); and the two cases of #512's draft on a link with the test variable absent (B-PR6c). The cases of #512's and #513's drafts that assert a fixed line of an ending stand in the package's test target `start`, outside every judged prefix; where one changes, the ticket that changes it names it. The landed case that counts the call sites of the worker's pass stays as it is, since the adapter's function has a name of its own.

## 5. Maps and what the catalog leaves open

### 5.1 Each invariant, decision and criterion with its records and cases

`EX` records are implemented claims of section 3; the others are proposed obligations of section 4. A cataloged property is a claim that its check must still establish. A row names the records whose check is the rule's first evidence; a record names every rule it serves.

| Rule | Records | Cases and lines |
|---|---|---|
| DV1 | SJ-12 | 6.15 for the spelling; DH-2 for the effect |
| DV2 | SU-8; SJ-12 | 6.15; DH-3 |
| DV3 | SJ-12 | 6.15; DH-4 |
| DV4 | SJ-12 | 6.15; DH-5 |
| DV5 | SU-1 to SU-6 | 6.12 to 6.14; DH-6, DH-12 |
| DV6 | SJ-11, SU-5, SW-17, SW-19; EX-C1 | 6.15, 9.7; DH-7, DH-12 |
| DV7 | SU-8; EX-C1 to EX-C4, EX-C13 | the drafts' cases of #512 and #513; DH-3 |
| DV8 | SJ-11, SJ-14 | 6.7, 6.15 |
| DV9 | SJ-1, SJ-14 to SJ-16, SJ-23, SW-23; EX-S1, EX-S2, EX-S11, EX-S12, EX-S16 | 6.3, 6.7, 6.9, 9.11 |
| DV10 | LK-1 to LK-4, SW-11, SW-13, SW-14; EX-C20, EX-V21, EX-V22 | 7.1, 7.2, 9.5, 9.6; DH-16; the adapter's ticket for every body |
| DV11 | SW-1 to SW-3, SW-26; EX-T5, which holds the opposite for a service with no agent configuration | 9.1, 9.2, 9.12; DH-19 |
| DV12 | SW-6, SW-7, SW-16; EX-V19 | 9.3, 9.4, 9.7 |
| DV13 | SW-9 to SW-11; EX-V22 | 9.4 to 9.6 |
| DV14 | SW-12, SU-6 | the landed cases on both builds; 9.2's control leg; the diff's reads |
| DV15 | RF-1, RF-6; EX-V17, EX-V18 | 8.1, 8.3 |
| DV16 | EX-V2 | no new case: the root's lock is the one check, and L4 states the rest; DH-21 |
| DV17 | LK-10, LK-11, SW-21; EX-C18 | 7.6, 9.10 |
| DD1 | SJ-1 to SJ-7 | 6.1 to 6.4 |
| DD2 | SJ-2, SJ-3, SJ-7 | 6.2 |
| DD3 | SJ-14 | 6.7 |
| DD4 | SJ-11, SJ-12, SU-5 | 6.15 |
| DD5 | SU-3 | 6.14 |
| DD6 | SU-1, SU-2, SU-4, SU-6, SU-8 | 6.12, 6.13, 6.14 |
| DD7 | SJ-14 to SJ-17, SJ-23 | 6.7, 6.9, 6.10 |
| DD8 | LK-1 to LK-4 | 7.1, 7.2 |
| DD9 | LK-5 to LK-9 | 7.3 to 7.5 |
| DD10 | LK-10, LK-11, SW-21 | 7.6, 9.10 |
| DD11 | SW-8, SW-9, SW-12 | 9.2, 9.5 |
| DD12 | SW-1 to SW-7 | 9.1 to 9.4 |
| DD13 | SW-9 to SW-11, SW-14 | 9.5, 9.6 |
| DD14 | SW-13 | 9.5, 9.6; the assertion; DH-20 |
| DD15 | SW-15 to SW-20 | 9.7 to 9.10; DH-14 |
| DD16 | SW-23, SW-25 | 9.11 |
| DD17 | RF-1 to RF-5 | 8.1, 8.2 |
| DD18 | RF-6 | 8.3 |
| DD19 | DH-1 to DH-22, without DH-8 | the readings of B-PR10's stages |
| DD20 | LK-12; DH-20 | 7.7; DH-20 |
| C6 | SW-26, RF-1 to RF-4, LK-5 to LK-7, SJ-14 to SJ-16 | 9.12, 8.1, 7.2 to 7.5, 6.7; DH-16 to DH-18 |
| C7 | SW-9 to SW-11, SW-13; EX-V22 | 9.4 to 9.6; DH-16; its second half is the model access adapter's ticket |
| C8 | SW-1 to SW-3, SW-26 | 9.1, 9.2, 9.12; DH-19 |
| C9 | SW-12, SU-6 | the diff's reads and the landed cases |

**Clauses that no repository case decides.**

- The effect of each property of the unit's word list (DV1 to DV4). Case 6.15 holds the spelling, and the start check reads four names. The host-run lines are the only evidence, read once (L17).
- One worker a store (DV16). The root's lock keeps a second service process out, and no code checks a second worker inside one process.
- That the package holds no second word list (SJ-12) and that the assertion of DD14 stands (SW-13). A second list or a missing assertion fails no case; the pre-PR gate reads both.
- What a model's answer says. No case grades a judgment; #517 puts the grade on a live model at the third milestone.

### 5.2 Each fault or state of the new behaviour with the records that need it

Section 3.5 holds the same map for the implemented claims. "Host" means that a line of B-PR10 constructs it and no repository case does.

| Fault or state | Records | The case or line that constructs it |
|---|---|---|
| A stop between the returned arrival and `sent`; behind `sent` | SJ-16, SW-23 | 6.9; 9.11 |
| A name left in `scratch/` by a stop inside `provision`, `submit` or the making of a result | SJ-1, SJ-2, SJ-14 | 6.4, by a planted name; 6.7, by a second value |
| A put-in-place that fails with the name absent | SJ-2 | 6.4 |
| The adapter's directory out of reach; one record that does not read | SJ-2, SJ-5, SJ-6, SW-25 | 6.1, 6.4; 9.11 |
| A second adapter value; a value made behind a restart | SJ-1, SJ-14 | 6.1, 6.3, 6.7 |
| An instance at its limit, with the handed time apart from the host's clock | SJ-17 | 6.10 |
| A request in the grammar and one outside it | SJ-14 | 6.7 |
| A unit left in its starter's namespaces; a `names` frame that reports a name that did not read | SU-3 | 6.14 by equal names; DH-6 on a host |
| A `names` frame out of its bound, its direction, its order or its form | SU-1, SU-3 | 6.12, 6.14 |
| An answer withheld from a live link; the input's end in its place | SU-2 | 6.13 |
| A body with a doubled or an escaped key, a limit that is no integer from 1 to the policy's, another model, a stream | LK-1 to LK-3 | 7.1, 7.2 |
| An answer with a tool call, with a block of another type, that is no message | LK-6 to LK-8 | 7.3 to 7.5 |
| Two connections at once at a link | LK-9 | 7.5 |
| Each ending of a session with no step, with a canary on every stream a program writes | LK-10, LK-11, SW-21 | 7.6, 9.10 |
| A sink torn by a stop inside its append; an operation left `Dispatched` | RF-6 | 8.3 |
| A further trace entry of a line's task behind a first read | RF-3 | 8.1 |
| A store that cannot be read at the reports read | RF-5 | 8.2 |
| A root that an unconfigured start built; a stop at the registered point of a first configured start | SW-4, SW-5 | 9.3 |
| A registration with a third cursor, another publish set or another cap; an unconfigured start on a configured root | SW-6, SW-7 | 9.4 |
| A configuration in part, out of its form or with a cap of 0 | SW-9, SW-10 | 9.5 |
| Events of other feeds beside bundles; held events past the alert period | SW-2, SW-3, SW-8 | 9.2 |
| A task whose scope publishes elsewhere | SW-16 | 9.7, at the function alone |
| A launch that fails; a repeated submit; two tasks | SW-15 | 9.8 |
| A held run with no request ready | SW-20 | 9.9 |
| A failed append; a failed `sent` behind a landed append | SW-25 | 9.11 |
| A kill of the service inside a call or inside a session; a host lost with its unsynced writes | DH-9, DH-10; L21 | host: the chaos stage |
| A process inside a unit that signals, connects, reads or writes outside its bounds | SU-8 | host: DH-2 to DH-5 |
| A configuration file planted in a session's working place or above it | SW-18 | 9.7 for the empty place; host: DH-14 |

### 5.3 Cases not written, and what is given up

Each is a scenario that a landed case or a host-run line already observes, or that no wrong build of this increment fails alone.

| # | Case | What observes its obligation | Given up |
|---|---|---|---|
| 1 | A unit started under a real manager in a repository case | DH-2 to DH-7 | the repository proves the logic around a unit and nothing of a property's effect (L17) |
| 2 | A loss of the host's unsynced writes under the adapter's directory | the chaos stage's loss of a host | across it a job can be recorded twice (L21) |
| 3 | A client that closes ahead of its answer; a post that races the turn's end | none; EX-C6 and EX-C7 name the wrong builds | those two builds of the link stay green; DH-20 reads the connections of the placed program |
| 4 | A second worker on one store beside a long call | the root's lock (EX-V2) | L4 |
| 5 | A refused commit at a run's settling step, through the service | the kernel's cases behind EX-V12 and EX-V16; DH-21 | L5 is read on a host or not at all |
| 6 | The made stream against the provider's own reader or the placed program | case 7.4's reader, written apart from the maker; DH-17 | a difference between the public form and what the program takes shows first on a host |
| 7 | A session of a task that meets its old unit | DH-10 | the count of `unit` lines behind a kill is a reading |
| 8 | Each refusal of a provider call through the entry | case 7.6 over a scripted link builds each word; the kernel's landed cases hold each refusal | a difference between the reply the kernel gives and the value the script builds |
| 9 | A report line torn in a running process | none | L23 |
| 10 | A provider call asked behind a cancel of its task, through the service | the kernel's landed cases of a cancel, which advance the task's token in its own commit; EX-S15 for the ports | no wrong build of this increment fails it, so no case of the service is written |
| 11 | Two calls of one session with no take-in between them, behind a renewal that failed | none | a true stale alert is not shown by a case |
| 12 | The placed program's permission requests | DH-22 | OQ5 |

### 5.4 The fresh evaluation of the merged catalog

A reader that took no part in the discovery read the merged catalog against the code at `f5f8abcf` by the four lenses of `/testing:property-discovery-and-catalog` (harness fit, coverage balance, implementability, wildcard). It sampled 24 implemented records against their lines, six a family, and built or ran nothing, so each judgment on a falsifier was made by reading.

**The result.** The evaluator returned 27 findings: 4 high, 17 medium and 6 low; 11 gaps, 14 refinements and 2 biases. As read, the catalog did not pass the skill's gate. Each finding was then applied as a form, an obligation, a case row or a stated limit, and the two biases are carried as an open question (the body's OQ-D5). The evaluator did not read the text behind those changes. A second reader then checked the findings of this evaluation and of three further reviews of the draft, 81 in all, against this file: 67 applied, 7 closed another way and 7 in part, and the parts it found open were closed after it.

The catalog now holds 78 implemented claims and 84 proposed obligations. Of those, 62 are checked by rows of repository cases and 22 on a host alone (the 21 host-run lines and SU-8). Every containment control (DV1 to DV4), the credential line and the caller check of the link's listener are among the 22. The findings on the start of a job's unit wait with that design (section 2.20), and three ids that no wrong build of their ticket failed alone left the catalog. Of the sampled implemented records, 22 said what their lines hold, two said more than their lines and one cited a neighbouring line; the three are corrected.

**What a reader of the catalog should know.**

- **Containment is read on a host, once.** The repository holds the spelling of the word list (case 6.15) and the compare of four names. A property that the manager accepts and that has no effect passes every repository case and the start check (L17).
- **The live path is first read whole on a host.** The crossing case runs under #509's test variable and starts no unit. The chain of launch, peer, unit command and link's words is held by literals in cases 6.15 and 9.7 and read whole by DH-17.
- **Every existing check is unaudited.** No test was run and no wrong build was tried for an implemented claim.
- **The obligations that state progress carry no time bound:** a result handed over until it is sent, a held run's turn, the crossing.
- **Rows that stay weak.** SW-16 is unreached on a service and read at the function alone. A proposed row holds its obligation, its case and its wrong build; it holds no priority and no confidence, since none is evidence before its ticket is built.
- **The four strongest records:** SW-2 with case 9.2, whose control leg shows the same ten bodies as ten tasks; LK-7 with case 7.4, read back by a reader written apart from the maker; RF-3 with case 8.1, where one fixture separates four wrong builds; SW-5 with case 9.3, byte equality of every stored row.

**What the evaluation changed in this text.**

- Names that did not read: the start check holds the four names to one form and one order (section 2.6; case 6.14; SU-3).
- The compare is with the caller: HA8 and DH-6 state and read that the service stands in the manager's namespaces.
- Rows that their wrong build did not fail gained the state or the stop that fails it: SW-4 (a stop at the registered point), SW-20 (the loop waits while nothing is ready), SW-8 (an alert that is due), LK-12 (bodies that the shaping changes), SW-25 (a failed pass).
- SW-12 is read on the shipped build as well: the landed targets run once under the feature.
- A line's cost is the sum at the read and can rise (RF-3; case 8.1; HA2).
- The redelivery behind a repair is read through the ledger (case 8.3).
- Three states of the directory have rows: an unreadable record, a scratch leftover, a result made whole (cases 6.4, 6.7).
- The shaping reads keys as a JSON reader decodes them and keeps an integer from 1 to the limit alone (case 7.1).
- The live path's words are compared with literals (cases 6.15, 9.7).
- The implemented records that a ticket ends or narrows are listed (section 3.5).
- Two connections at once have a row (case 7.5) and a figure (DH-20).
- Host-run lines gained a control sentence each where a line could pass with nothing reached (DH-3, DH-7, DH-9, DH-12, DH-14, DH-19).
- Rows that are structure are marked as review rules (SJ-12, SW-13), and SW-11 and SW-12 name their observation.

**What the one round of review changed behind the evaluation.** The start of a job's unit waits, since no deployment of this increment names a replay command: seven tickets stand where eight stood, and the design of a job's start is kept under the lines "The design that waits". The policy's output limit is a constant. Each id and each clause that no wrong build fails alone left. The readings of the host run were held to what a stated limit, an open question or a working figure names.

### 5.5 The skills applied to the specification

Each was available and ran as a fresh read-only pass with one question. The router's contract was applied in context.

- `/systems-design:llms-and-agents-as-system-components`, on what a bundle's text, a session's request body and a job's result can steer and reach. It gave the list of what an injected instruction reaches: three texts of a bundle, the spend of up to 32 calls a session and of repeated sessions under the restart bound, the act, the members of a request body, and what a unit can read. It changed section 2.7 (what the increment rests on at the model access adapter), section 2.13 (no locator in a session's hand), the roads through `/proc` in DH-4 and DH-7, the program's digest in DH-13, the reading that a session read its bundle (DH-17) and L19.
- `/operational-resilience:production-readiness-review`, for its table of evidence items alone, against section 2.16. No grade and no verdict was given. It changed the order of the first configured start against the controls, the attempts made inside units that the service's own code built, the way back from a configured root (L19), and where DH-20's figures come from. An owner, an on-call road, a restore rehearsal and a runbook are items of a later milestone.
- `/systems-design:idempotency-and-unknown-outcomes`, on twelve operations of the new behaviour, each with its key, where its evidence is kept, what a repeat does and what a kill leaves. It changed the step that puts a name in place and which of its failures means what, the scratch directory, the guard of `sent`, the loop's end on a failed `sent` and the crash model of L21.
- `/software-design:invariant-driven-domain-modeling`, on the states of a job's directory, of an instance and of a unit beside its files. It gave the invariants as checkable sentences. It changed the relation between a result and its `sent` mark (SJ-23) and the session unit's name beside a second run; what it gave for a started job waits with that design.
- `/testing:property-discovery-and-catalog`: four passes on implemented behaviour (section 3), and its step 8 as the fresh evaluation above.
- One further fresh reader checked this file's sentences on code and on published text against the commit, the drafts and the issues. It found 19 that differed or were incomplete, each corrected: the binary's `serve` arm is #223's, the landed cases that B-PR9b changes are named, the adapter's function has a name of its own, the refusal words cover every tag, and a report line can stand ahead of its confirmation.

**Weighed and not routed.** A deployment pipeline's design and a review of a service configuration's rollout: the deployment's program, its unit file and its stack stand outside the repository, and B-PR10 reads a deployment and designs none. A state machine's design: a job's files are listed in section 2.2 and their rules stand in section 2.5, with no second party. A bounded-resource design: each limit is a working figure that a host reading replaces. No installed skill owns the properties of a Linux sandbox; the host-run lines carry that risk, and L17 says so.
