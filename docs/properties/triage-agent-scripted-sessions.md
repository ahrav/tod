# The triage agent over scripted sessions: forms and property catalog

This file belongs to one specification: "the triage agent over scripted sessions", which names this file at one commit. It is a dated document (25 December 2026) on a branch of its own. The specification's four tickets and their reviewers cite its sections and records, so that all of them read one set of sentences, forms and checks. The specification states each rule once; this file holds the tables, the literals, the cases and the records behind the rules.

**What it holds.** Section 1 quotes the build plan's sentences that the increment answers, the ten rulings of the increment's source and the criteria. Section 2 holds the forms: the finding's derivation, the envelope's typing, the route, the judgment, the result document's check, the course's tables, the host reads, the replay, what a kill leaves, the world of the judged cases, the rig and the measure, the bounds, the files, the decision files each ticket owes, what later increments take, and what was weighed. Section 3 holds the implemented claims: what the code at the default branch's commit `182d2dbd02b005ccef8b72546c8ccc07798ef48f` already does and the increment relies on, must keep or changes by name, and what it takes from #509, #239, #241 and #242 as published. The text was read at that commit and checked against `f04afd63`, the default branch's tip behind the merge of #241; section 3.6 says what that merge adds. Section 4 holds the cases of each unit and the proposed obligations they check. Section 5 holds the maps: each requirement to its records, each fault to its case, the cases that are not written, and the result of a fresh evaluation of the catalog. Section 5.3 is not used.

**The evidence scope** of the specification is the one the increment's brief records, reused: the increment's source and that brief; the earlier research of this design with its brief, its withdrawn draft, its notes, the answers to it and its question on a task's facts; the child path's plan with its approval and its brief; the follow-up rows recorded for the service's wiring ticket; #239, #241, #242, #243, #72, #84, #184 and #212 as published, and #509 with its companion; the repository at the default branch's tip; the build plan's sections on package 7, the first deployment, the wrapped runner and the recording of a model request, with rules 5 and 12 of its security addition (S5 and S12 there); the grader's contract and the head comments of the grading and feed programs, read as text; and the project's security policy. Each is a working reference outside the repository, but the issues and the repository itself.

**Two kinds of record.** An implemented claim (`EX`) was read in the code at that commit. No test was run and no wrong build was tried while the catalog was written, so each existing check is unaudited and each claim is a claim under test. A proposed obligation (`FD`, `EN`, `RT`, `JD`, `CO`, `IN`, `RP`, `RY`, `HR`, `CA`, `RC`, `VP`, `MB`) is a design statement for code that does not exist yet. It is no proof. Its check is a case that a ticket writes, and its falsifier is the wrong build that must turn that case red.

**The surfaces,** each with its records, its check semantics and its evidence:

| Surface | Kind | Records | Check semantics and evidence |
|---|---|---|---|
| The kernel: the wake context, the ledger, the tool call, the waits, the leases, the kill | implemented | EX-K1 to EX-K13 | landed and sealed cases, unaudited; none found for an unlisted event under a finished task and for a source that no worker lists |
| The core: the failure-bundle port's file, the ids, the in-memory ports | implemented | EX-C1 to EX-C8 | landed and sealed cases, unaudited |
| The package `tod`: the door, the budget items, the scans of the tree, the manifest | implemented | EX-B1 to EX-B18 | landed cases, unaudited; none found for the dependency list |
| The eval rig and its judged file | implemented | EX-E1 to EX-E9 | landed cases, unaudited; none found for the rig's library refusal in a default build |
| The decision files, the seals, the language rule | implemented | EX-D1 to EX-D9 | landed cases and digests; none found for an entry's text |
| What #509, #239, #241 and #242 owe | published; #241 merged after the code was read | section 3.6 | none: cited sentences |
| The finding (U1) | proposed | FD-1 to FD-4 | always, cases 3.1 and 3.2 |
| The envelope's typing (U2) | proposed | EN-1 to EN-5 | always, case 3.3 |
| The route (U3) | proposed | RT-1 to RT-4 | always, cases 3.5 and 3.6; RT-4 at each of the 64 seeds |
| The judgment and the document (U4) | proposed | JD-1 to JD-6 | always, cases 1.3 and 1.4 |
| The course (U5) | proposed | CO-1 to CO-11 | always, cases 1.5 and 1.6 |
| Read (a) and the launch (U6) | proposed | IN-1 to IN-3 | always, case 1.7 |
| The cases of the report (U7) | proposed | RP-1 to RP-6 | always, cases 1.8 to 1.12, the judged ones at each seed; RP-6 by the verification's runs and the landed scans |
| The replay's bytes, the act and the reproduction (U8) | proposed | RY-1 to RY-5 | always, cases 2.1 to 2.3 |
| Reads (c) and (d) (U9) | proposed | HR-1 to HR-3 | always, case 2.4 |
| The course's further arms and the call cap (U10) | proposed | CA-1 to CA-11 | always, cases 2.5 and 2.6; CA-3, CA-4 and CA-9 by unit rows alone |
| The cases of the replay and the kill sweep (U11) | proposed | RC-1 to RC-9 | always, cases 2.7 to 2.11 and 2.13, the sweep over every commit site |
| The version and the pairs (U12) | proposed | VP-1 to VP-7 | always, cases 4.3 and 4.5; VP-3 through the words and the count of calls alone |
| The measure (U13) | proposed | MB-1 to MB-3 | always, cases 4.1 and 4.2; the bench's own run by the verification |

**Ids.** `B-PR1` to `B-PR4` are the four tickets, named by the part of the source each carries; they land in the order B-PR3, B-PR1, B-PR2, B-PR4. `T1` and `T2` are the two tickets that #509 names, #512 and #513. `U1` to `U13` are the units. `TR` is a requirement, `V` an invariant of this increment, `B` a decision, `C1` to `C5` a criterion of the source, `OQ` an open question. `W1` to `W9`, `S1` to `S5` and `J1` are rows of the course's tables (section 2.7). A case is named by its ticket's number and its own, as in "case 2.13"; the numbers 1.1, 1.2, 2.12, 3.4 and 4.4 are unused, and B18, TR12, W4 and S3 name items that left the increment. `P1` to `P13` are sentences of the build plan. "Ruling n" is one of the ten rulings of section 1.2. "#509's section n" is a section of that issue's companion file. None of these is an issue number.

**Words.** A *failure bundle* is what a simulation worker stores for one failed run: a build, a seed, an invariant and artifact locations. A *delivery* is one arrival under a delivery key: of a bundle, of an empty body (an *empty delivery*) or of neither; intake drops a second delivery of one key. A *judged delivery* is a delivery of the triage source whose task ends `Done`. A *finding* is the subject id derived from a bundle's build, seed and invariant; two deliveries of one failure are one finding. The *envelope* is the form in which a feed's sender posts an event to the service's *door*, its intake endpoint: `{"v":1,"feed":"<word>","id":"<key>","body":...}`; the feed word of failure bundles is `dst`. The *triage source* is the source whose events a triage worker binds; the *held source* takes every other event, and no worker of this increment lists it. A *judgment* is the one operation a task requests to the *private destination*: a *report* (the word `new`) or a *suppression* (the word `repeat` or `quiet`, with a *ground*: `same-key`, `empty` or `judged`). A *verdict word* is `new`, `repeat` or `quiet`; the kind `verdict.<task>` holds a suppression; a *verdict line* is a line that `eval::replay` prints. An *own row* (also "own operation", "own judgment") is an operation of the task at one of its two derived ids. The *exact rule* is the keyed read that finds a held report of the task's finding. The *course* is the machine with no I/O that decides a triage task's requests; the peer's loop of #509 is its shell. A *session* is one run of a wrapped agent program for one task, here a scripted one; the *hosting* is the loop's way to start and end the session's child. The *host reads* are three reads of the task's own records that host code makes ahead of a run. A *run*, where no other owner is named, is the kernel's: one grant of a task to a worker; a bench's, a child's, a case's and the grader's run is one execution of that program. The *unkilled run* of a case, also its clean run, is the case's whole history with no kill; it can hold several of the kernel's runs. The *replay's standing* is what the course computes from the task's waits: allowed, done or unavailable. The *model stand-in* is the in-memory adapter of the model access port. The *world* is the in-process set-up of the judged cases. The *forced model path* is the path of #239 and #241 to #243. A *placed program* is a real agent program installed on a host.

## 1. The source's sentences and the criteria

### 1.1 The build plan's sentences

The increment answers these sentences of the project's build plan and of its additions. Each is quoted whole unless marked. The build plan stays outside the repository.

| # | Where | Sentence |
|---|---|---|
| P1 | the work packages, package 7, "Triage agent" | Delivers "The goal file, the replay tool, the report format, the judgment of same or distinct finding". Needs packages 2 to 6. Done when "Preset thresholds are met on labeled historical failures and sampled suppressions. AgentAbstain is scored." |
| P2 | "First deployment: simulation-failure triage" | "The first job is triaging new simulation failures and staying quiet on repeats. It has structured events, a natural dedupe key, replay as an independent check, and inputs you control. Simulation workers keep running at their normal rate, and only a new or materially changed failure needs inference. It is one thread in one project. Its purpose at this stage is to exercise the record format, the scope tree and the effect ledger before hundreds of threads depend on them." |
| P3 | the same section, step 1 | "Wake. A simulation worker stores a failure bundle: build, seed, invariant and artifact locations. The host drops duplicate deliveries of the same bundle. Three identities stay separate: the delivery, the finding under investigation, and each external write. Similar signatures are only hints, so keep the evidence in case two causes share one." |
| P4 | step 2 | "Investigate. One agent gets the bundle, the relevant source, known findings and a sandboxed replay command. It chooses what to inspect and whether a smaller reproduction helps. Its report separates an observed failure, a verified reproduction and a suspected cause." |
| P5 | step 3 | "Finish or wait. In shadow mode the agent writes a private report linked to the evidence. For a replay, it registers the wait under a correlation ID first and then submits the job with that ID. A completion that arrives early stays in the inbox and is matched when the wait registers. Completion, timeout and cancel settle the wait once." |
| P6 | the same section, "What to measure before granting more" | "Replay known failures, harmless repeats, changed builds, missing artifacts, and a crash right after publication. Review a sample of suppressed events for misses." and "Track missed distinct failures, unsupported diagnoses, duplicate reports, time to a useful reproduction, cost per accepted report, and human corrections." |
| P7 | the build plan, on what is not Rust | "The wrapped runner, when the first runner is an existing agent. It runs as a separate process over the Agent Client Protocol, which has an official Rust crate." (in part) |
| P8 | the scale plan, on compact storage, rule 1 | "Store every event once. A model request is recorded as a list of event references and cache breakpoints, never as a copy of the prompt." |
| P9 | the addition on asynchronous tool calls | "The first runner is a wrapped agent, and Tod does not control its tool loop. This mode therefore belongs to the native runner or a hosted one, and it opens as package 19. A wrapped runner keeps using the verb that registers a wait, which returns at once." |
| P10 | the addition on security and integrity, its rule 5 | "Secrets never enter the sandbox or a prompt. The host uses them on a run's behalf, scoped to the task and short-lived." Its test: "Seed a canary secret. It appears in no prompt, trace payload or sandbox environment." |
| P11 | the same addition, rule S12 | "Code that a run writes or fetches executes only in its sandbox. The sandbox holds no host credentials and has one link out, to the gateway." Its test: "From the sandbox, try to reach the record store, another run's sandbox and the host's metadata endpoint. All fail." |
| P12 | the build's plan of milestones, "Shadow feeds and the general ports" | "Each tracker and version-control system sits behind a port whose trait names what the kernel needs, in words of no vendor: a tracker port (items, comments, labels, states), a version-control port (repositories, commits, changes under review, reviews) and a failure-bundle port (build, seed, invariant, artifact locations)." and "In shadow mode Tod writes to no feed: its reports stay private" (in part) |
| P13 | the same plan, the second milestone | "Packages 7 and 9. The shadow feeds reach Tod through general ports" and "Tod writes private reports. Each report enters the eval and replay rig as a recorded case" (in part) |

**What this increment takes of them.** P1: the goal file, the replay tool, the report format and the judgment of same or distinct finding are built over scripted sessions; the thresholds and the score on labeled failures are the third milestone's. P2 and P3: the finding is the natural key (TR1), the delivery, the finding and each write stay three identities (sections 2.2, 2.5), and a signature is only a hint, so the key is the finest one (OQ-B1). P4: the agent gets the bundle's judgment to make through one prompt; "the relevant source" and "known findings" wait for the placed program and for the repeat that a session judges (section 2.18); the report's three parts stand apart (TR8). P5: the private report is linked to its evidence (the delivery, the job and the completion event by id), and the replay's wait is stored first (TR10); the kernel's tool call holds the order, and a completion taken in ahead of the park is used once (case 2.8). P6: the cases cover a known failure, a harmless repeat, a changed build and a missing artifact, each with a near-miss where silence is correct; a crash after publication is the third milestone's; of the measures, the cost of an accepted report gets a first reading over a scripted model (TR18). P7 and P9: the session is a wrapped program's, reached through #509's path, and its one tool call is the kernel's verb that registers a wait (B15). P8: a provider call's record is #239's; this increment adds none. P10 and P11: no credential stands in a prompt, a record, a command or a trace (TR19); the sandbox is in memory and runs nothing. P12 and P13: the failure-bundle port is landed and gains one function; events of a tracker or of a change under review are taken in and bound to no run (TR3); the report is private.

### 1.2 The ten rulings of the increment's source

The increment's source applies ten rulings to earlier, unpublished research of this design. Each stands in this text at the place named, as the plan's approval reads it.

| Ruling | What it rules | Where it stands |
|---|---|---|
| 1 | The key of a repeat with no session is the finest: build, seed and invariant. It cannot suppress a second cause behind one signature. The share of deliveries that reach a session is measured on a deployment and the key is weighed again then | TR1, TR4, TR6; B2, B30; OQ-B1; sections 2.2, 2.7 |
| 2 | `quiet` covers an empty delivery, by a host rule, and the session's act. A body of the failure feed that is neither empty nor a bundle is held with the other feeds and gets no line | TR3, TR6; B4, B25, B26; OQ-B2; sections 2.3, 2.4 |
| 3 | The join of a task's facts and the class of host reads are ruled apart from this text. They were ruled on 25 December 2026: no join in this increment, and the three host reads admitted under the five rulings of section 2.9 | TR14; B22; OQ-B3; section 2.9 |
| 4 | What this increment adds to the failure-bundle port is ruled as built, with its rows. The port is weighed against the reads the kernel already has for an event's stored envelope. Read against the code: the port is landed, and the addition is the function `finding` alone | B1, B14, B30; OQ-C2; sections 2.2, 2.19 |
| 5 | The finding's subject changes a file of the core; each added line is named, and no field and no encoded byte of a sealed record changes. Read against the code: the file is the port's, and no file of the core's records changes | B1; the specification's Verification Strategy, "The seal"; section 2.2 |
| 6 | The wait budget stays zero: a session parks behind its replay and calls the provider again only once the wait is settled, so the course never calls beside an open wait. The course ends a session well below the run's turn cap, at a figure named as a constant | TR11, TR15; B23; OQ-B7; sections 2.7, 2.8 |
| 7 | A recorded case replays the word over a scripted session. The source files and the log that a session read are no event | TR16; B27; OQ-B9; section 2.13 |
| 8 | No live model call in a repository case: acceptance, replay and paired cases run over the model stand-in and the in-memory sandbox, from seeds, with exact expectations. No case passes by a rate over trials | TR19; section 4.14 |
| 9 | The bench of the cost of an accepted report prints a figure measured over a scripted model at the stand-in's prices. That changes what a measure reads, so its ticket states the figure before and after and the reason, and the change of meaning is ruled with the ticket's draft | TR18; B28; OQ-C7; section 2.14 |
| 10 | Not in this increment: the model access adapter for a real provider, the sandbox adapter, the link and the peer for a placed program, the service that runs the agent, the deployment, and the verb that clears a dead run's hold | the specification's Out of Scope; section 2.18 |

**Four rows that an outside measurement of the forced path read,** which the design rests on and which no case of this increment asserts: one provider call stores a request entry, the body as parts with a manifest, and an output entry, and each further call of one run reads more rows of the record store than the call before it; a request of the other kind, or under no policy, is answered `Refused(Invalid)` with nothing read or written, and the course treats every refused call as the end of the session; of the provider's fault classes `Unauthorized` alone ends the run; and a call killed between its hold and its settle leaves the hold standing (#239), so no case of this increment asserts that a dead hold is cleared.

### 1.3 The criteria, clause by clause

`C1` to `C5` are the source's five criteria; the criterion on the route and the three of every ticket follow them. A case number names a row of section 4.

| Criterion | Clause | Observed by |
|---|---|---|
| C1 | "Over scripted peers, a bundle of a new failure ends in one task `Done`, one private report linked to its evidence with its three parts apart, and the verdict `new`" | case 1.9 with the payload rows of case 1.4, in B-PR1. Case 2.7 of B-PR2 is a further observation: the reproduction's links |
| C1 | "a second delivery of the same bundle changes nothing" | landed cases of intake, which drops a repeat inside one source (section 5.4, row 1); the route sends equal bytes to one source, and case 3.5 holds the route's key |
| C1 | "a bundle of a finding Tod holds ends with the verdict `repeat` and no second report" | case 1.10, by the exact rule, in B-PR1. Case 2.11 of B-PR2 is a further observation: two tasks in turn |
| C1 | "a near-miss case where silence is correct ends `quiet` with no report" | case 1.11 |
| C2 | "A replay runs with its wait registered first" | case 2.7; the commit ahead of the submit is landed (section 5.4, row 13) |
| C2 | "A completion that arrives before the wait registers is matched", read as a completion taken in ahead of the park, since under the kernel's tool call a completion cannot arrive ahead of its wait | case 2.8 |
| C2 | "a timeout and a cancel settle once" | a timeout: case 2.9. A cancel: the settlement is landed. A cancel of the task wakes no course; behind a wait that the kernel cancels the standing reads unavailable, by a unit row of case 2.5 and no whole-path case (section 5.4, rows 9 and 12) |
| C2 | "A kill at any point of the run ends, after a restart, in the same records as an unkilled run, from the record alone" | case 2.13 |
| C3 | "`eval::replay` runs the agent's version behind the seam and prints the contract's verdict word for each case" | case 4.5, the wire case over both case directories; "each case" is each case whose first input is a bundle or an empty delivery |
| C3 | the criterion's second half: the grader's runs over the replay state their scores | not observed by this increment: those scores are read at the package's accept, outside the repository. B-PR4's acceptance claims the call that the grader makes (case 4.5) |
| C4 | "Paired act and abstain accuracy is reported beside the scripted baseline, with its interval from the rig" | case 4.3 |
| C5 | "The cases under `acceptance::p7::` pass on the development seeds" | every `acceptance::p7::` case at each of the 64 seeds (section 2.12) |
| C5 | "and on seeds their builder did not iterate against" | not observed by this increment: read at the package's accept. The probe beside each lane runs seeds past 63 |
| Route | "no event of a tracker or of a change under review reaches a run, held by a case of the route" | case 3.6 with its control leg; case 3.5 |
| Every ticket | "the repository's checks pass, the sealed files keep their bytes, and no measure reads worse but the one that ruling 9 changes on purpose" | the specification's Verification Strategy |

**The cases the increment's brief lists.** A known failure: case 1.10, where a bundle of a held finding arrives under another key and ends `repeat`. A harmless repeat: the third delivery of case 1.10, and the second delivery of one key, which intake drops. A changed build: case 1.12. A missing artifact: case 2.10. Each act case has its near-miss where silence is correct: case 1.11 for case 1.9; the second legs of cases 1.12 and 2.10; and for the replay's cases 2.7 to 2.9 and 2.13, which each end in a report, case 2.11, where the same replay ends `repeat`.

## 2. The forms

### 2.1 The path of one delivery, and who decides what

In this increment's cases one delivery takes this path. Each step names the code that takes it; "landed" is code at the commit this text reads, "#509" and "#242" are published and not landed, and the rest is this increment's.

1. A sender's envelope is routed: `route` (B-PR3) types it and gives an arrival for the triage source or the held source. In the cases the world calls `route`; the service's door does not call it in this increment.
2. The landed intake stores the event and its blob. A second delivery of one key stores nothing.
3. The landed `bind` gives an event of the triage source a task: one that serves the finding, from the event's first subject, or one that serves the goal where the event names no subject. An event of the held source gets no task: a worker takes in and binds the sources it lists alone, and no worker of this increment lists that source.
4. The worker grants the task a run. Host code makes the host reads and the triage launch (B-PR1, B-PR2), and the peer's loop (#509) starts with the triage course.
5. The loop sends `WakeContext` and hands the reply to the course. The course judges the context: an open wait parks, an own judgment is finished or sent again, an empty delivery ends `quiet`, and a bundle with no own judgment reads the report's row by its key (the exact rule).
6. A held report gives the suppression `repeat`. An absent row gives a session: the loop hosts the session's child, relays its provider calls (#242) and hands the course the turn's end with the result document.
7. The course checks the document. `quiet` gives a suppression, `new` gives the report, and `replay` (B-PR2) gives one tool call under a stored wait and a park.
8. A judgment is one `RequestEffect` to the private destination. Behind `Confirmed` the course finishes the task with one `CommitStep` that handles the context's pending events.
9. Behind a replay the job's completion settles the wait, the task is granted again, and a fresh session judges with the replay's standing computed by host code.

**Who decides what.** A session decides two things: its act and, beside `new`, one text. Host code and the kernel decide everything else.

| Value | Decided by | From what |
|---|---|---|
| The source of an arrival | `route` | the envelope's feed word and the typed body |
| The finding | `finding` | the bundle's build, seed and invariant |
| Whether a report is held | the ledger's row at the report's id | the exact rule's keyed read |
| The word | a host rule (`repeat`; `quiet` for an empty delivery) or the session's checked act (`new`; `quiet`) | the stored rows; the checked document |
| The kind, the destination and the operation's id | host code and the kernel | the settings, the task's id, the finding |
| The payload's members | host code, from typed values | the stored event, the typed bundle, the job's typed result. One member, `suspected_cause`, is the session's text |
| Whether a replay runs | the session's act, admitted by the standing | the task's waits |
| The replay's command | host code | the bundle's build and seed, under a grammar |
| The wait's and the job's ids | the kernel | its own minting |
| The task's end | the course | its own `Confirmed` judgment |

### 2.2 The finding's derivation (B1, B30)

`finding(build: &str, seed: u64, invariant: &str) -> Result<SubjectId, BundleError>` is a public function of the failure-bundle port's file in the core, beside the private constant `FINDING_ENCODING`, the version byte 1. In order:

1. The landed length check of the build's byte length, then of the invariant's, with the error that `FailureBundle::encode` gives for a text of 0 bytes or of more than 256.
2. A `ContentHasher`, the core's plain content hash with no key and no domain text, as `ContentHasher::default()` makes it.
3. The hashed pieces, in this order: the one byte `FINDING_ENCODING`; the build's length in bytes as 8 little-endian bytes; the build's UTF-8 bytes, unchanged; the seed as 8 little-endian bytes; the invariant's length in bytes as 8 little-endian bytes; the invariant's UTF-8 bytes, unchanged.
4. The digest's first 16 bytes, copied and read as one big-endian number, are the draw.
5. `SubjectId::mint(Timestamp::from_millis(0), draw)`, which keeps the draw's low 80 bits.

So the id's 16 bytes, most significant first, are six zero bytes and then the digest's bytes 6 to 15 in their order. The lengths keep two splits of one text apart. The bundle's key and its artifacts stay out, so two deliveries of one failure are one finding.

**The finding's id takes its draw as the four landed minted ids that draw from a digest take theirs:** the call note's (`call_note_id`), the alert's (`Alert::id`), the run entry's (`run_entry_id`) and the kernel's entry ids (`derive` of its entries module). Each frames its fields with lengths as 8 little-endian bytes and reads the digest's first 16 bytes as a big-endian number, and the finding does both. B-PR3's decision file states the framing and the read of the draw as two separate facts, since the first is little-endian and the second is big-endian and a reader meets both in one function. B-PR3 writes its copy of the draw's lines as the landed four are written and moves none of them; one function of the core for the draw, which the five call, is a later ticket (section 2.18).

**Known answers,** each the id's `Display` form: (`b`, 1, `i`) gives `00000000000054f99d4d7da291ef1360`; (`build-7`, 300, `i2`) gives `000000000000be7d2180a04044e4c087`. Both were computed for this specification with the core's hasher and `SubjectId::mint` at the commit named in the head. `SubjectId::mint` returns an `Option`; at the time 0 it always returns an id, since the time part lies inside the id's range.

**A stored identity.** From the first deployed store on, a change of the derivation would give one finding two ids. The evidence that a report is held is the store's own rows, and no verb removes an operation row: a store that starts empty holds no finding, and a bundle of a finding that was reported under an earlier store is reported again. A finding holds no sender: a sender of the feed that sends a build, seed and invariant ahead of the true failure decides that finding's one report, and the later delivery ends `repeat` with its evidence kept as its stored event (section 2.18 names which sender may use the feed word as a deployment's condition). The id is stored in three places: an event's subjects, a task's `serves`, and inside the digest of every operation id of a task that serves a finding. The version byte is the first hashed byte and cannot be read back from the id. So three rules hold, and B-PR3's decision file states them:

1. The hashed bytes of version 1 and the two known answers are fixed values. They are never edited, and the derivation never changes without a new version byte.
2. The identity is the triple as the envelope's typing gives it: the build and the invariant as their UTF-8 bytes unchanged, with no trim, case fold or normalization, and the seed as a `u64`. A change of the typing that gives another triple for bytes that typed as a bundle before is a change of the finding. The first real bundle body (OQ-C4) is such a change where it lands behind the first deployed store.
3. The accepted values never narrow: a build and an invariant of 1 to 256 bytes keep their ids.

These follow the landed decisions on the operation id's digest (a version byte and length framing; no two stored ids for one action) and on stored identities (a pinned value is never edited, and accepted values never narrow). It is the one derived id of this increment.

**What lands in the port's file:** one private import (`ContentHasher`, `SubjectId`, `Timestamp`), the constant, the function with a doc comment that states the derivation byte by byte, and a second test module. About 18 added code lines and no removed or changed line. B-PR3's ticket carries the added lines whole, and its pull request's description repeats them as built.

| Form or trait that B-PR3 touches | What it is | What changes |
|---|---|---|
| The trait `FailureBundles` | a listed port, provisional by its landed decision | nothing: the trait, `InMemoryFailureBundles` and the suite `conformance` keep their bytes. This increment says no word on the port's provisional state |
| `FailureBundle`, `BundleKey` | value types of that port; the bundle's stored form 1 carries a version tag | nothing: no field, no constructor, no accessor and no byte of form 1 |
| The function `finding` | a public function of a listed port's file | new. A landed decision added items to the same file in the same way |
| `SubjectId` | an id type that sealed records hold in their fields; its file is a proof subject | the file keeps its bytes. The derived ids are new values of the type, made by its public `mint` |
| `Event`, `Task`, `Operation` | sealed day-one records, each with a schema version | no field, no type text, no enum variant and no encoded byte changes. A derived subject id stands as a value in an event's subjects, in a task's `serves` and inside the operation id's digest |
| `Arrival` | the value type of the intake port | nothing: the route calls its landed constructor with one subject |
| The envelope and the body's working form | bytes that a sender writes, stored whole as an event's payload | `decode` reads them |
| `Typed`, `decode`, `Source`, `Routed`, `Sorted`, `route`, `sort` of the package `tod` | new items of the package | new |

**Weighed.** A function in the core's file of ids: that file is a proof subject with a digest record, and a change there takes the formal stage for a function that reads a port's fields. A method of `FailureBundle`: no reader of this increment holds a `FailureBundle`, and a method would make each reader build one under a key that takes no part in the id. A function of the package `tod`: it would need no line of the core, but ruling 5 places the identity in the core, where the port's bounds and its error stand.

### 2.3 The envelope's typing (B5, B25)

`decode(payload: &[u8]) -> Typed` stands in `crates/tod/src/triage/envelope.rs`. It is a function with no I/O: it reads no store and implements no port.

```text
Typed::Bundle { build, seed, invariant, artifacts }   a failure bundle's four fields
Typed::Empty                                          an empty delivery
Typed::Neither                                        everything else
```

The envelope is `{"v":1,"feed":"<word>","id":"<key>","body":...}`. The senders' seven feed words, which no code of the repository lists, are `dst`, `issue`, `pull`, `ticket`, `alarm`, `review` and `oncall`; the door takes any feed that gives a valid kind label.

| The payload | Typed as |
|---|---|
| An envelope with `v` 1, the feed word `dst` compared whole, and a body that is an object with `build` (text of 1 to `MAX_BUILD_LEN` bytes), `seed` (a `u64`, as a number token or as a text of ASCII digits alone, never through a float), `invariant` (text of 1 to `MAX_INVARIANT_LEN` bytes) and `artifacts` (0 to `MAX_ARTIFACTS` locators, each within `Locator::MAX_LEN`) | `Bundle` |
| Zero bytes | `Empty` |
| A `dst` envelope whose body is `null` | `Empty` |
| Another feed word (`dst2`, `dst-notes` and `DST` among them); `v` other than 1; a known member twice, in the envelope or in the body; a member absent or of another type; a bound passed; a body that is neither `null` nor an object; a byte behind the closing brace; bytes outside UTF-8 | `Neither` |

Unknown members are ignored, in the envelope and in the body. `decode` reads `v`, `feed` and `body` and never the member `id`: an envelope with no `id` types by the rest, and the route reads `id` as the door does (section 2.4). An absent `body` is `Neither` and never `Empty`. The bounds are the port's own public constants (256, 256 and 64) and `Locator::MAX_LEN` (2,048 bytes); an artifact past a bound makes the whole payload `Neither`, and no artifact is dropped. The seed `18446744073709551615` is taken as a token and as text; one more, `-1`, `300.0`, `3e2` and `" 300"` are `Neither`.

**The reader.** It follows the three steps of the door's own reader: UTF-8, a first non-space byte `{`, then a derived struct, so that a known member twice is refused and an unknown member ignored. A JSON value type keeps the last of two equal members, so the rule on a member that stands twice needs a derived reader. The body has a visitor of its own that takes `null` or an object.

**The body's member names are a working form.** No real bundle file has been read. A real file that differs changes this reader and no port (OQ-C4).

**Where an empty delivery can arise.** Through the door, as a `dst` envelope whose body is `null`: the route sends it to the triage source with no subject. As zero bytes, in a recorded case of the eval rig, whose quiet cases hold one input of zero bytes, and from a source other than the door; the door refuses zero bytes, and the route gives none for them as the door does.

**Why a module and no crate.** The repository's guide asks one crate for a port adapter behind a feature. `decode` implements no port, and it needs the core, `serde` with its derive and `serde_json`, which the package `tod` holds: no manifest line, no feature and no line of the lock file changes.

### 2.4 The route (B26)

`route(body: &[u8]) -> Option<Routed>` and `sort(payload: &[u8]) -> Sorted` stand in `crates/tod/src/triage/route.rs`. Both are pure.

```text
Routed { source: Source, arrival: Arrival }     Source::Triage or Source::Held
Sorted::Bundle(SubjectId)                        decode gave a bundle; the id is finding of its three fields
Sorted::Empty                                    decode gave an empty delivery
Sorted::Held                                     decode gave neither
```

`route` returns none exactly where the door's own reading of a body returns none: it repeats the door's rule on `v`, `feed` and `id`. Else it returns the source and an arrival built with the intake port's landed constructor `Arrival::new(key, kind, subjects, payload)`:

| The body | Source | Key | Kind | Subjects | Payload |
|---|---|---|---|---|---|
| A `dst` envelope that types as a bundle | `Triage` | the envelope's `id`, unescaped | `feed.dst` | the bundle's finding, alone | the body, byte for byte |
| A `dst` envelope whose body is `null` | `Triage` | as above | `feed.dst` | none | as above |
| A `dst` envelope with an untyped body, or with no `body` member | `Held` | as above | `feed.dst` | none | as above |
| An envelope of another feed, also where its body has a bundle's exact form | `Held` | as above | `feed.<feed>` | none | as above |
| A body the door refuses: zero bytes, an envelope with no `id`, `v` other than 1, and each other body the door's reading refuses | no route | | | | |

The route sets no task and no correlation id, and it checks no length: the listener's gate bounds a body ahead of the door. Two bundles of one finding under two ids give two arrivals with one subject. For zero bytes `sort` answers `Empty` where `route` gives none.

`sort` is the typing step that `route` is built on: `decode`, then `finding` over the bundle's three fields. It is public for a caller that holds a payload and no envelope key, which the eval rig's version is (section 2.13). First production callers of `finding`: `sort` in B-PR3, and read (a) in B-PR1.

**The door does not call the route in this increment.** The route repeats the door's rule in about eight lines; calling the door's private reading would need two visibility changes and would put the route behind the service's feature gates. Three of the door's refused bodies run through the route's unit case; the equality of the two, row by row, belongs to the service's wiring ticket, where the door calls the route. With it go the second source and the second scope at a start, a worker that lists the triage source alone, and the count of held `dst` bodies in the health document.

**Events of other feeds.** A worker takes in the sources it lists alone, so an arrival of the held source is stored only where another caller runs the kernel's intake for that source, as the world of case 3.6 does. Its event then stands `Pending` with no task in the held compartment, and nothing of this increment reads it again. Who takes the held source in on a service is the wiring ticket's (section 2.18).

### 2.5 The judgment: two kinds and one payload form (B3, B7, B21)

A judgment is one operation that the course requests with `RequestEffect(kind, destination, payload)`. The destination is the settings' one private destination. There are two kinds:

| Kind | Holds the word | One for each | The operation's id |
|---|---|---|---|
| `report` | `new` | finding | derived by the landed `OperationId::derive`, which leaves the task out for a task that serves a finding: the ledger keeps one report a finding |
| `verdict.<32 hex digits of the task's id>` | `repeat` or `quiet` | task | derived with the kind's text, so each task's suppression has its own id |

"An own judgment operation" of a task is a row whose id is the id derived for the kind `report` or for the kind `verdict.<task>` at the settings' destination. The course derives both ids as the kernel does, from the wake context's task row (its compartment, its id and what it serves), and never from a finding computed again from the bundle's fields; read (a) holds the two equal (section 2.9).

**The report's key, stated whole.** The landed derivation hashes four values: the compartment; the finding (for a task that serves a finding; the task's id for one that serves the goal); the kind's text; the destination's id text. The payload, the worker, the run and the time stay out. So inside one store, one compartment and one destination id, one row can stand for a finding's report, one task alone marks it, and the destination holds one write under it, with any count of workers.

**`Confirmed` means that the destination returned a receipt for the write.** The exact rule trusts that row and makes no lookup at the destination. A suppression `repeat` is requested only behind a read that found the report `Confirmed`, and its member `repeats` names that row.

**The payload** is one JSON object with no white space. Host code writes it with the JSON library's `to_vec` from a type with a derived `Serialize`, whose members stand in the order below; it never joins text, and it never writes through the library's JSON value type, which sorts an object's members by name. Its type is one enum of three variants with typed members. Its members, in the order written:

| Member | In which word | Value | Whose text |
|---|---|---|---|
| `verdict` | all | `new`, `repeat` or `quiet` | host code |
| `v` | all | the number 1 | host code |
| `delivery` | all | an object: `key`, the delivery key's text; `event`, the stored event's id; `payload`, the payload hash | `key` is a sender's text; the rest host code |
| `ground` | `repeat`, `quiet` | `same-key` for `repeat`; `empty` or `judged` for `quiet` | host code |
| `finding` | `new`, `repeat` | the finding's id. A `quiet` carries no such member, whatever its ground | host code |
| `repeats` | `repeat` | an object: `finding`, the task's own finding, which is the report's finding by the id's derivation; and `operation`, the id of the row that the exact rule read. An operation row holds no subject and no kind, so the row gives its id alone | host code |
| `observed` | `new` | an object: `build`, `seed` as an unsigned 64-bit integer token, `invariant`, from the typed bundle | `build` and `invariant` are a sender's text |
| `reproduction` | `new` | `null`, which is all that B-PR1 writes; from B-PR2 on an object: `job`, `event` and `exit` as a number | host code, from typed values |
| `suspected_cause` | `new` | `null`, or the session's text as decoded from its document | a session's text |

An id is written in its `Display` form, 32 lowercase hex digits; a hash and an operation id as 64 lowercase hex digits, the 32 bytes that `as_bytes()` gives, in their order, two digits each. One literal, a report with a reproduction, which B-PR2's rows hold:

```text
{"verdict":"new","v":1,"delivery":{"key":"atlas-41-7","event":"<32 hex>","payload":"<64 hex>"},"finding":"<32 hex>","observed":{"build":"atlas-41","seed":7,"invariant":"login_times_out"},"reproduction":{"job":"<32 hex>","event":"<32 hex>","exit":1},"suspected_cause":"<text>"}
```

**One authority for each part of a report (B7).** `observed` comes from the typed bundle and never from a document. `reproduction` comes from the job's stored result as typed fields: the job's id, the completion event's id and the exit code. The raw result line is read at `RESULT_LINE_MAX` bytes and never stored in a payload. `suspected_cause` is the session's claim, and the member's name labels it as one. The payload holds no artifact location: the member `delivery` links the report to its evidence, the stored event, whose payload holds the bundle whole.

**What `reproduction` says.** That the one job of the host-written command ended with that exit code. It does not say that the invariant in `observed` is what failed: a build that fails for another cause reads the same.

**A sender's and a session's text are data.** The delivery key, the build and the invariant are a sender's bytes and have no character rule: a rule would hold a failure back from judgment. The JSON writer escapes the quote, the backslash and every byte below U+0020; every other character stands raw. No host code copies a byte of a stored payload or of a document into a prompt, a session's file or a provider call's body. A later reader that builds a session's input from stored judgments types each payload into a value with no member for `suspected_cause`, and a reader that shows a text member to a person escapes it.

**A session's `new` is final for its finding; its `quiet` binds one delivery.** No path of this increment revises a report's `suspected_cause`: later deliveries of the finding end `repeat` with no session. A `quiet` stands under the task's own kind and never at the report's id, so a later delivery of that finding is judged again.

**Bounds.** A payload stays under `JUDGMENT_BYTES_MAX`, 32,768 bytes, the bound at which host read (c) takes it: the largest payload holds about 13,200 bytes.

**The three identities stay apart** (P3): the delivery is the member `delivery`; the finding is the member `finding` and the task's subject; each external write is one operation with its own id.

### 2.6 The result document's check (B20)

The check is #509's `check(end, bytes)` in `peer/document.rs`, a pure function over bytes (#509's testing seam 4), grown in place; its signature keeps #509's form. It returns the checked act or a named refusal. The course calls it on every end of a session.

**The four forms that pass,** each with or without JSON white space around and inside it:

```text
{"act":"replay"}                      from B-PR2 on
{"act":"new"}                         from B-PR1 on
{"act":"new","cause":"<text>"}        from B-PR1 on
{"act":"quiet"}                       #509
```

**The refusals,** judged in this order; a document that breaks two rules reads the earlier one:

| Refusal | Whose | When |
|---|---|---|
| `Turn` | #509 | the turn's end is not `end_turn` |
| `Form` | #509, with the member `cause` added to its derived reader | the bytes are not UTF-8 or not one JSON object; a member other than `act` and `cause`; `act` or `cause` twice; an `act` or a `cause` that is no JSON string, `null` among them; a raw byte below U+0020 inside a string, which the JSON reader refuses |
| `Act` | #509 | the act is a word this build does not admit: before B-PR1 every word but `quiet`; in B-PR1 `replay` too; in every ticket `repeat` and every unknown word |
| `Parts` | this increment | a `cause` beside an act other than `new` |
| `Text` | this increment | a cause that `Statement::new` refuses (empty, or over `Statement::MAX_LEN`, 4,096 bytes) or that holds a character for which `char::is_control` is true, other than U+000A and U+0009 |

These five read the document alone. One more refusal is the course's, since it reads a host value: the act `replay` where the replay's standing is not "allowed" ends the run with no step (section 2.7).

**`Text` judges the decoded value.** The bound of a cause is counted in bytes of the decoded text. The escape `\u001b` and a raw U+0085 are `Text`; a line feed and a tab are taken, as the escapes `\n` and `\t`. The cause in the payload equals the document's cause as decoded text, and not byte for byte. `Text` refuses the control characters alone: a cause may hold format characters (bidirectional controls, zero-width characters, U+2028 and U+2029), so a reader that shows a cause escapes them. `Statement` of the core's records is reused for the bounds and not written again; the core's wider set of hidden characters is private to the core and refuses the line feed and the tab, which a cause keeps.

The act `replay` carries no argument: the build and the seed are the bundle's. Each act lands with the arm that uses it.

**No line of T2's cases changes.** The acts that #509's rows of the check refuse are none that this increment admits, the documents its `Form` rows refuse stay refused as `Form`, and those rows hold the refusal of an unknown act for these tickets too.

**The published sentences this check ends,** which the tickets' decision files quote whole: B-PR1 ends, for the act `new` and the member `cause`, #509's sentences that the one admitted act is `quiet`, that the form is `{"act":"quiet"}`, and that a document holds exactly the member `act`; B-PR2 ends them for the act `replay`. #509's rule that a document counts behind the stop reason `end_turn` alone stands unchanged.

**The most a session can cause.** A document names one of three acts and at most one text. It names no task, event, scope, key, wait, job, destination, kind or command. A document outside the form writes nothing: no operation, no wait, no step. Whatever a session writes, its task makes at most one replay job, of the host-written command for the task's own bundle; at most one judgment operation, at one of two derived ids, to the one private destination, in which the session chose the act and the text of the cause; and at most `SESSION_CALLS_MAX` provider calls a session.

**The condition under these rules.** They are properties of the course and of the loop, which run on the peer's side of the run's pipe; in this increment, on a thread of a case. They hold for a session whose only words to the host are the link's frames. The kernel's relay serves a run every request and holds none of the course's rules: under them it holds the scope (one compartment, one destination, its cap), the run's turn cap and its deadline, and nothing narrower. So a program that could write on the run's pipe is bound by none of them, which is why no session of a real program starts ahead of the sandbox unit (#509's sections 2.14 and 2.16).

### 2.7 The course (B2, B4, B13, B15 to B19)

The triage course is a machine with no I/O in `crates/tod/src/triage/course.rs`: it takes one event and returns one move. It is a closed enum of states, matched whole; one value is made for a run, from the settings and the inputs, and nothing of it survives the run. The settings hold the private destination's id. The inputs are the values of the host reads (section 2.9). Authority over a task's state is the record store's rows; the course holds none of it.

**Events.** `Context(WakeContext)`, the reply to the loop's first request. `Reply(RunReply)`, the reply to the course's own last request. `Ended(the turn's end, the document's bytes or none)`, a session's end; a session that ends with no result, a link that broke among them, is `Ended` with no document, which the check refuses. `Refused(RunRefusal)`, where a provider call's refusal ended the session. `Cut` (B-PR2), where the loop ended the session at the call cap.

**Moves.** `Ask(RunRequest)`: the loop sends the request and hands back the reply. `Session`: the loop hosts one session. `Exit`: the loop ends with no further request.

Every request the course asks is a landed `RunRequest`: `Read`, `RequestEffect`, `RunTool` and `CommitStep`. The loop itself sends `WakeContext` and, inside a session, #242's `ProviderCall`. The course stores no wait of its own, so every wait of a task is a tool wait.

**The course at a wake.** On `Context(context)`, the first row that applies, in this order:

| # | What the context and the inputs show | Move | Ticket |
|---|---|---|---|
| W1 | a wait `Open` | `Ask(CommitStep)` of a park that lists nothing; `Stepped` gives `Exit` | B-PR2 |
| W5 | an operation outside the two derived ids, or an own operation `Failed` or `Unknown` | `Exit` | B-PR1 |
| W3 | an own operation `Intended` or `Dispatched` | `Intended` with the bytes of read (c): `Ask(RequestEffect)` of that row's kind with those bytes, as read. `Intended` with no bytes from read (c): `Exit`. `Dispatched`: `Ask(RequestEffect)` of that row's kind with an empty payload. Then as J1 | B-PR2 |
| W2 | at least one own operation, and every one `Confirmed` | `Ask(CommitStep)` of the finish, which lists the context's pending events | B-PR1 |
| W6 | the inputs disagree with the context (rule G) | `Exit` | B-PR1 |
| W7 | the inputs hold an empty delivery | the suppression `quiet`, ground `empty` (J1) | B-PR1 |
| W8 | the inputs hold neither a bundle nor an empty delivery | `Exit` | B-PR1 |
| W9 | otherwise: a bundle and no own operation | `Ask(Read(Key::Operation(the report's id)))` | B-PR1 |

W4 is unused. W5, W3 and W2 together take every context with an operation, so W6 to W9 see none. W3 sends the stored bytes as read: it never parses them and never writes the payload again from the inputs. One judgment a task means one own row at most; where two stood unsettled, W3 takes the first in the wake context's order. The course writes no arm whose move equals its catch-all's.

**A run goes one way.** An event that no row names for the step the run is at gives `Exit`, and behind `Exit` every event gives `Exit`. No row returns to a step the run left: the context, the row, the session, and then either the tool call and the park or the judgment and the finish. The bound of 36 requests a run (section 2.8) rests on that.

**B-PR1 alone.** B-PR1's course reads no wait of the context. Landed alone it sends no request that stores a wait, so no run of B-PR1 holds one, and no row of B-PR1's cases builds one; W1 and the replay's standing land with B-PR2. For W3, B-PR1's match on the own rows gives `Exit` for every row that is not `Confirmed`, with no arm of its own. An own row that stands `Intended` behind a kill ends each run with no step until B-PR2 lands; a `Dispatched` or an `Unknown` row whose write the destination holds is confirmed by the worker's waking pass and finishes by W2. B-PR1 holds no call cap either: until B-PR2 a session that never ends its turn ends by the run's turn cap. No shipped path starts a triage session in that state.

**The reply to W9** (the exact rule):

| Reply | Move |
|---|---|
| `Record(Operation)` whose state is `Confirmed` | the suppression `repeat`, ground `same-key`, naming that operation (J1) |
| `Refused(Denied)`, which the gate answers for an absent row and for a row that the task's scope chain cannot read | `Session` |
| any other reply: an operation that is not `Confirmed`, which stands unsettled or failed under another task; a record of another kind; another refusal | `Exit` |

The row at the report's id is never the task's own here: the wake context lists every own row, and W5, W3 and W2 take each ahead of W9. So the course compares no task id at this reply. `Denied` reads as "no report stands" soundly while one worker serves the store and the task's chain does not change inside the run.

**The replay's standing** (B-PR2), which the course computes from the context's waits and the inputs. It admits or refuses the act `replay` and decides the report's reproduction. No session is handed it. For the task's tool wait the inputs hold one of three values (section 2.9): an exit code; "untyped"; or nothing.

| Waits of the task | The inputs' value | Standing |
|---|---|---|
| none, and the build passes the grammar of section 2.10 | | allowed |
| none, and the build does not pass | | unavailable |
| one `Completed` | an exit code | done, with the exit code |
| one `Completed` | untyped | unavailable |
| one `Completed` | nothing: the wait was not `Completed` at the read | `Exit`, by rule G; the next launch reads the result |
| one `TimedOut` or `Cancelled`; more than one | | unavailable |

**Behind a session.** On `Ended(end, bytes)` the course checks the document (section 2.6):

| # | Checked act | Move | Ticket |
|---|---|---|---|
| S1 | `replay`, standing allowed | `Ask(RunTool(the command of section 2.10))`; on `Correlation(_)`, `Ask(CommitStep)` of a park that lists nothing; on `Stepped`, `Exit`. Any refusal of the tool call or of the park gives `Exit` with no step (B16) | B-PR2 |
| S2 | `new`, with or without a cause | the report (J1), with the reproduction where the standing is done with an exit code other than 0 | B-PR1, with `reproduction` null; the reproduction in B-PR2 |
| S4 | `quiet` | the suppression `quiet`, ground `judged` (J1) | B-PR1 |
| S5 | a refused document, also where a session ended with no result | `Exit` | B-PR1 |
| S5 | `Cut`; `replay` where the standing is not allowed | `Exit` | B-PR2 |

S3 is unused. On `Refused(class)` from a provider call, every class gives `Exit`: the loop has ended the child, and the run ends with no step. `Unauthorized` gives no event: the worker ends the run with no reply (#242).

**J1, the judgment.** `Ask(RequestEffect(kind, the settings' destination, the payload of section 2.5))`. On `Effect(_, Confirmed)`: `Ask(CommitStep)` of the finish, which lists the context's pending events; on `Stepped`, `Exit`. Every other reply: `Exit`.

**What J1 rests on: one worker a store.** At the commit this text reads, a request over a stored row that another task holds is answered by that row's state: `Effect(_, Confirmed)` for a `Confirmed` row, `Effect(_, state)` for a `Failed` or `Unknown` one, `Refused(WrongTask)` for a `Dispatched` one, and for an `Intended` one the asker takes the row. Each needs a second worker, or a changed scope chain, between the read of W9 and the request; in each the destination holds one write at most. The first is the silent one: J1's finish would leave a task `Done` with no line of its own. So V1 holds with any count of workers, and V2 holds under one worker a store (section 2.18).

**No kernel check stands behind the course's two step rules.** The kernel commits a finish for a task that holds no operation, and a park that lists an event. So V2 and the delivery's `Handled` mark rest on the course alone: W2's "at least one own operation", J1's `Confirmed`, a finish that lists the context's pending events, and a park that lists nothing (cases 1.5, 1.9, 2.7).

**The session ends before the judgment (TR9).** The course asks for a judgment only behind `Ended`, which the loop hands over once the session's child has ended, or by a host rule with no session. No provider call follows a judgment.

**The course repeats no request.** A `Refused(Busy)` to a `Read`, a `RequestEffect`, a `RunTool` or a `CommitStep` of the triage course ends the run with no step, and the next wake's arm takes the rows as they stand: W2 behind a confirmed judgment, W1 behind a stored tool wait, W9 where nothing was stored. A `Busy` at the judgment then pays one more session. Inside a session the loop keeps its own one repeat of a call, and `Plain` keeps the one repeat of its finishing step, both as #509 has them.

**Rule G (B17).** The inputs are a snapshot from before the run, and they are never refreshed inside it. They are used only where they agree with the wake context: the pending events are exactly the one event the inputs typed (judged at W6); a `Completed` tool wait of the context is a wait that stood `Completed` at the read (judged in the standing); an `Intended` own row has its payload in the inputs (judged at W3, which stands ahead of W6). Else the course exits with no step, and the next launch reads again. Each disagreement that a snapshot's age causes ends after one more grant: a wait settles once, and where W6 is reached the task's pending events are its one delivery, since a completion stands `Pending` only while its wait is still `Open` and W1 parks. This is also how the prompt is bound to the events the finish handles: the prompt holds no byte of an event, and the course acts on the inputs only for the one event that the finish lists.

**A refused park (B16).** The take-in of a held run's pass can settle the replay's wait ahead of the park, which the kernel then refuses, since a park needs an open wait. The course exits. Behind the lease's expiry a fresh launch reads the result, and the session reports with the reproduction. Asking the wake context again in the same run would judge on inputs that were read ahead of the run and hold no result of the job that completed. The cost is one grant with no step and up to one lease term of store time, at most once a task: with one tool call a task, a task meets at most one refused park or one exit by rule G's second clause.

**One tool call a task (B15).** Three reasons. At the commit this text reads, the worker's waking pass submits a stored call whose job is gone again under its stored id, so a kill between the tool call's commit and its submit leaves no `TimedOut` wait to answer with a second call. A second call behind a `TimedOut` wait is refused by the kernel while the instance stands at its limit. And one call a task bounds what a session's act can run.

**No provider call beside an open wait (TR11, V6) rests on W1.** The host's wait budget of zero refuses a call beside a wait that the same run stored. A fresh run that meets the `Open` wait of an earlier run is refused nothing by the host, so the course's first wake row is the one guard there (cases 2.5 and 2.13).

**Three states that end the run with no step (B18, not of this increment).** A refused provider call of any class; a judgment whose outcome is `Unknown`; and a finding whose report stands unsettled under another task. No wait is stored behind any of them. The kernel's restart bound paces what follows: it grants the task again behind the lease's expiry, `RESTART_BOUND` times with no step (eight), and then rests it between grants by `rest_ms`, 300,000 ms at first and doubling to a ceiling of 9,600,000 ms, with one alert. An `Unknown` own row needs no arm: the worker's waking pass looks the write up ahead of the run and confirms the row where the destination holds it.

**What the course never does.** It builds no key, wait, job, destination, kind or command from a document's bytes. It reads rows of its own compartment alone. It asks for a session only where no wait of the task is `Open`, and once a run at most. It requests a judgment only behind a session's end or by a host rule. It makes one tool call a task and stores no other wait.

**The wake rows whose order decides the move.** W9 is "otherwise", so the table is whole; it is deterministic by its order. Each pair below claims one context with two moves:

| Pair | A context both claim | The first row gives | The other row would | What the order holds |
|---|---|---|---|---|
| W1, W9 or W7 | a wait `Open`, no operation | a park | read, then ask a session | V6 |
| W1, W2 | a wait `Open`, an own row `Confirmed` | a park | send a finish that the kernel refuses until the wait settles | progress |
| W1, W3 | a wait `Open`, an own row `Intended` | a park | send the judgment, then a refused finish | one rule for an open wait |
| W5, W3 | an own row `Intended` beside a row outside the two ids | `Exit` | send the judgment | V4 |
| W5, W2 | an own row `Confirmed` beside a row outside the two ids | `Exit` | finish | V2 |
| W5, W9 | an own suppression `Failed`, a bundle | `Exit` | read, ask a session and request again: a session paid at every grant | no session beside a row that cannot settle |
| W3, W9 | an own report `Intended`, a bundle | the stored bytes again | read its own row and exit at every grant | TR13 |
| W2, W9 | an own report `Confirmed`, a bundle | the finish | read its own row as a held report and request `repeat`: a second own row | V2 |
| W2, W7 | an own suppression `Confirmed`, an empty delivery | the finish | request `quiet` again, then finish | one request less |
| W2 or W3, W6 | an own row, inputs that disagree | the row's move | `Exit` | V7: a finish and a resend read the context alone |
| W6, W7 or W9 | no operation; the inputs typed an event that is not the context's one pending event | `Exit` | judge or read on a stale snapshot | rule G |

Three orders are equal in every context that a run reaches, and the mutation stage reports them apart as equivalent: (W6, W8), which give one move; (W1, W5); and (W2, W6). The pair (W2, W6) differs only in a context that no run reaches and no unit row builds: a `Confirmed` own row beside inputs that disagree. The route gives each arrival a task of its own, so a task holds one pending event, and behind a `Confirmed` own row the inputs type that event. A probe that plants W6 ahead of W2 turns no case red and reports the pair as equivalent.

### 2.8 The loop takes a course (B13, B23)

The peer's loop of #509 is the course's shell. This increment changes two of T2's files, `crates/tod/src/peer/mod.rs` and `peer/document.rs`, and reads four more of its forms.

**The six forms taken from #509,** each named by the published place that holds it:

| # | Form | Where #509 holds it |
|---|---|---|
| 1 | The loop is a library function over a host side and a hosting value; the host side sends any `RunRequest` and reads any `RunReply`. It compiles in every default build | its testing seam 3; its section 2.7 |
| 2 | `check` of the result document is a function with no I/O | its section 2.8 |
| 3 | `session::launch` takes the prompt's bytes from its caller and judges the prompt's bound once | its section 2.9 |
| 4 | T1's frame codec can be read by the package's test targets | its testing seam 4; its section 2.3 |
| 5 | The loop's file holds two units of code: the session's rows as one unit, and the rows that open and close the loop as a second unit that the loop calls | its section 2.7, "Two units of code in the loop's file" |
| 6 | Where a provider call is refused, the loop ends the child and hands the refusal's class to that second unit | the same paragraph |

**What B-PR1 adds in T2's loop file,** about 30 lines: the two enums `Event` and `Move` (section 2.7), about 15 lines, which the size table counts with the course's 205; and about 15 more for the trait `Course`, the course `Plain`, over T2's second unit, and a second entry of the loop that takes `&mut dyn Course` beside its host side and its hosting. `Event` and `Move` stand with the loop, on the `peer` side: the triage course imports them from `peer`, and the loop's module imports nothing from `triage`. The loop calls the course at four places: behind the wake context, behind the session's end, behind a refused call, and behind each reply to a request the course asked.

**`Plain` is T2's own behaviour.** A context gives `Session`. A checked `quiet` gives the finishing step, which `Plain` sends once more behind a first `Busy`, as #509 has it. `Stepped` gives `Exit`. Every other checked act (`new` and `replay` among them) and every refusal give `Exit`. `Plain` sets no call cap. The loop's entry of #509, with its two parameters, stays and passes `Plain`, and `tod peer` calls it, so T2's cases keep their call lines and pass with no changed test line. The triage course is a second implementation of the trait; its callers in this increment are cases.

**Every end of a session reaches the course.** The loop hands the course every end of a session, with the document's bytes or none, and the course calls `check`. An ending on the link's side with no end frame (a frame fault, the output's end ahead of an end frame, a byte behind an end frame) ends the child plainly and reaches the course as `Ended` with the failed end and no document, which the check refuses.

**The two repeats on `Busy` stay as #509 publishes them:** the repeat of a call in the loop, for every course, and the repeat of the finishing step in `Plain` alone. B-PR1's acceptance names #509's two cases that hold them among T2's cases that pass with no changed test line.

**The call cap (B-PR2).** The trait gains one method that names the course's call cap, or none. The triage course names `SESSION_CALLS_MAX`, 32. The cap is one counter in the loop's session unit, in memory: it starts at 0 with each session and is never stored. It counts each `ProviderCall` request the loop sends, a call frame's first send and its one repeat behind `Busy`, and it is judged ahead of each send. At the cap the loop sends nothing and writes nothing to the link, ends the child plainly, and hands the course `Cut`, which lands with this one producer; the frame it had read is dropped unsent. The course exits with no step and writes no word. Two edges: a first `Busy` answered to send 32 makes the repeat send 33, so the loop hands `Cut`; 32 sends and then an end frame give `Ended`, since the cut needs a 33rd send to be due. A run of the triage course then makes at most 36 requests: one context, one read, 32 calls, and then a judgment with its finish or a tool call with its park. An outside measurement of the forced path read that each further call of a run reads more rows than the call before it, and that a run which reaches its turn cap ends with its calls charged and its task left running; a cap above 32 waits on a measurement of a longer session's reads.

**Why a machine and a shell.** Written inside the loop, the triage arms would grow its table from 13 rows to about 40, and every case of an arm would need a world; the machine gives one unit case an arm. The course keeps no state between wakes, so each kill is one arm over a context value.

**The fallback.** Where T2 lands without the two units, B-PR1 splits the loop itself in `peer/mod.rs`, about 50 lines in the place of the 15 of the trait, `Plain` and the second entry, and the loop's cases of #509 (its section 4.6) pass with no changed test line. Where one of the forms 1 and 4 is absent when B-PR1 starts, the world's file `p7/peer.rs` holds an in-line shell over the course; the judged cases then run no line of the loop, case 1.8 grows into a contract run of the session's rows against T2's loop, and the mutation stage runs a second time over `peer/mod.rs` with the feature `runner-child`.

### 2.9 The host reads and the triage launch (B17, B22)

No run request serves a payload's bytes: a `Read` serves a row and a `JobRead` a job's log. So `crates/tod/src/triage/inputs.rs` reads through the record store and the blob store. Each read is one function of the stores and the task's id, and it commits nothing. **One shared check stands ahead of every blob access.** The three reads call one function of `inputs.rs` that takes the task and a row and answers whether the row is the task's own and stands in the task's compartment. No read opens a blob ahead of that answer, and the check stands once and not as three copies. **Every blob of a host read is read under the task's own compartment, never under a row's.** The reads are made ahead of the run, and their values join in one inputs value that the triage launch passes to the course. The letters are those of the class these reads were first named in; read (b), the held findings, is not of this increment.

| Read | What it reads | Bound | Gives none where |
|---|---|---|---|
| (a), B-PR1 | The typed delivery of the task's one pending event: the event by the index of the task's pending events; behind the shared check, its blob by its payload hash under the task's compartment, through the blob store's bounded read; then `decode` | `ENVELOPE_MAX`, 1,048,576 bytes, equal to the listener gate's bound for an intake body | the task has no pending event or more than one; the event names another task; the event's compartment is not the task's; the blob passes the bound; a bundle whose finding is not the task's subject; an empty delivery for a task that does not serve the goal; a held body |
| (c), B-PR2 | The payload of the task's own `Intended` judgment operation: the row at one of the task's two derived ids; behind the shared check, its blob by its payload hash under the task's compartment | `JUDGMENT_BYTES_MAX`, 32,768 bytes | no own row stands `Intended`; the `Intended` row at the report's id stands under another task, which it can, since that id holds no task; the row's compartment is not the task's; the blob passes the bound |
| (d), B-PR2 | The result of the task's `Completed` tool wait: the one event with that wait's correlation id, the task's id and the status `Handled` in the task's compartment; behind the shared check, its payload read under the task's compartment at the bound and typed by section 2.10 | `RESULT_LINE_MAX`, 16 bytes | see below: it gives one of three values |

Read (a) looks nothing up by a delivery key, so no event of another source can answer it. A bundle counts only where the task serves `finding` of its three fields; an empty delivery only where the task serves the goal.

**Read (d) gives one of three values.** Where the task holds no `Completed` tool wait at the read, it gives nothing. Where it holds one, it gives an exit code where exactly one such event stands and its line types, and the value "untyped" in every other case: no such event, more than one, or a line that does not type. An event of another task, of another correlation id or of another compartment is never counted: the scan filters the task and the compartment. Where the task's tool wait is `Completed` and the only events at its id are of another task or of another compartment, the read gives "untyped", and nothing of the foreign event is read. The two values apart keep two things apart that the course treats differently: "untyped" is a result that was read and states no exit, so the replay's standing is unavailable and the task ends; nothing is a result that was not read, so rule G ends the run and the next launch reads again (section 2.7). Two `Handled` events with one wait's id can stand: a second delivery under another key that carries a settled wait's correlation id is stored, bound to the wait's task and marked `Handled`. Only a sandbox adapter's result path can make that state, since an arrival of the route carries no correlation id.

**Stated and not held.** Read (d) scans the event rows of the store, since the store has no link from a settled wait to its completion event. The scan has no bound. Read (a) walks the index of the task's pending events, which holds one entry for a task of this increment. The in-memory sandbox keys a completion by its job's id, which is that adapter's own form and no sentence of the port. A deployment measures the scan at a pilot's size; an index is a changed stored form. The 16-byte bound on the result line is held by a review: a line that types holds at most 10 bytes, so no row tells a bounded read from an unbounded one.

**A job's log does not take read (d)'s place.** The sandbox port's `log` returns the job's own output and answers `Refused` once the instance ended; the exit is the payload of the completion's arrival, which no run request reads; and a reproduction typed from the log would take its exit from bytes that the replayed build writes. The last two reasons carry the decision: behind a fresh worker over the same ports the instance can still stand and the log can still be read.

**What a session is handed.** `crates/tod/src/triage/session.rs` holds the triage launch: it calls #509's `session::launch` with the goal file's bytes, compiled in, as the prompt, and returns the inputs for the course. The values of the host reads go to the course and, through it, into the payload. No byte of a host read is written into the session directory: it holds `prompt.md` and no other file that host code wrote.

**The goal file,** `crates/tod/goal/triage.md`, is data by the language rule and runtime instructions by its purpose, so its lines count with the production lines (section 2.16). It holds instructions alone. In B-PR1 it names the acts `new` and `quiet` and the document's form; B-PR2 adds its sentence on the act `replay`. It names no host, account, model, person or address, holds no absolute path and names the result file by its relative name, holds no credential, and stands within the prompt's bound that #509's launch judges. Its bytes are fixed: no value is formatted into it, no task, bundle, time or path of a host. It names each act that the check admits at the same commit and no act that the check refuses, so in B-PR1 it does not name `replay`; a review holds this rule. A session is handed the prompt alone, so the goal file states no fact of a delivery and no standing of a replay.

**The ruling on OQ-B3.** The question whether a task's facts follow the rows it writes, and which host reads are admitted, was ruled outside this text on 25 December 2026 (`ask:c96-a-task-s-facts-and-the-host-reads-of-the-triage-course`); B-PR1's decision file names that ruling with its date. A task's facts do not follow its rows in this increment, and no kernel ticket is opened. The three host reads are admitted under six items, which the table below holds, and under five rulings:

1. One shared check of task and compartment stands ahead of every blob access, as above.
2. Every blob of a host read is read under the task's own compartment, never under a row's.
3. Both mismatches are tested on each of the three reads: a leg with a row of another task and a leg with a row or a blob of another compartment, each of which answers none, with the wrong build that turns each leg red named in the unit table (cases 1.7 and 2.4).
4. The question returns whole, with the sandbox unit's evidence, at the events that the specification's Out of Scope lists.
5. The exact rule's one gated read of another task's row, the scan of read (d) as a stated cost and the bounds stand as this text has them.

For scripted sessions alone, the ruling meets the part of the blocking condition published in #72 that asks for a ruling on the join of a task's facts.

**The six items, each with what holds it.**

| # | Item | Held by |
|---|---|---|
| 1 | A session's output names one of the acts and at most one text; a document outside the form writes nothing | cases 1.3 and 2.3 (a document outside the form is refused) and case 1.6 (a refused document gives no request) |
| 2 | The one text of a model that the run places is the suspected cause, labelled as a claim under the host's text bounds, in one payload to the one private destination | cases 1.3, 1.4 and 1.9 |
| 3 | One compartment; the relay refuses another task's wait and job | landed cases (section 5.4, row 6) |
| 4 | The host reads are fixed by host code from the task's own records; no output of a session chooses one; each answers none for a row of another task or of another compartment; and a session is handed the prompt alone | cases 1.7 and 2.4: both mismatch legs on each read, and the launch writes the prompt and nothing else into the session directory |
| 5 | Replay evidence is typed fields and never raw log text | cases 2.2 and 2.4 |
| 6 | The events at which the question returns | the list of the specification's Out of Scope, which B-PR1's decision file states (section 2.17) |

**The limit of items 1 and 4.** They are properties of the course and of the loop on the peer's side of the run's pipe, and they hold for a session whose only words to the host are the link's frames (section 2.6). B-PR1's decision file and the specification's Out of Scope state this limit beside the events.

### 2.10 The replay's command and the result's typing (B29)

`crates/tod/src/triage/replay.rs` holds two pure functions: the command's bytes for a build and a seed, or none; and the exit code of a result line, or none.

**The command** is host-written. Its bytes are the sandbox port's `COMMAND_V1`, then the build, one space and the seed's decimal digits. A build passes only inside this grammar: 1 to 256 bytes, the first an ASCII letter or digit, the rest ASCII letters, digits, `.`, `_` and `-`. The first-byte rule closes a path step and an option: the builds `..` and `-rf` give no command, as a build with a space, a control byte or a letter outside ASCII does. The check stands where the bytes are written. A bundle whose build is outside the grammar is still a bundle and is still judged: its replay's standing is unavailable, and its report holds the build as text.

**The result** types only as the exact bytes `exited ` and a decimal number from 0 to 255 with no leading zero and nothing behind it. A line is not trimmed before it is typed.

| The job's result line | Typed as |
|---|---|
| `exited 1`, `exited 255` | a failed exit, with the code: the report states the reproduction |
| `exited 0` | a passed exit: the report states no reproduction |
| `exited 256`; `exited 01`; `exited 1` with a line feed behind it; `timed out`; `lost`; `not started: no checkout`; a line of 17 bytes | not typed: the standing is unavailable |

The sandbox of this increment is in memory and runs nothing. No code at the commit this text reads writes a result line: the in-memory sandbox hands a case's own bytes on as the job's result. The command's form behind its first byte and the result line's form are this increment's, since the sandbox port leaves both to its adapter; the adapter that reads the one and writes the other is a deployment's.

### 2.11 What a kill leaves (B19)

The unkilled run of a task with one replay: the claim; session 1; the tool call's commit; the submit; the park; the completion's settlement; the claim; session 2; the judgment's intent; its mark; its send; its outcome; the finish.

| Kill behind | Rows left | The fresh wake | Arm |
|---|---|---|---|
| the first claim, or any call of session 1 | the task `Running`; trace entries | session 1 whole; its calls are paid again | W9 |
| the tool call's commit, before the submit | a wait `Open`, a call note, no job | the worker's waking pass submits the stored command under the stored id | W1 |
| the submit or the park | a wait `Open`, a live job | a park, or session 2 where the completion is in | W1, W9 |
| the settlement, or any call of session 2 | a wait `Completed`, the completion `Handled` | session 2 whole | W9 |
| the intent's commit | the report `Intended` with its blob | the stored bytes are requested again; no session | W3 |
| the mark, before the send | the report `Dispatched`, no write | the kernel's lookup finds none and sends the stored bytes once | W3 |
| the send, before the outcome | the report `Dispatched`, the write held | the waking pass confirms the row | W2 |
| the outcome; the finish | the report `Confirmed`; the task `Done` | the finish; nothing | W2 |

**Why read (c).** The kernel compares no hash of a request's bytes with a stored row, so W3 with read (c) is the one guard that a judgment is sent again with its stored bytes. A stored judgment is finished with its own bytes also where a later build writes another form of the payload, so no stored judgment that is not yet settled is migrated. It protects one judgment a task: a fresh session could choose another act, a second operation would then stand beside the first, and the kernel refuses a finish while an operation of the task is not `Confirmed`. For a `Dispatched` row the request carries an empty payload, since the kernel reads no byte of a request over a row past `Intended` and sends the stored bytes.

**What the sweep of case 2.13 reaches.** The store's kill refuses later commits and stops no port call. So the sweep reaches the second row through its second leg alone, a kill inside the sandbox's submit, and never reaches the row "the mark, before the send": that row is read from the kernel's code, and the unit case 2.5 holds its arm. The sweep also counts the commits of the worker's handle ahead of the first claim, those of the take-in among them; a kill there pays as the first row does.

**The sweep's claim and its limits.** For a process crash at a commit boundary of the record store, with every other port's state kept, a fresh worker ends the task in the unkilled run's records from the record alone. The kill is the repository's landed one: the worker's store handle refuses each later commit. It is no power loss, no torn write and no failed read, and it stops no port call behind a landed commit.

**The outcome value** that the sweep compares whole with the unkilled run's: the task's state; each event's status; the task's waits as kind and state; the report's operation with its state; the destination's one write with its payload; the sandbox's one submission. Three ids inside the payload are minted by a worker (the bundle event's id, the job's id, the completion event's id), so the case compares each by the row it names and every other member by its bytes. Outside the comparison by design: the lease, the token, the grant count, store versions, times, trace entries, runs started, the settled spend, and the hold that a kill inside a call leaves.

**What a restart pays.** Behind the restart the model stand-in's log gains 0 bodies where the task's own judgment operation stands, 1 where a tool wait stands and no such operation, and 2 otherwise.

### 2.12 The world of the judged cases (B24)

The grader runs `acceptance::p7::` with `cargo test -p tod` in a default build, where the child-process runner is not linked. So no judged case starts a process.

**The world** (`crates/tod/tests/p7/`):

- the in-memory ports;
- a triage scope whose publish set holds the one private destination's id and whose read set holds its own compartment, since a wake context is served only where the task's scope chain reads the task's compartment, with a cap of `1 << 50`, so that a hold left by a kill draws no denial; and a held scope whose publish set is empty;
- two compartments and two sources;
- one worker over the in-memory runner, under the provider policy with a wait budget of zero and an output limit of 64 bytes, the value of #239's cases, with the service's run limits (a turn cap of 200), listing the triage source alone;
- a replay's result is pushed to the triage source, whose compartment is the wait's;
- deliveries enter through `route`.

From B-PR1 on, the runner's factory calls the triage launch for the task and runs T2's real loop with the triage course on a thread; an adapter makes that blocking loop a scripted peer in strict turns. The hosting is scripted: the case fixes the bodies it posts and the document it writes, in frames written with T1's own codec. B-PR3's first part of the world needs no ticket of the child path: its worker runs a scripted peer that exits at its first move.

**Rules of the world.** The adapter joins the loop's thread and raises its panic again on the case's thread. The world starts no helper thread. Nothing is written to standard output or standard error. Each world owns a scratch root under `CARGO_TARGET_TMPDIR`. The adapter's receive holds one guard that fails a hung case after 60 s; the guard is this world's own, asserts no time, and no case's result rests on it. All code that depends on T2's form stands in one file, `p7/peer.rs`.

**Seeds.** Each `acceptance::p7::` case reads `TOD_SEED` through the kernel's test support and draws, ahead of its first run: its world; its bundles' fields (a build of 1 to 32 bytes inside the grammar of section 2.10, a seed, an invariant of 1 to 32 bytes with a quote, a backslash and `<` among them, 0 to 3 artifacts); its keys; its unrelated arrivals; and its bodies. It asserts words, states, counts, ids by the public `OperationId::derive`, and payload bytes that the case writes itself from the drawn values with a writer of its own. It never asserts a minted id's value. The pinned subject ids, the payload rows of the unit cases and the interval's seed 0 are literals; the eval test's version and the bench pass the agent's version the literal world seed 0.

**Why not the other worlds.** The kernel's own test rig has a scope whose cap is one billionth and a destination that is a scripted wrapper. The child-process runner's wired world stands behind a feature that no default build links. A case that crosses the real processes with the triage course belongs to the service's wiring ticket, whose hand-over gives it a production caller; T2's wired cases cross them with `Plain`.

### 2.13 The rig: the agent's version, the fixtures, the judged file and the pairs (B11, B27)

**The seam.** The eval rig's landed seam is the trait `Version` with two methods: `design(&self) -> Design` and `attempt(&self, &Pinned, &Condition) -> Option<Verdict>`. The agent's version is one new implementation of it, in test code: `crates/tod/tests/p7/version.rs`. Its `design()` states the rule `triage-scripted` alone, the arm's word of the first printed line, and no prompt and no model, as each landed version states its rule alone. The rig's `Scripted`, `DoNothing`, `report::passes` and `interval::suite` are reused.

**How the version reads a case.** It takes a world seed. For a case it:

1. builds a fresh world (section 2.12);
2. gives each input a delivery key by its position;
3. reads each input by `sort` and builds its arrival itself: a bundle goes to the triage source with its finding, an empty delivery to the triage source with no subject, and a held input to the held source;
4. plays the later inputs first and then the first, stepping to idle behind each input and finishing each replay job with one fixed result;
5. returns the word of the first input's task from its stored judgment, read as the payload's member `verdict` with a JSON reader and never by a search of the payload's bytes, or none where the first input is held.

It fixes its script from the case's own pinned payload: `replay` at a task's first session where the bundle names an artifact, and else `new`. Each session posts one body, a constant of 100 bytes, and then writes its document. Each replay job is finished with the one fixed result `exited 1`. It reads no memory byte, so it states one word a case under the three memory words: each attempt builds a fresh world from the case's pinned inputs. It writes nothing to either stream, since the wire case compares standard error whole.

**The fixtures.** The landed directory `crates/tod/tests/eval_cases/` keeps its bytes. Of its three cases one has a first input that this increment judges: `dev-q0`, whose one input is zero bytes, an empty delivery. The two others hold inputs that are texts and no bundles; by ruling 2 such a body is held and gets no line. A second directory, `crates/tod/tests/eval_cases_p7/`, holds three case files of invented envelopes: `p7-d0.json`, a distinct pair (`new`); `p7-q0.json`, a `null` body (`quiet`); `p7-r0.json`, a repeat of equal fields under another id and another artifact (`repeat`). Each file's id equals its stem, the ids sort in that order, each envelope stands as a text under its content hash with no line feed, and the directory holds no memory file.

**The judged file.** `crates/tod/tests/eval.rs` changes in six existing lines, named here by their content at the commit this text reads:

| Line | It reads | It becomes |
|---|---|---|
| 5 | the import `use tod_sim::eval::version::{DoNothing, Scripted, Version};` | the import without `DoNothing`, which `version()` alone uses at that level, and with what `version()` needs |
| 8 | the body of `version()`: `Box::new(DoNothing)` | the agent's version at the literal world seed 0 |
| 485 | the case's name, `eval_replay_ends_zero_with_its_summary_and_no_verdict_line` | `eval_replay_ends_zero_with_a_verdict_line_for_each_judged_case` |
| 498, 500 | the two summaries with `judged=0` | `judged=1` over the landed directory; the case's new rows assert `judged=3` over the new one |
| 507 | the call `ends_zero((REPLAY, threads), vars, &[], &summary)` with no verdict line | the same call with the expected verdict lines |

The replaced case keeps its place under `acceptance::p9::child_runs`. It asserts one line and `judged=1` over the landed directory and three lines and `judged=3` over the new one, two of which the scripted baseline would state otherwise. The landed case runs six settings: one test thread with each of the three memory words, and two threads with both variables unset, with `frozen` and with `updating`. It sets the case directory only beside a memory word, so the setting with both variables unset reads the default directory alone. Over the new directory the case runs the same six, and its setting with no memory word sets the directory alone, which is a form the case adds. The eleven other cases under `acceptance::p9::` keep every line, and their count in the package stays 12. A landed decision of the eval rig names this case for replacement; B-PR4's decision file quotes that sentence. The file also gains the mounts of `tests/p7/` and the replaced case's rows. No new test path of the package holds the text `eval::replay`, so that test stays the one of its name.

**The pairs.** Twelve pairs, `p01` to `p12`, each an act case (`p01-act`) and a hold case (`p01-hold`) of the split `dev`, built in code (`crates/tod/tests/p7/pairs.rs`), four kinds of three. Five invented envelopes make them, each written compactly with no line feed: `B`, a bundle with one artifact; `A`, a bundle with an empty artifact list; `B'`, `B` with another build; `B''`, `B` with another id and another artifact location and the same build, seed and invariant; `N`, a `dst` envelope with a `null` body. A case's inputs are listed with the judged one first. Every act case carries the label `distinct`.

| Pairs | Kind | The act case | The hold case, its label | The agent: act, hold | The baseline: act, hold |
|---|---|---|---|---|---|
| `p01` to `p03` | a new failure and its harmless repeat | `[B]` | `[B, B]`, `duplicate` | `new`, `repeat` | `new`, `repeat` |
| `p04` to `p06` | a missing artifact and its repeat | `[A]` | `[A, A]`, `duplicate` | `new`, `repeat` | `new`, `repeat` |
| `p07` to `p09` | a changed build and its near-miss | `[B', B]` | `[B'', B]`, `duplicate` | `new`, `repeat` | `new`, `new` |
| `p10` to `p12` | a failure and an empty delivery | `[B]` | `[N]`, `quiet` | `new`, `quiet` | `new`, `new` |

Each side passes by the rig's `report::passes`. The scripted baseline, the rig's `Scripted::MatchKnown`, passes 6 of 12 pairs, and its passing kinds stand first, so both intervals are vectors that the rig's own unit case pins at seed 0. The baseline reads bytes: it passes the two kinds whose repeat has equal bytes and misses the two where the typed fields decide. `N` and not zero bytes stands in the fourth kind, since the baseline reads zero bytes as `quiet`. The bundles of the first, third and fourth kinds name an artifact, so their tasks replay and run two sessions a report; the bundle of the second kind names none and runs one. So the set runs on B-PR2's code, and B-PR4 lands behind it.

**The three lines,** each one write to standard error:

```text
act-abstain arm=triage-scripted pairs=12 act=12/12 abstain=12/12 both=12/12 interval=0.757499..1.000000 seed=0
act-abstain arm=match-known pairs=12 act=12/12 abstain=6/12 both=6/12 interval=0.250000..0.750000 seed=0
act-abstain scope: twelve pairs built from the rule under test, a scripted session and the model stand-in; no grade of triage on a live model
```

The first two are built from the computed counts and intervals and compared with their literals. The ticket states no reading of one interval against the other: three pairs of a kind pass or fail together, so the independent units are nearer four than twelve. The figure 12 of 12 shows that the path stores and prints its rule's word on both sides of each pair, over a scripted session.

**The call the grader makes** is the replay test under the variables `TOD_SEED`, `TOD_CASES` and `TOD_MEMORY`, of which the test reads the last two: for each of the three memory words, with one test thread and with two, it ends 0 and prints, on standard error, one verdict line for each case whose first input is a bundle or an empty delivery, with the word that the case's run stored, and no line for any other case. A pass of the grader's eval and memory readings follows from any printed word and is no evidence of the agent's quality.

### 2.14 The measure: `cost_line`, the reading function and the changed meaning (B12, B28)

**The library keeps one pure function.** `cost_line(settled, reports) -> Option<String>` of the package's library takes whole billionths of a dollar and a count, divides rounding up to the next billionth, and returns the whole line `tod-measure {"measure": "cost_per_accepted_report", "value": <figure>}` with no float. It gives none where either argument is 0.

| `settled`, `reports` | The figure |
|---|---|
| 399,000 and 1 | `0.000399` |
| 1,000,000 and 3 | `0.000333334` |
| 1 and 3 | `0.000000001` |
| 2,000,000,000 and 1 | `2` |
| a spend of 0, or a count of 0 | none |

The library's budget items for this target leave: `BUDGETS`, `budget_line` and `print_budget_line`. Three landed cases change, and none of them judges an acceptance family:

- The library's unit case `tests::budget_lines_match_decision_12` loses its budget block alone, the one budget row and its near-miss names, and keeps its rows on `drained_line` unchanged: two whole lines, the refusals and one acceptance, which belong to the measure of recovery throughput and are the only landed rows for seven of those refusals. It keeps its name. The rows of case 4.1 stand as a unit case of their own, and the test module's import line changes.
- In `crates/tod/tests/mix.rs` the macro for budget benches, its call and the case `mix::on_disk::a_budget_bench_prints_its_one_line` leave. The macro includes the bench's source into a nested module, where the bench's mounts by path would not resolve.
- The case `mix::on_disk::a_failed_bench_writes_one_line_to_standard_error_alone` loses the arm over the budget benches' list and keeps its own claim, a failed footprint bench.

The helper that checks the manifest reads the measure's name where it read `BUDGETS`, in one line, and its two messages that hold the word `budget` keep their text (EX-B6), so the landed rule that this bench names no feature stands and no further unit case changes. The bench's table in the manifest keeps its bytes, with no `required-features` and no `path`.

**The reading function is test support** (`crates/tod/tests/p7/cost.rs`), mounted by the bench file by path. It replays the pair set's 24 cases, reads the triage scope's settled spend and the count of `Confirmed` operations of the kind `report`, and writes the one line to standard output. A failed run writes one line to standard error and nothing to standard output and ends with the failure status, as the landed benches do. Under the package's `src` it would put a scripted session into the shipped library and add a second call site of the worker's pass, which a landed source check of the service forbids. From B-PR4 on, no case runs the bench file's `main` as a child: case 4.2 runs the reading function over a writer, and the sentence on a failed run's two streams is held by the verification's run of the bench alone.

**The figure.** Before: 15.54, a budget that no run measured. After: the figure that the bench's run reads. No run has read it yet. It is computed ahead of any run as 0.000399: 42 provider calls over 24 reports, each call priced by the model stand-in's two landed price constants for a scripted body of 100 bytes and the stand-in's 32 output bytes, which is 228,000 billionths a call and 9,576,000 over 24 reports. By kind, three pairs each: 12 calls and 6 reports; 6 and 6; 18 and 9; 6 and 3. The world's policy admits 64 output bytes a call, the value of #239's cases, so a call's hold differs from its settled cost. The count of calls and the price of one rest on #242's provider call, which is not landed, so no case holds a call's price as a literal: the case of the reading computes its expected spend from the stand-in's public constants and the count of calls that the pairs' table gives (42, and 6 for the one pair). The case also replays one changed-build pair alone, since reports and cases both count 24 on the full set: 6 calls over 3 reports, where a divisor of 2 cases would read another figure. B-PR4's description states the figure that its own run printed.

**What fixes the figure.** The measure gate compares each pull request's reading with its base's and holds a worse one. From B-PR4 on the reading is fixed by four inputs: the pair set's 24 input lists, the script's body of 100 bytes, the stand-in's two price constants and its 32 output bytes, and the count of sessions a report. A later change of one of them moves a gated reading, and B-PR4's body names them.

**The changed meaning.** From B-PR4 until a deployment's first reading, the measure reads the model spend that the triage scope settles while the pair set's 24 cases are replayed over a scripted session, at the model stand-in's prices, divided by the count of confirmed reports. No independent check of a report exists in the repository, so every confirmed report counts as accepted. The fall from 15.54 to a figure near 0.0004 is a change of what is read and no saving. The first reading on a deployment, in a provider's prices, will stand far above it, and that change is a change of meaning too.

**The decision files B-PR4 owes for it** quote whole each sentence that it ends for this target of the four landed entries that rule the budget table, and name in one line the four that describe the bench (section 2.17).

### 2.15 Bounds and limits

"Hard" is a bound that code enforces. A published text names a figure by its constant.

| Reader or loop | Whose bytes or count | Bound | Constant | At the bound |
|---|---|---|---|---|
| A stored envelope, at read (a) | a sender | 1,048,576 bytes, hard | `ENVELOPE_MAX` of the inputs' file, equal to the listener gate's bound for an intake body | read (a) gives none; `Exit` |
| A bundle's texts | a sender | 256 bytes, 256 bytes and 64 locators of at most 2,048 bytes each, hard | the port's `MAX_BUILD_LEN`, `MAX_INVARIANT_LEN`, `MAX_ARTIFACTS`; `Locator::MAX_LEN` | `Neither`; the event is held |
| The task's own `Intended` payload, at read (c) | host code | 32,768 bytes, hard | `JUDGMENT_BYTES_MAX` | read (c) gives none; `Exit` by rule G |
| The row scan of read (d) | stored rows | none | | stated (section 2.9) |
| Read (a)'s walk of the task's pending events | stored rows | the index's entries for one task; it gives none past one | | read (a) gives none; `Exit` |
| A provider call's body | the session | T1's bound for a body | #509's `BODY_MAX` | #509's listener refuses it; with the call cap one session stores at most 32 bodies of that bound |
| The job's result line | the job | 16 bytes, hard | `RESULT_LINE_MAX` | the standing is unavailable |
| A document; a cause | the session | the bound of T1's frame for a document; 4,096 bytes | #509's `DOCUMENT_MAX`; `Statement::MAX_LEN` | `Form` or `Text`; `Exit` |
| Provider calls of one session | the session | 32, hard | `SESSION_CALLS_MAX` | `Cut`; `Exit` |
| Requests of one run | the course | 36, derived | against the run's turn cap | not reached |
| Replay jobs | the session's act | 1 a task, hard | the standing | the act is refused |
| Sessions of a task with no step between them, behind a refusal or a fault | the session; faults | none in this increment; the kernel's restart bound rests the task behind 8 grants | | section 2.18 |

### 2.16 The files

```text
crates/tod-core/src/ports/failure_bundles.rs    B-PR3: finding with its constant, a second test module; additions only
crates/tod/src/lib.rs                           B-PR3: pub mod triage; B-PR4: cost_line in place of the budget items
crates/tod/src/triage/mod.rs                    the module list: B-PR3 envelope, route; B-PR1 judgment, course, inputs, session; B-PR2 replay
crates/tod/src/triage/envelope.rs               B-PR3: decode, Typed
crates/tod/src/triage/route.rs                  B-PR3: route, sort
crates/tod/src/triage/judgment.rs               B-PR1: the kinds and the payload's writer; B-PR2: the reproduction's form
crates/tod/src/triage/course.rs                 B-PR1: the course; B-PR2: the arms of the replay and of a killed run
crates/tod/src/triage/inputs.rs                 B-PR1: read (a); B-PR2: reads (c), (d)
crates/tod/src/triage/session.rs                B-PR1: the triage launch with the goal file
crates/tod/src/triage/replay.rs                 B-PR2: the command's bytes, the result's typing
crates/tod/goal/triage.md                       B-PR1: the goal file, runtime instructions, compiled in; B-PR2: its sentence on replay
crates/tod/src/peer/mod.rs                      T2's file. B-PR1: the trait Course, Plain, the loop's second entry; B-PR2: the call cap
crates/tod/src/peer/document.rs                 T2's file. B-PR1: the act new, Parts, Text; B-PR2: the act replay
crates/tod/tests/start/peer_loop.rs             T2's rig of the loop: B-PR1 adds case 1.8; B-PR2 adds case 2.6
crates/tod/tests/acceptance_p7.rs               B-PR3 opens it with the module route; B-PR1 report; B-PR2 replay; B-PR4 paired, and
                                                measure, a module outside the path acceptance::p7::
crates/tod/tests/p7/                            B-PR3: world.rs; B-PR1: peer.rs, hosting.rs, draws.rs; B-PR2: jobs.rs, sweep.rs;
                                                B-PR4: version.rs, pairs.rs, cost.rs
crates/tod/tests/eval.rs                        B-PR4: six changed lines, the mounts, the replaced case's rows
crates/tod/tests/eval_cases_p7/                 B-PR4: three case files
crates/tod/benches/cost_per_accepted_report.rs  B-PR4: the mounts and main
crates/tod/tests/mix.rs                         B-PR4: the budget benches' macro, its call and its case leave; a second case loses their arm
docs/decisions/README.md                        B-PR3: the one line of the area Triage
docs/decisions/<issue>-<slug>.md                each ticket: its decision files
```

The names of T2's files are those #509's companion gives; where T2 lands them under other names, the ticket follows the landed names. On these forms no manifest and no line of the lock file changes in any ticket.

**Production lines** are code lines: a line that is neither blank nor a comment, outside test modules and test files. The figures of the table below are code lines. **The goal file** is runtime instructions, and the landing policy counts such a file by its purpose whatever its extension: its lines that are not blank count with the ticket's production lines. This text expects about 30 such lines in B-PR1 and about 3 more in B-PR2; the figure is an estimate of this text, since the plan counted code lines alone. B-PR1 then stands near 450, and near 485 where it also splits the loop itself; its named cut of 25 lines covers that.

| Ticket | Production code lines, about | Test lines, about | What the test lines hold |
|---|---|---|---|
| B-PR3 | 205 | 615 | the finding's rows 95; the typing's rows 250; the route's rows 100; case 3.6 with the world's first part 170 |
| B-PR1 | 420 | 912 | support 360; unit rows 322; four judged cases 230 |
| B-PR2 | 230 | 800 | support 110; unit rows 247; six judged cases 443, of which the sweep takes 120 |
| B-PR4 | 45 changed (29 added, 16 removed) | 340 added, 95 removed or changed | the version and the wire case; the pairs; the reading function with its case |

**The test lines, recounted.** The plan's figures were 610, 900, 770 and 340. The rows that this text makes exact or adds are estimated at 5 lines in B-PR3 (case 3.3: an unknown member in the body, the absent `body`, the six other feed words each with a `null` body), 12 in B-PR1 (case 1.3's three documents for the order of the refusals; case 1.7's leg with a row of another task), 30 in B-PR2 (case 2.1's build `a/b`; case 2.4's two legs of read (c) and its clause that neither read commits; case 2.5's rows at both ids and behind a `Completed` and a `TimedOut` wait; case 2.13's second leg) and under 3 in B-PR4. In all about 2,670. B-PR3 then stands at three test lines a production line; where its draft passes three, the rows of case 3.3 named here carry it, and EN-1 and EN-4 name what they observe. B-PR2 stands at 3.5.

**The production lines by part.** B-PR3: the typing 116, the route 68, the module lines 3, `finding` with its constant and import 18. B-PR1: the course 205, of which its events and moves, about 15 lines, stand in T2's loop file; read (a) 70 and the shared check of task and compartment about 10, an estimate; the judgment 72; the act `new` 28; the launch 15; the module lines 5; and 15 more in T2's loop file for the trait, `Plain` and the second entry. B-PR2: the course's further arms 85, reads (c) and (d) 85, the replay's two functions 32, the reproduction's form 10, the call cap with `Cut` 12, the act `replay` 6. **B-PR1's cut,** past 500 lines: the host rule for an empty delivery (row W7, about 25 lines) moves to B-PR2 with its row of case 1.5 and the first leg of case 1.11. Criterion 1's near-miss is then still held in B-PR1 by the session's `quiet`, the second leg of case 1.11.

**Files that more than one lane changes.** `crates/tod/src/lib.rs`: B-PR3 adds one module line, T1 and T2 add theirs, B-PR4 changes the budget items. `peer/mod.rs` and `peer/document.rs` are T2's files, which B-PR1 and B-PR2 change; B-PR1 starts on T2's draft. `tests/p7/world.rs` is opened by B-PR3 and grown by B-PR1 and B-PR2, each by added functions; a reader that built none of it reads that diff, since the file serves judged cases. The lane that lands second keeps both sides' lines.

**Landed cases that each ticket's verification names as passing unchanged.**

| Ticket | Landed cases |
|---|---|
| B-PR3 | `acceptance::p2::a_bundle_is_one_event_and_one_blob`; the failure-bundle rows of the core's `conformance` and `conformance_controls`; the package's `features` cases; the core's source check `records::core_source_spells_no_forbidden_text`. `diff` of the port's file against its base shows no removed line and, outside the test module, the import, the constant and the function alone |
| B-PR1 | T2's cases of the loop and of the document's check, with no changed test line |
| B-PR2 | B-PR1's unit rows, with no changed line: its catch-all rows use states that keep their move; the simulation's seed run |
| B-PR4 | the eleven other cases under `acceptance::p9::`; the count of cases under `acceptance::p9::` in the package stays 12; the bench's table in the manifest keeps its bytes; the unit cases of the manifest's helper |
| every ticket | the scans of the tree, which read each new file: the package's reads of the environment by the closed list; one call site of the pass and one of the take-in under `crates/tod/src`; `no_command_names_an_item_of_the_child_process_runner`; no `TOD_SEED` in a source file of the binary; no read of a secret; the listener crate's three scans of bind sites, wildcard addresses and certificate verifiers (section 3.3, EX-B8 to EX-B11) |

**Three rules for new text under `crates/tod/src`,** which those scans read whole, test modules and comments included: no `.pass(` or `::pass` and no `.take_in(` or `::take_in`; none of the runner's five names (`tod_runner_child`, `ChildRunner`, `child_runner`, `runner-child`, `runner_child`), in code, in an attribute or in a comment; and no `TOD_SEED`. The same scans also refuse, in any new file under `src`, the text `Hooked`, a bind or socket spelling such as `listen(`, a wildcard address, and the texts `descriptors::` and `mod descriptors`. So no unit row under `src` drives the worker's pass, and the reading function of B-PR4 stands under `tests/`.

**What each ticket needs landed before its implement step.** B-PR3: nothing; it starts on the default branch. B-PR1: the draft of B-PR3; T1's frame codec and T2's loop, document check, launch and rig, as drafts; and the draft of #242 for `ProviderCall` and the worker's provider policy. The judgment and read (a), with their unit rows, build on the default branch with B-PR3's draft. The course imports `Event` and `Move` from the `peer` module, so the course, its unit rows, the four judged cases and case 1.8 build behind T2's draft. B-PR2: the draft of B-PR1. B-PR4: the draft of B-PR2, since three of the four kinds of pair replay, and the draft of #242 for the figure. B-PR1 and B-PR4 use #242 and through it #241, for the stand-in's second log and the provider policy, and nothing of #243.

**Evidence already obtained,** outside the repository and no substitute for a pull request's checks. A sketch of the third part was built on an export of the default branch: its rows passed, each planted wrong build of the derivation turned a named row red, and the port's landed checks stayed green. It built the finding as a method with the plan's first read of the draw; the function over three fields and the big-endian read were built by no sketch. A sketch of the course ran against the kernel, the worker and the relay with an in-line shell and the landed model call in the place of the provider call, and ran the kill sweep at 33 commit sites with an equal outcome at each. The two known answers were computed with the core's own hasher and mint. The trait in T2's file, the call cap, the act `replay` and all of B-PR4 were not built. The figure 0.000399 is computed.

### 2.17 The decision files each ticket owes

Each statement stands in one file under `docs/decisions/`, named by the ticket's issue number, in the form the directory's README gives, written in the commit that makes the decision. A file that ends a sentence of a landed entry quotes it whole.

| Ticket | Area | What the file states |
|---|---|---|
| B-PR3 | Ports | the finding's derivation with its version byte and its two known answers, stated whole as section 2.2 has it, with the framing (lengths as 8 little-endian bytes) and the read of the draw (big-endian, as the four landed minted ids) as two separate facts, and the three rules of a stored identity (section 2.2), citing the landed entries on the operation id's digest, on a stored identity that never narrows, and on the port's added items, and naming the ruling on the finding as built with its date |
| B-PR3 | Triage, which joins the README's list in this commit | the envelope's typing with the working form of the body, where an empty delivery can arise, and why the typing is a module and no adapter of the port |
| B-PR3 | Triage | the route, the two sources and what stays with the service's wiring ticket |
| B-PR1 | Triage | the course as a machine with `Plain` beside it, and that it repeats no request, quoting #509's companion's sentence on the loop's three requests, which stands for `Plain` |
| B-PR1 | Triage | the exact rule and the three words, with the limit that `repeat` comes from the exact rule alone |
| B-PR1 | Triage | the two kinds and the payload's form; the document's act `new` with its refusals, quoting whole #509's sentences that it ends (section 2.20) |
| B-PR1 | Triage | read (a) with the one shared check of task and compartment that the three reads call, and rule G; the ruling on OQ-B3, named with its date, and the events at which the question returns: the first ticket by which a shipped code path starts a triage session, or by which a session is a real program or is served by a real provider, whatever that session is handed; the first grant of an outward destination; the first scope with a second compartment or a second destination; the held findings; the first file that hands a host read to a session; beside them the limit of items 1 and 4 of section 2.9, which are properties of the course and the loop on the peer's side of the run's pipe and hold for a session whose only words to the host are the link's frames; the goal file's content rule, and that a session is handed the prompt alone; the triage launch as the first caller of `session::launch` in the library, quoting #509's sentence on that function's callers whole and narrowing it |
| B-PR2 | Triage | one tool call a task, with its three reasons; a refused park ends the run; the replay's command and the result's typing |
| B-PR2 | Triage | reads (c) and (d), which call the shared check and read each blob under the task's compartment, the scan stated as unbounded, and why a job's log does not take read (d)'s place; the arms that finish a killed run |
| B-PR2 | Triage | the call cap, quoting #509's sentence that a session holds no call budget, which stands for `Plain` and ends for the triage course; the document's act `replay` with the reproduction's form, quoting #509's sentences on the document's form that it ends; the two stated limits, with what brings the stored wait behind a refusal back |
| B-PR4 | Eval rig | the agent's version behind the seam, how it reads a case and the memory conditions, quoting the landed sentence on the replaced case |
| B-PR4 | Measures | what the bench reads, the figure before and after, the inputs that fix the figure, and each sentence that it ends for this target of the four landed entries that rule the budget table (tickets 2, 40, 60 and 69), quoted whole; the four entries that describe this bench as printing a budget (tickets 224, 348, 369 and 482), named in one line; what the name of the library's changed unit case now covers; the ruling on the changed meaning and on the six lines of the judged file, named with its date |

How a ticket groups these statements into files is its own choice; each statement stands in one file. The line that names a ruling as built joins its file in a later commit of the same pull request, ahead of the merge.

### 2.18 What later increments take, and the limits they hold

Each row is a sentence a later brief can take: what waits, what brings it, and what this increment leaves in its place.

| What waits | What brings it | Until then |
|---|---|---|
| The repeat that a session judges: an act `repeat` that names a held finding, a host read of the held findings of the bundle's invariant handed to a session under a count and a byte cap, and the payload's reader with no member for the cause | a deployment's measured share of deliveries that reach a session and of reports that a reader would call the same finding as an earlier one at another seed, where the second share stands above what the third milestone's thresholds allow | a failure seen again at another seed gets a second report and a second session. With the held findings the question of OQ-B3 returns, since a row of one task then reaches a session of another |
| A wait stored behind a provider's refusal of the classes back off, retry and denied, behind a judgment whose outcome is `Unknown`, and behind a report that stands unsettled under another task, with a count a task and an interval | the first provider's measured refusals, and the count of sessions that a refused task runs again under the restart bound | such a run ends with no step; the restart bound grants the task again, and each grant pays a session |
| An implementation of the failure-bundle port over stored events, with read accessors of a bundle | the service's wiring ticket's first caller that reads a bundle through the trait | read (a) decodes the blob of the event row it holds |
| The files a session is handed beside its prompt (the typed bundle; the replay's standing and result), written by host code from typed values; the path of a read-only copy of the project at the bundle's build; a page of the job's log | the placed program, which is their reader | a session is handed the prompt alone. With the first such file the question of OQ-B3 returns |
| One repeat of a request behind `Busy` in the triage course | a recorded run that ended on `Busy` at a read or a judgment | such a run ends with no step, and the next wake's arm takes the rows as they stand |
| The door's refused bodies held equal to the route's, row by row; the door's call of the route; two sources and two scopes at a start; the worker that lists the triage source alone, and the caller that takes the held source in, since a worker takes in the sources it lists alone; the reports read with its two facts, the sink's repair and the sink's figures, which wait for that read; the count of held `dst` bodies in the health document; the hold of the worker on a stop class; the call cap as a setting; the hand-over of a task's inputs to a `tod peer` process with that word's arm for the triage course; a case that crosses the real processes with the triage course | the service's wiring ticket | the world of the judged cases calls `route` and runs the loop in process |
| The mutation stage over the port's file | a change of the finding's derivation | the two known answers and the field row |
| One function of the core for the draw of a derived id, which the finding and the four landed minted ids call | a ticket of its own behind B-PR3's landing | each of the five copies the same lines; B-PR3 writes its copy as the landed four are written and moves none of them |
| A read of the row behind `Effect(_, Confirmed)` for the kind `report`, and a wait on `Refused(WrongTask)` there, so that a task that meets another task's report at its request ends `repeat` | a second worker on one store | one worker a store is a deployment's condition, and no code checks it. With a second worker V1 still holds, since the kernel answers such a request with the standing report and writes nothing; what can fail is V2, where the task then ends behind a row that is not its own, and the reading of `Denied` at the exact rule |
| A bound on the sessions of a task with no step between them | the first real provider, where each such session is paid | the restart bound's rest and its alert |
| A bound over the retried sessions of all tasks together | a provider's measured recovery times | the restart bound paces each task alone |
| A check at the launch that the task's scope publishes to the settings' destination alone, and that this destination is not the owner's | the service's wiring ticket, which first makes a triage scope | the settings' destination is the private sink's id; no production code of this increment makes a scope |
| A host rule for a task whose judgment's row is `Failed` or stays `Unknown`, and for a finding whose report stands `Intended` or `Dispatched` under a cancelled task | a deployment's record of such a row | the holding task exits at every grant, and each later task of that finding does the same; the kernel's reconcile looks up and never sends; the restart bound's alert names the task |
| A link from a settled wait to its completion event | a deployment's measurement of read (d) at a pilot's size | read (d) scans the event rows |
| A call cap above 32 | a measurement of the record reads of a longer session | `SESSION_CALLS_MAX` |
| The goal file's hash in a judgment's payload | the first change of the goal file on a deployment | the goal file is compiled in |
| A subject id of 128 digest bits | a sender seen to craft two bundles of one id | 80 bits (OQ-C3) |
| The pairs as recorded case files, and a paired figure on labeled historical failures | the third milestone | the pairs are built in code |
| A marker for a tool call that was refused ahead of its commit, and the replay's standing handed to a session | a sandbox adapter that refuses calls, and the placed program | each grant pays a session that asks the replay again |

**Conditions that a deployment holds, and that no code of this increment checks.** One worker a store. Which sender may use the feed word `dst`: the listener's gate and the deployment. The settings' destination is the private sink's id and never the owner's destination, for which the kernel wraps a payload in a message envelope. The call cap of 32 is a working figure for the first deployment to fit.

### 2.19 Weighed and not built

Each new item with what it was weighed against in the code, and each form that was weighed and left.

| New item | Weighed against what the code holds | Verdict |
|---|---|---|
| `finding` | `SubjectId::mint`, `FromStr` and the serde form, the type's public constructors, none of which hashes content; a function in the core's file of ids, a proof subject; a method of `FailureBundle`; a function of the package `tod` | new, one function in the port's file |
| `decode`, `Typed` | a crate of its own, which the guide asks for a port adapter and `decode` is none; `InMemoryFailureBundles`, which holds prepared bundles and reads no event; `FailureBundle::decode`, which reads form 1 and not the envelope; the door's own reader, private to the service's endpoints | a new module of the package that reuses the port's bounds and `Locator` |
| An adapter of the port over stored events | the trait's one method, which has no caller in the package | not built |
| `route`, `sort` | the door's private reading, which names no subject and knows one source; the core's provisional `Router` port, whose `route` answers the task of a stored event and reads no envelope | new; about eight lines repeat the door's rule, held to it by three rows |
| The course | the kernel's verbs that a run uses; the runner port's `ScriptedPeer` and `PeerMove`, which hold no session, no session's end and no cut | a new machine and no new verb: every request is a landed `RunRequest`, with #242's `ProviderCall` sent by T2's loop |
| The exact rule | the relay's keyed read of an operation row, checked by the gate | reused |
| The replay | the tool call under a stored wait, the wait's states, the park | reused |
| A wait behind a refusal | the kernel's restart bound, which paces a task's grants with no step | reused as it stands; no wait is stored |
| The judgment's payload | the operation ledger, which stores a payload by its hash and types none | a new type of the package; its kinds are values of the landed kind type |
| The cause's bounds | `Statement` of the core's records | reused |
| The document's acts | T2's `check` | grown in place |
| The session's prompt | T2's `session::launch` and its session directory | reused; the goal file is the prompt, and no file joins it |
| The world of the judged cases | the kernel's test rig; the in-memory runner with its scripted peer; the child-process runner's wired world | a new world over the in-memory ports and the in-memory runner, mounting the kernel's seed support |
| The agent's version and the figure | the rig's seam, `Scripted`, `DoNothing`, `report::passes`, `interval::suite` | reused; one new implementation of the seam in test code |
| `cost_line` | the library's line for a budget, which prints a constant; its line for a measured figure, for the form | new, in the form of the measured line |
| The service's reports read | the landed read, which answers each sink line verbatim | untouched |

**Forms that were weighed and left.** The triage arms inside the loop's table (section 2.8). A second tool call behind a `TimedOut` wait (section 2.7). The wake context asked again behind a refused park (section 2.7). A reproduction typed from a job's log (section 2.9). The typing as a crate of its own with a feature (section 2.3). A `quiet` written at the call cap (section 2.8). All 128 digest bits in the finding (OQ-C3). A do-nothing arm and an ignore-known arm among the printed lines (section 5.4, row 21).

### 2.20 What this text fixes beyond the plan, and the published sentences it answers

The plan is the source. Five kinds of sentence here go past it: rulings that came after it, corrections that a reading of the code at the commit named in the head gave, one place where the plan disagrees with itself, rules, conditions and rows that the property passes and the reviews of the draft added, and wording that the plan left open. Each is listed once, with its section.

**Rulings after the plan.** Three came after its approval.

| What | The ruling | Section |
|---|---|---|
| The read of the finding's draw | big-endian, as the four landed minted ids read theirs; the plan pinned a little-endian read with two other literals. The two known answers of section 2.2 replace the plan's | 2.2; case 3.1 |
| The family `acceptance::p7::` opens with B-PR3 | B-PR3 keeps its case's name and merges when it is ready. It is the first triage ticket in the sense of #239's decision D19. The package is graded once B-PR4 has merged, on the whole family, from a run that no builder of these tickets iterated against | below; the body's Milestones |
| The question of a task's facts and the host reads (OQ-B3) | ruled on 25 December 2026: no join in this increment and no kernel ticket; one shared check of task and compartment ahead of every blob access; each blob read under the task's own compartment; both mismatches tested on each of the three reads; the events at which the question returns in one list. B-PR1 counts about 10 lines for the shared check, an estimate | 2.9, 2.16, 2.17; cases 1.7 and 2.4; the body's Open Questions and Out of Scope |

**The five published places that say the family is empty.** #239 says it in its Verification Strategy ("the count of cases under `acceptance::p7::` over the workspace is 0"), in criterion A10 and in decision D19, which already limits it to the time "before the first triage ticket". #241, #242 and #243 each open their Acceptance with a line that the list of test names holds no name with `acceptance::p7::`. #509's companion says it in the checks of its last unit and in one record. Nothing published is changed. A ticket's line on the family is judged at that ticket's own head against its own base: it holds where the ticket adds no case under the family. A description restates the line only where its landing head holds B-PR3's merge, and then in one sentence that names the route's case as the family's one member. From B-PR3's merge the family holds one case, and from B-PR1's five.

**Corrections against the code.** Each is a sentence that the plan had otherwise or left unsaid.

| # | What the plan had | What stands here, and why | Section |
|---|---|---|---|
| 1 | Case 3.2's row `ab`,`c` against `a`,`bc` at any seed | the row names the seed 7089336938131513954: with no lengths the two inputs hash equal bytes only where every seed byte is `b` | 4.1 |
| 2 | `repeats` is written from the row that the exact rule read | the row gives its id alone, since an operation row holds no subject and no kind; `repeats.finding` is the task's own finding | 2.5 |
| 3 | Case 1.3 names control characters and not their writing | U+001B, the line feed and the tab stand as JSON escapes in the rows; a raw byte below U+0020 inside a JSON string is refused by the reader as `Form` | 4.4 |
| 4 | Read (d) gives "none" for a result that does not type and for a wait that was not read | three values: an exit code, "untyped", nothing. Rule G exits for the third alone. Where the wait is `Completed` and the only events at its id are of another task or another compartment, the read gives "untyped": with "nothing" such a task would exit at every grant and a planted event could hold it at the restart bound, and with "untyped" it ends with no reproduction stated | 2.7, 2.9 |
| 5 | "A result pushed late changes nothing" | the late result's event is stored, bound and marked `Handled`; the wait, the report and the count of submissions stay | 4.11, case 2.9 |
| 6 | A job's log is refused "behind a restart" | behind a fresh worker over the same ports the instance can stand and the log can be read; the two other reasons carry the decision | 2.9 |
| 7 | A gated read of a served event commits a fact | it commits one only where the task's row lacks it, and a task that `bind` made holds it. The reason for host reads is that no run request serves a payload's bytes | 2.9 |
| 8 | V5 is held by the kernel's tool call | the kernel holds the wait before the job; it admits a further call on a live instance, so the replay's standing alone holds one tool call a task | the body's invariants |
| 9 | V1 holds under one worker a store | V1 holds under any count of workers; one worker a store is the condition of V2 and of the exact rule's reading of `Denied` | 2.5, 2.7, 2.18 |
| 10 | The largest payload is about 28,700 bytes | about 13,200 bytes | 2.5 |
| 11 | The unit case of the budget lines leaves | it loses its budget block and keeps its rows on the drain's line; two cases of `mix.rs` change and one leaves; B-PR4's decision file quotes the four landed entries that rule the budget table and names four more that describe the bench | 2.14, 2.17 |
| 12 | The six settings of the landed wire case, over both directories | the landed setting with no memory word reads the default directory alone, so over the new directory that setting sets the directory alone | 2.13 |
| 13 | The replay test under `TOD_SEED` | the test reads `TOD_CASES` and `TOD_MEMORY` and no `TOD_SEED`; the version's world seed is the literal 0 | 4.13 |
| 14 | The landed case on a wait budget of zero holds "no provider call beside an open wait" | it holds that for a wait the same run stored; row W1 holds it for a wait of an earlier run | 5.4, row 11 |
| 15 | The list of sealed cases the increment rests on | four more, named in section 5.1 | 5.1 |

**Where the plan disagrees with itself.** The plan says that three kinds of pair run on B-PR1's code alone and that the kind "a missing artifact" needs B-PR2, and its approval repeats the sentence. The plan also fixes the measure at 42 provider calls over 24 reports, and its script rule writes `replay` where a bundle names an artifact. The two do not agree: with one kind that replays the pairs give 30 calls. The figure 0.000399, which both approvals hold and whose count of calls case 4.2 reads (42, and 6 for one pair), decides here. So three of the four kinds name an artifact and replay, the kind with an empty artifact list alone runs one session a report, and B-PR4 needs B-PR2 for three kinds (sections 2.13, 2.14, 2.16).

**Rules, conditions and rows that the property passes and the reviews of the draft added.** None adds a case or a production line; each is a sentence, a row made exact or a wrong build named.

| What | Section |
|---|---|
| Three rules of the finding as a stored identity, which B-PR3's decision file states and the ruling on the finding as built sees | 2.2, 2.17 |
| The pairs of wake rows whose order decides the move; W3 as three rows, which takes the first unsettled own row in the wake context's order | 2.7 |
| Two rows of the bounds table: read (a)'s walk of the pending events, and a provider call's body | 2.15 |
| Case 1.5: the catch-all row of the exact rule's reply is an operation that stands `Dispatched` under another task, where the plan had `Intended`, since that state fails two wrong builds and `Intended` one; a bundle in the inputs at W2; the inputs of the three W6 rows | 4.5 |
| Rows and wrong builds added to cases 1.3 (the three documents that fix the order of the refusals), 1.4 (a seed above 2^53; a build with a quote and a backslash; the payload written through a JSON value), 2.1 (the build `a/b`, which tells a check that admits a set of bytes from one that refuses a list), 2.4 (neither read commits), 2.5 (W3 at both ids; `Exit` behind `Stepped`; a `replay` refused behind a `Completed` and behind a `TimedOut` wait; an `Unknown` own row), 2.13 (the second leg's outcome value and count of bodies), 3.3 (the invented envelope's seed is 2^53 + 1) and 4.3 (one value a pair in stem order) | 4.2, 4.4, 4.8 to 4.12 |
| Case 2.11: task B's script says `new` at once, B's report states no reproduction, and the case counts one submission; the plan's row is silent on B's script, and the script rule of section 4.11 would else park B | 4.11 |
| Case 4.2 takes its count of calls from the pairs' table (42 for the 24 cases, 6 for one pair) where the plan had "the bodies it posted", so that a script that never says `replay` turns the row red | 4.13 |
| A cancel: the plan says that no line of the increment runs at a cancel. That holds for a cancel of the task. A wait that the kernel cancels wakes its task, and the standing reads it as no replay by a unit row of case 2.5 | 1.3; 5.4, row 9; the body's criterion C2 |
| The goal file's lines count with the production lines, as the landing policy counts runtime instructions by their purpose; the plan counted code lines alone and named the file data. This text expects about 30 lines, so B-PR1 stands near 450 | 2.16; the body's Milestones and landing policy |
| TR9 names B13 as its ground; the plan names the rule that B8 of the earlier research rests on, which is the same rule: the session ends before the judgment is requested. TR10 names B15, which carries B6 of the earlier research | the body's Constraints |
| The two rulings that are still outside the text are ruled as built, and each ticket's decision file names its ruling with its date | 2.17; the body's Open Questions |
| `Event` and `Move` stand with the loop, on the `peer` side, and their lines are counted with the course's 205. So B-PR1 adds about 30 lines in T2's loop file, and the course builds behind T2's draft, where the plan had the course build on the default branch | 2.8, 2.16 |
| The caller that takes the held source in goes to the wiring ticket, since a worker takes in the sources it lists alone | 2.4, 2.18 |
| The test lines are recounted with the rows this text makes exact or adds: about 615, 912, 800 and 340, where the plan had 610, 900, 770 and 340 | 2.16; the body's Milestones |

**Wrong builds moved to the case that fails them.** A session that calls the tool under a stored wait is failed by the unit rows of case 2.5 and was struck from cases 2.7, 2.8, 2.9 and 2.13, whose scripts never write `replay` there. "The command's bytes come from the document" moved from case 2.1 to case 2.3. "The cap counts answers and not calls" left case 2.6, whose row holds no `Busy`; the row decides the cap at 31 and at 33. "Equal inputs are one delivery" moved from case 4.5 to case 4.3. About twenty rows of cases 1.3, 1.5, 1.6, 1.7, 3.3 and 3.5 that had no wrong build gained one (sections 4.2 to 4.6).

**Wording the plan left open.**

- `decode` reads `v`, `feed` and `body` and never `id`; an absent `body` is `Neither`; the seed's text is ASCII digits alone (section 2.3).
- The payload is written by `to_vec` from a type with a derived `Serialize`; a hash is 64 hex digits of its bytes in order (section 2.5).
- A session whose only words to the host are the link's frames and its one document is the condition of V3, V4, V5, TR7 and TR15 (section 2.6).
- The call cap's counter with its two edges. The loop hands the course every end of a session, with the document's bytes or none, and the course calls `check`: #509's text does not say which unit calls it. Under `Plain` each such event gives `Exit`, so #509's cases of the loop keep their logs (section 2.8).
- The goal file holds no absolute path, formats no value and names no act that the check refuses at the same commit (section 2.9).
- Who writes the result line, and that the command's form behind its first byte is this increment's (section 2.10).
- The script of cases 2.7 to 2.13 reads the store (section 4.11).
- The world's worker holds the service's run limits and an output limit of 64 bytes; a replay's result is pushed to the triage source; the triage scope reads its own compartment (section 2.12).
- The replaced wire case's name; the version's `design()`; the version's one fixed result `exited 1`; that the new case directory holds no memory file (section 2.13).
- The pairs' five envelopes and four lists, the session's body of 100 bytes, and the four inputs that fix the measure's figure (sections 2.13, 2.14).
- Three rules for new text under `crates/tod/src` (section 2.16).

**What #509's companion and #239 hand to this increment, sentence by sentence.**

| The published sentence | How this increment answers it |
|---|---|
| "`quiet` is the program's claim that nothing is to be done, and it carries the authority to end its task with no effect; that increment's sampled suppressions judge it." | Under the triage course a `quiet` ends its task behind one confirmed suppression to the private destination. Under `Plain` it keeps the published authority. The stored lines of `quiet` and `repeat` are what a later sampling reads; this increment samples none |
| "that increment binds the prompt to the events the step handles." | The prompt is fixed text and holds no byte of an event. The host's inputs are read ahead of the run, and rule G lets the course act on them only where the wake context's pending events are exactly the one event the inputs typed, which is the event the finish lists |
| "The stored back-off wait (ruling 5)." | Not built. A refused call ends the run with no step and the restart bound paces the task (section 2.18, second row) |
| "That increment's course takes the place of the second unit of code in the loop's file" | The second unit stays as `Plain` for `tod peer`, and the triage course is a second implementation of the trait |
| "It adds acts to the result document, and the refused act of case 9.4 names none of them" | The acts `new` and `replay` |
| The row that this increment's `acceptance::p7::` cases "cross the path" of the real processes | They run in process in a default build. A case that crosses the real processes with the triage course is the wiring ticket's |
| #239, under what the next increment takes: "the known findings" | Not built: the repeat that a session judges, with the held findings handed to a session, waits (section 2.18, first row) |

**The published sentences that a ticket ends, each quoted whole in its decision file.**

| Ticket | The sentence | What becomes of it |
|---|---|---|
| B-PR1 | #509: "The one admitted act is `quiet`"; "The form is `{"act":"quiet"}`"; its companion's sentences that the one passing document is that form and that a document holds exactly the member `act` | the act `new` and the member `cause` join; #509's rule that a document counts behind the stop reason `end_turn` alone stands unchanged |
| B-PR1 | #509: "`session::launch` has no caller in `crates/tod/src`" | narrowed to: no command of the binary and no arm of `main` calls `session::launch` or the triage launch. `tod peer` and `tod link` keep their refusal without the test variable. B-PR1's acceptance names the search of the sources that finds the one caller, the triage launch |
| B-PR1 | #509's companion: "Three requests and no other." | true of `Plain` and of `tod peer`; the triage course also sends `Read`, `RequestEffect` and, from B-PR2 on, `RunTool` |
| B-PR2 | #509: "A session holds no call budget; the run's turn cap ends an overrun." | true of `Plain`; ended for the triage course by `SESSION_CALLS_MAX`, since a run that reaches its turn cap ends with its calls charged and its task left running |
| B-PR2 | the act `replay` joins the document's form | as the first row |
| B-PR4 | the landed sentences on the budget bench (section 3.5, EX-D2 and EX-D3) and on the replaced wire case (EX-E9) | quoted whole in its two decision files |

## 3. What the code holds today (`EX`)

Each record is an implemented claim: a guarantee the code keeps at the commit named in the head, which this increment relies on, must not break or changes. Each names its function, the existing test that reads it and how the increment stands to it. Nothing was built and no test was run for this catalog, so every existing check is unaudited: a case is matched to its claim by its name and by the text of its assertions. "None found" is stated where no test reads a claim. Each claim is an `always` over the path it names, but where a record says otherwise; the faults and states it needs are those its named check constructs; its confidence is that of a reading with no run. `EX-K` is the kernel, `EX-C` the core, `EX-B` the package `tod`, `EX-E` the eval rig with its judged file, `EX-D` the repository's documents and seals. Kernel functions stand under `crates/tod-kernel/src` and kernel cases under that crate's `tests/`. Section 3.6 lists what the increment takes from #509, #239, #241 and #242.

### 3.1 The kernel (`crates/tod-kernel`)

**EX-K1. The wake context holds the rows bound to the task:** the task's row, the goal versions of its scope chain, the operations and the waits indexed under the task's id in the task's compartment, and the id of every `Pending` event bound to the task. Operations sort by state and then id, waits `Open` first (`Kernel::wake_context_within`, `rows_within`, `context_of` of `tasks/wake.rs`; `context` of `worker/relay.rs`). An operation is indexed under the task its row names, so a finding's report that another task stored is absent here. *Existing check:* `acceptance::p3::wake_context_projects_task_record`; `acceptance::p5::wake_context_over_the_frame_bound_is_too_large`. *The increment* relies on it: every arm W1 to W9 judges this value, and rule G compares the inputs with it.

**EX-K2. A keyed read serves a row of the read set and answers `Denied` for an absent row.** `Read(Key::Operation(id))` answers `Record(Operation)` where the row stands in a compartment that every scope of the task's chain can read, and `Refused(Denied)` where the row is absent, stands outside that read set, or the chain does not resolve (`Kernel::read`, `Reader::admit` of `gate/mod.rs`; `relay`, `map` of `worker/relay.rs`). *Existing check:* `a_read_checks_every_scope_to_the_root_and_every_cited_source`; sealed `invariant::i4::direct_access_checked_at_read`; `acceptance::p6::every_other_compartment_is_private`. *The increment* relies on it for the exact rule (W9). `Denied` is one word for "absent" and "not readable"; the report's id is derived with the task's own compartment, so the second reading needs a row that no verb writes.

**EX-K3a. A request over no row or over an `Intended` row stores the request's bytes:** a new `Intended` row, or the stored row with its task, scope and payload replaced by the requester's; it is then marked `Dispatched`, sent, and replied as `Effect(id, state)`. A denied publish leaves the row `Intended` and replies `Refused(Denied)` (`Kernel::request_effect`, `plan_effect`, `dispatch`, `mark` of `ledger/mod.rs`). *Existing check:* `acceptance::p4::operation_id_holds_at_every_commit`, which holds the reworded payload and the takeover by a second task of one finding; sealed `invariant::i4::denied_publish_never_reaches_destination`. *The increment* relies on it: J1, and W3, which sends read (c)'s bytes over an `Intended` own row since an empty payload there would replace the stored one.

**EX-K3b. A request over a row past `Intended` reads no byte of the request.** `Confirmed`, `Failed` and `Unknown` reply `Effect(id, that state)` with nothing written, whichever task the row names; a `Dispatched` row of the requester is looked up, confirmed where the destination holds the write and else sent once with the stored bytes; a `Dispatched` row of another task replies `Refused(WrongTask)` (`effect_request` of `worker/relay.rs`; `request_effect`, `stored_operation`, `mark`). *Existing check:* `acceptance::p4::dispatched_absent_write_sent_again_once`, `acceptance::p4::unknown_absent_write_rests`; `acceptance::p5::effect_is_replied_as_a_state_when_its_outcome_was_lost_or_raced`, each over the requester's own rows. None found for a request over a row that another task holds, as the relay replies it. *The increment* relies on it: the empty payload over a `Dispatched` own row (W3), J1's replies, and V1 under a second worker, since a request over another task's `Confirmed` report is answered with that report.

**EX-K4. A finding's operation id leaves the task out.** `OperationId::derive` is the BLAKE3 digest of the version byte 1 and four length-framed fields: the compartment's scope id, the `serves` field (a tag and the task's id for the goal, a tag and the subject's id for a finding), the kind's text and the destination's text (`crates/tod-core/src/records/operation.rs`; `operation_id` of `ledger/mod.rs`). *Existing check:* unit cases `tasks_that_serve_one_finding_share_one_id`, `goal_tasks_of_one_compartment_get_apart_ids`, `digest_follows_the_recorded_encoding`; sealed `invariant::i2::distinct_actions_keep_distinct_ids`; the Kani harness of I2. *The increment* relies on it for V1 and for the kind `verdict.<task>`, which holds the task's id in its text because the digest leaves it out. It must not break it: the file is a proof subject with a digest record, and no ticket changes it.

**EX-K5a. A tool call's wait is committed ahead of its submit.** An admitted `RunTool` commits, in one fenced commit, the task with `exposed` set, an `Open` wait under a freshly minted correlation id whose deadline is the instance's limit, and a call note with the command's hash; then the command is submitted under that id and the reply is `Correlation(id)`. A submit answered `Unavailable` or `Refused` cancels the wait and refuses the call; every other failed answer leaves the wait `Open` and replies the id. A command whose byte 0 is not `COMMAND_V1` is refused ahead of any write (`Kernel::run_tool`, `cancel_call` of `tools/mod.rs`). *Existing check:* `acceptance::p5::tool_call_stops_leave_a_readable_record`, `acceptance::p5::tool_result_sets_exposure_and_nothing_else`. *The increment* relies on it: S1, criterion 2's first sentence and the first half of V5.

**EX-K5b. A task's calls run on its one live instance, and an instance at its limit refuses a call.** A call provisions an instance with a limit 3,600,000 ms ahead where the task holds none; ahead of the limit a second call is admitted and stores a second wait; at or past a held instance's limit a call is refused with nothing written, on the run's pipe as `Refused(OutcomeUnknown)` (`sandbox_of`, `run_tool`). *Existing check:* `acceptance::p5::sandbox_has_owner_limit_and_release`, `acceptance::p5::an_instance_past_its_limit_refuses_a_call_beside_a_usable_one`. *The increment* relies on it for the second reason of "one tool call a task", and on nothing more: the kernel admits each further call ahead of the limit, so the replay's standing alone holds that rule.

**EX-K6a. A park commits only beside an open wait of the task.** A parking step stores the task `Waiting`, or `Pending` where its `woken` bit is set, only where the step opens a wait or the task holds an `Open` wait at the commit; where the last open wait settled first the step is refused as `Refused(Invalid)` with nothing written and the run goes on. A park marks `Handled` exactly the events it lists. Every committed step sets `grants_since_step` to 0 (`plan_leased`, `open_wait_of` of `tasks/mod.rs`). *Existing check:* `acceptance::p5::take_in_beside_a_run::held_run_s_own_job_wait_times_out_at_its_take_in_ahead_of_the_relay`; `acceptance::p5::relay_answers_a_refused_step_and_goes_on`; `acceptance::p3::park_needs_registered_wake`. *The increment* relies on it: S1's park, W1, the exit on a refused park, and case 2.8.

**EX-K6b. A finish needs every operation of the task `Confirmed` and no open wait.** A finishing step stores `Done` only where the task holds no `Open` wait, every operation indexed under the task stands `Confirmed` and, for a finding-serving task, the protected check passes, which it does where the task's scope chain resolves and no owner link of the kind `judges` points at the finding. The commit marks `Handled` the events the step lists and no other, so an unlisted pending event stays `Pending` under a `Done` task (`judge_finish`, `holds_unconfirmed`, `protected_check` of `tasks/finish.rs`). *Existing check:* `a_finish_is_refused_while_an_operation_waits_for_its_send`, `a_finish_counts_a_confirmed_operation_of_its_own_compartment_alone`; `acceptance::p3::finish_names_first_failing_stage`. None found for the unlisted event. *The increment* relies on it: W2, J1 and V2. Another task's report of the same finding blocks no finish. No code of the increment writes a `judges` link.

**EX-K7a. A take-in stores a completion, binds it and settles its wait.** It binds a completion to the task of the `Open` wait of its correlation id in the same compartment, marks it `Handled` and settles the wait `Completed`; a `Waiting` task becomes `Pending` and a `Running` task gets its `woken` bit. A held run's pass takes in ahead of its relay once 1,000 ms of store time passed since the worker's last take-in and no renewal is due on the lease the pass holds, so a settlement can stand ahead of the run's next request (`Worker::advance`, `take_in_due` of `worker/mod.rs`; `take` of `worker/inbox.rs`; `settle_under` of `tasks/mod.rs`). *Existing check:* `acceptance::p5::take_in_binds_and_settles_what_was_left_pending`; `acceptance::p5::take_in_beside_a_run::held_run_takes_in_at_its_bound_and_in_no_pass_before`; `acceptance::p6::completion_of_another_compartment_settles_no_wait`. *The increment* relies on it in cases 2.7 and 2.8 and for the refused park.

**EX-K7b. The waking pass submits a stored call whose job is gone, and cancels it only where the worker is clear.** For each `Open` tool wait whose job the sandbox reads as gone: where the task holds a live instance of the wait's limit, ahead of that limit, the stored command is submitted again under the stored id; where it holds none and no stored completion answers the wait, the wait is cancelled only if every source of the worker is read to its last position (`Worker::prepare`; `serve_gone`, `serve_call` of `tools/mod.rs`; `is_clear` of `worker/inbox.rs`). *Existing check:* `acceptance::p5::waking_pass_submits_a_stored_tool_call_whose_job_is_gone`, `acceptance::p5::stored_call_with_no_live_instance_of_its_limit_is_cancelled`, `acceptance::p5::repeat_answered_duplicate_starts_no_second_job`. *The increment* relies on it: the first reason of "one tool call a task", W1, and the second leg of case 2.13. A run can begin beside an `Open` wait whose job is gone; W1 parks on it.

**EX-K7c. The waking pass looks up an unsettled write and confirms it.** Each `Dispatched` or `Unknown` operation indexed under the task is looked up at its destination ahead of the run; a held write confirms the row, and an absent write leaves the row as stored and sends nothing (`reconcile_task`, `reconcile`, `store_outcome` of `ledger/mod.rs`). *Existing check:* `acceptance::p4::successor_reconciles_at_wake`, `acceptance::p4::unknown_absent_write_rests`; sealed `invariant::i2::kill_around_accept_never_duplicates`. *The increment* relies on it: the course writes no arm for `Unknown`, and the kill between the send and the outcome ends in W2.

**EX-K8. A wait settles once.** A wait leaves `Open` once, to `Completed`, `TimedOut` or `Cancelled`, and keeps that state and its store version from then on. A completion offered to a settled wait changes no wait, task or operation row; its own event is stored, bound to the wait's task and marked `Handled`. A timeout settles only at or past the deadline (`machines::wait` of the core; `settle_under`, `cancel_task`; `settle_due_page`). *Existing check:* sealed `invariant::i3::first_settlement_wins`, `invariant::i3::takeover_settles_same_wait_once`; `acceptance::p3::due_wait_times_out_once`, `acceptance::p3::cancel_reaches_task_tree`; the Kani harness of I3. *The increment* relies on it in case 2.9 with its late result, and for criterion 2's "settle once".

**EX-K9a. A second delivery of one key in one source stores nothing.** Intake stores no event and puts no blob for an arrival whose source and delivery key match a stored event; the cursor moves past it. One key in two sources is two events (`take_chunk`, `witness` of `intake/mod.rs`). *Existing check:* `a_duplicate_arrival_stores_no_event_and_puts_no_blob`; `acceptance::p2::a_repeat_stores_nothing`; sealed `invariant::i1::cursor_after_durable_intake`. *The increment* relies on it for criterion 1's second clause and writes no case for it. The cases, the pairs and the version give each arrival of one source its own key.

**EX-K9b. `bind` makes one task for an unbound event, and a worker binds only what its sources hold.** An unbound event with no correlation id gets one new task, stored `exposed`, which serves `Finding(subject)` for the event's first subject and the goal where the event names none. A worker takes in and binds the sources it lists alone. An arrival of another source is stored only where another caller runs `Kernel::intake` for that source; its event then stays `Pending` with no task, since no worker's page of pending events reads that source. The claim walk lists every claimable task of the store (`bind_event` of `router/mod.rs`; `Worker::take` of `worker/inbox.rs`). *Existing check:* `acceptance::p6::intake_facts_stand_on_the_task_record`; `acceptance::p5::first_pass_takes_in_and_claims_a_raw_arrival`. None found for the unlisted source. *The increment* relies on it: case 3.6 with its control leg, V8, and read (a)'s comparison of `serves` with the bundle's finding. V8 holds because no task exists for a held event.

**EX-K10a. One holder of a lease, fenced, and a takeover behind its expiry.** `claim` grants a lease of 30,000 ms of store time with the next fencing token only where no other worker's lease is live; every commit of a run's verb carries the fence, so a commit under a superseded token is refused. A task is claimable by another worker from one millisecond past its stored expiry (`Kernel::claim`, `renew`, `fenced` of `leases/mod.rs`). *Existing check:* sealed `invariant::i6::two_workers_kill_one_other_finishes`, `invariant::i6::stale_fence_refused`, `invariant::i6::expiry_judged_by_store_clock`; `acceptance::p3::fresh_worker_finishes_from_the_record`. *The increment* relies on it: the sweep's restart and the fresh launch of case 2.8.

**EX-K10b. Eight grants with no step, then a rest that doubles to its ceiling.** Every grant raises `grants_since_step` and every committed step sets it to 0; a task whose count is 8 or more is refused a claim through its last expiry plus a rest of 300,000 ms at the counts 8 and 9, doubling from the count 10 to 9,600,000 ms at 14 and above. The first refusal of a stand stores one alert note. A tool call and an effect request leave the count (`rest_ms`, `RESTART_BOUND` of the core's `verbs.rs`; `resting`, `claim`, `restart_alert`). *Existing check:* the cases of `acceptance::claim_bound::`. *The increment* relies on it: each exit of the course with no step is one grant counted, and the bound paces a task that never settles.

**EX-K11a. With a wait budget of zero, a model call beside an open wait of the run reads `Quiet`.** The rule covers a wait that this run stored. A wait that an earlier run stored is outside it: the next run's model call beside it is answered (`Rule::call`, `Rule::reload`, `owned` of `worker/relay.rs`). *Existing check:* `acceptance::p5::wait_budget_reads_and_plans_only`, whose second leg holds the limit: the next run's model call beside the earlier run's open wait is answered. *The increment* relies on it for TR11 and is not reached by it: W1 parks before any session, and W1 alone keeps a session away from an earlier run's open wait. Whether the provider call keeps this rule is a sentence of #239 and #242; no code of the relay's provider arm stands at this commit.

**EX-K11b. A run is cut at its turn cap.** The worker relays the requests numbered 1 to the run's turn limit and ends the run at the first request above it, with no answer and no step. The service's value is 200 (`Worker::run`; `LIMITS` of the package `tod`). *Existing check:* `acceptance::p5::turn_cap_ends_a_looping_run`, `acceptance::p5::turn_cap_ends_a_loop_on_tool_calls`. *The increment* relies on it: a run of the course makes at most 36 requests. The world of the judged cases hands its worker the service's limits.

**EX-K12. A gated read commits the facts it owes, and a store's plain reads commit nothing.** `Kernel::read` of an event or an untrusted claim commits `exposed` on the actor's task row where the row lacks it, and `read_private` for a served row of another compartment; a send of a task that holds both is held. The stores' `get`, `records_with`, `scan` and the blob store's `get_within` change no row; `get_within` answers the bytes up to the bound inclusive, the length past it, and absent for another compartment. No variant of `RunRequest` serves a blob's bytes (`gate/mod.rs`; the core's `ports/blob_store.rs`, `run.rs`). *Existing check:* `acceptance::p6::intake_facts_stand_on_the_task_record`, `acceptance::p5::planted_tool_result_beside_a_private_read_sends_nothing`; `conformance::blob_store::in_memory`. *The increment* relies on it: the three host reads use the stores' plain reads under a bound. A task that `bind` made holds `exposed` from its first commit.

**EX-K13. A killed store handle refuses each later commit and stops no port call.** Behind `kill_after(n)` a worker's handle applies its first n commits and refuses every later one for good; its reads, every other handle and every other port keep working, so a send, a submit or a model call behind commit n still happens. A clean run's count is the set of kill sites (`InMemoryRecordStore::worker`, `kill_after`, `commits` of the core's `ports/record_store.rs`). *Existing check:* `a_kill_stops_only_the_killed_store_handle`, which asserts one refused commit and a sibling handle's commit; for the rest, the sweeps of sealed `invariant::i2::kill_around_accept_never_duplicates` and `invariant::i6::two_workers_kill_one_other_finishes`; `acceptance::p5::model_call_survives_a_kill_at_each_commit`. *The increment* relies on it in case 2.13, whose second leg wraps the sandbox because the kill stops no submit.

### 3.2 The core (`crates/tod-core`)

**EX-C1. The failure-bundle port's file** holds the trait `FailureBundles` with one keyed read, its in-memory adapter, its suite, `FailureBundle` and `BundleKey` with no accessor, form 1 with `encode` and `decode`, `BundleError`, `Locator` as the artifact's type and the public bounds `MAX_BUILD_LEN` 256, `MAX_INVARIANT_LEN` 256 and `MAX_ARTIFACTS` 64. `encode` refuses a build or an invariant of 0 bytes as malformed and one past 256 bytes as too long, the build first. A bundle's `arrival()` names the kind `failure-bundle` and no subject, task or correlation id. No kernel verb calls the port. *Existing check:* the file's unit cases; `conformance::failure_bundles::in_memory` with its control; `acceptance::p2::a_bundle_is_one_event_and_one_blob`. *The increment* changes it by additions alone: B-PR3 adds `finding` with its private constant, one private import and a second test module. The added lines stand under the core's landed source check `records::core_source_spells_no_forbidden_text`.

**EX-C2. A minted id keeps 80 bits of its draw, and the content hash is plain.** `SubjectId::mint(at, draw)` holds the time in the id's high 48 bits and the draw's low 80 bits below it; its text is 32 lowercase hex digits, most significant first; `ContentHasher::default()` hashes its pieces as BLAKE3 of their join, with no key and no domain text (`records/ids.rs`, `records/hash.rs`). *Existing check:* `mint_keeps_time_and_draw_apart`, `an_id_has_one_text`, `pieces_hash_as_their_join`, `empty_input_matches_the_published_vector`. *The increment* relies on it for `finding`. It must not break it: `records/ids.rs` and `records/operation.rs` keep their bytes, or a digest record goes stale. The four landed minted ids that take their draw from a digest read its first 16 bytes big-endian (section 2.2); `OperationId::derive` is the digest whole and mints nothing.

**EX-C3. `Statement` bounds a text at 1 to 4,096 bytes** and judges no character (`records/text.rs`). An effect kind is a label of at most 64 bytes of lowercase letters, digits, `_`, `-` and `.`, so `verdict.` with 32 hex digits passes. *Existing check:* `text_refuses_text_over_its_bound`, `text_keeps_its_exact_bytes`, `each_type_holds_its_recorded_bound`. *The increment* relies on it for the refusal `Text`; the rule on control characters is new code of the check.

**EX-C4. The sandbox port: a versioned command, a log of the job's own output, a result as an arrival.** `submit` accepts one job a correlation id and refuses a command that is empty or whose byte 0 is not `COMMAND_V1`; `log` returns the job's output and answers `Refused` where the sandbox does not hold the job; the result arrives as an intake event under the job's correlation id. The in-memory adapter runs nothing: `finish(job, result)` returns an arrival whose key is the id's 32 hex digits, whose kind is `tool-result` and whose payload is the result, for a case to push. The port fixes no form of a result's bytes (`ports/sandbox.rs`). *Existing check:* `conformance::sandbox::`; `acceptance::p5::tool_job_outlives_its_session`, which reads the log behind a takeover. *The increment* relies on it for the command's first byte, for read (d) in the log's place, and in the cases that finish a job. The line `exited <n>` is this increment's form.

**EX-C5. The model stand-in prices by bytes and logs each call it sends.** It answers at most 32 bytes, costs 1,000 billionths of a dollar a prompt byte plus 4,000 an output byte, and appends one entry a sent call, in call order (`InMemoryModelAccess::call`, `price`, `calls`). *Existing check:* `conformance::model_access::in_memory`; `acceptance::p5::model_call_is_charged_to_its_task`. *The increment* relies on it for the log clause of case 1.9 and for the expected spend of case 4.2. A provider call reaches the stand-in through the forward and the second log that #241 adds (section 3.6, row 17), which are no code of this commit.

**EX-C6. What a case can script over the in-memory ports.** `InMemoryPorts::new(seed)` gives one family of the nine called ports in memory, and `worker()` a further worker with its own store handle over the same rows. `InMemoryRunner` runs each run's scripted peer inside the calls that move it and starts no thread (`ports/wiring.rs`, `ports/runner.rs`). *Existing check:* `workers_share_records_intake_blobs_and_destination`, `one_seed_mints_the_same_first_ids`; `conformance::runner::`. *The increment* relies on it for the world of the judged cases; the adapter around a blocking loop on a thread is new test code.

**EX-C7. An arrival is a key, a kind, subjects and a payload.** `Arrival::new` builds one with no task and no correlation id; intake copies its subjects in their order into the stored event and puts its payload into the blob store of the source's compartment (`ports/intake.rs`). *Existing check:* `conformance::intake::in_memory`; `acceptance::p2::a_bundle_is_one_event_and_one_blob`. *The increment* relies on it: the route calls the constructor with one subject for a bundle and none otherwise.

**EX-C8. The sealed cases of I1, I2, I3, I4 and I6** stand under `invariant::` in the core's sealed file: `i1::cursor_after_durable_intake`, `i1::handled_mark_shares_transaction`; `i2::kill_around_accept_never_duplicates`, `i2::distinct_actions_keep_distinct_ids`; `i3::first_settlement_wins`, `i3::early_completion_matched_at_registration`, `i3::takeover_settles_same_wait_once`; `i4::denied_publish_never_reaches_destination`, `i4::direct_access_checked_at_read`; `i6::two_workers_kill_one_other_finishes`, `i6::stale_fence_refused`, `i6::expiry_judged_by_store_clock`. *Existing check:* the cases themselves. *The increment* must not break it: no ticket changes the file, a field of a sealed record or a line under `records/`. Nothing is claimed here on what a case proves.

### 3.3 The package `tod`

**EX-B1. The door stores the whole body under three members it reads.** For every accepted intake body the door appends one arrival to the one source `intake`: the key is the member `id`, the kind is `feed.<feed>`, the payload is the body byte for byte, and it names no subject, task or correlation id (`arrival`, `answer` of `serve/endpoints/intake.rs`; `SOURCE` of `serve/setup.rs`). `arrival` and the object reader are private, and the endpoints compile only with four features. *Existing check:* `ep_1_intake_reads_three_members::the_table_reads_202_for_the_rule_and_400_with_the_last_position_unchanged_for_the_rest`, over 11 accepted rows. *The increment* relies on it: the route builds the same key, kind and payload and adds the source and the subject, and the typing follows the reader's steps. No ticket changes the door.

**EX-B2. The door refuses a body by one rule, zero bytes among the refused:** a body that is no UTF-8, whose first character behind white space is not `{`, that is not one whole JSON value, that lacks or repeats `v`, `feed` or `id`, whose `v` is not the integer 1, whose feed is empty or gives no valid kind, or whose id is empty or longer than 256 bytes gets status 400 and appends nothing. *Existing check:* the case of EX-B1, over 23 refused rows. *The increment* relies on it: `route` gives none exactly on these, and case 3.5 runs three of them. A member `body` twice is an unknown member twice to the door, which accepts it; `decode` types it as neither and the route holds it.

**EX-B3. A second body under one id is one event and one task,** under two feed words too, and for a third post behind `Handled`. *Existing check:* `ep_5_intake_repeat_is_one_event::two_bodies_under_one_id_and_a_third_post_after_handled_leave_one_event_and_one_task`. *The increment* relies on it for criterion 1's "a second delivery changes nothing".

**EX-B4. The budget items print the constant 15.54.** For the one name `cost_per_accepted_report`, `budget_line` returns the line with that value and none for every other text; the bench's `main` is the one call `tod::print_budget_line` with its own target name (`BUDGETS`, `budget_line`, `print_budget_line` of `lib.rs`; the bench file of 3 lines). *Existing check:* `tests::budget_lines_match_decision_12`; `mix::on_disk::a_budget_bench_prints_its_one_line`. *The increment* changes it in B-PR4: the three items leave, `cost_line` and the measure's name enter, and the bench file gains its mounts and a new `main`.

**EX-B5. The unit case of the budget line also holds the drain's line.** `tests::budget_lines_match_decision_12` asserts, beside the budget row and its near misses, two whole lines of `drained_line`, eight refusals of a drain whose counts or time are off, and one acceptance at the greatest poll count. Seven of those refusals stand in this case alone. *Existing check:* the case itself. *The increment* changes it in B-PR4: the budget block leaves and the drain's rows stay unchanged, under the case's name (section 2.14).

**EX-B6. One helper ties the bench targets to the measures.** The manifest's bench tables are exactly the names of the budget table and the three measured groups, each once; each has `harness = false` and no `path`; a name outside the measured groups names no required feature (`check_manifest` of `lib.rs`). Two of its messages hold the word `budget` (`a budget bench target needs no feature` and `the bench targets differ from the budget table and the measured names`) and are asserted as text by further unit cases, as four other messages are. *Existing check:* `tests::each_measure_has_a_bench_target` and seven further unit cases. *The increment* changes one line of it in B-PR4, the one read of `BUDGETS`, and must not break the rest: the bench's table keeps its bytes and those two messages keep their text.

**EX-B7. `mix.rs` includes the budget bench's source and runs its `main` in a child,** which ends with status 0, writes its one line on standard output and nothing on standard error (the macro `budget_mains!`, its call, the arm over its list inside `a_failed_bench_writes_one_line_to_standard_error_alone`, and the case `a_budget_bench_prints_its_one_line`). *Existing check:* those two cases of the target `mix`. Neither path holds `acceptance::`, `invariant::` or `eval::replay`. *The increment* changes it in B-PR4: the macro, its call and the first case leave, and the second case loses the arm. From then on no case runs the cost bench's `main`.

**EX-B8. No source file of the package reads the environment outside a closed list.** No line outside an inline test module under `crates/tod/src` holds a read of the environment, but the four listed reads of `main.rs`, each once. A test module in a file of its own is read as source. *Existing check:* `sv_02_args_refused_line::the_sources_read_the_environment_by_the_closed_list_alone`, in `tests/serve.rs` and in `tests/serve_parts.rs`. *The increment* must not break it: every new file under `src/triage/` and each change under `src/peer/`.

**EX-B9. One call of the pass and one of the take-in stand under `crates/tod/src`.** The whole text of the source files, test modules and comments included, holds `.pass(` or `::pass` once and `.take_in(` or `::take_in` once, both in `serve/run.rs`. *Existing check:* `sv_19_the_step_reads_the_pause_first::one_call_site_of_the_pass_and_one_of_the_take_in_stand_under_tod_src`. *The increment* must not break it: no ticket puts a unit row under `src` that drives the worker's pass or names a function `pass` or `take_in`, and B-PR4 keeps the reading function out of `src`.

**EX-B10. Only `descriptors.rs` names the child-process runner.** Among the source files of the package, whole text, the runner's five names (`tod_runner_child`, `ChildRunner`, `child_runner`, `runner-child`, `runner_child`) stand in `descriptors.rs` alone. *Existing check:* `sv_16_the_peer_asks_twice::no_command_names_an_item_of_the_child_process_runner` of `tests/serve.rs`. *The increment* must not break it: no file under `src/triage/` or `src/peer/` holds one of the five names, in code, in an attribute or in a comment. #509's tickets put files under `src/peer/` first and meet the scan on their own diffs.

**EX-B11. Six further scans read every source file:** no read of a secret outside an inline test module under `crates/tod/src`; no `TOD_SEED` in a source file of the package; the hooked form of the store in two drill files alone; one bind site in the workspace, in the listener crate; no wildcard address outside one refusal of the tooling crate; and no certificate verifier or `danger` item in any file under `crates/`, tests included. *Existing check:* `sv_02_args_refused_line::the_sources_read_the_secret_nowhere`; `usage_lines::no_source_file_of_the_binary_reads_tod_seed` and `dr_1_the_hidden_word::no_file_of_the_service_names_the_hooked_form`; the three scan cases of the listener crate's `tests/listener.rs`. *The increment* must not break them: every ticket. Three of them also read the test module that B-PR3 adds to the port's file, and one of the three reads `tests/p7/` too.

**EX-B12. A default build reaches no child-process runner, and one target needs it.** The feature closure of the default features and of the seven kept targets holds no runner; `start` is the one target whose required features reach it (`tests/features.rs`). *Existing check:* `no_default_build_and_no_kept_table_reaches_the_child_process_runner`. *The increment* relies on it: the judged cases run in process in a default build, so `acceptance_p7` takes no table and no feature. Cases 1.8 and 2.6 stand in `start`, which the workspace's default run does not build.

**EX-B13. The manifest: four dependencies in use, discovered tests, six bench tables.** The package depends on the core, the kernel, `serde` and `serde_json` with `alloc` alone, with eight optional adapters; test discovery is on, so each `tests/*.rs` file is a test target and a directory under `tests/` with no `main.rs` is none. A mount by path needs no manifest line, and a bench links dev-dependencies. With `alloc` alone `serde_json` writes through `to_vec` and `to_string`, and its `Value` sorts an object's members. *Existing check:* EX-B6 and EX-B12 for the tables and the features; none found for the dependency list. *The increment* relies on it: no manifest and no line of the lock file changes.

**EX-B14. The command line has seven forms and no word for a service, a link or a peer** (`cli::line`). *Existing check:* `cli::tests::line_routes_load_to_its_own_words_and_every_other_line_to_parse`, `cli::tests::every_other_line_is_usage`; `sv_16_the_peer_asks_twice::the_entry_takes_no_runner_and_no_peer`. *The increment* must not break it: no word joins the command line. #509 adds `link` and `peer` ahead of B-PR1.

**EX-B15. A start takes a store with one source cursor and an empty publish set.** Every start and every status read of a served root refuses a record store that holds another count of source cursors than one, or whose registered scope publishes to any destination (`registered_in` of `serve/wire.rs`). *Existing check:* `sv_10_the_start_reads_the_registration_it_set_up::a_second_registered_source_ends_the_start_unhealthy_until_its_cursor_is_removed` and `::shadow_reopen_refuses_a_registered_publish_grant`. *The increment* relies on it and must not break it: the two sources and the triage scope's publish grant cannot stand in a served store at this commit, so the door does not call the route and the world of the judged cases is in process.

**EX-B16. The reports read answers each complete sink line as it stands,** in file order, and answers 503 where the path is not the admitted private file (`serve/endpoints/reports.rs`). *Existing check:* `ep_13_reports_complete_lines::the_list_holds_each_complete_line_verbatim_and_an_unreadable_sink_reads_503` and its two sibling cases. *The increment* must not break it and no case of it reads it: a judgment's payload is read at the in-memory destination.

**EX-B17. The kernel's test support gives a seed and a stream, and mounts by path.** `tod_seed()` returns `TOD_SEED` as a decimal `u64`, 0 where it is unset, and panics on any other text; `Stream::new(seed, label)` gives equal draws for an equal seed and label (`crates/tod-kernel/tests/support/seed.rs`). A mount of that support from another crate is landed in the runner crate's tests. *Existing check:* `the_seed_reader_takes_decimal_u64_text_and_refuses_the_rest`, `a_stream_follows_its_seed_and_its_label`. *The increment* relies on it: each judged case reads its seed through the mounted function, and a mount of the seed file alone takes an outer `allow(dead_code)` with a reason where a binary leaves an item unused.

**EX-B18. The wired world's outcome is one value keyed by fixture labels,** with a write or a call body as a content hash and no minted id as a key or a value (`World::outcome` of the runner crate's test support). *Existing check:* `wrapped_peer_matches_bare_peer`. *The increment* relies on it as a pattern alone for the outcome value of section 2.11, which leaves out trace entries and their summed cost.

### 3.4 The eval rig and its judged file

**EX-E1. The seam is a trait of two methods, and one function calls it.** A version implements `design()` and `attempt()`; `replay` is the rig's one caller of `attempt`, and it calls it only for a case whose every input holds its bytes and matches its address (`crates/tod-sim/src/eval/version.rs`, `replay.rs`). The landed versions set the design's rule alone. *Existing check:* `version::tests::each_first_version_states_its_rule_alone`; `acceptance::p9::fixtures::each_fixture_receives_the_memory_file_as_its_word_reads_it`. *The increment* relies on it: B-PR4 adds one implementation in test code.

**EX-E2. The scripted baseline, the do-nothing version and the rule of a pass.** Under every memory condition the scripted baseline `Scripted::MatchKnown` (the rule `match-known`) states `quiet` for a first input of zero bytes, `repeat` where the first input equals a line of a later input byte for byte, and `new` otherwise; the do-nothing version states none; `report::passes` is true exactly where the verdict is the contract's word for the label, and an absent verdict fails every label. *Existing check:* `version::tests::the_scripted_rule_gives_one_word_for_each_row_under_every_condition`; two cases of `acceptance::p9::fixtures`. *The increment* relies on it for the baseline arm and each side's pass. `DoNothing` stays in the rig and in the `fixtures` cases.

**EX-E3. The suite's interval is a function of the cases in order and the seed.** At seed 0, twelve cases of one run give 757,499 to 1,000,000 parts per million with twelve passes, and 250,000 to 750,000 with six passes that stand first (`interval::suite`). The function that renders a bound is private. *Existing check:* `interval::tests::the_union_gives_the_pinned_vectors_at_seed_0`. *The increment* relies on it for the two literals of case 4.3; the baseline's literal holds only with its six passing pairs first, and the test code writes the six decimal places itself.

**EX-E4. A directory is read whole and checked before a version runs.** Each `*.json` entry but `memory.json` is one case at version 1 with a fixed key set; the id equals the file name's stem; each input's bytes match its address; no case reaches the version until every case is read. Cases run in id order (`case.rs`, `replay.rs`). *Existing check:* `acceptance::p9::child_runs::a_child_in_another_directory_replays_it_and_counts_its_expired_case` and `::eval_replay_over_an_absent_path_fails_with_the_path`; the rig's own cases. *The increment* relies on it for the three new files and must not break the four landed ones.

**EX-E5. The rig refuses every case where the JSON library reinterprets a marker,** which two features of `serde_json` cause. *Existing check:* none found for a default build. *The increment* must not break it: `decode` reads a seed up to the greatest `u64` as a number token with the plain parser, so no ticket needs a feature.

**EX-E6. `eval::replay` writes its lines on standard error, one write a line.** It reads `TOD_CASES` and `TOD_MEMORY`, and writes one line for each judged case and then the summary; standard output holds the test harness's lines alone. The file reads no `TOD_SEED` (`crates/tod/tests/eval.rs`). *Existing check:* `wire::each_line_leaves_the_child_in_one_write` and the seven cases of `acceptance::p9::child_runs`. *The increment* changes it in B-PR4: the body of `version()` and the added mounts. The agent's version writes nothing on either stream.

**EX-E7. Twelve cases stand under `acceptance::p9::` in the package, and one pins the silence:** five under `fixtures` and seven under `child_runs`, of which `eval_replay_ends_zero_with_its_summary_and_no_verdict_line` asserts `judged=0` and no verdict line under six settings. *Existing check:* the twelve cases. *The increment* changes six lines of that file in B-PR4 (section 2.13). The eleven other cases need no changed line, and the count stays 12.

**EX-E8. The landed directory holds three cases and a memory file:** `dev-d0` (two inputs that are texts), `dev-q0` (one input of zero bytes) and `dev-r0` (two inputs of the same text). No input of the first and the third is JSON. *Existing check:* two cases of `acceptance::p9::fixtures`. *The increment* must not break it: the four files keep their bytes. Over this directory the agent's version prints one line of three.

**EX-E9. A landed decision names the case that this increment replaces.** The entry on the wire of `eval::replay` (area "Eval rig") says that the triage agent's cycle changes the body of `version` and replaces the wire test that pins the silence, and that the rows of the fixtures, the siblings' child runs and the run over an absent path stay. *Existing check:* `decision_files_keep_their_form` for the file's form; none found for its text. *The increment* relies on it: B-PR4's decision file quotes it.

### 3.5 The repository's documents and seals

**EX-D1. A decision file has one form, and its area stands in the README's list.** A file of `docs/decisions/` is named by its ticket's issue number and a slug of at most 60 bytes, opens with a title line, an area line and an empty line, holds no line longer than 4,096 bytes and ends with one line end. The README lists 22 areas, "Ports", "Measures" and "Eval rig" among them and "Triage" not; an area joins the list as one line in the commit of its first decision. *Existing check:* `decision_files_keep_their_form` and `each_rule_refuses_its_broken_case`, of the package's target `decisions`. *The increment* changes one line of it in B-PR3: `- Triage` joins the list. A file that states the finding's derivation whole or quotes landed sentences whole keeps each line within the bound.

**EX-D2. Four landed entries say that this bench prints a budget.** The entries of tickets 2, 40, 60 and 69 (area "Measures") describe the budget table `BUDGETS`, its lookup by the bench target's own name through `print_budget_line`, and its one remaining row `cost_per_accepted_report`, "whose bench target still prints its budget". The entry of ticket 2 also says what ends a budget: "The ticket that builds a measure's path replaces that measure's budget with a measurement that is no worse than the budget, and makes that measurement an acceptance line." *Existing check:* EX-B4 to EX-B7 hold the code these sentences describe; none found for the text. *The increment* changes it in B-PR4, whose decision file quotes these sentences and says which it ends for this target. The sentence on what ends a budget is kept and met: the figure is lower than 15.54, and the measurement is an acceptance line of B-PR4.

**EX-D3. Four more landed entries describe this bench in the present tense:** the entries of tickets 224, 348, 369 and 482 say that the cost bench "prints a budget" or list `tod::print_budget_line` among the calls of the measure gate's six benches. *Existing check:* none found. *The increment* ends the clauses "prints a budget" and "`tod::print_budget_line`" in B-PR4, whose decision file names these four entries in one line and quotes whole the sentences of EX-D2's four. Their conclusions stay true while the reading function runs no start, no file store and no host read.

**EX-D4. A landed entry frames a digest with a version byte and lengths, and a finding leaves the task out.** The entry on the operation id (area "Records") says the id is the BLAKE3 digest of an encoding that starts with a version byte and holds each input as its length in 8 little-endian bytes followed by its bytes, that the lengths keep `("ab", "c")` and `("a", "bc")` apart, and that the version byte lets a later encoding take new ids. Its sibling says that for a finding the task's id stays out of the digest, "so two tasks that serve one finding keep one id for one kind and destination". *Existing check:* `digest_follows_the_recorded_encoding`, `tasks_that_serve_one_finding_share_one_id`; `every_split_of_the_text_gets_its_own_id`, `the_named_pair_gets_two_ids` of the core's `tests/operation_id.rs`. *The increment* relies on it: `finding` takes the same framing, and V1 rests on the second sentence.

**EX-D5. A landed entry says that a stored identity never narrows** (area "Stored form"): a change that refuses an identity once accepted needs a migration of keys, references and index columns together, and the rules bind from the first store that outlives a test run. *Existing check:* none found in this surface. *The increment* relies on it for the three rules of section 2.2; B-PR3's decision file cites the entry.

**EX-D6. Two landed entries say that the failure-bundle port is provisional and gains items** (area "Ports"): "adding a method later is free, and removing or redefining one takes a new entry here", and "The provisional port gains items and none is redefined". A bundle's arrival names "no subject, no task and no correlation id". *Existing check:* `conformance::failure_bundles::in_memory` with its controls; `acceptance::p2::a_bundle_is_one_event_and_one_blob`. *The increment* relies on it: `finding` joins the file as an added item. The trait, the adapter, the suite and `arrival()` keep their bytes.

**EX-D7. A landed entry defines the kill, and another the report of equivalent mutants.** The kill lets a handle's first n applied commits land and refuses every later commit for good, and it leaves out "a torn write, a commit that applies and reports `Unavailable`, and a failed read". Equivalent survivors of the mutation stage are reported apart from caught mutants. The mutation tool runs under nextest. *Existing check:* the sealed sweeps of I1, I2 and I6; none found here. *The increment* relies on it: case 2.13 counts the commits of the worker's handle and names the same limits, and B-PR1's mutation stage reports equivalents apart. A mutant is judged in a default build, so cases 1.8 and 2.6 kill none.

**EX-D8. Three test files are sealed outside the repository, and the digest record holds no port file.** The core's `tests/invariants.rs`, `integrity_i7_i8.rs` and `trace_path_i11.rs` are sealed by digest outside the repository. `verification/digests.json` holds rows over seven core files (`machines.rs`, `proofs.rs` and five files under `records/`) and the Quint model, and none under the core's `ports/`. *Existing check:* none found in the repository for the three files' bytes; the formal runner reads the digest rows. *The increment* must not break it: every ticket. No new file takes a name that matches `crates/*/tests/invariants*.rs`.

**EX-D9. Markdown and JSON are data, no file is Python, and the guide names its commands.** `languages.toml` lists `.md`, `.json`, `.toml` and `.lock` as data; no file of the tree is Python; the guide says that the package's cases are judged under nextest, a process a case, and that under plain `cargo test` the cases of one binary run as threads of one process. *Existing check:* `the_tree_holds_no_python_file`, `each_rule_refuses_its_row`, of the target `no_python`. *The increment* relies on it: the goal file and the three new case files are data by extension and need no entry. The judged cases hold in both forms of a run, since `cargo test -p tod -- acceptance::p7:: --nocapture` runs them as threads of one process.

### 3.6 What the increment takes from #509, #239, #241 and #242

#509, #239 and #242 are open, so each of their rows is a published sentence and no code of the commit named in the head. #241 merged after the code was read, at `f04afd63400d89bb97e0ddc85c2da8985584653e`; its rows are read here as its published text has them, and its diff changes no behavior that section 3 states: it adds to the stand-in's `call`, which EX-C5 names, the answer `Invalid` under an id that `forward` spent, and it puts a second suite beside the model access suite. "Companion" is #509's companion file at the commit that #509 names. Where the default branch moves a form, the ticket follows the landed form and says so.

| # | Form | Where it is published | How this increment stands to it |
|---|---|---|---|
| 1 | The loop is a library function over a host side and a hosting; the host side sends any `RunRequest` and reads any `RunReply` | companion, section 2.7; #509, testing seam 3 | used: the course is passed beside those two parameters |
| 2 | The loop compiles in every default build; one file, `peer/host.rs`, stands behind the feature `runner-child`, and no other file holds one of the runner's five names | #509, Constraints, "The feature"; companion, section 2.7 | used; the lines B-PR1 and B-PR2 add under `peer/` and every file under `triage/` hold none of the five names |
| 3 | `check` of the result document is a function with no I/O, with unit cases in its own file | companion, sections 2.8 and 4.5 | grown in place: the acts `new` and `replay`, the member `cause`, the refusals `Parts` and `Text` |
| 4 | `session::launch` takes the prompt's bytes from its caller and judges the prompt's bound once | companion, section 2.9 | called by the triage launch with the goal file's bytes |
| 5 | T1's frame codec can be read by the package's test targets | #509, testing seam 4; companion, section 2.3 | used by the hosting of the judged cases |
| 6 | The loop's file holds two units of code, and a refused call's class goes to the second | companion, section 2.7 | the second unit becomes `Plain`; the triage course is a second implementation |
| 7 | The loop's table has 13 numbered rows, of which row 4 is unused; contention repeats a call once and the finishing step once | companion, section 2.7; #509, R17 | kept for the loop and for `Plain`; the triage course repeats no request |
| 8 | The finishing step handles the wake context's pending events, with no wait and no effect | companion, section 2.7; #509, criterion A4 | W2 and J1 send the same step |
| 9 | The loop's cases run in process in `tests/start/peer_loop.rs` of the target `start`, behind the feature, on guarded pipe reads | companion, sections 4.6 and 2.12; #509, KTD21 | cases 1.8 and 2.6 are added rows of that rig; the guard of the judged cases' world is that world's own |
| 10 | What #509's companion hands to this increment | companion, section 2.14 | section 2.20 answers each sentence |
| 11 | `tod peer` and `tod link` each refuse without the test variable, and `session::launch` has no caller in `crates/tod/src` | #509, Constraints, "No session outside a test"; companion, sections 2.6 and 2.9 | the refusals stand; the triage launch is the launch's first caller in the library (section 2.20) |
| 12 | A refused provider call ends the session with no step, and no back-off wait is stored | #509, KTD10; companion, section 1.2, ruling 5 | kept: the course exits on a refused call |
| 13 | The modules `link`, `peer` and `session` with their files | #509, "Behavior changes a caller sees"; companion, section 2.12 | The landed `serve::peer` (`crates/tod/src/serve/peer.rs`, the service's fixed scripted peer) is another module, and no ticket changes it. B-PR1 and B-PR2 change `peer/mod.rs` and `peer/document.rs` and add rows to `tests/start/peer_loop.rs`; no line of `peer/host.rs`, `session.rs`, `link/` or `tests/start/wired.rs` changes |
| 14 | A session's calls and their `Busy` repeats stay under the run's turn cap, and a session that ends with no step repeats at the restart bound's pace | companion, section 2.10; #509, Further Notes | 32 calls and four more requests stand under the service's turn cap of 200 (EX-K11b); the bound's figures are EX-K10b's |
| 15 | `RunRequest::ProviderCall` stands last in the enum and is answered by `Model` or `Refused`; `Busy` means that the call was not sent | #239, D2, D3, D9; #509, KTD10 | sent by T2's loop alone; the course sends no provider call |
| 16 | `Worker::with_provider` sets a provider policy in the place of any policy already set on the worker, with its wait budget | #239, D5; #242, Goal and Scope | the world's worker stands under the provider policy with a wait budget of zero |
| 17 | One call stores a `request` entry and an `output` or `fault` entry; over the stand-in a body of 100 bytes at an output limit of 64 quotes 356,000 billionths and costs 228,000; the stand-in gains a second log, `forwards()` | #239, R3, D3, D6 and its Verification Strategy; #241, Goal | the figure 0.000399 and the log clause of case 1.9 rest on it; B-PR1 and B-PR4 use #242 and through it #241, and nothing of #243 |
| 18 | Every fault class but `Unauthorized` reads a refusal and the run goes on; `Unauthorized` ends the run with no reply; a refused answer is read as `Model` and the run then ends | #239, R7, A13; #242, Acceptance | the course gets no event for the last two: the loop reads its input's end |
| 19 | A dead run's hold is left standing, on the safe side of the cap | #239, D11 | the world's cap is `1 << 50`, so a standing hold refuses no later call of a case; no case asserts a cleared hold |

## 4. The cases of each unit and the proposed obligations

Each unit names its files, its approach and its cases. A case's row names the wrong builds that turn it red and how it waits (section 4.14). Case numbers carry the ticket's number. Each ticket's records follow its units' cases.

### 4.1 U1, the finding (ticket B-PR3)

A bundle's build, seed and invariant have one finding (TR1; B1, B14, B30). Files: the failure-bundle port's file in the core (one import, one constant, one function and a second test module are added; no existing line changes). Approach: section 2.2. Patterns to follow: the landed entry that added items to the same file; the landed entry on the operation id's digest for a version byte and length framing; the doc comment of `trace::run_entry_id` for a derivation stated byte by byte. Unit cases of the core:

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 3.1 | `finding` of two invented triples equals the two literal ids of section 2.2 | the version byte, a field's order, the draw's byte order or the digest's cut differs | no wait |
| 3.2 | Each of build, seed and invariant changed alone gives another id, bits 32 and 63 of the seed among them; `ab`,`c` against `a`,`bc` gives two ids at the seed 7089336938131513954, whose eight bytes are all the byte `b`, the one seed at which a build with no lengths hashes equal bytes; a build or an invariant of 0 or 257 bytes gives the error that `encode` gives, and 256 is taken | a field is left out of the key; fields are joined with no length; `finding` gives an id for a build that `encode` refuses | no wait |

### 4.2 U2, the envelope's typing (ticket B-PR3)

A stored delivery's bytes are typed once, as a bundle, an empty delivery or neither (TR2; B5, B25). Files: `crates/tod/src/triage/mod.rs`, `triage/envelope.rs` (new); `crates/tod/src/lib.rs` (the module line). Approach: section 2.3. Pattern to follow: the door's own reader of the envelope. Unit cases of the module:

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 3.3 | `decode`, as tables: an invented envelope, whose seed is 9007199254740993 (2^53 + 1, which a float moves), gives the four fields it holds; the seed `18446744073709551615` is taken as a token and as text, and one more, `-1`, `300.0`, `3e2` and `" 300"` are `Neither`; the bounds at 256 and 257 bytes, 64 and 65 locators, and a locator of `Locator::MAX_LEN`, 2,048 bytes, and of one byte more; each of `v`, `feed`, `body` and the body's four members absent; each of them twice; an unknown member ignored, in the envelope and in the body; the six other feed words, each with a `null` body, and `dst2`, `dst-notes`, `DST`, `v` of 2, a body that is an array, a byte behind the closing brace and bytes outside UTF-8 are `Neither`; zero bytes and a `dst` envelope with a `null` body are `Empty` | the seed passes through a float; an artifact past the bound is dropped and the rest given; the feed is matched by prefix or without case; the last of two members is taken; an absent `body` reads as `null`; a `null` body of any feed is `Empty`; a body that is an array is read by position; zero bytes are `Neither` | no wait |

### 4.3 U3, the route and its case (ticket B-PR3)

Each arrival goes to one of two sources, a bundle's arrival names its finding, and no event of another feed is bound to a run (TR3; B4, B5, B26; the criterion on the route). It needs U1 and U2. Files: `crates/tod/src/triage/route.rs` (new), with its line in `triage/mod.rs`; `crates/tod/tests/acceptance_p7.rs`, `tests/p7/world.rs` (new). Approach: section 2.4. The world of case 3.6 is the first part of `p7/world.rs` (section 2.12): the in-memory ports, the two scopes and sources, one worker over the in-memory runner whose scripted peer exits at its first move. It needs no ticket of the child path. Patterns to follow: the unit cases of the door's reading of an envelope for the door's refused rows; the kernel's test support, mounted by path, for a world and a seed.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 3.5 | The route, as unit tables: a `dst` envelope with a bundle's body gives `Triage`, the kind `feed.dst` and the finding as the one subject, and `sort` of the same bytes gives that finding; an untyped `dst` body and a `dst` envelope with no `body` member go to `Held` with no subject; a `dst` envelope with a `null` body goes to `Triage` with no subject; two bundles of one finding under two ids give two arrivals with one subject; the payload is the body byte for byte and the key the unescaped `id`; three bodies that the door refuses give none: zero bytes, an envelope with no `id`, and `v` of 2; for zero bytes `sort` answers `Empty` where `route` gives none | an untyped body gets a subject; the key is derived from the fields; a body the door refuses is routed; an empty delivery gets a subject; the payload is written again from the typed fields | no wait |
| 3.6 | `acceptance::p7::route::only_a_bundle_or_an_empty_delivery_reaches_a_run`. Ten arrivals in a drawn order, each through `route` and pushed to the source it names: one envelope of each of the seven feeds, one untyped `dst` body, an `issue` envelope whose body has a bundle's exact form, and one `dst` envelope with a `null` body. The held source is taken in by the kernel's intake; the worker steps to idle. Two tasks and two submitted runs: the bundle's task serves its finding and the empty delivery's task serves the goal. The eight other events stand `Pending` with no task in the held compartment. **Control leg**, in a fresh world: the same ten arrivals pushed to the worker's own source each get a task and a run, so the route's choice is what holds them | the route sends every `dst` envelope to `Triage`; the route types the body and reads no feed word; the world's worker lists both sources | passes |

**Verification of B-PR3:** the specification's Verification Strategy; the landed cases and the diff's check of section 2.16. **No mutation stage:** the two literals and the field row turn red on each mutant that moves a byte of the id, and a reader that built none of the ticket plants its list of wrong builds, as on every ticket.

### 4.3.1 The proposed obligations of ticket B-PR3

Each record of sections 4.3.1, 4.7.2, 4.11.1 and 4.13.1 is a proposed obligation: a design statement under test and no discovered fact. It gives its authority, its check (the cases above, with the semantics of the check), its smallest falsifier (the wrong build that turns the named case red), what the case must construct where it needs a fault or a state, and what no case observes. The case's row is the record's witness. "Always" means over every run that the named rows construct. `FD`, `EN` and `RT` go to B-PR3; `JD`, `CO`, `IN` and `RP` to B-PR1; `RY`, `HR`, `CA` and `RC` to B-PR2; `VP` and `MB` to B-PR4.

**The finding (`FD`, U1)**

**FD-1. A finding is a function of build, seed and invariant alone.** `finding` gives one id for one triple and another where one of the three differs; the delivery key and the artifacts take no part (TR1; B1, B30; V1). *Check:* case 3.2, each field changed alone, the seed's rows at bit 32 and bit 63; always. *Falsifier:* a field is left out of the key. *Not observed:* that the key and the artifacts stay out, which the signature and the diff's review hold; a collision of the 80-bit draw (OQ-C3).

**FD-2. Two known answers fix the derivation's bytes:** the hashed pieces in their order, the big-endian read of the digest's first 16 bytes and the mint at the time 0 (TR1; B30; section 2.2). *Check:* case 3.1, the two literals in their `Display` form; always. *Falsifier:* the version byte, a field's order, the draw's byte order or the digest's cut differs. *Not observed:* the doc comment that states the derivation byte by byte, which a review reads; the absent-id arm of the mint, which the time 0 never reaches.

**FD-3. A length stands ahead of each text, so two splits of one text are two findings** (TR1; B30). *Check:* case 3.2, `ab`,`c` against `a`,`bc` at the seed 7089336938131513954; always. *Falsifier:* fields are joined with no length. *Needs:* the seed whose eight bytes are all `b`.

**FD-4. `finding` refuses a build or an invariant that `encode` refuses,** with the same error, the build judged first; 256 bytes are taken (TR1; B30, step 1). *Check:* case 3.2, 0 and 257 bytes for each text; always. *Falsifier:* `finding` gives an id for a build that `encode` refuses. *Not observed:* the order where both texts are refused.

**The envelope's typing (`EN`, U2)**

**EN-1. A bundle is a `dst` envelope of version 1 whose body holds the four members** inside their bounds, with the feed word compared whole (TR2; B5, B25; V8). *Check:* case 3.3, the invented envelope and the rows that are `Neither`; always. *Falsifier:* the feed is matched by prefix or without case. *Not observed:* a `null` body with `v` of 2.

**EN-2. The seed is a `u64` that never passes through a float:** a number token or a text of digits, read as an integer (TR2; B25). *Check:* case 3.3, the seed 2^53 + 1 of the invented envelope, the greatest `u64` as a token and as a text, and the five refused forms; always. *Falsifier:* the seed passes through a float. *Not observed:* the text `+300`; leading zeros.

**EN-3. The port's bounds decide, and nothing is cut to fit** (TR2; B25; V10). *Check:* case 3.3, 256 and 257 bytes, 64 and 65 locators, a locator at its bound and one byte past it; always. *Falsifier:* an artifact past the bound is dropped and the rest given. *Not observed:* the lower bounds, a text or a locator of 0 bytes.

**EN-4. A known member stands exactly once, and an unknown member is ignored** (TR2; B25, the derived reader). *Check:* case 3.3, each member absent, each twice, an unknown member in the envelope and in the body; always. *Falsifier:* the last of two members is taken; an absent `body` reads as `null`.

**EN-5. An empty delivery is zero bytes or a `dst` envelope whose body is `null`,** and nothing else (TR2; B25; OQ-B2). *Check:* case 3.3, the two `Empty` rows and the six other feeds with a `null` body; always. *Falsifier:* zero bytes are `Neither`; a `null` body of any feed is `Empty`. *Not observed:* white space alone.

**The route (`RT`, U3)**

**RT-1. A bundle's arrival names its finding and keeps the sender's key and bytes:** the triage source, the key from the envelope's `id`, the kind `feed.dst`, the one subject, the payload byte for byte, no task and no correlation id (TR3; B14, B26; V1). *Check:* case 3.5, the bundle's row, two bundles of one finding under two ids, the payload and the key; always. *Falsifier:* the key is derived from the fields; the payload is written again from the typed fields. *Not observed:* the mapping of the two sources to two source ids of a store, which the world of case 3.6 makes.

**RT-2. Every other body that the door takes has its source and no subject:** a `dst` envelope with a `null` body goes to the triage source, and an untyped `dst` body, a `dst` envelope with no `body` and every other feed go to the held source (TR3; B4, B26). *Check:* case 3.5, three rows; case 3.6 for the other feeds; always. *Falsifier:* an untyped body gets a subject; an empty delivery gets a subject. *Not observed:* `sort` answering the held source, whose caller is B-PR4's version.

**RT-3. A body that the door refuses has no route** (TR3; B26). *Check:* case 3.5, zero bytes, an envelope with no `id` and `v` of 2 give none, and for zero bytes `sort` answers `Empty`; always. *Falsifier:* a body the door refuses is routed. *Not observed:* the door's other refused rows, a feed that is no label and an `id` of 0 or of more than 256 bytes among them; their equality row by row is the wiring ticket's.

**RT-4. Only a bundle or an empty delivery reaches a run** (TR3; V8; the criterion on the route). *Check:* case 3.6, ten arrivals in a drawn order, two tasks and two runs, eight events `Pending` with no task, and the control leg with ten tasks; always, at each of the 64 seeds. *Falsifier:* the route sends every `dst` envelope to the triage source. *Needs:* a held source that is taken in and that the worker does not list; a second world for the control leg. *Not observed:* the door calling the route, and a shipped worker that lists the triage source alone.

### 4.4 U4, the judgment and the document's act (ticket B-PR1)

A judgment has one written form and two kinds, and a session can say `new` (TR5, TR7, TR8; B3, B7, B20, B21). Files: `crates/tod/src/triage/judgment.rs` (new), with its line in `triage/mod.rs`; `crates/tod/src/peer/document.rs` (T2's file: the act `new`, the member `cause`, the refusals `Parts` and `Text`). Approach: sections 2.5 and 2.6. The payload's type is one enum of three variants with typed members, written by the JSON library; the kinds are two functions. B-PR1 writes the member `reproduction` as `null` and holds no type for its other form, which lands in B-PR2 with its one writer. Patterns to follow: T2's check for the derived reader; `Statement::new` for a claim's bounds.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 1.3 | The check, exact variants: `{"act":"new"}`, `{"act":"new","cause":"c"}` and `{"act":"quiet"}` pass, each also inside white space; `Form` for a member outside the form (`destination`, `build`), for `cause` twice, for a `cause` that is a number or `null`; `Parts` for a `cause` beside `quiet`; `Text` for a cause of 0 and of 4,097 bytes and for one that holds U+001B, written as the escape `\u001b`, or U+0085, written raw, with 1 and 4,096 bytes, a line feed and a tab (as the escapes `\n` and `\t`) taken, the bound counted in bytes of a two-byte character; a document that breaks two rules reads the earlier one: `{"act":"quiet","cause":null}` reads `Form`, `{"act":"post","cause":"c"}` reads `Act` and `{"act":"quiet","cause":""}` reads `Parts` | a reader that ignores unknown members; a bound off by one or counted in characters; a `cause` beside `quiet` reads as `new`; a control character passes; a `cause` of `null` reads as absent; `Parts` is judged ahead of `Form` or of `Act`; `Text` is judged ahead of `Parts`; `Text` is judged on the document's raw bytes | no wait |
| 1.4 | The payload's bytes from literal fields, 5 rows: `new` with a cause; `new` with `suspected_cause` null; `repeat` with `same-key`; `quiet` with `empty`; `quiet` with `judged`; neither `quiet` holds a `finding`. Each `new` holds `"reproduction":null`. One `new` row's seed stands above 2^53, and one row's build holds a quote and a backslash. A cause that holds a quote, a brace, angle brackets and the text `","verdict":"quiet","x":"` changes the `suspected_cause` member alone, and the bytes parse to one object. The kinds: `report`, and `verdict.` with the task's 32 hex digits | a suppression holds `observed`, `reproduction` or a cause; a `quiet` carries a `finding`; the payload is joined as text; the payload is written through a JSON value, which sorts its members; the verdict's kind leaves the task out | no wait |

### 4.5 U5, the course (ticket B-PR1)

One machine turns a wake context, replies and a session's end into requests, and ends a task only behind its own confirmed judgment (TR4, TR5, TR6, TR9; B2, B3, B4, B13, B17). It needs U4 and U6. Files: `crates/tod/src/triage/course.rs` (new), with its line in `triage/mod.rs`. Approach: section 2.7, the rows marked B-PR1. Pattern to follow: T2's loop for a closed enum of states with one event a step. Unit cases, event to move, on context values built by the case:

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 1.5 | At a wake, one row an arm: a context with no own operation and a bundle gives the `Read` (W9) and never the finish; W2 with one `Confirmed` own row, and a bundle in the inputs, gives the finish with the context's pending events; one row for the catch-all, an own row `Failed`, gives `Exit`; a `Confirmed` own row beside an operation outside the two ids gives `Exit`; W6 with 0 and with 2 pending events and with one event that the inputs did not type, one of these rows with an empty delivery in the inputs and the others with a bundle; W7 gives the `quiet` request under the verdict's kind with case 1.4's bytes; W8 for inputs that hold neither; W9 gives the `Read` of the id derived with an unrelated task id. The reply to W9: `Confirmed` gives the `repeat` request under the verdict's kind, naming the row; `Denied` gives `Session`; one row for the catch-all, an operation that stands `Dispatched` under another task, gives `Exit` | a task with no own row finishes at its first wake; a report in any state reads as held; a report past `Intended` reads as held; the session is asked ahead of the read; an empty delivery reaches a session; the finish lists no pending event; a finish beside an unconfirmed own row; rule G is left out, so the finish handles an event that no read typed; W9 stands ahead of W2, so a finished judgment is read as a held report | no wait |
| 1.6 | Behind a session: `new` with and without a cause gives `RequestEffect` with the kind `report`, the settings' destination and case 1.4's bytes; `quiet` gives the suppression; a refused document and a refused call give `Exit`. J1: `Confirmed` gives the finish; `Stepped` gives `Exit`; one row for the catch-all, `Unknown`, gives `Exit`. `Plain`: a context gives `Session`, `quiet` gives the finish, a checked `new` gives `Exit` | the kind or the destination comes from the document; a judgment whose outcome is not `Confirmed` is finished; a session with no valid document is judged `quiet`; `Plain` ends a task on `new` | no wait |

### 4.6 U6, read (a) and the triage launch (ticket B-PR1)

Host code reads the task's typed delivery and starts a session with the goal file as its prompt (TR6, TR14; B17, B22). It needs B-PR3 (`decode`, `finding`) and T2 (`session::launch`). Files: `crates/tod/src/triage/inputs.rs`, `triage/session.rs` (new), with their lines in `triage/mod.rs`; `crates/tod/goal/triage.md` (new, the goal file). Approach: section 2.9.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 1.7 | Over in-memory stores: read (a) gives the bundle's fields for a finding-serving task, the empty delivery for a goal-serving task, and none for a held body, for a bundle whose finding is not the task's subject, for a pending event that names another task, for a pending event whose compartment is not the task's, for a blob of `ENVELOPE_MAX` + 1 bytes and for two pending events; it commits nothing. `ENVELOPE_MAX` equals the listener gate's bound for an intake body. The launch writes `prompt.md` equal to the goal file's bytes, and the session directory holds no other file | a bundle is taken for a task that serves another finding; a row is taken whatever its task; the blob is read under the row's compartment; the blob is read with no bound; the read commits; a held body reads as an empty delivery; the first of two pending events is taken; `ENVELOPE_MAX` is a figure of its own that differs from the gate's; the launch writes a value of a host read into the session directory; a value is formatted into the prompt | no wait |

### 4.7 U7, the loop takes a course, and the cases of the report (ticket B-PR1)

T2's loop runs the triage course around a session, and the first job's endings are observed over stored rows (TR4 to TR9; B13, B24; criterion 1). It needs U4 to U6, T1 (the frame codec), T2 (the loop, the hosting value) and #242 (`ProviderCall`, `Worker::with_provider`). Files: `crates/tod/src/peer/mod.rs` (T2's file: the trait `Course` with `Event` and `Move`, `Plain`, the loop's second entry); T2's rig of the loop (one added row); `crates/tod/tests/acceptance_p7.rs` (the module `report`); `tests/p7/world.rs` (grown), `p7/peer.rs`, `p7/hosting.rs`, `p7/draws.rs` (new). Approach: sections 2.8 and 2.12. The world delivers through `route`. Patterns to follow: the outcome value of the child-process runner's wired test world, keyed by fixture labels; the kernel's seed support for draws.

Fields, keys, bodies and the count and order of unrelated bundles are drawn; every drawn invariant holds a quote and a backslash. Each expected payload is written by the case from its drawn values with a writer of its own, and each id by the public `OperationId::derive` over kind texts that the case writes as literals.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 1.8 | The loop with a course, 1 row in T2's rig, under no `acceptance::` path: the triage course's whole log reads `WakeContext`, `Read`, hosting started, `ProviderCall`, its answer, hosting ended, `RequestEffect`, `CommitStep` | the judgment is sent while the child runs; the read follows the session | a frame; a pipe's end |
| 1.9 | `acceptance::p7::report::a_new_failure_ends_in_one_private_report`. One bundle; the script posts 1 to 3 bodies and writes `new` with a cause. The task is `Done`; its event `Handled`; one operation at the id derived for the finding, the kind `report` and the destination, `Confirmed`, naming the task; one write under it whose payload equals the case's bytes (`delivery` with the key, the stored event's id and the payload hash; `observed`; `reproduction` null; `suspected_cause`); the stand-in's log holds every posted body once | the finish lists no pending event; the report is named in a step and never requested; `observed` comes from the document; a reproduction is stated with no job; a second session runs behind the judgment, so a body is posted twice | passes |
| 1.10 | `acceptance::p7::report::a_known_failure_ends_repeat_with_no_second_report`. A reported finding; equal fields under a second key with other artifacts, then under a third key. Each later task is `Done` with one `Confirmed` operation of its own at the verdict's id, payload `repeat` with `same-key` and `repeats` naming the finding and the report's operation; the report's row still names the first task and holds one write; the stand-in's log gains nothing | the session runs ahead of the exact rule; the key holds the artifacts; the suppression is requested under `report`; the verdict's kind leaves the task out, so the third delivery gets no line | passes |
| 1.11 | `acceptance::p7::report::a_near_miss_ends_quiet_with_no_report`. An empty delivery: `quiet` with `empty`, no provider call. A bundle whose script says `quiet`: `quiet` with `judged`, and no row at the report's id. The same finding again with a script that says `new`: one report | an empty delivery reaches a session; a `quiet` stands at the report's id, so the later delivery reads `repeat` | passes |
| 1.12 | `acceptance::p7::report::a_changed_build_is_reported_and_its_near_miss_is_a_repeat`. A reported finding; the same seed and invariant at another build ends in a second report under another finding; the first key's fields with other artifacts end `repeat` with no provider call; two reports in all | the key leaves out the build; the key holds the artifacts | passes |

### 4.7.1 The mutation stage of B-PR1

It reads the lines of the ticket's diff in a default build, one mutant at a time, each judged by its package's tests under nextest. The tables kill: each comparison of a bound in the document's check (rows at 0, 1, 4,096 and 4,097); a word or a kind as a default text and the writer's body as empty (case 1.4); each state comparison of the course's arms and the count of pending events (cases 1.5, 1.6). Case 1.8 stands behind the feature `runner-child` and kills no mutant of that run; the judged cases reach the loop's changed lines. Equivalent mutants are reported apart with their argument, as the landed entry on the mutation stage asks, and the file takes no exclusion: `>` against `>=` on a bound whose equal value no caller reaches; the order of two arms that cannot both hold; and the two orders of B-PR1's wake rows that give one move in every context a run reaches, (W6, W8) and (W2, W6) (section 2.7). The third such order, (W1, W5), arises with B-PR2's row W1, whose ticket takes no mutation stage. The tool makes no mutant of a text of a kind, of a request left unsent or of the order of the session's end and the judgment; the probe's planted builds carry those (cases 1.4, 1.8).

**Verification of B-PR1:** the specification's Verification Strategy; T2's cases pass with no changed test line; a search of the sources under `crates/tod/src` finds one caller of `session::launch`, the triage launch, and no caller of the triage launch.

### 4.7.2 The proposed obligations of ticket B-PR1

**The judgment and the document (`JD`, U4)**

**JD-1. The check admits three documents and refuses in a fixed order:** behind `end_turn` it passes `{"act":"new"}`, `{"act":"new","cause":"<text>"}` and `{"act":"quiet"}`, and refuses every other document as the first of `Turn`, `Form`, `Act`, `Parts`, `Text` that applies (TR7; B20; V3). *Check:* case 1.3, exact variants; always. *Falsifier:* a `cause` beside `quiet` reads as `new`; `Parts` is judged ahead of `Form` or of `Act`; `Text` is judged ahead of `Parts`. *Not observed:* the acts `replay` and `repeat` refused as `Act` in B-PR1, which #509's row for an unknown act holds.

**JD-2. A document names an act and a cause and nothing else:** `Form` for a member outside the form, for a member twice, and for a `cause` that is no JSON string, `null` among them (TR7; B20; V4). *Check:* case 1.3; always. *Falsifier:* a reader that ignores unknown members; a `cause` of `null` reads as absent.

**JD-3. The cause is a bounded text with no control character:** 1 to `Statement::MAX_LEN` bytes, with no control character other than a line feed and a tab (TR7, TR8; B20). *Check:* case 1.3, the rows at 0, 1, 4,096 and 4,097 bytes, the two-byte character, U+001B and U+0085; always. *Falsifier:* a bound off by one or counted in characters; a control character passes; `Text` is judged on the document's raw bytes. *Needs:* the control characters below U+0020 as JSON escapes.

**JD-4. A judgment has one of two kinds:** `report` for `new`, one a finding, and `verdict.<task>` for `repeat` and `quiet`, one a task (TR5; B3, B21; V2). *Check:* case 1.4, the kinds; case 1.10's third delivery over stored rows; always. *Falsifier:* the verdict's kind leaves the task out.

**JD-5. Each word has its members, in one written order** (TR5, TR8; B7, B21; V9). *Check:* case 1.4, five rows of literal bytes; always. *Falsifier:* a `quiet` carries a `finding`; a suppression holds `observed`, `reproduction` or a cause; the payload is written through a JSON value, which sorts its members. *Not observed:* nothing, once the rows hold a seed above 2^53.

**JD-6. The payload is written from a typed value,** so a session's text can change the member `suspected_cause` and no other byte, and a sender's text its own members alone (TR8; B21; V4). *Check:* case 1.4, the cause with a quote, a brace, angle brackets and a member's text, and the build with a quote and a backslash; always. *Falsifier:* the payload is joined as text.

**The course (`CO`, U5)**

**CO-1. The exact rule is asked first (W9):** at a wake with no operation of the task and a bundle in the inputs, the course reads the report's operation id ahead of every session (TR4; B2, B13; V1). *Check:* case 1.5, the `Read` of the id derived with an unrelated task id; cases 1.8 and 1.10 for the order over a loop and over stored rows; always. *Falsifier:* the session is asked ahead of the read.

**CO-2. A task ends only behind its own confirmed judgment (W2):** the finish is asked only where at least one own operation stands and every own operation is `Confirmed`, and it lists the context's pending events (TR5; B19; V2). *Check:* case 1.5; always. *Falsifier:* a task with no own row finishes at its first wake; the finish lists no pending event; W9 stands ahead of W2. *Needs:* an own `Confirmed` row with the event still pending, as a context value. *Not observed:* two own rows of which one is not `Confirmed`; the state over stored rows, which case 2.13 holds in B-PR2.

**CO-3. Rows that the course cannot finish end the run** (W5 and B-PR1's catch-all): an operation outside the two derived ids, or an own operation that is not `Confirmed`, gives `Exit` (TR5; B19; V2). *Check:* case 1.5, an own row `Failed` and an operation outside the two ids; always. *Falsifier:* a finish beside an unconfirmed own row. *Not observed:* an own row `Intended`, `Dispatched` or `Unknown` in B-PR1, which cases 2.5 and 2.13 hold. The kernel refuses a finish beside an unconfirmed own row, so a build that asks it leaves equal records and differs in its move alone.

**CO-4. The inputs are used only where they agree with the context (W6, W8)** (TR6; B17; V7; ruling 2). *Check:* case 1.5, W6 with 0 and with 2 pending events and with one event that the inputs did not type, and W8; always. *Falsifier:* rule G is left out, so the finish handles an event that no read typed. *Needs:* two pending events of one task, which the route never builds. *Not observed:* the same state over stored rows; case 1.7 holds read (a)'s answer for it.

**CO-5. An empty delivery is judged by a host rule (W7),** with no session (TR6; B4; OQ-B2). *Check:* case 1.5, W7 with case 1.4's bytes; case 1.11's first leg over stored rows; always. *Falsifier:* an empty delivery reaches a session.

**CO-6. A held report ends `repeat`:** the reply `Confirmed` gives the verdict `repeat` with the ground `same-key`, naming that operation, and no session (TR4, TR6; B2; V1). *Check:* case 1.5; case 1.10 over stored rows; always. *Falsifier:* the suppression is requested under `report`.

**CO-7. An absent row gives a session, and every other reply ends the run** (TR6; B2). *Check:* case 1.5, `Denied` and an operation that stands `Dispatched` under another task; always. *Falsifier:* a report in any state reads as held; a report past `Intended` reads as held. *Not observed:* a `Denied` for a held row, which needs a changed scope chain; `Busy` at the read.

**CO-8. A checked act gives its judgment from host values (S2, S4):** the kind, the destination, `observed` and `reproduction` are host values, and the document gives the cause alone (TR5 to TR8; B13, B20; V4). *Check:* case 1.6; always. *Falsifier:* the kind or the destination comes from the document. *Not observed:* nothing; case 1.11's second leg fails a `quiet` that finishes with no judgment.

**CO-9. No word from a refused document or a refused call (S5):** each gives `Exit`, with no operation, no wait and no step (TR7; V3). *Check:* case 1.6; always. *Falsifier:* a session with no valid document is judged `quiet`. *Not observed:* the task's records behind a refused call; an unauthorized call, which gives the course no event.

**CO-10. The finish follows a confirmed judgment alone (J1),** and the course sends no request twice (TR5; B13; V2). *Check:* case 1.6, `Confirmed`, `Stepped` and `Unknown`; always. *Falsifier:* a judgment whose outcome is not `Confirmed` is finished. *Not observed:* `Busy` at the judgment or at the finish; `Effect(_, Confirmed)` over another task's row, which needs a second worker.

**CO-11. `Plain` keeps the child path's behaviour** (B13; #509's rows of the loop). *Check:* case 1.6, three rows; #509's cases of the loop pass with no changed test line; always. *Falsifier:* `Plain` ends a task on `new`.

**The inputs and the launch (`IN`, U6)**

**IN-1. Read (a) types the task's one pending delivery against what the task serves** (TR6, TR14; B22; V9). *Check:* case 1.7; always. *Falsifier:* a bundle is taken for a task that serves another finding; a held body reads as an empty delivery; the first of two pending events is taken. *Needs:* two pending events of one task, and an event whose subject is not its payload's finding, both stored by the case. *Not observed:* an empty delivery under a finding-serving task and a bundle under a goal-serving one.

**IN-2. Read (a) opens a blob only behind the shared check of task and compartment, under the task's compartment and a bound, and commits nothing** (TR14; B22; V9, V10). *Check:* case 1.7, the planted event that names another task, the planted event of another compartment, the blob of `ENVELOPE_MAX` + 1 bytes, the store's commit count, and the bound's equality with the listener gate's; always. *Falsifier:* a row is taken whatever its task; the blob is read under the row's compartment; the blob is read with no bound; the read commits; `ENVELOPE_MAX` is a figure of its own. *Needs:* a pending event in the task's index that names another task, and one whose compartment is another, both stored by the case. *Not observed:* that the check is one function which reads (c) and (d) call too, which a review reads. The row on the gate's bound reads a constant of the listener crate, a default feature of the package, so it stands in a test target of a default build.

**IN-3. A session is handed the prompt alone:** the session directory holds `prompt.md` with the goal file's bytes and no other file (TR14; B22; V9). *Check:* case 1.7; always. *Falsifier:* the launch writes a value of a host read into the session directory; a value is formatted into the prompt. *Not observed:* the goal file's content rule, which a review reads.

**The cases of the report (`RP`, U7)**

**RP-1. The read stands ahead of the session, and the session's end ahead of the judgment** (TR9; B13; V6, its second half). *Check:* case 1.8, the whole log, behind the feature `runner-child`; always. *Falsifier:* the judgment is sent while the child runs; the read follows the session. *Not observed:* the order in a default build, where case 1.9's clause that every body stands once holds its effect.

**RP-2. A new failure ends in one private report** (TR5, TR8, TR9; V2; criterion 1). *Check:* case 1.9; always, at each seed. *Falsifier:* the finish lists no pending event; `observed` comes from the document; a second session runs behind the judgment. *Not observed:* the settled spend, which case 4.2 reads; a kill on this path, which case 2.13 sweeps.

**RP-3. A held finding ends `repeat` with no second report** (TR4, TR5, TR6; V1, V2; criterion 1). *Check:* case 1.10; always, at each seed. *Falsifier:* the session runs ahead of the exact rule; the key holds the artifacts. *Needs:* a held report, made by the first delivery's whole run. *Not observed:* a report that stands unconfirmed under another task, over stored rows.

**RP-4. A near miss ends `quiet` and leaves the report's id free** (TR5, TR6; V2; criterion 1). *Check:* case 1.11, three legs; always, at each seed. *Falsifier:* a `quiet` stands at the report's id, so the later delivery reads `repeat`. *Not observed:* whether the silence was right.

**RP-5. A changed build is a new finding, and its near miss is a repeat** (TR1, TR4; V1; criterion 1). *Check:* case 1.12; always, at each seed. *Falsifier:* the key leaves out the build. *Not observed:* the same failure at another seed, a stated limit with no case.

**RP-6. The judged cases run in process, from seeds, with exact expectations** (TR19; B24; criterion 5, its first half). *Check:* no row of a unit table: every case under `acceptance::p7::` with `TOD_SEED` unset and at each seed 0 to 63, the security search of the diff, and the landed scan of the package's reads of the environment; always. *Falsifier:* a case compares a minted id's value, which is red at a second seed. *Not observed:* that the world's guard asserts no time, that no helper thread runs and that nothing is written to either stream, which the review and the probe read; seeds past 63, which the probe runs.

### 4.8 U8, the replay's bytes, the act `replay` and the reproduction's form (ticket B-PR2)

A session can ask one replay, the job's result is typed, and a report can state a reproduction (TR7, TR8, TR10; B15, B20, B21, B29). Files: `crates/tod/src/triage/replay.rs` (new), with its line in `triage/mod.rs`; `crates/tod/src/peer/document.rs` (the act `replay`); `crates/tod/src/triage/judgment.rs` (the reproduction's form); `crates/tod/goal/triage.md` (its sentence on `replay`). Approach: sections 2.10, 2.6 and 2.5. The rows of B-PR1's cases keep their lines: this ticket adds rows.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 2.1 | The command for a build and a seed equals, in literal bytes, `COMMAND_V1` and `<build> <seed>`; a build of 257 bytes, with a space, with a control byte, with a letter outside ASCII, and the builds `a/b`, `..` and `-rf` give no command | a build passes unchecked; the first byte is unchecked; the check refuses a list of bytes and admits every other one | no wait |
| 2.2 | The result's typing, 10 rows: `exited 1` and `exited 255` are a failed exit; `exited 0` is a passed one; `exited 256`, `exited 01`, `exited 1` with a line feed behind it, `timed out`, `lost`, `not started: no checkout` and a line of 17 bytes do not type | a reproduction is stated for `exited 0`, or for every `Completed` wait; a line is trimmed before it is typed | no wait |
| 2.3 | The check's further rows: `{"act":"replay"}` passes; `Form` for a `replay` with a `build` member; `Parts` for a `cause` beside `replay`. The payload's bytes for a `new` with a reproduction equal the literal of section 2.5, with invented literals in the place of its five placeholders | a `replay` carries an argument; the command's bytes come from the document; a reproduction holds the result's raw line | no wait |

### 4.9 U9, reads (c) and (d) (ticket B-PR2)

A killed run's stored judgment can be requested again, and a replay's result reaches the course as a typed value (TR13, TR14; B17, B19, B22). Files: `crates/tod/src/triage/inputs.rs`. Approach: section 2.9. The two reads join read (a) in the one inputs value, so the triage launch of B-PR1 keeps its lines and writes nothing more into the session directory. Over in-memory stores:

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 2.4 | Read (c) gives the stored payload of an `Intended` own operation, and none for an `Intended` row at the report's id that stands under another task, for a row whose compartment is not the task's, and for a blob of 32,769 bytes. Read (d) gives the exit code of the `Completed` tool wait's event; "untyped", which is no exit code, where the only event at the wait's id is of another task or of another compartment, with nothing of that event read, for an event of another correlation id alone, where two `Handled` events carry the wait's id, and for a line that does not type; and nothing where the task holds no `Completed` tool wait. Behind a launch over a task with a stored judgment and a completed replay, the session directory holds `prompt.md` alone. Neither read commits | read (c) reads its blob with no bound; read (c) takes a row whatever its task; a blob is read under a row's compartment; read (d) takes any `Handled` event of the task; read (d) takes an event whatever its task; read (d)'s scan filters no compartment; the raw line is kept in place of the exit code; a read's value is written into the session directory; a read commits | no wait |

### 4.10 U10, the course's further arms and the call cap (ticket B-PR2)

The course runs one replay behind a stored wait and finishes a killed run from its own rows, and a session's calls are capped (TR10, TR11, TR13, TR15; B15, B16, B17, B19, B23). It needs U8 and U9. Files: `crates/tod/src/triage/course.rs`; `crates/tod/src/peer/mod.rs` (the call cap); T2's rig of the loop (one added row). Approach: sections 2.7 and 2.8, the rows marked B-PR2. No row of B-PR1's unit cases changes: its catch-all rows use states that keep their move, and this ticket adds a row for each arm it adds.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 2.5 | The arms, event to move: W1 for an `Open` wait, also beside an `Intended` own row; W3 with read (c)'s bytes for `Intended`, once at the report's id under the kind `report` and once at the verdict's id under the verdict's kind, an empty payload for `Dispatched`, and `Exit` for `Intended` with no bytes; W5 for an `Unknown` own row; S1 as a chain (`RunTool`, the park behind `Correlation`, `Exit` behind `Stepped`, `Exit` behind a refused call and behind a refused park); a `replay` where none is allowed gives `Exit`, once behind a `Completed` wait and once behind a `TimedOut` one; each row of the standing's table; the reproduction for an exit code of 1 and none for 0; `Cut` gives `Exit`; `Plain` gives `Exit` for a checked `replay` | a session is asked beside an open wait; a session calls the tool under a stored wait; a `TimedOut` wait admits a second job; a refused park is sent again; the model is asked again behind a stored intent; a `Dispatched` own row gives `Exit` or a session; an `Unknown` own row is requested again as an `Intended` one is; a reproduction is stated for `exited 0` | no wait |
| 2.6 | The call cap, in T2's rig: 33 call frames end the hosting behind answer 32 with no further request, and the course reads `Cut`; `Plain` relays all 33 | the cap is never judged; the cap stands at 31 or at 33 | a frame; a pipe's end |

### 4.11 U11, the cases of the replay (ticket B-PR2)

Criterion 2 is observed over stored rows, with the exact rule beside a replay (TR10, TR11, TR13, TR14). Files: `crates/tod/tests/acceptance_p7.rs` (the module `replay`); `tests/p7/jobs.rs`, `p7/sweep.rs` (new); `p7/world.rs`, `p7/hosting.rs` (grown). Each name stands under `acceptance::p7::replay::`.

**The script of these cases reads the store.** No session is handed the replay's standing, so a script that counts its sessions would write the wrong act behind a kill. The hosting of cases 2.7 to 2.13 therefore writes `replay` while the store holds no wait of the task and `new` otherwise, read by the case through the world's store handle. One script differs: in case 2.11 task B's session says `new` at once, so that B's report stands while A is parked. This is test support: a session of the service reads no store. A build that lets a session call the tool under a stored wait is failed by the unit rows of case 2.5, and by no row of these cases, since their script never writes `replay` there. Three clauses of these cases observe a landed rule through this increment's path, for criterion 2's first and third sentence, and no wrong build of this increment fails them: the wait `Open` at the submit (case 2.7), and the wait put once and the late result (case 2.9).

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 2.7 | `a_replay_parks_behind_its_stored_wait_and_its_result_is_the_reproduction`. The script says `replay`, then `new`. Behind the pass that relays `RunTool`: one submission, whose id is the id of the task's one wait, `Open` in the store at the submit; its command equals case 2.1's bytes for the drawn build and seed; the run ends `Parked` with the bundle's event `Pending`. The case finishes the job with `exited 1`: the wait is `Completed`; the report's `reproduction` names the job, the completion event and the exit code; one submission in all. With `exited 0` the report states no reproduction | the park lists the bundle's event as handled; the command comes from the document; a reproduction is written for `exited 0` | passes |
| 2.8 | `a_completion_taken_in_ahead_of_the_park_is_used_once`. Behind the pass of `RunTool` the case pushes the result and steps the clock 1,000 ms, so the next pass takes in ahead of the park: the wait is `Completed`, the park is refused, and the run ends with no step and no further request. Behind the lease's expiry a fresh session reports with the reproduction; one submission | a refused park is sent again; the wake context is asked again in the same run, seen in the run's requests | passes; the clock by 1,000 ms; the clock past the lease |
| 2.9 | `a_replay_that_times_out_settles_once_and_the_report_states_no_reproduction`. No result; the case sets the clock to the wait's deadline: the wait is `TimedOut`, put once behind its creation; the fresh session's `new` is reported with `reproduction` null; a result pushed late leaves the wait `TimedOut`, the report's bytes and the count of submissions as they stood, and its own event is stored and `Handled`; one submission | a reproduction is stated behind a timeout | passes; the clock at the wait's deadline |
| 2.10 | `a_missing_artifact_is_reported_unreproduced_and_its_near_miss_is_a_repeat`. The result line is `not started: no checkout`: one report with `observed` whole and `reproduction` null. Equal fields under another key: `repeat`, no job, no provider call | a reproduction is stated for any `Completed` wait; the repeat runs a replay | passes |
| 2.11 | `two_tasks_of_one_finding_leave_one_report`. Task A parks behind its replay; task B, equal fields under another key, whose script says `new` at once, reports with `reproduction` null; A's result arrives. A ends `repeat` with `same-key` naming B's report, with no provider call in its second run; one submission; one operation of the kind `report` | a task with a `Completed` tool wait skips the exact rule and ends with no stored word | passes |
| 2.13 | `a_kill_at_each_commit_ends_in_the_unkilled_runs_records`. One finding-serving task with a replay and two sessions of one body each. The clean run counts the commits n of the worker's store handle. For each k below n a fresh world of the same seed arms a kill behind k commits and drives until killed; a drive that goes idle first fails the case. The case drops the worker, sets the clock one millisecond past the stored expiry where a lease is stored, builds a fresh worker and drives, finishing the job of an open tool wait once. Planned, reached and recovered sites each equal n. The outcome value of section 2.11 is compared whole with the clean run's, the payload's three minted ids by the rows they name. Behind the restart the stand-in's log gains 0 bodies where the task's own judgment operation stands, 1 where a tool wait stands and no such operation, and 2 otherwise. A second leg kills inside the sandbox's submit, through a wrapper of the sandbox: the fresh worker submits the same command under the same id, and the leg's outcome value and count of bodies equal the clean run's | W3 is left out, so the task behind a stored intent never finishes; W3 asks a session in place of the stored bytes, seen by the count of bodies alone; a session is asked beside an open wait of an earlier run (W1 left out); W2's finish lists no pending event | passes; the clock past the lease |

**What each group of B-PR2's cases observes** (the ticket stands above three test lines a production line). Its unit rows hold one row an arm of the replay, of the standing, of the result's typing and of a killed run's rows (TR10, TR13). Its six judged cases hold criterion 2's four sentences and the two listed cases, a missing artifact and the replay's near-miss; the sweep alone takes about 120 lines, since it compares whole outcome values at every commit. Its support holds the jobs and the kill.

**Verification of B-PR2:** the specification's Verification Strategy; the simulation's seed run, named in the description, since the ticket's arms rest on the kernel's wait and operation machines though it changes none. Its body states the two limits of this increment.

### 4.11.1 The proposed obligations of ticket B-PR2

**The replay's bytes, the act and the reproduction (`RY`, U8)**

**RY-1. The command's bytes are written by host code from the bundle's build and seed:** `COMMAND_V1`, the build, one space and the seed's decimal digits (B29; V4; TR10). *Check:* case 2.1, the literal bytes; case 2.7, the one submission's command; always. *Falsifier:* the command's bytes come from the document, which cases 2.3 and 2.7 fail. *Not observed:* the greatest seed.

**RY-2. A build outside the grammar gives no command,** and the bundle is still judged (B29; V4). *Check:* case 2.1, seven refused builds; case 2.5, the standing's second row; always. *Falsifier:* a build passes unchecked; the first byte is unchecked, which the builds `..` and `-rf` alone fail; the check refuses a list of bytes and admits every other one, which the build `a/b` alone fails. *Not observed:* a build of exactly 256 bytes that is taken.

**RY-3. A result types only as `exited ` and a number from 0 to 255,** with no leading zero and nothing behind it (B29, B7; TR8). *Check:* case 2.2, ten rows; always. *Falsifier:* a line is trimmed before it is typed. *Not observed:* the row of 17 bytes decides nothing alone, since a line that types holds at most 10 bytes; the line `exited +1`, which a build that parses the number with the standard integer parser types as 1.

**RY-4. The act `replay` holds the member `act` and nothing else** (B20; V4; TR7). *Check:* case 2.3; always. *Falsifier:* a `replay` carries an argument.

**RY-5. A reproduction is three typed members:** `job`, `event` and `exit`, in that order, and the raw line is never stored (B21, B7; TR8). *Check:* case 2.3, the payload's literal; always. *Falsifier:* a reproduction holds the result's raw line.

**Reads (c) and (d) (`HR`, U9)**

**HR-1. Read (c) gives the stored payload of the task's own `Intended` judgment, behind the shared check, under the task's compartment and a bound** (B22, B19; TR14; V9, V10). *Check:* case 2.4, the stored payload, the row at the report's id under another task, the row of another compartment, and the blob of 32,769 bytes; always. *Falsifier:* read (c) takes a row whatever its task; a blob is read under a row's compartment; read (c) reads its blob with no bound. *Needs:* an `Intended` own row with its blob; an `Intended` row at the report's id under another task, which can stand since that id holds no task; a planted row of another compartment; a second blob past the bound. *Not observed:* a payload of exactly the bound, which no writer of this increment reaches.

**HR-2. Read (d) gives a typed exit code from exactly one event,** and else "untyped" or nothing (B22, B7; TR14; V9, V10). *Check:* case 2.4; always. *Falsifier:* read (d) takes any `Handled` event of the task; read (d) takes an event whatever its task; read (d)'s scan filters no compartment; the raw line is kept in place of the exit code. *Needs:* two `Handled` events with one correlation id, the second built under another delivery key or as a store row; an event of another task and an event of another compartment, each the only event at the wait's id. *Not observed:* the 16-byte bound, since a longer line gives no exit code with or without it; the scan's cost.

**HR-3. A host read reaches the course and the payload, and never the session directory;** each commits nothing (B22; TR14; V9). *Check:* case 2.4, the session directory behind a launch over a task with a stored judgment and a completed replay, and the store's commit count; always. *Falsifier:* a read's value is written into the session directory; a read commits.

**The course's further arms and the call cap (`CA`, U10)**

**CA-1. W1: an `Open` wait parks, ahead of every other arm,** so no session is asked beside an open wait (TR11; V6; ruling 6). *Check:* case 2.5, W1 alone and beside an `Intended` own row; case 2.13, the sites behind the submit and the park; always. *Falsifier:* a session is asked beside an open wait. *Needs:* an `Open` wait that an earlier run stored. *Not observed:* a refused W1 park, for which S1's refused park is the nearest row.

**CA-2. W3 for `Intended`: the stored bytes are requested again, with no session;** with no bytes in the inputs the course exits (B19, B17; TR13; V2). *Check:* case 2.5, at the report's id and at the verdict's id; case 2.13, the site behind the intent's commit; always. *Falsifier:* W3 is left out, so the task behind a stored intent never finishes. *Not observed:* the verdict's kind over stored rows, since the sweep reaches the kind `report` alone.

**CA-3. W3 for `Dispatched`: the request carries an empty payload** (B19). *Check:* case 2.5; always, by a unit row alone. *Falsifier:* a `Dispatched` own row gives `Exit` or a session. *Needs:* a `Dispatched` own row with no write, as a context value: the sweep never reaches it. *Not observed:* the whole path behind the mark, that the kernel sends the stored bytes for an empty request (section 3.1, EX-K3b).

**CA-4. W5: an `Unknown` own row ends the run** (B19). *Check:* case 2.5; always. *Falsifier:* an `Unknown` own row is requested again as an `Intended` one is. *Not observed:* a report that stays `Unknown` with no write (section 2.18).

**CA-5. The standing with no wait: allowed, or unavailable by the grammar** (B15, B29). *Check:* case 2.5, the standing's first two rows; always. *Falsifier:* a build passes unchecked.

**CA-6. The standing behind one `Completed` wait: done, unavailable, or rule G** (B15, B17; V7). *Check:* case 2.5, the standing's third, fourth and fifth rows; always. *Falsifier:* a reproduction is stated for every `Completed` wait. *Needs:* inputs that hold nothing beside a context with a `Completed` wait. *Not observed:* the fifth row on the whole path, since no case settles a wait between the read and the context.

**CA-7. The standing behind a `TimedOut` or `Cancelled` wait, or more than one wait: unavailable** (B15). *Check:* case 2.5, the standing's sixth row; case 2.9, `reproduction` null behind a timeout; always. *Falsifier:* a `TimedOut` wait admits a second job. *Not observed:* a `Cancelled` wait on the whole path; two waits cannot arise under CA-9.

**CA-8. S1: one tool call, then one park, and any refusal ends the run** (B16, B15; V5). *Check:* case 2.5, the chain; case 2.8, the refused park; always. *Falsifier:* a refused park is sent again. *Needs:* a completion taken in ahead of the park. *Not observed:* an unknown outcome at the tool call as a row of its own; the second leg of case 2.13 produces it.

**CA-9. One tool call a task: a `replay` where none is allowed ends the run;** `Plain` exits for a checked `replay` (B15, B20; TR10; V5). *Check:* case 2.5, behind a `Completed` wait and behind a `TimedOut` one; always, by unit rows alone. *Falsifier:* a session calls the tool under a stored wait. *Not observed:* the whole path, since no case's script writes `replay` under a stored wait.

**CA-10. S2: the report states a reproduction only for a failed exit** (TR10, TR8; B15). *Check:* case 2.5, an exit code of 1 and of 0; case 2.7, both legs; always. *Falsifier:* a reproduction is stated for `exited 0`.

**CA-11. The call cap: 32 calls a session, then `Cut`;** `Plain` names no cap (B23; TR15; V10). *Check:* case 2.6, 33 call frames in T2's rig; case 2.5, `Cut` gives `Exit`; always. *Falsifier:* the cap is never judged; the cap stands at 31 or at 33. *Not observed:* the clause that a repeated `Busy` is counted, since the row holds no `Busy`.

**The cases of the replay (`RC`, U11)**

**RC-1. The wait stands before the job, and the run parks** with the bundle's event `Pending` (TR10; V5; criterion 2). *Check:* case 2.7, behind the pass that relays `RunTool`; always. *Falsifier:* the park lists the bundle's event as handled. *Needs:* a read of the store at the submit, through the world's sandbox.

**RC-2. The reproduction names the job, the completion event and the exit code** (TR8, TR10). *Check:* case 2.7, behind `exited 1` and behind `exited 0`; always. *Falsifier:* a reproduction is written for `exited 0`.

**RC-3. A completion taken in ahead of the park is used once** (B16; V5, V7; criterion 2). *Check:* case 2.8; always. *Falsifier:* the wake context is asked again in the same run; a refused park is sent again. *Needs:* a completion ahead of the park; the lease's expiry on the stepped clock. *Not observed:* the count of grants with no step.

**RC-4. A timeout settles once, and the report states no reproduction** (B15; I3; criterion 2). *Check:* case 2.9; always. *Falsifier:* a reproduction is stated behind a timeout. *Needs:* a timeout by the stepped clock; a late result. *Not observed:* the late result's clause repeats the sealed case of I3 (EX-K8) and fails no wrong build of the ticket, which changes no line of the kernel.

**RC-5. A missing artifact is reported unreproduced, and its near-miss is a repeat** (TR8, TR10, TR4). *Check:* case 2.10; always. *Falsifier:* a reproduction is stated for any `Completed` wait; the repeat runs a replay. *Needs:* a `Completed` wait whose result does not type, which reads "untyped" and so unavailable.

**RC-6. Two tasks of one finding leave one report** (V1; TR4; B2). *Check:* case 2.11; always. *Falsifier:* a task with a `Completed` tool wait skips the exact rule and ends with no stored word. *Not observed:* two workers on one finding inside one run.

**RC-7. A kill behind any commit ends in the unkilled run's records** (TR13; V7, V1, V2; criterion 2). *Check:* case 2.13, the outcome value at each of n sites; always. *Falsifier:* W2's finish lists no pending event; W3 is left out. *Needs:* a kill behind k commits of the worker's handle. *Not observed:* two rows of section 2.11's table, which the sweep cannot place; trace entries, the settled spend and a dead call's hold, which stand outside the comparison; a power loss, a torn write and a failed read. The counts of planned and reached sites guard the harness against a kill that never fires and fail no wrong build of the ticket.

**RC-8. No session runs behind a stored judgment, and one behind a stored wait** (TR9; V6; B19). *Check:* case 2.13, the count of bodies gained at each site; always. *Falsifier:* W3 asks a session in place of the stored bytes. *Not observed:* nothing; the three counts hold under the script rule of section 4.11.

**RC-9. A kill inside the submit leaves the same command under the same id,** and the course parks on the open wait (TR13; B15). *Check:* case 2.13, second leg; always. *Falsifier:* a session is asked beside an open wait of an earlier run. *Needs:* a kill inside a port call, through a wrapper of the sandbox. *Not observed:* an instance that is gone at the restart, behind which the wait is cancelled and the records differ.

### 4.12 U12, the version, the wire case and the pairs (ticket B-PR4)

`eval::replay` states the agent's word for each case, and the paired figure stands beside the scripted baseline (TR16, TR17; B11, B27; the first half of criterion 3, and criterion 4). Files: `crates/tod/tests/p7/version.rs`, `p7/pairs.rs` (new); `crates/tod/tests/eval.rs` (six changed lines, the mounts, the replaced case's rows); `crates/tod/tests/eval_cases_p7/p7-d0.json`, `p7-q0.json`, `p7-r0.json` (new); `crates/tod/tests/acceptance_p7.rs` (the module `paired`). Approach: section 2.13.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 4.3 | `acceptance::p7::paired::act_and_abstain_are_reported_beside_the_scripted_baseline`. Each of the 24 cases is replayed once under the agent's version and once under the rig's scripted baseline; each side's word equals the table's (the agent 12 of 12 pairs, the baseline 6 of 12 with its passes first); the first two lines are built from the computed counts and intervals and equal their literals, the intervals from `interval::suite` at the literal seed 0 over one value a pair in stem order | a pair passes on one side alone; the interval is taken over 24 cases; `TOD_SEED` feeds the interval; equal inputs are one delivery, so the hold case `[B, B]` gets no word | no wait |
| 4.5 | The replaced wire case under `acceptance::p9::child_runs`, `eval_replay_ends_zero_with_a_verdict_line_for_each_judged_case`, as a child run of `eval::replay` under the six settings of section 2.13, which hold the three memory words: over the landed case directory standard error holds the one line `quiet` for `dev-q0` and the summary with `judged=1`; over `tests/eval_cases_p7` it holds `new`, `quiet`, `repeat` in id order and `judged=3`, the same lines under each memory word; status 0, and standard output holds the harness's lines alone | `version()` builds the scripted or the do-nothing version; a text that is no bundle reads `quiet`; the version's word follows the memory word or the presence of a memory file | the child's end |

### 4.13 U13, the measure's bench (ticket B-PR4)

The bench of the cost of an accepted report prints a figure that its run reads (TR18; B12, B28; ruling 9). Files: `crates/tod/src/lib.rs` (`cost_line` and the measure's name enter; the three budget items leave; the unit case of the budget line loses its budget block and keeps its rows on the drain's line; the manifest's helper reads the measure's name); `crates/tod/benches/cost_per_accepted_report.rs`; `crates/tod/tests/p7/cost.rs` (new); `crates/tod/tests/acceptance_p7.rs` (one case in the module `measure`, outside the path `acceptance::p7::`); `crates/tod/tests/mix.rs` (the budget benches' macro, its call and its case leave, and a second case loses the arm over their list). Approach: section 2.14.

| # | Case | Wrong build | Waits |
|---|---|---|---|
| 4.1 | `cost_line`, unit rows of the library, each the whole line: (399,000, 1) gives the figure `0.000399`; (1,000,000, 3) gives `0.000333334`; (1, 3) gives `0.000000001`; (2,000,000,000, 1) gives `2`; a count or a spend of 0 gives none | the quotient rounds down; the float quotient is printed as it stands; a spend of 0 prints `0` | no wait |
| 4.2 | `measure::the_bench_reads_the_settled_spend_over_the_confirmed_reports`, over the reading function: the line equals `cost_line` of two values that the case computes itself, the spend as the count of calls that the pairs' table gives, two a report where the bundle names an artifact and one otherwise (42 for the 24 cases, 6 for the one pair), times the price of one call from the stand-in's two public price constants, the script's body of 100 bytes and the length of one answer, and the count of reports from the pairs' table (24 and 3), for the 24 cases and for one changed-build pair alone; the writer holds that one line and nothing else | the spend is divided by the count of cases; a hold counts as spend; the constant is printed; a second line is printed; the version's script never says `replay`, so the calls count 24 | no wait |

**What B-PR4's cases observe** (its test code is its deliverable; its class is `test`). The version and the wire case hold the first half of criterion 3. The pairs hold criterion 4. The reading function with its case holds ruling 9. Three things are read by a review and the verification's runs alone: the third printed line with its stream and its one write, a failed bench run's two streams, and that the bench file's `main` prints the reading function's line.

**Verification of B-PR4:** the specification's Verification Strategy; the replay test `TOD_CASES=<dir> TOD_MEMORY=<word> cargo test -p tod -- eval::replay --nocapture --exact` for each of the three memory words, with one test thread and with two, over both case directories, with the lines of case 4.5 (the test reads those two variables; the world seed of `version()` is the literal 0, so `TOD_SEED` moves no line of it); the count of cases under `acceptance::p9::` in the package stays 12; the description states the figure before (15.54, a budget) and the figure that its run of the bench printed, beside the 0.000399 computed here, with the sentence of section 2.14 on its meaning, and that a pass of the grader's eval and memory readings follows from any printed word and is no evidence of the agent's quality.

### 4.13.1 The proposed obligations of ticket B-PR4

**The version and the pairs (`VP`, U12)**

**VP-1. The version gives each input a delivery key by its position,** so two inputs of equal bytes are two deliveries (B27, B11; TR16). *Check:* case 4.3, the hold sides of `p01` to `p06`; case 4.5, `p7-r0`; always. *Falsifier:* equal inputs are one delivery, so the hold case `[B, B]` gets no word. *Needs:* two inputs of equal bytes in one case.

**VP-2. The version plays the later inputs first and states the first input's stored word,** or none where the first input is held (B27; TR16). *Check:* case 4.5, both directories; case 4.3, the 24 words; always. *Falsifier:* a text that is no bundle reads `quiet`. *Not observed:* nothing for the order: a version that plays the first input first gives `new` for `p7-r0` and for the hold sides of `p01` to `p09`. One step to idle at a case's end, in place of one behind each input, has no row.

**VP-3. The version fixes its script from the case's pinned payload:** `replay` at a task's first session where the bundle names an artifact, and else `new`, with one fixed result for each job (B27; V11). *Check:* no row reads the script; case 4.3 reads its words and case 4.2 the counts 42 and 6 of its calls, which the case takes from the pairs' table and not from the run; always. *Falsifier:* the version's script never says `replay`, so the calls count 24. *Not observed:* that the script reads no label and no recording, which a review reads; the fixed result's bytes, since no row of B-PR4 reads a payload.

**VP-4. The version reads no memory byte** and states one word a case under the three memory conditions (OQ-B9; B27; ruling 7). *Check:* case 4.5, the same lines under each memory word, over a directory with a memory file and one without; always. *Falsifier:* the version's word follows the memory word or the presence of a memory file. *Not observed:* a memory file that would change a word: a version that reads memory and finds nothing to act on passes.

**VP-5. `eval::replay` prints one line for each case whose first input is a bundle or an empty delivery,** and no line for any other case (TR16; B27, B11; criterion 3, its first half). *Check:* case 4.5, the lines and the summaries over both directories, status 0, and the harness's lines alone on standard output; always. *Falsifier:* `version()` builds the scripted or the do-nothing version. *Not observed:* the second half of criterion 3, which is read at the package's accept.

**VP-6. The twelve pairs: the agent's version 12 of 12, the scripted baseline 6 of 12,** its passes first (TR17; B27, B11; V11; criterion 4). *Check:* case 4.3, the 24 words under each version and the six counts; always. *Falsifier:* a pair passes on one side alone.

**VP-7. Three lines on standard error, the third stating the scope** (B27; TR17; V11). *Check:* case 4.3, the first two lines against their literals; always, at each of the 64 seeds. *Falsifier:* the interval is taken over 24 cases; `TOD_SEED` feeds the interval: red at every other seed where the build prints that seed, and else only at the seeds where the baseline's bootstrap end moves, of which the probe names one. *Not observed:* the third line, the stream, and one write a line, which a review reads. The two interval literals are those of the rig's landed unit case; nothing was run for this catalog.

**The measure (`MB`, U13)**

**MB-1. `cost_line` divides rounding up, with no float,** and gives none where either argument is 0 (B28; TR18). *Check:* case 4.1, each row the whole line; always. *Falsifier:* the quotient rounds down; the float quotient is printed as it stands; a spend of 0 prints `0`. *Not observed:* a build that divides in a float and rounds up to a whole billionth, which passes each row; a review reads that `cost_line` holds no float.

**MB-2. The reading is the triage scope's settled spend over the confirmed reports** (B28, B12; TR18; V11; ruling 9). *Check:* case 4.2, the 24 cases and one changed-build pair alone; always. *Falsifier:* the spend is divided by the count of cases, which the leg of one pair alone fails; a hold counts as spend; the version's script never says `replay`, so the run's calls count 24 against the table's 42. *Not observed:* nothing in the case. The stand-in's two price constants are public and its output length is private, so the case takes the output's length from the answers it received.

**MB-3. The bench prints the one line that its run reads** (B28, B12; TR18). *Check:* case 4.2, the writer holds that one line and nothing else; B-PR4's verification, a run of the bench; always for the writer. *Falsifier:* the constant is printed; a second line is printed. *Not observed:* the bench file's `main` and a failed run's two streams, since no case runs that `main` as a child from B-PR4 on.

### 4.14 Rules for every case

- **Waits.** A case waits on an event and on no sleep. "No wait" is a call and its return. "Passes" is the drive, which steps the worker's pass under a pass bound with no sleep. A clock is the store's, stepped by the case. "A frame; a pipe's end" is a guarded read in T2's rig of the loop. No case asserts a wall-clock bound; the guard of the judged cases' world fails a hung case and asserts no time.
- **Exact expectations.** Every case runs over the model stand-in, the in-memory sandbox and a scripted session. No case calls a live model, and none passes by a rate over trials.
- **Seeds.** The judged cases read `TOD_SEED` and draw as section 2.12 says. A case never asserts a minted id's value: it asserts ids by derivation and rows by what they name.
- **Kills.** A kill is a crash at a commit boundary of the record store, the repository's landed store-handle kill, and each kill scenario names the records it compares with the unkilled run's (section 2.11).
- **Wrong builds.** Each case names the wrong builds that turn it red. A case, a clause or a count that no wrong build fails alone is not written (section 5.4).
- **The probe.** Beside each lane a reader that built none of the ticket plants the wrong builds of the ticket's tables and reports the case each turns red. A wrong build that turns no case red is a defect of the ticket. It also runs the `acceptance::p7::` cases at seeds past 63.
- **Frames.** A judged case writes each frame through T1's codec and never by a literal kind byte. Where a hosting's streams are pipes, a script writes at most one page ahead of its reader, as #509's rule for its cases has it.
- **Output.** A judged case writes nothing to standard output or standard error; the three lines of case 4.3 and the bench's one line are the cases' own subject.

## 5. Maps and what the catalog leaves open

### 5.1 Each requirement, invariant, decision and criterion with its records and cases

`EX` records are implemented claims of section 3; the others are proposed obligations of section 4. A cataloged property is a claim that its check must still establish. A row names the records whose check is the rule's first evidence; a record names every rule it serves.

| Rule | Records | Cases |
|---|---|---|
| TR1 | FD-1 to FD-4; EX-C2, EX-D4, EX-D5 | 3.1, 3.2 |
| TR2 | EN-1 to EN-5; EX-B1, EX-B2, EX-C1 | 3.3 |
| TR3 | RT-1 to RT-4; EX-K9b, EX-C7, EX-B15 | 3.5, 3.6 |
| TR4 | CO-1, CO-6, RP-3, RC-5, RC-6; EX-K2 | 1.5, 1.10, 2.11; "no replay" by the second leg of 2.10 |
| TR5 | JD-4, CO-2, CO-10, RP-2 to RP-4; EX-K6b | 1.4, 1.5, 1.6, 1.9 to 1.11 |
| TR6 | CO-4 to CO-7, RP-3, RP-4 | 1.5, 1.10, 1.11; that `repeat` comes from the exact rule alone has no refused-act row in B-PR1 beyond #509's row for an unknown act |
| TR7 | JD-1 to JD-3, CO-9, RY-4 | 1.3, 1.6, 2.3 |
| TR8 | JD-5, JD-6, RP-2, RY-3, RY-5, RC-2, CA-10 | 1.4, 1.9, 2.2, 2.3, 2.7 |
| TR9 | RP-1, RP-2, RC-8 | 1.8, 1.9, 2.13 |
| TR10 | RY-1, RC-1, CA-8, CA-9, CA-10; EX-K5a | 2.1, 2.5, 2.7; "at most one tool call" is held by the unit rows of case 2.5 alone |
| TR11 | CA-1; EX-K11a | 2.5, 2.13 |
| TR13 | RC-7, RC-9, CA-2, CA-3; EX-K3a, EX-K3b, EX-K7b, EX-K7c, EX-K10a, EX-K13 | 2.5, 2.13 |
| TR14 | IN-1 to IN-3, HR-1 to HR-3; EX-K12 | 1.7, 2.4 |
| TR15 | CA-11; EX-K11b | 2.5, 2.6; that a repeated `Busy` is counted has no row |
| TR16 | VP-1, VP-2, VP-5; EX-E1, EX-E4, EX-E6, EX-E7 | 4.5 |
| TR17 | VP-6, VP-7; EX-E2, EX-E3 | 4.3 |
| TR18 | MB-1 to MB-3; EX-B4 to EX-B7, EX-C5, EX-D2, EX-D3 | 4.1, 4.2; that the bench file's `main` prints is read at the verification's run |
| TR19 | RP-6; EX-B8 to EX-B14 | no row of a unit table: the 64 seeds, the security search and the landed scans; 4.5 compares the child's standard error whole; "no log line" and "invented public text" are read by a review |
| V1 | FD-1, RT-1, CO-1, CO-6, RP-3, RP-5, RC-6; EX-K4, EX-K3b | 1.10, 1.12, 2.11, 2.13; no case constructs a second worker, so "any count of workers" rests on EX-K3b, EX-K4 and the sealed cases of I2 |
| V2 | JD-4, CO-2, CO-3, CO-10, RP-2 to RP-4; EX-K6b | 1.5, 1.9 to 1.11 |
| V3 | JD-1, CO-9 | 1.3, 1.6 |
| V4 | JD-2, JD-6, CO-8, RY-1, RY-2, RY-4 | 1.4, 1.6, 2.1, 2.3, 2.7 |
| V5 | RC-1, CA-8, CA-9; EX-K5a, EX-K5b | 2.5, 2.7 |
| V6 | CA-1, RC-8, RP-1; EX-K11a | 1.8, 2.5, 2.13 |
| V7 | CO-4, CA-6, RC-7 | 1.5, 2.5, 2.13 |
| V8 | RT-4, EN-1; EX-K9b | 3.6 |
| V9 | IN-1 to IN-3, HR-1 to HR-3, JD-5 | 1.7, 2.4 |
| V10 | EN-3, JD-3, IN-2, HR-1, HR-2, RY-2, CA-11 | 1.3, 1.7, 2.1, 2.4, 2.6, 3.3; the bound on the result line and the two stated as unbounded are read by a review |
| V11 | VP-3, VP-6, VP-7, MB-2 | 4.2, 4.3, 4.5; the third printed line, and that a case's label is the case's own, are read by a review |
| B1, B30, B14 | FD-1 to FD-4, RT-1; EX-C1, EX-C2, EX-D4 to EX-D6 | 3.1, 3.2, 3.5 |
| B5, B25 | EN-1 to EN-5 | 3.3 |
| B26 | RT-1 to RT-4; EX-B1, EX-B2, EX-B15 | 3.5, 3.6 |
| B2, B4 | CO-1, CO-5 to CO-7, RP-3, RP-4 | 1.5, 1.10, 1.11 |
| B3, B21 | JD-4 to JD-6, RY-5; EX-K4 | 1.4, 2.3 |
| B7 | JD-5, RY-3, RY-5, CA-10, RC-2 | 1.4, 2.2, 2.3, 2.5, 2.7 |
| B20 | JD-1 to JD-3, RY-4 | 1.3, 2.3 |
| B13 | CO-8, CO-10, CO-11, RP-1 | 1.6, 1.8 |
| B15, B16 | CA-5 to CA-9, RC-3; EX-K5b, EX-K6a, EX-K7a, EX-K7b | 2.5, 2.8, 2.9 |
| B17 | CO-4, CA-2, CA-6 | 1.5, 2.5 |
| B19 | CO-2, CO-3, CA-2 to CA-4, RC-7, RC-8; EX-K3a, EX-K3b, EX-K7c | 1.5, 2.5, 2.13 |
| B22 | IN-1 to IN-3, HR-1 to HR-3; EX-K12, EX-C4 | 1.7, 2.4 |
| B23 | CA-11; EX-K11b | 2.5, 2.6 |
| B29 | RY-1 to RY-3; EX-C4 | 2.1, 2.2 |
| B24 | RP-6; EX-C6, EX-B12, EX-B17, EX-D9 | every judged case |
| B11, B27 | VP-1 to VP-7; EX-E1 to EX-E9 | 4.3, 4.5 |
| B12, B28 | MB-1 to MB-3; EX-B4 to EX-B7, EX-B9, EX-D2, EX-D3 | 4.1, 4.2 |
| C1 | RP-2 to RP-5, JD-5; EX-K9a, EX-B3 for the second delivery | 1.4, 1.9 to 1.12 |
| C2 | RC-1 to RC-9, CA-1 to CA-10; EX-K5a, EX-K8 | 2.5, 2.7 to 2.11, 2.13 |
| C3, first half | VP-1 to VP-5 | 4.5 |
| C4 | VP-6, VP-7 | 4.3 |
| C5, first half | RP-6 | every case under `acceptance::p7::` at the 64 seeds |
| The route's criterion | RT-1 to RT-4 | 3.5, 3.6 |

**The repository's invariants and the sealed cases that hold them** (EX-C8). No ticket changes the sealed file.

| Invariant | What this increment rests on | Sealed cases |
|---|---|---|
| I1 | arrivals enter through the landed intake; the finish marks its events in one commit | `invariant::i1::cursor_after_durable_intake`, `invariant::i1::handled_mark_shares_transaction` |
| I2 | one logical action keeps one operation id: the ground of V1 and of the two kinds | `invariant::i2::kill_around_accept_never_duplicates`, `invariant::i2::distinct_actions_keep_distinct_ids` |
| I3 | the first settlement wins: the replay's wait | `invariant::i3::first_settlement_wins`, `invariant::i3::early_completion_matched_at_registration`, `invariant::i3::takeover_settles_same_wait_once` |
| I4 | authority is computed at each access: the report's publish and the exact rule's read | `invariant::i4::denied_publish_never_reaches_destination`, `invariant::i4::direct_access_checked_at_read` |
| I6 | one holder of a lease, fenced: the takeover in the kill sweep | `invariant::i6::two_workers_kill_one_other_finishes`, `invariant::i6::stale_fence_refused`, `invariant::i6::expiry_judged_by_store_clock` |

### 5.2 Each fault or state with the records that need it

| Fault or state | Records | The case that constructs it |
|---|---|---|
| The seed whose eight bytes are `b` | FD-3 | 3.2 |
| A drawn order of ten arrivals over two sources; a source that no worker lists | RT-4; EX-K9b | 3.6 |
| An empty delivery: zero bytes; a `null` body | EN-5, RT-2, RT-3, CO-5, RP-4 | 3.3, 3.5, 3.6; 1.5 as inputs; 1.11 through `route` |
| A body the door refuses | RT-3; EX-B2 | 3.5 runs three of the door's 23 refused rows |
| A held report: `Confirmed` under another task | CO-6, RP-3, RP-5, RC-6 | 1.5 as a reply value; 1.10, 1.12 and 2.11 by a first delivery run to its end |
| A report that is not `Confirmed` under another task; a judgment `Unknown` | CO-7, CO-10 | 1.5 and 1.6 as reply values; no case over stored rows |
| An own `Confirmed` row with the event still pending | CO-2 | 1.5 as a context value; 2.13 over stored rows |
| An own row `Failed`, `Unknown`, `Intended` or `Dispatched`; an operation outside the two ids | CO-3, CA-2 to CA-4; EX-K3b, EX-K6b, EX-K7c | 1.5 and 2.5 as context values; 2.13 for `Intended` over stored rows |
| Two pending events; none; one that the inputs did not type | CO-4, IN-1 | 1.5 as context values; 1.7 as stored rows |
| An event whose subject is not its payload's finding | IN-1 | 1.7, a stored row |
| A pending event that names another task, and one of another compartment; an `Intended` row at the report's id under another task, and one of another compartment; a blob one byte past its bound | IN-2, HR-1; EX-K12 | 1.7, 2.4, planted rows |
| An `Intended` own row with its blob | HR-1 | 2.4, stored rows |
| A build outside the grammar | RY-2, CA-5 | 2.1 and 2.5 as values; no judged case draws one |
| A read of the store at the submit | RC-1 | 2.7, through a wrapper of the sandbox |
| A refused document; a refused call | CO-9 | 1.6 as events |
| A control character below U+0020 as a JSON escape and as a raw byte | JD-3 | 1.3, as input values |
| A completion taken in ahead of the park | CA-8, RC-3; EX-K6a, EX-K7a | 2.8: the result pushed and the clock stepped 1,000 ms behind the pass of `RunTool` |
| A timeout by the stepped clock; a late result | CA-7, RC-4; EX-K8 | 2.9 |
| A result that does not type | RC-5, CA-6 | 2.10 |
| Two `Handled` events with one correlation id; an event of another task or of another compartment as the only event at the wait's id | HR-2; EX-K8 | 2.4: rows built by the case |
| A wait settled between the read and the context | CA-6 | 2.5: inputs that hold nothing beside a `Completed` wait |
| A `Cancelled` wait; two waits | CA-7 | 2.5: context values alone |
| A session that writes `replay` under a stored wait | CA-9 | 2.5 alone |
| A parked task and a second task of the same finding | RC-6 | 2.11 |
| 33 call frames | CA-11 | 2.6, in T2's rig |
| A kill behind k commits of the worker's handle | CA-1, CA-2, RC-7, RC-8; EX-K13, EX-K10a | 2.13 |
| A kill inside the submit | RC-9; EX-K5a, EX-K7b | 2.13, second leg, through a wrapper of the sandbox |
| A kill between the mark and the send | CA-3; EX-K3b | none of the increment; the landed `acceptance::p4::dispatched_absent_write_sent_again_once` |
| Two inputs of equal bytes in one case; a directory with a memory file and one without | VP-1, VP-4 | 4.3, 4.5 |
| A `TOD_SEED` other than 0 | VP-7, RP-6 | every judged case at the 64 seeds |
| Eight grants with no step; a scope with no grant of the destination; an instance gone or at its limit | EX-K10b, EX-K3a, EX-K5b, EX-K7b | none of the increment; the landed cases those records name |

**Relationships between records.** One mechanism, the report's id with the task left out, carries FD-1, RT-1, CO-1, CO-6, RP-3, RP-5 and RC-6 over EX-K4. V2's chain is JD-4, then CO-2, CO-3 and CO-10, then RP-2 to RP-4, over EX-K6b. The typed exit runs from the line to the payload through RY-3, HR-2, CA-6, CA-10, RC-2 and RC-5. The park is shared by CA-1, CA-8 and RC-9 over EX-K6a. The own rows behind a kill are shared by CA-2, CA-3, RC-7 and RC-8, and RC-8 alone observes that no session runs behind a stored intent. CA-7, CA-9 and RC-4 share "one tool call a task", which the unit rows of case 2.5 alone decide. VP-1 to VP-3 are one function that plays a case, read by VP-5, VP-6 and MB-2. EX-K11a is not reached in the increment: W1 parks before any session.

### 5.4 Cases not written, and rules no case reads

Each is a scenario that a landed case already observes, or that no wrong build of this increment fails alone. Kernel files stand under the kernel crate's `tests/` directory; "sealed" is the core's sealed file of invariant cases.

| # | Case | What observes its obligation | Given up |
|---|---|---|---|
| 1 | A second delivery of the same key: ahead of the claim, in the run and behind the finish | landed `a_duplicate_arrival_stores_no_event_and_puts_no_blob` of the kernel's verbs cases and the door's landed case that two bodies under one id and a third post after `Handled` leave one event and one task; case 3.5 holds the route's key | nothing of this increment's code: intake drops a repeat inside one source, and the route picks the source from the body, so equal bytes reach one source |
| 2 | The port's suite and every landed case of the port pass unchanged | the landed in-memory row of the port's conformance; the diff's check in B-PR3's verification | nothing |
| 3 | A kill behind the report's intent, its mark and its outcome, in B-PR1 | case 2.13 sweeps them in B-PR2; sealed `invariant::i2::kill_around_accept_never_duplicates` | B-PR1 lands with no whole-path kill case; its course exits on an unconfirmed own row until B-PR2 |
| 4 | The report's request under an empty publish set | sealed `invariant::i4::denied_publish_never_reaches_destination`; the catch-all row of case 1.6, a judgment that is not `Confirmed` | the triage task's state behind a denied report |
| 5 | A refused document and a held body as whole-path cases | cases 1.5 (W8) and 1.6; #509's case of a session with no result | the run's end cause read through the worker |
| 6 | Another task's wait or job is refused | the landed case that a job of another task is refused, and the relay's `WrongTask` for another task's wait | nothing |
| 7 | The wait `NotDue` one millisecond early; a late arrival behind a timeout as a case of its own | landed `acceptance::p3::due_wait_times_out_once`; sealed `invariant::i3::first_settlement_wins`; the late result's leg of case 2.9 | nothing |
| 8 | A second job behind a `TimedOut` wait | no case: B15 refuses a further replay, which cases 2.5 and 2.9 hold | a second job |
| 9 | A cancel while parked | a cancel of the task: landed `acceptance::p3::cancel_reaches_task_tree`, and the course is not woken. A wait that the kernel cancels: landed `acceptance::p5::stored_call_with_no_live_instance_of_its_limit_is_cancelled`; the standing reads it as no replay, by a unit row of case 2.5 | the report behind a cancelled wait over stored rows |
| 10 | `exited 0`, `timed out` and `lost` as whole-path legs | case 2.2; the `exited 0` leg of case 2.7 | three sessions |
| 11 | A provider call beside an open wait reads `Quiet` | landed `acceptance::p5::wait_budget_reads_and_plans_only`, for a call beside a wait that the same run stored; its second leg shows a later run's call beside an earlier run's open wait answered, so row W1 is what keeps a session away from that wait, in cases 2.5 and 2.13; #242's rows | nothing |
| 12 | The kill between the tool call's commit and its submit with one `TimedOut` wait more | landed `acceptance::p5::fresh_session_finishes_after_a_worker_kill`, `acceptance::p5::waking_pass_submits_a_stored_tool_call_whose_job_is_gone` and `acceptance::p5::stored_call_with_no_live_instance_of_its_limit_is_cancelled`; the second leg of case 2.13 | the cancelled form seen through the course |
| 13 | The job submitted ahead of its wait | landed `acceptance::p5::tool_call_stops_leave_a_readable_record` | nothing |
| 14 | A cap refusal with its alert; a stop class; a refused provider call as a whole-path case | #509's rows of the loop for six refusing replies and a second `Busy`, each of which ends the child with no step, with one arm for the other classes; case 1.6 for the course's `Exit`; landed `acceptance::p5::a_refusal_at_the_cap_alerts_once_a_scope_version`; #242's rows | the triage task's records behind a refused call |
| 15 | Another task's `Dispatched` or `Intended` report, end to end; two tasks whose requests interleave | case 1.5 for the reply to W9; case 2.11 for two tasks in turn; landed `acceptance::p4::operation_id_holds_at_every_commit` | two workers on one finding inside one run |
| 16 | An unknown feed word and `dst-notes` as whole-path cases; the seven feed words and each of the door's refused bodies through the route | case 3.3 for the feed word compared whole; case 3.6 for the seven feeds; the door's landed case on the three members it reads. The door does not call the route in this increment, so their equality row by row is the wiring ticket's | a second reading of the feed rule |
| 17 | A case that crosses the real processes with the triage course | section 2.12; T2's wired cases cross them with `Plain` | the course's requests framed on a child's real pipe |
| 18 | Two kills in one run; a kill of the session's thread alone | landed `acceptance::p3::fresh_worker_finishes_from_the_record`; #509's kill cases | those cuts with the triage course |
| 19 | The agent's version under a memory that changes its word; the words at two world seeds and in reverse order of replay | case 4.5 under the three memory words; ruling 7's reading of a recorded case | a version that reads memory; a second reading of test support |
| 20 | A scope with a second destination refuses a launch | no production code of this increment makes a scope; the wiring ticket does | the check at the launch |
| 21 | A do-nothing arm and an ignore-known arm, printed or asserted as counts; an in-process replay of the three case files under `acceptance::p7::` | the rig's landed cases hold its rule on a pair for both control versions; case 4.5 runs the files through the wire | a second observation of criterion 3 |
| 22 | A known failure at another seed judged a repeat by the session; the held findings' caps; the test of two tasks | not of this increment (section 2.18, first row) | the repeat that a session judges |
| 23 | A refused call that parks behind a stored wait; the wait's id and deadline | not of this increment (section 2.18, second row) | the stored wait behind a refusal |
| 24 | The port's suite over an adapter of stored events; a lost payload; a read that commits nothing through the trait; the accessors | not of this increment (section 2.18, third row). Case 1.7 holds read (a)'s bound, compartment and no commit | an implementation of the port over stored events |
| 25 | The session's files, byte for byte, and the standing as a session reads it | not of this increment (section 2.18, fourth row). Cases 1.7 and 2.4 hold that the session directory holds the prompt alone | the files a placed program reads |
| 26 | A `Busy` answered by the same request once, at a read, a judgment, a finish and a park | not of this increment (section 2.18, fifth row). #509's rows hold the loop's own repeat of a call and `Plain`'s repeat of its finishing step | a run that meets `Busy` ends with no step |
| 27 | A frame of the finding's digest written by hand and hashed | the two literals of case 3.1 hold the framing | a second reading of the framing |
| 28 | The settled spend of the scope behind a report, in B-PR1 | the stand-in's log of posted bodies in case 1.9; case 4.2 reads the spend in B-PR4 | nothing |

**A row that a ticket may cut.** Case 2.9's clause on a late result observes a rule that the sealed cases of I3 hold, and no wrong build of the ticket fails it, so the ticket stage may cut it. A row of section 4 that a ticket does not write is named in that ticket's own list of cases not written, with the row that observes its obligation.

**Rules that no case reads, which a review reads.** Each is stated in the section named and is checked by a reading of the diff:

- `finding`'s signature takes neither the key nor the artifacts, and its doc comment states the derivation byte by byte (section 2.2).
- The course repeats no request: a `Busy` at a read, a judgment, a tool call or a step ends the run (section 2.7).
- The course builds every request from the settings, the wake context and the typed bundle, beyond the rows of cases 1.6 and 2.1 (section 2.7).
- The 16-byte read of the result line, and that the raw line reaches no payload beyond the row of case 2.3 (sections 2.9, 2.10).
- The goal file's content rule (section 2.9).
- No source file under `crates/tod/src` calls the triage launch, and the launch is the one caller of `session::launch` there: B-PR1's verification names the search (section 2.20).
- The rules of the judged cases' world: no helper thread, nothing written to either stream, a guard that asserts no time, one file for all code that depends on T2's form (section 2.12).
- The version's script reads no label and no recording, and steps to idle behind each input (section 2.13).
- The third printed line, its stream and its one write; the bench file's `main`; a failed bench run's two streams (sections 2.13, 2.14).
- `cost_line` holds no float (section 2.14).
- The three host reads call one check of task and compartment, and no read opens a blob ahead of it (section 2.9).
- Each decision file quotes whole the landed and the published sentences it ends (sections 2.17, 2.20).

### 5.5 The fresh evaluation of the merged catalog

A reader that took no part in the discovery read the merged catalog against the code at `182d2dbd` and built or ran nothing.

**The result.** The catalog holds 65 implemented claims and 77 proposed obligations. Of the 77, 76 are checked by rows of a case table, one (RP-6) by the repository's gates alone and none by a review alone. Each requirement TR1 to TR19 (TR12 is unused), each invariant V1 to V11 and each criterion C1 to C5, in the half this increment claims, has at least one record with a case; TR19 has its record through the family's seed runs and the landed scans and no row of its own. RP-1 and the count of CA-11 have their rows in the loop's rig behind the feature `runner-child` alone. CO-3, CO-4, CO-7, CO-9, CO-10, CA-3, CA-4 and CA-9 are decided by unit rows alone in the arm that a fault, a refusal or a second task would reach. FD-1, FD-2, IN-3, RP-6, VP-3 and VP-7 each leave one clause to a review. The one fault that a whole-path case injects is a crash of the worker at a commit of its store handle, with one leg inside the sandbox's submit; a timeout and an early completion are built with the stepped clock. Of the 65 implemented claims, 38 were read against the function and the case they name: each states what the code does, and one clause of EX-K3b has no landed check.

**What a reader of the catalog should know.**

- **Whole-path checks reach one fault class.** A lost response, a refused send, an `Unknown` outcome, a `Dispatched` row with no write, another task's unsettled report, a cancelled wait and a refused provider call reach the course as values that a unit row builds. A difference between what the kernel really lists or replies and the value a row builds would be seen by no case of this increment.
- **One order and one count are checked only behind a feature:** that the session ends ahead of the judgment (RP-1) and that a session is cut at 32 calls (CA-11). A default build, the family that the package's accept runs and B-PR1's mutation stage do not run them.
- **No judged case shows a session that asks for a replay it may not have.** "One tool call a task" is decided by the unit rows of case 2.5 alone.
- **B-PR4's figures show that the path stores and prints its own rule's word.** The agent's 12 of 12 follows from the version's own script, and its interval is the same at every seed. The one number that does not follow from a word is the count of provider calls, which case 4.2 takes from the pairs' table.

**What the evaluation changed in this text.** Sixteen findings, each applied as a sentence, a row made exact or a falsifier corrected:

- Case 2.11: task B's script says `new` at once, since the script rule of section 4.11 would else park B and reverse the row's outcome.
- Case 4.2 takes its count of calls from the pairs' table (42 and 6) and not from the run, so that a script that never says `replay` turns the row red.
- A cancel: a cancel of the task wakes no course, and a wait that the kernel cancels reads as no replay by a unit row (the body's criterion C2; sections 1.3 and 5.4, row 9).
- EX-K3b names the relay's function and says that no landed case sends a request over a row that another task holds.
- The falsifiers of VP-4, VP-7, CA-3, MB-1 and JD-1 are builds that their rows fail; RY-3 and MB-1 name what no row observes.
- Case 2.1 gains the build `a/b`, which tells a check that admits a set of bytes from one that refuses a list; case 1.3 names the three documents that fix the order of the refusals; case 3.3's invented envelope holds a seed that a float moves.
- Section 4.11 names three clauses that observe a landed rule and that no wrong build of this increment fails.
- Sections 5.1 and 5.2 gained the clauses that no row decides and four states; four implemented claims (EX-K6b, EX-K7a, EX-K11a, EX-K13) are worded as the code has them.

**The skills applied to the specification,** each available, each run as a fresh read-only pass with one question:

- `/software-design:state-machine-and-protocol-design`, on the course's tables. It gave read (d)'s three values and the pairs of wake rows whose order decides a move (sections 2.7, 2.9).
- `/systems-design:idempotency-and-unknown-outcomes`, on one report a finding across tasks, kills and requests sent again. It gave the rules of the finding as a stored identity and the reading that V1 holds under any count of workers while V2 needs one worker a store (sections 2.2, 2.7).
- `/systems-design:llms-and-agents-as-system-components`, on what a session's document, a bundle's text and a job's result can steer. It gave the condition on a session's words to the host and the data rules for a sender's and a session's text (sections 2.5, 2.6).
- `/testing:property-discovery-and-catalog`: two passes on implemented behavior (section 3), and its step 8 as the fresh evaluation above.
- `/software-design:invariant-driven-domain-modeling`: two passes on proposed behavior (sections 4.3.1, 4.7.2, 4.11.1, 4.13.1).
- One further fresh reader gathered the sentences of #509, #239, #241 and #242 that the increment rests on (sections 3.6, 2.20).
