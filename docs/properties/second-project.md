# The second project on one configured service: widened texts, the deployment's lines, stated limits and the property catalog

This file is the companion of the specification "the second project on one configured service" of this repository's tracker. That specification is an addition to the specification of the triage agent's deployment (#533), whose own companion is `docs/properties/triage-agent-deployment.md` at commit `6619c4b349060d1135be9d1c14e6a611c45ed811`; "the companion of #533" and "section 2.n of #533" name that file and its sections. The specification's ids are used as it defines them: `SU1` to `SU4` the milestones, `SV` an invariant, `SD` a decision, `SL` a stated limit, `SH` a host-run line, `OQ-S` an open question, `C1` to `C7` the source's criteria.

It is a dated document, no code and no test, and no check reads it. Nothing of the increment is built. It holds:

1. the landed and published texts that the increment widens, each quoted whole with its place;
2. the deployment's host-run lines, what the repository's side assumes of the deployment, and the stated limits, each with the read that shows it; the measure tests' wiring (2.4), where the source is read otherwise than its words (2.5) and the decisions in full (2.6);
3. the implemented claims (`EX-R`, `EX-G`, `EX-J`): what the code holds at the heads read, on the surfaces the increment touches;
4. the proposed obligations (`PO`): design statements for the new behavior, each with its check and a falsifier or a legal witness;
5. the maps between rules, records, faults and cases, the fresh evaluation of the catalog, and the skills applied.

**The heads read (28 December 2026).** `main/` is the default branch at `d77b4455597af85e4ff87f7247573e8d92975ca6`. `b550/`, `b551/` and `b552/` are the draft branches of #550 (the configured service) at `b3c4dfd91c179bf47a7f72a499757c72c436ee26`, of #551 (the launch of a triage session) at `bb6737362fe492776ba5dd2d4da9a2614e9028bd` and of #552 (the loop beside a held run) at `b0c74fda035174c2a92550011dddeee4c1457b3d`. An evidence place reads `<head>/<path>:<line>` with the function's name. **Since the read,** #550 landed as read: the default branch stands at `1336a6f62aa1c1b554d34fc87e8872548b4f318a`, the merge of `b3c4dfd9`, whose files of the package `tod`, of the listener, of the core and of the kernel equal the ones cited as `b550/` and `main/`. The default branch then moved to `c68eefe9b67ebebdadc18e64900be0d258d0dc05`, a merge that changes one file named here, `crates/tod/tests/serve.rs`, where the closed list of the environment's names keeps its place and its 17 rows; that commit is the parent of this file's commit. #551 and #552 moved to `bb3fda835f29ec17c0e14ca4a086cd730d80244b` and `7fd532d21a2a8a422a0996c72e440a8fb24e1d43`; the files that hold the forms named here were compared at the new heads and no named form changed, though a line number of `b551/` or `b552/` can stand a few lines off. The two drafts are unlanded ground: a claim about one can move before it lands, and a ticket that builds on it reads the landed form first.

**The evidence scope** is the one the increment's brief records, reused: the increment's plan and brief with their source, the build plan's fourth and fifth milestones, the campaign's contract and measures, the decision panel's ruling on those milestones, #533 with its companion, #550 to #553 with their decision files, the security policy and this repository. The plan, the brief, the contract, the judge and the policy are working references outside the repository; what a builder needs of them stands in the specification and here. `KTD1` to `KTD9`, `R1` to `R7`, `U1` to `U4` and `S1` to `S6` are ids of the increment's plan, kept in the records so that a ruling can be followed; "the approval's points" are the seven points with which that plan was approved. None is an issue number.

**How the records were made.** Three passes of property discovery read the existing behavior, one a surface, and one design pass modelled the new behavior; each ran as a fresh read-only reader and cited each fact at its place. Two further readers gave the rules on stored forms and on delivery identity. A reader that saw none of this writing then evaluated the merged catalog (section 5.4). No test was run and no wrong build tried: every existing check is unaudited.

## 1. The texts that the increment widens, each quoted whole

A quotation keeps its source's bytes, except that a line break inside a paragraph is written as one space. Each ticket's decision file quotes the sentences it widens; landed and published texts keep their bytes.

### 1.1 Sections 2.11 to 2.13 of #533

| # | Place | The sentence | What the increment does to it |
|---|---|---|---|
| Q1 | section 2.11, second paragraph | "Its member `sources` lists `triage` and `intake` on a configured service and `intake` alone on the other, in the file's landed form, so no member and no line is added." | On a root with projects one member, `projects`, is added (SD11). The sentence holds on every other root |
| Q2 | section 2.11, "The door calls the route" | "On a configured service the handler hands each body to `route` of #521 and appends the routed arrival under the route's source." | On a root with projects the route still types the body; the admitted path names a bundle's source and a held key's label (SD6) |
| Q3 | section 2.11, "The registration's check" | "**The registration's check** of a configured start admits exactly two cursors, `intake` and `triage`; an `intake` scope with an empty publish set; and a triage scope whose publish set is exactly the private sink's id, whose read set is its own compartment and whose cap equals the configured cap." | It also admits up to 8 project cursors, each with the one project scope that it names (SD3) |
| Q4 | section 2.11, "The health document" | "The loop raises alerts for `triage` alone: the held source's pending events stand by design, and its figures are no alarm. Where a sent bundle went is read from the two `accepted` figures; the figure of `triage` counts each appended job result as well." | Alerts are raised for each project's source too; on a root with projects a sent bundle is read from its project's entry, and the `accepted` of `triage` counts what `triage` took ahead of the first gain and each job result since (SD7, SD11) |
| Q5 | section 2.11, the table of the two sources | two rows: the row whose three cells read "What the door appends under it", "a `dst` envelope that types as a bundle (with its finding as the one subject) or as an empty delivery; a job's result (section 2.5)" and "every other body the door accepts", and the row whose three cells read "Who lists it", "the service's one worker" and "no worker" | For the first row: on a root with projects a bundle or an empty delivery is appended under its project's source, and `triage` keeps the job's result (SD6). For the second: that worker also lists each project's source (SD7) |
| Q6 | section 2.12, first paragraph | "Each name read is a row of the landed closed list of the binary's environment reads." | The list gains `TOD_PROJECTS` (SD2), and the landed case that holds the list gains its row |
| Q7 | section 2.12, "What one pass holds" | "The sum, 55,000 ms, stands 5,000 ms under the source's stale bound of 60,000 ms, which is left for the pass's own commits and appends." | The take-ins of the projects' sources stand inside those 5,000 ms (SD9) |
| Q8 | section 2.13, "The inputs for the peer" | "The launch writes them as one file under `inputs/`, mode 0600, in the package's own serialized form (private to one build, no version), at most the sum of the typed bundle's bounds and of #517's bounds for reads (c) and (d), 164,368 bytes." | The file also carries the root's projects, and its bound grows by that table's greatest length (SD10). The table is a fourth part of that one file, and the constructor of the course keeps its signature. The draft decision file of #551, `docs/decisions/551-the-launch-hook-the-error-stream-s-setting-and-the-triage-ar.md` at `bb673736`, holds the same figure in one sentence, which SU3's decision file quotes too: "`Snapshot::read` reads the file once, ahead of the loop, and at most `INPUTS_MAX`, 164,368 bytes." |

Section 2.13 keeps every other sentence. A project's task is launched as any task, and SU2 adds the launch's check: at the handover the launch reads the task's scope row once and refuses unless its publish set is exactly the private sink's id and its read set is exactly the task's own compartment (SD8).

### 1.2 The three places that the added path widens

- **Q9, section 2.16 of #533, the first table:** "| Tod's listener, its four endpoints and the managed front | `listener-private`, `gate-fail-closed`, `anonymous-refused`: unchanged by this increment | the deployment's exposure check, as #223 reads it; DH-1 |". The three rules stay. The endpoints are the three landed pairs of operator, health and reports and one intake path a project, and the exposure check reads each (SH-3).
- **Q10, the landed decision file `docs/decisions/217-the-seam-between-the-listener-and-the-package-tod.md`, its first sentence:** "The listener's crate knows the four actions and no endpoint's behaviour; the endpoints' code stands in `tod`." The crate also knows one action for a project's intake path, which carries the place of the admitted path in the table. A second sentence of that file is touched: "A handler is called with the gate's `Admission`, which shows the action and the declared length, and with a reader of the body that yields at most that length, under the body's deadline: a body that ends short of the length reads `UnexpectedEof`, and a passed deadline reads `TimedOut` or `WouldBlock`, after which the connection closes with no HTTP byte whatever the handler answers." The admission keeps its three members; for a project's intake path the action that it shows is that one action, which carries the place of the admitted path.
- **Q11, the landed decision file `docs/decisions/219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`.** Its four endpoints are `POST /v1/intake`, `POST /v1/operator`, `GET /v1/health` and `GET /v1/reports`. The last three keep every sentence; their bullets are named here and not quoted. Of the first, three sentences are widened:
  - "- `POST /v1/intake` takes one event in the sender's form `{"v":1,"feed","port","source","id","at","body"}`." Each project's path takes the same form, with the same three members read.
  - "The key is one namespace across every feed of the source, and no fingerprint is kept, so the sender's `id` must cover every byte that matters to it." The key is one namespace across every feed of one project's source, and a held body's key one namespace across every feed of one project under `intake` (SD6).
  - "Every other outcome (503, 403, an answer of the front's own, a timeout, a closed connection) leaves the event with the sender, which sends it again under the same `id` to the same deployment." The sender sends it again to the same path of the same deployment.

### 1.3 Further landed and draft texts

- **Q12, the landed decision file `docs/decisions/570-the-source-of-the-health-document-states-the-bound-on-pendin.md`, under "Nulls":** "`pending_after_ms` is null where the cursor of `intake` or its scope does not read as a root scope: a read that fails, an absent row, a row of another kind, or a scope that `setup::intake_root` does not take, such as one with a parent." A project's entry is read through a scope whose parent is the triage root, and such an entry's `state` reads other than `unreadable` on a sound root (SD11).
- **Q13, the decision file of #550 (a draft at the read, landed since with these bytes), `docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md` at `b3c4dfd9`,** three sentences: "A later configured start writes no row of the registration." A later configured start whose configuration names a project that the root lacks writes that project's two rows (SD4). "`registered_in` admits two sets of source cursors: `intake` alone, and `intake` with `triage`." It also admits `intake`, `triage` and one cursor for each stored project (SD3). "A key is unique inside its source, and a held event gets no task." This holds as it stands, and SD6 rests on it. #550 landed with these sentences, so SU1's decision file quotes the first two. The first is the ruled sentence that OQ-S1 puts to the decision panel as specified.
- **Q14, the texts that rule out a comparison of the admitted principal with a configured value** (SD5). The landed decision file `docs/decisions/218-the-host-holds-no-table-of-roles.md`: "IAM at the front is the one place of truth for who may do an action (D6 of issue #209). The front authorizes each method by IAM before it forwards a request, and the host holds no table of roles, no mapping from a principal to an action and no default caller." The landed decision file `docs/decisions/218-the-principal-is-one-header-read-on-a-verified-connection-al.md`: "The host judges no form of the value." The project's security policy has authorization checked per action beside the caller's identity. The two landed decision files keep their bytes, and all three texts keep their force: the host reads no principal for a project.
- **Q15, the landed decision file `docs/decisions/548-the-repository-builds-the-front-s-function.md`,** the limit that SL4 widens from the caller to the path: "The form has one limit: a party that may call the function directly, or change it, can name any caller to the host. Who may do either is the deployment's to grant." The function sends the gateway's resource path and its method the same way, so such a party can name any path as well.
- **Q16, the two sentences of OQ-S2 on a standing root.** The published body of #553, scope item 2: "The head's start can raise a stored form's level, and the first configured start extends a root one way (L19); after either, an earlier build needs the copy." The decision file of #550 named under Q13: "No word of the binary adds the `triage` pair to a standing root or takes it out, and none changes a cap. A configured start refuses a root that holds `intake` alone." The specification builds on the second. Its gain acts only on a root that already holds the `triage` pair, so SU1 to SU3 are the same under either reading.

## 2. The deployment's lines, what is assumed of the deployment, and the stated limits

### 2.1 The host-run lines of SU4

Each is read on the deployment of SU4's head, in each region, and recorded in the pull request with its reading and the stage that read it. SU4 lands after SU3 and after #553, and behind the ruling of OQ-S2.

| Line | What is read |
|---|---|
| SH-1 | With the stores copied and read back ahead of it, the first start with `TOD_PROJECTS` set gains both projects: the health document lists both by name under `projects`, `sources` reads `triage` and `intake` as before the gain, and the document holds no path word. Ahead of that start each sender held no unretired event and `triage` read `unread` 0 and `pending` 0. The triage root's spend row reads equal at the gain and at the end of SH-2 |
| SH-2 | One bundle on each path ends as one private report line whose judgment holds that path's project as `home`; `GET /v1/reports` returns both lines with their facts |
| SH-3 | The exposure check reads both roads of SL4. Its reads of the front's statements find, for each project's path, a resource of its own that is authorized for that project's sender alone, and no statement that ends in a wildcard behind the landed intake path. Its read of who may call or change the front's function finds the front alone. An anonymous and a forged request to each configured path are refused, and a sender of one project is refused at the front on the other's path. As the control, the same sender is admitted on its own path |
| SH-4 | Withdrawn by the approval of this specification. What it would read on a host stands in the code at the default branch's tip: the registration's check admits `intake` alone or the pair and reads one page of three cursors, so a build ahead of SU1 ends at the count line on a root that holds a project. The first roll-back onto a gained root brings the line back |
| SH-5 | The deployment's watch reads `projects` and the two members of each line's judgment, and writes its lines of the three measures by project. A reading that bundles of the host-run lines produced is marked as made: SH-2 and SH-6 post bundles of the campaign's own, and SH-6 can post one finding on both paths, which is a `repeat` across projects. Every other reading is marked as not made |
| SH-6 | The stages. Chaos: a kill at the gain, read as all rows or none and a healthy next start; a kill of the service between two paths' bundles, read as one line a bundle. Mutation: the share check, the path's table and the derivation of `cited`, each survivor with a test, an equivalence reason or a defect ticket. Stress: a burst on both paths with one project's cap spent; the stale alerts of each project's source and the oldest pending age of each are recorded, for the two projects of this deployment; a third to an eighth project has no measurement (SD9) |

### 2.2 What the repository's side assumes of the deployment

| # | Assumed | Needed by |
|---|---|---|
| SA1 | The gateway holds one resource for each project's path and authorizes it for that project's sender alone. The gateway's own alphabet for a resource's path part admits lowercase letters, digits and `-` (not read; SU4 confirms it). The front forwards the gateway's resource path, so a resource with a path parameter or a greedy part reaches the gate with a brace and is refused: the design fails closed there | SH-3; SV3 |
| SA2 | Each sender posts to its own project's path alone, retires an event on 202 and sends every other event again under the same `id` to the same path | SH-2; SL7 |
| SA3 | The front's resources and the service's configuration change in one step of the deployment, with the senders stopped, and `TOD_PROJECTS` is set on no served root by a build ahead of SU3's | SL5; SD12 |

### 2.3 The stated limits, each with the read that shows it

| # | The limit | Read by |
|---|---|---|
| SL1 | Both projects share one compartment, so a run of one project reads the other's rows. Authority does not cross for writes alone: each run publishes to the private sink alone and changes no code. `GET /v1/reports` and `GET /v1/health` are one resource each, so whoever may read them reads both projects' lines and names | the read set of each project's Scope row, equal to the root's |
| SL2 | Two projects' sessions run under one word list, one policy and one compiled goal, and differ by task and scope. A project's Scope row holds the root's `goal_version`, a counter, and no goal text | the instruction version of each session's requests in the trace |
| SL3 | A finding holds no project. One finding has one `report` operation across both projects; the later bundle ends as a `repeat` with no session. Where two projects' tasks judge one finding at once, one `new` line stands, and its `home` is the project of the task whose intent the ledger stored. A sender of one project that posts another project's build, seed and invariant first makes that project's own bundle end as a `repeat` with no session | the `repeat` line's `cited`; the operation row's `scope` |
| SL4 | The front is the one place of truth for who posts for a project. The host cannot see a wide statement at the front, of which one that ends in a wildcard behind the landed intake path is the nearest, nor a direct call of the front's function, which can name any caller and any path. A caller so admitted on a project's path binds tasks under that project's share and can take that project's delivery ids first | SH-3 |
| SL5 | A path word stands in no stored row, so a start cannot see a moved word. A changed word, or a change of which project has no word, moves that path's later deliveries under another project's source and cap | the deployment's record of its configuration; SA3 |
| SL6 | What the triage root spent ahead of the first gain stays spent and lowers the room for shares. A task bound under the triage root ahead of the first gain spends on under the root's own cap behind it, so the root and the projects together can pass `TOD_SPEND_CAP` by what those tasks spend behind the gain, and by no more than the sum of the shares. The deployment makes its first gain with the senders stopped and `triage` drained (SH-1), so the deployed root does not meet it. A refusal of the first gain over pending work was weighed and left: no criterion observes it and its guarantee was not shown. SH-1 or the deployment's watch reading the triage root's spend row moved behind a gain brings it back. A charge above its hold can pass a cap, as landed | the triage root's spend row; the budget alert's note |
| SL7 | A delivery that the root took ahead of the first gain and that its sender sends again behind it is a second event. A bundle gets a task under the project, which ends as a `repeat` with no session where the first one's report stands confirmed and is judged in a session otherwise. A held body stands twice, once under its bare key and once under its labelled key. An `id` sent ahead of the gain whose text equals a later labelled key makes the take-in drop that later held body as a repeat | the `duplicates` count of the take-in of `intake`; the `repeat` line; SA2 and SH-1 |
| SL8 | The projects share one worker, which runs one session at a time as the drafts of #551 and #552 have it, one spool with one size budget and one held source. A backlog of one project delays the other's sessions by the passes of its runs; a task whose calls are denied rests at the restart bound; a burst on one path can bring the other's posts to 503; the held source grows by one event for each held body of either project | the health document's entries; the `restarts` alert; SH-6 |
| SL9 | Names are compared byte for byte, so two spellings that differ in case are two projects with two labels | the health document's `projects` |
| SL10 | A root restored from the copy holds nothing accepted, reported or spent since the copy; a sender has retired what it was answered 202 for | the deployment's record of what was accepted since the copy |

### 2.4 The measure tests' wiring (SD13)

Everything here is a proposed design for SU3; nothing is built. The places named were read at the draft head of #552.

- **The build.** The judge's entry verb builds the package `tod` with default features, which hold the listener, the file destination and the spool and not the feature `agent`. The derivation of the two members, the listing of the stored projects and the health member `projects` therefore stand outside that feature, as the parse of `TOD_PROJECTS`, the registration's check and the gain of SU1 do.
- **The root.** Each test makes a data root on disk as the landed default-build cases of the service wire one. No default-build road registers the `triage` pair: the set-up registers it only for a service configured for the agent, and the configured values are an uninhabited type without the feature. The test therefore plants the `triage` scope and cursor by one commit of its own, in the form that the configured set-up writes, and says so in a comment and in its decision file. It then calls SU1's gain for two projects with made names.
- **The load.** The test appends one bundle under the second project's source and then a bundle of the same build, seed and invariant under the first's, and steps the service's worker over a scripted runner that drives the landed course, as the default-build acceptance target of the triage course drives a worker over a scripted peer. The two judgments reach the sink's file as two lines.
- **The readers.** `projects` is read from the document that the service's health module builds over that root. The two members are read from the sink's lines: the reader takes `payload`, decodes the hexadecimal digits and parses the JSON as a value. That reader is the repository's first decoder of a judgment and is test code; no production code decodes one.
- **One function.** The three measure tests and the case that asserts the readings call one function that makes the root and returns the three readings, so a root that broke fails the asserting case in the same run. The measure tests themselves assert no threshold (SV13).
- **The line.** Each test writes its one line to standard error. Under one test thread the harness writes the name of a test to standard output with no line end ahead of the test's own output, so standard error is the stream on which the line always stands at a line start. SU3's pull request records one run of the judge's command for each name, with one test thread and without, read with the two streams apart and joined.
- **Where the wiring does not hold (OQ-S9).** That a scripted runner drives the landed course over the on-disk worker in a default build was read and not tried. If it does not hold, SU3 may take one fallback: the same two readers over the in-memory ports, only where the health module itself still builds the document over those ports, so that `projects_onboarded` is read from a document. Any other fallback is a request to this specification's owner at SU3's draft.

### 2.5 Where the source is read otherwise than its words

Each reading stands inside the accepted decision of the plan and was put to this specification's owner with the specification, who took each. A tenth, a refusal of the first gain over pending work of `triage`, was put and left: SL6 states the limit in its place.

1. **A held body's key is a digest of its id (SD6).** A label, a separator and a delivery id of 256 bytes pass the bound of a key, so the key holds the label and the 64 hexadecimal digits of the content hash of the id.
2. **"One project, the landed endpoints"** holds for a project with no path word, and "no project, the landed service" on a root that holds none (SV7). One project with a path word holds the three landed pairs and that project's path, and the landed intake path reads the gate's refusal.
3. **The sum of shares is judged against `TOD_SPEND_CAP` of the environment (SD3),** since a fresh root has no stored cap.
4. **The members' presence follows the task's scope (SD10).** A task of a project writes both members; a task bound under the triage root, on any root, writes the landed bytes. A fresh root gains its projects by the one gain path.
5. **Three test lines change (SV7);** the plan has none. Two are landed: the closed list of the environment's names gains a row, and the helper that builds the nine names of the agent's configuration gains a tenth row. One is a case of the draft of #551: the unit case of the longest inputs follows the bound.
6. **`cited` is read from the task's scope and the repeat's operation row (SD10).** The plan derives it from three named rows; the two reads give the same names in this increment, since a job's result stands at the triage root.
7. **A measure test prints one value (SD13).** The source defines `projects_spanned` of a task; the test prints the greatest over the lines it reads.
8. **The listener's action type gains a variant (SD5).** A payload on the landed intake variant or a fourth member of the admission would each change landed cases of the listener; a fifth variant that carries the place of the admitted path changes none.
9. **The measure tests plant the `triage` pair (SD13, section 2.4),** since no default-build road registers it.

### 2.6 The decisions in full (SD1 to SD15)

The body of the specification states each decision with its reason. This section holds each decision's full form under the same id; a ticket builds from it. Everything here is a proposed design: nothing is built. *The root* is the service's data root. *The triage root* is the root scope of the source `triage`, whose cap is `TOD_SPEND_CAP`.

- **SD1. A project is a Scope row and a SourceCursor row of the landed kinds; no record gains a member.** Its *name* is `owner/name`: two parts joined by one `/`, each 1 to 100 bytes of ASCII letters, digits, `-`, `_` and `.`, compared byte for byte. Its *label* is `p-` and the first 24 lowercase hexadecimal digits of the core's content hash of the name's bytes: 26 bytes for every project, so the order of the configuration is no input. The scope's `name` is the label, its one alias is the name, its cap is the project's share, and the rest is the root's (SV1). The cursor's source id is the label, which makes a project unique in a store; the scope's id is minted. The function from a name to its label keeps its bytes for the life of a root.
- **SD2. One name of the environment, `TOD_PROJECTS`,** a further row of the closed list of section 2.12 of #533, not needed: 1 to 8 entries split at single spaces, each `name:share` or `name:share:word`. The share is the project's cap in billionths of a dollar, a decimal `u64` of 1 or more. The *path word* is 1 to 64 bytes of lowercase ASCII letters, digits and `-`: one path segment's alphabet, with no slash, question mark, percent sign or dot. SU1 builds the first two parts and refuses a third as out of form; SU2 admits it. The value reaches a start as a tenth member of the list in which the nine names of the agent's configuration reach it. Two names were weighed and left: an operator would keep two lists equal.
- **SD3. What a start refuses, each ahead of the gain,** in the landed form of a start's refusal, with one line that holds no path, path word, credential or engine's message text; each new line names `TOD_PROJECTS`.
  - *Ahead of the first health write, touching no path,* at status 1: an entry out of form; more than 8 entries; one name twice; a sum of shares above `TOD_SPEND_CAP`; and, from SU2's build on, two entries with one word and two entries with no word. Under SU1's build no entry holds a word and the door is the landed one, so a root gains two projects there and its bundles still arrive under `triage` (SD12). Two names with one label, a collision of 96 bits, have no refusal of their own: the gain's commit expects each row absent and ends such a start. The name set on a service that is not configured for the agent reads the landed refusal of an absent needed name or, in a build without the feature, of that build.
  - *At the registration's check,* which `serve`, `tod status` and `tod replace-spool` run: `serve` ends `unhealthy` with `stores`, and the two words print the refusal with the reason `stores`. From stored rows alone: a cursor beside `triage` and `intake` whose scope is no child of the triage root reads the landed line, "the store holds another count of source cursors than one", byte for byte, so the two landed cases that plant such a cursor keep their bytes; a *project cursor*, one whose scope is a child of the triage root, reads a line of its own where that scope breaks SV1 or where more than 8 stand. Two project cursors that name one scope have no refusal of their own: the gain's one commit writes a project's two rows together, each expected absent. At a `serve` start alone: a stored project whose name the configuration lacks (so also the name absent on a root that holds a project); a share that differs from the stored cap; a stored label that is not the label of its alias, which guards the label function across builds.
- **SD4. The gain.** A configured project whose cursor the root lacks is gained behind the start's last refusal, the listener's among them, and ahead of the settled write of the health file; until the flag behind that write every post reads 503, as landed, so nothing is appended under a project's source ahead of its cursor. One commit holds the two rows of every project that the start gains, each expected absent. A fresh root is made as landed and gains its projects by the same commit. A settled write that fails ends the start with the gain committed and whole. Ahead of the commit stands one refusal, and behind it the rule for its errors:
  - *The cap:* a refusal where the sum of every configured share and of what the triage root's own spend row has settled and holds is above the root's cap.
  - *The commit's errors:* each ends the start `unhealthy` with `stores` and no second commit in the process; for an answer of unknown outcome the line says that the root may hold the projects. The next start reads the root again: all rows of the gain stand or none. PO-23 states the assumption on the store's commit under which that start reads `healthy`, and what follows where the assumption fails: one further start can end at a conflict of its own gain.
- **SD5. One intake path a project, and the path decides.** The gate's table is built at the start: the landed pairs of operator, health and reports; `POST /v1/intake` where no project is configured or one project has no path word; and `POST /v1/intake/<word>` for each word. A target is compared whole and byte for byte, so a trailing slash, a query, an escape, another case or a second segment reads the gate's one refusal, as the landed path does on a root where every project has a word. The listener's action type gains one variant, a project's intake, which carries the place of the admitted path in the table; the four landed variants, the admission's three members and the landed constructors keep their form, and the table reaches the gate by a further constructor. The front's function forwards the gateway's resource path unchanged and needs no line. **Weighed and not built:** the door comparing the admitted principal with a configured value a project. That is a mapping from a principal to an action on the host; the landed decisions that the host holds no table of roles and judges no form of the principal's value, and the security policy's rule that authorization is checked per action, rule it out (Q14 of section 1.3).
- **SD6. The door** takes the project from the admitted action and calls the landed route, whose two sources keep their form. A bundle or an empty delivery of the feed `dst` is appended under the project's source, keyed by the decoded `id` as landed. Every other accepted body is appended under `intake`, as landed, under the key `<label>/<the 64 lowercase hexadecimal digits of the content hash of the decoded id>`: 91 bytes for every admitted `id`, so the door refuses exactly the bodies it refuses today, and the envelope, stored whole, still holds the `id`. The held event keeps the held source's scope and compartment, so no session's read set gains a held body. **A repeat of one delivery id on a second project's path is a delivery of that project:** two events stand, one under each source, each bundle with a task of its own. **The key space of a feed and of a job's result:** on a root with projects a feed's delivery stands under its project's source and a job's result under `triage`, so the two share no key space; on a root with no project, and on a gained root under SU1's build alone, they share `triage` as today, and the limit that the draft of #552 states for that shared space stands there. The landed sender's rule now reads "to the same path of the same deployment".
- **SD7. The worker and the readers of a source.** The worker lists `triage` and each project's source in ascending order of the labels; each source has its own budget of deliveries a pass. A job's result still arrives under `triage` at the triage root and settles a project task's wait, which compares the compartment. Each reader that covers `triage` covers each project's source as well: the loop's alerts and its rule for stepping again behind a moved cursor, the record of a failed append, `tod status` and the operator's `status`, and the reads of `replace-spool`.
- **SD8. Bind, spend and the launch's check.** Bind and spend need no kernel line (SV4): from SU2 on every intake path of a root with projects is a project's, so no new bundle binds under the triage root. A task bound under the triage root ahead of the first gain keeps its scope and spends on under the root's own cap (SL6). **The launch's check (SU2):** at the handover the launch reads the task's scope row once and refuses unless its publish set is exactly the private sink's id and its read set is exactly the task's own compartment. The registration's check judges a project scope at a start alone (SV1), and the launch of the draft of #551 reads the task's own scope row with no walk of its parents, so a project scope changed behind the start is judged here. One refusal case plants a project scope that holds a second read grant, changed behind the start. Where #551 lands with that check for every scope, SU2 keeps the case alone and says so. About 10 production lines.
- **SD9. The pass.** With two projects a take-in of the worker holds two further sources, each at least one commit and one acknowledgment, inside the 5,000 ms that section 2.12 of #533 leaves under the stale bound. The constant admits eight, since the page of cursors and the inputs' bound need a bound, and a third to an eighth project has no measurement (OQ-S8).
- **SD10. The judgment's two members.** A report line carries its judgment as `payload`, the hexadecimal digits of the judgment's JSON; the line's five keys keep their names. Each of the judgment's three variants (`new`, `repeat`, `quiet`) gains two trailing members behind its landed ones: `home`, the name of the project of the task's scope (the scope of the task's own event, `delivery.event`), and `cited`, the distinct names in ascending byte order of the home and, for a `repeat`, of the project of the scope of the operation row that `repeats.operation` names. A row whose scope is the triage root or the root scope of `intake` names no project, and a job's result, which `reproduction.event` names, stands at the triage root. So `cited` always holds `home` and, in this increment, at most two names.
  - **Presence follows the task's own scope.** The members are written exactly where the task's scope is a project's, and neither is ever `null` or empty. A judgment is fixed at its first composition and a resend writes the stored bytes, so a line composed ahead of a gain lacks the members, as does the line of a task bound under the triage root, and a reader counts each as naming no project.
  - **The payload stays at `v` 1,** under the rule that SU3's decision file states for it: the writer may add a member behind a variant's landed members; a landed member keeps its name, place, value form and meaning; a reader ignores a member it does not know. No production code of the repository decodes a judgment, and its stored bound of 32,768 bytes stays.
  - **The course's lines.** The launch hands the peer the root's projects as pairs of scope id and name, at most 8, as a fourth part of the one inputs file of section 2.13 of #533 (a form of the draft of #551), whose bound grows from 164,368 bytes by the table's greatest length; SU3 states the figure with its arithmetic. The service and the peer are one binary and the launch writes the file for the peer it starts, so no file of the older form meets a newer peer. SU3 touches three functions of the course, named with their lines at the default branch's tip in `crates/tod/src/triage/course.rs`: `Triage::new` (line 96) keeps its signature; `held` (lines 176 to 200), which reads the report's operation row and keeps `row.id` at line 189, keeps `row.scope` beside it; `judge` (lines 242 to 249), the composing step, writes the two members around the landed judgment, whose three variants keep their members. `park` (lines 89 to 92) and `resend` (lines 156 to 174) keep their bytes, as do the one read of the report's operation row and the one tool call a task, and the course asks no further read.
- **SD11. The health document's member `projects`.** On a root that holds projects the document gains a sixteenth member, last, behind `gate`: one entry a stored project, in ascending byte order of the names. An entry holds `name` and then the ten landed members of an entry of `sources`, with `source` the project's label. Its figures are read through a scope whose parent is the triage root, which the landed read answers `unreadable`; SU3 widens that read, and an entry's pause reads the triage root's row as well. The member is absent on a root with no project and never `null` or empty; from a start's first document on it lists the stored projects, so a start refused ahead of the gain shows no project that the root did not hold. `sources` keeps `triage` and `intake` in their places; on a root with projects the `accepted` of `triage` counts what `triage` took ahead of the first gain and each job result since. The health file keeps its members and bytes.
- **SD12. Stored forms (the line each ticket carries).** No record body changes and no form level rises; the judgment's payload and the health document stay at `v` 1. Reader and writer land together because a root with no project stores and serves the landed bytes, and no earlier build serves, reads the status of or exchanges the spool of a root that holds a project: each ends at the registration's check on the count of cursors, the one refusal that an earlier build makes by stored bytes, and writes no row of a scope or a cursor. Its `pause`, `resume` and `cancel` on a stopped root open it as today. The way back from a gain is the copy of the stores taken ahead of the first start with the name set (SL10). The held body's key changes on a root with projects alone, and a build without the labelled held key reads it as an opaque key. No served root sets `TOD_PROJECTS` under a build ahead of SU3's: under SU1 alone bundles of a gained root would bind under the triage root, and lines of SU2's build would lack the members for good.
- **SD13. The three measure tests.** The campaign's contract holds the entries `M4` (`projects_spanned` at least 2), `P11` (`projects_onboarded` at least 2) and `P13` (`cross_project_changes` at least 1). For each measure the judge's entry verb runs `cargo test -p tod -- measure::<name> --nocapture --exact` on a checkout, with default features, reads each output line of the form `tod-measure {...}` whose `measure` is that name, and keeps the first `value`.
  - One new default-build test target of the package `tod` holds `measure::projects_onboarded`, `measure::projects_spanned` and `measure::cross_project_changes`; no other target holds such a name. The derivation and the health listing stand outside the feature `agent`, since the judge builds default features. The tests make the root of criterion C3 on disk, plant the `triage` pair by a commit of their own (no default-build road registers it), call SU1's gain and step the service's worker over a scripted runner that drives the landed course. They read `projects` from the document that the health module builds and the two members from the sink's lines. Section 2.4 holds the wiring (OQ-S9); the cases of the target `start` read the same members through the service's entry.
  - Each prints exactly one line on standard error, `tod-measure {"measure":"<name>","value":<n>,"made":true}`, with `value` a JSON integer: for `projects_onboarded` the count of entries of `projects`; for `projects_spanned` the greatest count of distinct names over `home` and `cited` of one judgment, 0 with none; for `cross_project_changes` the count of judgments with two or more such names. The tests assert no threshold; one further case of the target asserts 2, 2 and 1 through the same function and parses each printed line by the judge's rule.
- **SD14. A made load counts for no entry.** By the decision panel's ruling on the fourth and fifth milestones, a goal that a test, a seat of the campaign or a script made to move a measure counts for nothing, and the entry `M4` counts on one real change that a person or an agent of one of the two projects brought. Every reading of SD13 is of a made load and says so. The judge keeps `value` alone, so the word `made` reaches no grade (OQ-S4). The deployment's watch, the campaign's daily reader of the entry measures on a deployment, reads the same members on the deployed root. It marks a reading as made where bundles of the host-run lines produced it (SH-2 and SH-6 post bundles of the campaign's own), and as not made otherwise.
- **SD15. The deployment (SU4).** The front gains a resource for the second project's path, authorized for that project's sender alone. The stores are copied ahead of the first start with the name set, and that start is made with the senders stopped, each holding no unretired event. Section 2.1 holds the host-run lines SH-1, SH-2, SH-3, SH-5 and SH-6, read in each region. SD15 names no constant of the repository, so SU4 states no production line. SH-3 is the exposure check over both roads of SL4: an anonymous and a forged request to each configured path, and a sender of one project refused at the front on the other's path.

## 3. The implemented claims (`EX`)

Forty-two records of what the code holds at the heads read, on the three surfaces that the increment touches. Each record states a guarantee, its quantification, the exact check with its semantics (always, always-or-unreached, sometimes, reachable, unreachable), the faults and states it needs, its evidence, its existing checks, the reader's confidence, what the increment does to it and what stays open. A record is a claim with evidence and no proof. No case was run and none was judged for strength, so every existing check is unaudited; whether a case proves its claim is a later review's question. The plan's ids (`KTD`, `U`, `R`) in the lines "The increment" say which decision of the plan a record bears on; the specification's ids say what was decided.

### 3.1 The registration, the scopes, the spend, and the kernel's take-in and bind (`EX-R1` to `EX-R15`)

Reading notes. "Today" means `b550` for the service and `main` for the core and the kernel. After a first full citation, `wire.rs`, `setup.rs`, `run.rs` and `agent.rs` mean the files of `b550` under `crates/tod/src/serve/`, and kernel and core files mean `main`. `[C]` marks a claim of a document that was not checked in code and `[R]` a recommendation; a sentence with a code place is a fact read at that place.

**The existing checks of this surface, each unaudited.**

| Case | File | What it asserts | Status |
|---|---|---|---|
| `a_first_configured_start_registers_both_pairs_in_the_staged_store` | `b550/crates/tod/tests/start/root.rs:78` | at the stop point `Registered` and after the start: 2 scopes, 2 cursors; `triage` with its own read grant, `private`, the cap, no parent; `intake` with its own read grant and cap 0 | unaudited |
| `a_second_configured_start_changes_nothing` | `root.rs:265` | every versioned row is equal across a second configured start with the same names | unaudited |
| `a_configured_start_and_the_words_admit_the_two_registrations_alone` | `root.rs:367` | another cap, and no configuration on a paired root, print the cap line; a planted third cursor `zeta` prints the count line from the start and from `wire::judged`; five planted authorities print the placement line | unaudited |
| `an_extra_intake_read_grant_is_admitted_only_on_a_single_source_root`, `a_configured_start_adds_nothing_to_a_root_of_another_registration` | `root.rs:424`, `:449` | a further read grant passes on a one-source root and is refused on a paired one; rows equal after a placement refusal | unaudited |
| `a_configured_start_refuses_a_root_with_unread_intake_work_that_an_unconfigured_one_binds` and its two siblings | `root.rs:182`, `:194`, `:213` | the fresh-root line; rows, spool positions and the files of the spool and the compartments equal across the refusal, on roots that hold both Connection rows | unaudited |
| `a_registered_scope_with_a_parent_ends_the_start_unhealthy` | `b550/crates/tod/tests/serve.rs:5459` | name and the root line at `:6177` read; body not read | unaudited |
| `a_triage_registration_that_stops_reading_behind_the_check_ends_an_unconfigured_start` | `root.rs:558` | a parent planted behind the check makes the cap line read `unread` | unaudited |
| `a_configured_start_that_the_listener_refuses_leaves_a_standing_root_as_it_stood`, `a_listener_s_refusal_is_named_ahead_of_another_cap`, `a_descriptor_open_across_exec_ends_a_configured_start_and_leaves_the_root_as_it_stood` | `b550/crates/tod/tests/start/configuration.rs:229`, `:258`, `:162` | rows equal across a listener's or a descriptor check's refusal; the listener is named ahead of the cap | unaudited |
| `a_needed_name_that_is_absent_beside_a_set_one_ends_the_start_with_its_line`, `a_value_outside_its_form_ends_the_start_with_its_line`, `of_several_names_absent_or_outside_their_form_the_line_names_the_first_of_the_nine` | `configuration.rs:50`, `:62`, `:199` | the line `tod serve: agent: <KEY>: absent` or `outside its form`, status 1, empty standard output, an empty listing of the root; cap rows empty, `0`, `+5`, `-1`, `1.5`, ` 7`, 2^64 | unaudited |
| `the_sources_read_the_environment_by_the_closed_list_alone` | `b550/crates/tod/tests/serve.rs:942` (list at `:885`), `serve_parts.rs:714` (list at `:657`) | each environment read of `src` stands once in a list of 17 rows, and no other read stands | unaudited |
| `a_start_over_a_root_with_no_connection_stores_both_and_a_second_start_changes_neither` | `b550/crates/tod/tests/deploy_contract.rs:592` | `[C]` both rows `Admitted` with their manifests after a serving start (decision file `223-every-start-...`; body not read) | unaudited |
| `a_session_s_calls_read_the_model_and_the_scope_s_spend_holds_their_charge` | `b550/crates/tod/tests/start/calls.rs:28` | the Spend row of the `triage` scope holds two charges and no hold | unaudited |
| `an_old_event_raises_an_alert_under_triage_alone_from_the_loop_and_from_the_status_word`, `the_held_source_s_take_in_stores_one_page_of_64_in_a_pass` | `b550/crates/tod/tests/start/deliveries.rs:384`, `root.rs:691` | an old-work note for `triage` and none for `intake`; 64 held events after the first pass | unaudited |
| `a_configured_door_refuses_what_the_other_refuses_and_appends_each_body_under_its_route` | `b550/crates/tod/tests/start/door.rs:132` | the arrivals appended under `triage` and `intake` equal the route's table | unaudited |
| `a_bundle_is_one_event_and_one_blob`, `a_repeat_stores_nothing` | `main/crates/tod-kernel/tests/acceptance_p2.rs:794`, `:881` | the bound task's scope and compartment equal the cursor's; one event for a repeated key, with the first delivery's hash | unaudited |
| `a_first_entry_holds_the_scope_and_the_compartment_of_its_event` | `main/crates/tod-kernel/tests/verbs.rs:5826` | a cursor whose scope is a child and whose compartment is the parent's gives the event, the task and the first trace entry that pair | unaudited |
| `no_verb_scans_a_record_kind` | `verbs.rs:4009` | one key under another source is no duplicate (read to `:4035`) | unaudited |
| `a_parent_scope_without_the_destination_denies_a_child_task_its_send`, `the_gate_denies_a_broken_chain_and_every_scope_of_the_chain_narrows` | `verbs.rs:1865`, `:1791` | a child that grants a destination its root lacks is `Denied(Publish)`; a narrowed scope of a three-scope chain denies a read | unaudited |
| `over_cap_is_refused_and_puts_no_hold`, `a_refusal_at_the_cap_alerts_once_a_scope_version` | `main/crates/tod-kernel/tests/acceptance_p5_cap.rs:790`, `:1377` | the refusal adds its note alone and no Spend row; the second by its name alone | unaudited |
| `duplicate_sources_keep_first_visit_order_and_one_page_each`, `a_round_takes_a_chunk_of_each_open_source` | `main/crates/tod-kernel/tests/worker_inbox.rs:38`, `acceptance_p5_loop.rs:8547` | the take-in visits each source once in list order; with 100 repeats on each of two sources a pass moves the first-listed source's cursor by 64 | unaudited |
| `stale_alert_once_for_each_good_check`, `staleness_is_each_sources_own`, `status_lists_every_source` | `acceptance_p8_alerts.rs:1655`, `acceptance_p2.rs:1356`, `acceptance_p8_status.rs:745` | names alone read, but for the last: 65 cursors listed once in name order | unaudited |
| `a_scope_name_refuses_what_a_label_refuses`, `an_alias_set_keeps_each_alias_once_in_byte_order_up_to_its_bound`, `delivery_id_is_its_source_and_key` | `main/crates/tod-core/src/records/text.rs:525`, `:542`, `:750` | `Tod` and `two words` are no scope name; 16 aliases pass and a 17th fails; equal keys of two sources are two delivery ids | unaudited |

**None found:** a case that reads the two Connection rows a refused start stored; a reserve of a child scope beside its parent's budget, or of two sibling scopes; one key posted under two sources through the service's door.


**The records.**

#### EX-R1 registration-rows-are-written-once-inside-the-build
- **Guarantee:** A root's Scope and SourceCursor rows are written by its first start alone, inside the staging directory ahead of the rename, one commit of two puts under `Expect::Absent` a source; a later start commits no row of either kind.
- **Quantification:** every root the service built, and every later start on it, of either mode, serving or refused.
- **Check:** at the stop point `Registered` the staged store holds the pairs of the mode (one unconfigured, two configured); across any later start with the same names every versioned Scope and SourceCursor row is equal. `always`: a pair written behind the rename would leave a kill window in which the root holds one source (the catalog's SW-4).
- **Faults and enabling state:** a kill between the two `register` commits (it leaves a staging directory that no start renames); a kill between the rename and the connections writer; a second start.
- **Evidence:** `setup.rs:248-290 build`, `:357-397 register` (the one writer of these kinds under `crates/tod/src/serve`); `wire.rs:277`; decision file 550, "The root": "A later configured start writes no row of the registration."
- **Existing check:** `a_first_configured_start_registers_both_pairs_in_the_staged_store`, `a_second_configured_start_changes_nothing`; `unaudited`.
- **Confidence:** high; both functions were read whole, and a search of `crates/tod/src` found two other puts of a Scope: the operator's write of the store's own scope (`b550/crates/tod/src/operator.rs:311`, not read) and a second at `b550/crates/tod/src/recovery.rs:486 put_scope`, a bench driver over its own store.
- **The increment:** widens it. The gain is a second writer of both kinds, on a standing root, behind the rename. The quoted sentence and the case `a_second_configured_start_changes_nothing` then hold for an unchanged configuration alone.
- **Open questions:** whether a fresh root with projects registers them inside the build, where the rename makes the set whole, or through the gain behind the last refusal. The plan's first scenario of U1 fits both.
#### EX-R2 connections-are-stored-ahead-of-the-later-refusals
- **Guarantee:** Every start stores each of the two admitted connections whose row is absent, in one commit, behind the registration's check and ahead of the client's home, the listener, the descriptor check and the cap comparison.
- **Quantification:** every start that passes the registration's check; the rows `intake` and `tracker`.
- **Check:** on a root with no Connection row, a start that a later step refuses leaves both rows `Admitted` in the compartment of `intake`; on a root that holds both, a refused start leaves every versioned row equal. `always-or-unreached`: the first half needs a root that no b550 start has passed its check on, which most campaigns never build.
- **Faults and enabling state:** a root as its rename left it (a kill between the rename and the writer), or one that a build ahead of the writer served last; then a refusal of the listener, the gate, the descriptor check or the cap.
- **Evidence:** `wire.rs:281-282 open` against `:158-171 wire`; `connections.rs:83-127 store_admitted`; decision file 550, "The two connections ahead of a refusal"; decision file `223-every-start-calls-the-connections-writer-outside-the-build-o.md`.
- **Existing check:** for a serving start, `a_start_over_a_root_with_no_connection_stores_both_and_a_second_start_changes_neither` (body not read); for a refused start on a root with no row, none found. The cases of rows equal across a refusal run on roots that hold both rows; `unaudited`.
- **Confidence:** high for the order, which stands in two functions read whole.
- **The increment:** must leave it unchanged, and it contradicts the wide reading of C5 and R7, "a start that refuses stores nothing first". That sentence holds for rows of a scope and a cursor and fails for the two Connection rows.
- **Open questions:** `[R]` the specification words the clause as "commits no Scope and no SourceCursor row ahead of its last refusal" and names the connections writer as the landed exception.
#### EX-R3 the-check-admits-two-cursor-sets-alone
- **Guarantee:** A start and each word over a stopped root admit a record store whose source cursors are exactly `intake`, or exactly `intake` and `triage`, and refuse every other set with one line.
- **Quantification:** every start of either mode and every caller of `wire::judged` (`[C]` `tod status`, the operator endpoint and `tod replace-spool`, by the decision file).
- **Check:** with a third cursor of any name the start ends at status 1, the health file reads `unhealthy` with `stores`, the line ends `the store holds another count of source cursors than one`, and that start commits no row. `always`.
- **Faults and enabling state:** a planted or gained third cursor; a failed read of the listing, which prints the same line.
- **Evidence:** `wire.rs:306`, `:327-350 registered_in`; the landed build admits one cursor, `main/crates/tod/src/serve/wire.rs:258`, `:279-293`.
- **Existing check:** `a_configured_start_and_the_words_admit_the_two_registrations_alone`, `the_spool_word_asks_its_drain_of_both_sources` (`root.rs:623`); `unaudited`.
- **Confidence:** high.
- **The increment:** widens it to one more cursor a configured project, and relies on it for KTD8: every build ahead of the increment refuses a gained root with this line, which names no project and no key.
- **Open questions:** the check reads one page of 3 rows; a widened check pages the index, whose page holds at most 64 rows (`record_store.rs:28`).
#### EX-R4 each-admitted-cursor-names-a-root-scope-of-its-own-compartment
- **Guarantee:** Each admitted cursor names a scope with no parent, whose compartment and the cursor's are the compartment of that scope's own id, with a read grant on it and exactly the expected publish set; on a paired root the authority holds nothing more.
- **Quantification:** both cursors, at every start and at every judged word.
- **Check:** a planted parent, another compartment, a further read grant on a paired root, or another publish id ends the start with the root line or the placement line. `always`. Beside it, `reachable`: a Scope row that no cursor names is read by no start and is admitted.
- **Faults and enabling state:** a root edited between two starts; a scope with a parent, or with its parent's compartment, under a cursor, which is the row the increment stores.
- **Evidence:** `setup.rs:69-83 root_of`; `wire.rs:364-380 placed`; the other readers of `root_of`: `wire.rs:291 capped`, `run.rs:151 figures_of`, `run.rs:419-421 position`.
- **Existing check:** the five planted authorities of `a_configured_start_and_the_words_admit_the_two_registrations_alone`; `an_extra_intake_read_grant_is_admitted_only_on_a_single_source_root`; `a_registered_scope_with_a_parent_ends_the_start_unhealthy`; `unaudited`.
- **Confidence:** high.
- **The increment:** must leave it unchanged for the two roots. A project's scope fails `root_of` (it has a parent) and `placed` (its compartment is the root's), so its check and every reader of its cursor are new code beside these two functions.
- **Open questions:** the health figures of a source read its scope through `root_of`, so a project's source would read `unreadable` there today; the check that finds a stored project the configuration lacks goes by cursors (settled by SD3), since no index lists scopes by parent.
#### EX-R5 the-stored-cap-equals-the-configured-cap-or-the-start-ends
- **Guarantee:** A start serves only where the stored cap of the `triage` scope equals the configured cap, both absent included, and no start and no word changes a stored cap.
- **Quantification:** every start, behind the bind and the descriptor check.
- **Check:** another cap, or no configuration on a paired root, ends `unhealthy` with `stores` and the line that names `TOD_SPEND_CAP` with the stored cap; a configured start on a root of `intake` alone prints the fresh-root line; every versioned row of a scope and a cursor is equal across each. `always`.
- **Faults and enabling state:** a name changed between two starts; a registration that stops reading behind the check, which prints `unread`.
- **Evidence:** `wire.rs:133`, `:288-304 capped`; `b550/crates/tod/src/serve/layout.rs:41`; decision file 550: "none changes a cap" and "a root keeps the cap of its first configured start".
- **Existing check:** `a_configured_start_and_the_words_admit_the_two_registrations_alone`, `a_listener_s_refusal_is_named_ahead_of_another_cap`, `a_triage_registration_that_stops_reading_behind_the_check_ends_an_unconfigured_start`; `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it, since the root's stored cap is the bound of the shares, and adds a comparison of the same kind for each share.
- **Open questions:** this comparison stands behind the connections writer (EX-R2), so KTD5's "ahead of any store" needs a place of its own for the shares.
#### EX-R6 the-agents-names-are-whole-or-absent-ahead-of-any-path
- **Guarantee:** With none of the nine names set the service is unconfigured; with any set, each needed one stands in its form, or the start ends at status 1 with `tod serve: agent: <NAME>: absent` or `outside its form` before the root is touched; a build without the feature `agent` refuses any set name.
- **Quantification:** every start; the line names the first failing name in the list's order.
- **Check:** empty standard output, that one line, status 1 and an empty listing of the root. `always`.
- **Faults and enabling state:** none; a table of environments.
- **Evidence:** `agent.rs:27`, `:52-60 judged`, `:73-124`; `b550/crates/tod/src/serve.rs:435-438 start_under`; `b550/crates/tod/src/main.rs:103-113`.
- **Existing check:** the three cases of `configuration.rs` at `:50`, `:62`, `:199`; `the_sources_read_the_environment_by_the_closed_list_alone` holds the list of reads; `unaudited`.
- **Confidence:** high.
- **The increment:** widens it by one name, which reaches a start as a tenth member of the list of the nine names (SD2). The closed-list case changes with any new environment read: the specification's SV7 names that row among its three test lines.
- **Open questions:** `TOD_SPEND_CAP` admits 1 to 2^64 - 1, so a sum of shares can pass a `u64`; `Cost::checked_add` exists for it (`spend.rs:50`).
#### EX-R7 a-scope-name-is-a-label-and-an-alias-is-opaque-text
- **Guarantee:** `Scope.name` holds 1 to 64 bytes of `a-z`, `0-9`, `_`, `-` and `.`; `Scope.aliases` holds at most 16 distinct texts of 1 to 256 bytes, kept byte for byte in byte order; the store holds neither unique across scopes.
- **Quantification:** every Scope value built or decoded.
- **Check:** `ScopeName::new("a/b")` and `ScopeName::new("Tod")` answer `BadLabelByte`; `Alias::new("owner/Name")` keeps its bytes; the empty text and 257 bytes are refused; a 17th distinct alias answers `AliasSetError`. `always`.
- **Faults and enabling state:** none, the values are pure; `[C]` a stored list out of order or over the bound fails the decode (doc at `text.rs:219-224`).
- **Evidence:** `text.rs:35-57`, `:108`, `:195`, `:226-252`; `day_one.rs:43`, `:53-54`.
- **Existing check:** `label_refuses_empty_long_and_uppercase` (`text.rs:393`, it refuses `a/b`), `each_type_holds_its_recorded_bound` (`:419`), and the two cases at `:525` and `:542`; `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it. A project's name fits `aliases` and does not fit `name`, and the label derived from the name must fit 64 bytes of the label's alphabet.
- **Open questions:** an alias admits spaces and control characters, so the configuration's form must bound the name; the start must hold the names of a root distinct, since the store does not.
#### EX-R8 a-commit-applies-whole-or-not-at-all
- **Guarantee:** A transaction's puts land together or not at all, and a put under `Expect::Absent` on a held key answers `Conflict` and leaves every record unchanged.
- **Quantification:** every commit of every adapter under the port's contract.
- **Check:** after `Conflict`, `Fenced` or `Invalid` every row is equal; after `Unavailable` a later read shows all of the puts or none of them, and the contract adds that a read that lacks the puts does not prove they never land (`record_store.rs:426-430`). `always`.
- **Faults and enabling state:** a kill inside the commit; a refused commit; a lost answer, for which `Unavailable` leaves the outcome unknown.
- **Evidence:** `record_store.rs:25`, `:141-150 commit`, `:286-311 Expect`, `:346-413 Transaction`, `:415-431 CommitError`.
- **Existing check:** the port's suites `conformance` and `conformance_indexed` (`record_store.rs:1051`, `:2861`; names alone read); `the_registration_is_one_commit_of_the_record_store` (`b550/crates/tod/tests/serve_parts.rs:2348`; name alone); `unaudited`.
- **Confidence:** medium: the contract was read and the SQLite adapter was not.
- **The increment:** relies on it for C5. The gained Scope has a newly minted id, so its `Absent` guards nothing; the cursor's key is the source id, so the cursor's `Absent` is what refuses a second pair for one project and what makes a repeated gain behind an unknown outcome a `Conflict`.
- **Open questions:** one commit holds at most 64 guards and puts, so one gain holds at most 32 projects, fewer with guards.
#### EX-R9 an-event-takes-its-cursors-scope-and-compartment
- **Guarantee:** Each new event holds the scope and the compartment of the cursor of the source it was read under, and the connection `intake`; no member of the arrival sets either.
- **Quantification:** every arrival that `Kernel::intake` stores, on every source.
- **Check:** `event.scope == cursor.scope`, `event.compartment == cursor.compartment` and `event.delivered_by == Connection("intake")` for every stored event, whatever the arrival's payload, subjects, task and correlation id. `always`.
- **Faults and enabling state:** none is needed; a cursor whose scope is a child and whose compartment is the parent's is the state the increment stores.
- **Evidence:** `intake/mod.rs:20`, `:236-245 take_chunk`; `intake.rs:33-40 Arrival`; the door's arrival, `route.rs:54-68`.
- **Existing check:** `a_first_entry_holds_the_scope_and_the_compartment_of_its_event`, which uses a child scope with its parent's compartment; `a_bundle_is_one_event_and_one_blob`; `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it for KTD2: a project's cursor alone places a project's events, with no change to the kernel.
- **Open questions:** an arrival's `task` and `correlation_id` attach an event to a task or a wait of any scope in the compartment. The door sets neither from a body, so R3 rests on the door's construction of the arrival and on no kernel check.
#### EX-R10 a-delivery-key-is-unique-inside-its-source
- **Guarantee:** One source holds at most one event a delivery key; a repeat stores nothing and moves the cursor past it; the same key under another source is another event.
- **Quantification:** every key of every source, for repeats inside one read and across reads.
- **Check:** after any sequence of pushes, the events with `delivery_id == (source, key)` number at most one and keep the first delivery's payload hash; for two sources and one key, two events stand. `always`.
- **Faults and enabling state:** a redelivery behind a lost acknowledgment; a second send after the event is `Handled`; a sender that posts one id on two paths.
- **Evidence:** `intake/mod.rs:185-202`, `:279-287 witness`; `record_store.rs:64-66 event_by_delivery`; `text.rs:353-377 DeliveryId`.
- **Existing check:** `a_repeat_stores_nothing`, `no_verb_scans_a_record_kind`, `delivery_id_is_its_source_and_key`; through the service's door with two sources, none found; `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it and must state its consequence: one id posted on two projects' paths is two events and, for a bundle, two tasks. The landed sentence "The key is one namespace across every feed of the source" then holds for each project's source by itself.
- **Open questions:** a held body's key with a project's label ahead of it can pass the key's bound of 256 bytes (SD6 keys a held body by a digest of the id).
#### EX-R11 a-bind-copies-the-events-scope-under-its-chain
- **Guarantee:** A task that `bind` creates holds its event's scope and compartment, and the commit guards the store's scope and every scope of the event's chain at the version the plan read.
- **Quantification:** every bind of an event that names no task and no correlation id.
- **Check:** `task.scope == event.scope` and `task.compartment == event.compartment`; a pause time on any scope of a resolved chain leaves the event unbound; a chain row that moves between the read and the commit fails the commit. `always`.
- **Faults and enabling state:** a pause that lands between the reads and the commit; a chain that does not resolve, where the store's pause alone counts.
- **Evidence:** `router/mod.rs:25-83 bind_event`; `gate/mod.rs:314-335 scope_chain`, `:374-389 judged_chain`.
- **Existing check:** `a_first_entry_holds_the_scope_and_the_compartment_of_its_event`, `a_bundle_is_one_event_and_one_blob`; `paused_chain_binds_no_new_task` and `pause_racing_a_bind_wins` (`acceptance_p8_alerts.rs:666`, `:975`; names alone read); `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it; the bind's plan keeps its bytes. A project task's chain holds two rows, the project and the root, so a pause of the root holds the binds and the sends of every project.
- **Open questions:** `wake_context` hands a run one goal version for each scope of the chain (`main/crates/tod-kernel/src/tasks/wake.rs:266-269`), two for a project's task where a root's task gets one; whether the peer of b551 reads their count was not read.
#### EX-R12 a-hold-reads-its-tasks-own-scope-and-a-denial-writes-one-note
- **Guarantee:** A reservation is admitted against the cap of the task's own scope and that scope's own Spend row; over the cap it answers `Denied(Budget)`, puts no hold, sends nothing and writes at most one alert note for each version of the scope's row.
- **Quantification:** every reserve of every running task.
- **Check:** `settled + holds + amount <= scope.budget.cap()` on the row keyed by `task.scope`, with no read of a parent's budget or of another scope's Spend row; after a denial every Spend row is equal and the store gained at most one note. `always`.
- **Faults and enabling state:** two workers racing a reserve; a lowered cap racing a reserve; a spent cap in one scope while a task of another scope calls.
- **Evidence:** `spend/mod.rs:56-155 reserve_placed`, `:158-167`; `spend.rs:84-109`; `relay.rs:516`.
- **Existing check:** `over_cap_is_refused_and_puts_no_hold`, `a_refusal_at_the_cap_alerts_once_a_scope_version`, `a_session_s_calls_read_the_model_and_the_scope_s_spend_holds_their_charge`; for a child scope beside its parent's budget, or for two sibling scopes, none found; `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it for C4. It is also why the root's cap bounds no project: the sum of the shares is held by the start's check and by nothing in the kernel.
- **Open questions:** a task bound under the root keeps spending under the root's cap behind a gain (SL6 states this as a limit with its bound).
#### EX-R13 a-scope-chain-grants-the-intersection
- **Guarantee:** A task reads a compartment, sends to a destination or makes a model call only where every scope from its own to the root grants it; a child scope that stores more than its parent gains nothing by it, and no code refuses such a row.
- **Quantification:** every read, dispatch and model or provider call of a task whose chain resolves; a chain that does not resolve is denied.
- **Check:** for a child that holds a grant its parent lacks, `read` answers `Denied(Read)` and `dispatch` answers `Denied(Publish)`. `always`. Beside it, `reachable`: the commit of the row with the wider authority succeeds.
- **Faults and enabling state:** a parent narrowed while a child's task runs; an absent parent; a chain that returns to a scope it holds.
- **Evidence:** `gate/mod.rs:58-80`, `:314-335`, `:470-485`; `model/mod.rs:69-75`; `day_one.rs:33-34`.
- **Existing check:** `a_parent_scope_without_the_destination_denies_a_child_task_its_send`, `the_gate_denies_a_broken_chain_and_every_scope_of_the_chain_narrows`, `each_scope_of_a_three_scope_chain_can_deny_a_send` (`verbs.rs:3056`; name alone read); `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it. "A child holds no more authority than its parent" as a fact of the stored rows is the start's check alone. `[C]` the launch of b551 reads the task's own scope row with no walk (plan, KTD1; not read).
- **Open questions:** both projects hold a read grant on one compartment, so a run of one reads the other's rows; SL1 states it as a limit.
#### EX-R14 a-pass-takes-each-source-in-list-order-within-its-own-budget
- **Guarantee:** A worker takes its sources in in the order given, each within its own budget of deliveries a pass, and reads one pending page of each ahead of the claim.
- **Quantification:** every seeking pass and every take-in of a held run, for every listed source.
- **Check:** with 100 deliveries on one source and 1 on another, one pass moves the first cursor by at most 64 and stores the other's event; the source reads of a round stand in list order. `always`.
- **Faults and enabling state:** a source whose read fails, which closes its slot while the others go on; a backlog of repeats; a slow store, since a later round starts only under 5,000 ms.
- **Evidence:** `worker/mod.rs:230-241`, `:378-415`; `inbox.rs:44-121`; `intake/mod.rs:46-73 Taking`.
- **Existing check:** `duplicate_sources_keep_first_visit_order_and_one_page_each`, `a_round_takes_a_chunk_of_each_open_source`, `a_seeking_pass_claims_behind_each_chunk_and_stops_at_64_deliveries` (`acceptance_p5_loop.rs:8433`), `take_in_reads_on_past_a_failed_source_call` (`:2180`; name alone read); `unaudited`.
- **Confidence:** high for the order and the budget; medium for the time of a pass over several sources, which nothing measured.
- **The increment:** relies on it once the service's worker lists a project's source. Each listed source adds at least one commit and one acknowledgment to every take-in, which is the pass arithmetic the plan defers to the specification.
- **Open questions:** the claim order is by claimable time across all scopes; the kernel holds no fairness between scopes.
#### EX-R15 the-service-lists-one-source-and-raises-alerts-for-it-alone
- **Guarantee:** The service's worker lists the first of the service's sources, the step takes each other source in with no bind, and the loop calls `raise_alerts` for the first source alone, at its first step and then once 30,000 ms of store time have passed.
- **Quantification:** every step of the loop; the first source is `triage` on a configured service and `intake` on the other.
- **Check:** an event of `intake` on a configured service gets no task and no alert note; a stale or an old-work note stands under the first source's cursor alone. `always`.
- **Faults and enabling state:** a source that no take-in reads for 60,000 ms; a pending event older than its cursor's bound.
- **Evidence:** `run.rs:62`, `:78-98 under`, `:100-106 step`, `:375-417 run`, `:419-427`; `operator/mod.rs:27-40`, `:63-135`.
- **Existing check:** `of_ten_deliveries_the_two_of_triage_get_a_run_and_the_eight_others_stand_held` (`b550/crates/tod/tests/start/deliveries.rs:118`; name alone read), `an_old_event_raises_an_alert_under_triage_alone_from_the_loop_and_from_the_status_word`, `the_held_source_s_take_in_stores_one_page_of_64_in_a_pass`; `unaudited`.
- **Confidence:** high.
- **The increment:** widens it. The worker lists each project's source; the alerts, the rule of no idle wait (`position`, `behind`) and the flag `more` each read `sources[0]` or the last held source today.
- **Open questions:** `Stepper.sources` is a list of the two-variant `route::Source`, so a project's source needs another type there, as the plan says.


**The maps and the hand-off.**

| Fault or state | Records that need it |
|---|---|
| a kill inside the build, between the two registration commits | EX-R1 |
| a root with no Connection row, then a refused listener, descriptor check or cap | EX-R2 |
| a refused commit, a kill inside a commit, a lost answer | EX-R8, and through it EX-R1, EX-R2 |
| a third cursor, planted or gained; an earlier build over a gained root | EX-R3 |
| a scope with a parent or with another compartment under a cursor; a Scope row that no cursor names | EX-R4 |
| a cap or a name changed between two starts | EX-R5, EX-R6 |
| one delivery id sent twice, under one source and under two | EX-R10, EX-R9 |
| a pause of the root or of the store racing a bind | EX-R11 |
| a spent cap in one scope while another scope's task calls; racing reserves | EX-R12 |
| a child with a wider grant; a parent narrowed under a running task | EX-R13 |
| a backlog on one of several sources; a failed read of one source; a source unread for 60,000 ms | EX-R14, EX-R15 |

- **The registration** (`register`, `registered_in`, `placed`, `root_of`, `capped`) carries EX-R1, EX-R3, EX-R4 and EX-R5. Where EX-R3 holds, no root with a cursor outside the two sets serves, so EX-R4 is read for at most two cursors.
- **The commit** carries EX-R1, EX-R2, EX-R11 and EX-R12; each rests on EX-R8.
- **The cursor as the one carrier of place:** EX-R9, then EX-R11, then EX-R12 (the event's scope, the task's scope, the Spend row's key). Where the first two hold, a call is charged to the scope of the source its bundle was appended under.
- **The chain walk** (`scope_chain`) carries the pause of EX-R11, the grants of EX-R13 and the call's admission beside EX-R12. **The source list** carries EX-R14 in the kernel and EX-R15 in the service.
- **Against issue 533's catalog:** EX-R1, EX-R3 and EX-R4 replace `EX-V6` for b550; EX-R12 widens `EX-V22` to a cap above 0; EX-R15 restates `EX-V13` for the two modes; EX-R10 is the kernel's half of `EX-V9`.
- **Hand-off.** `/testing:invariant-test-review`: every case of the table above, first the gaps under EX-R2, EX-R10 and EX-R12. `/testing:test-strategy`: the widened EX-R1, EX-R3 and EX-R5 (the gain, the widened check, the shares). `/testing:deterministic-simulation-testing` or the service's stop points: a kill at the gain's commit (EX-R8). `/testing:stateful-workload-design`: several listed sources (EX-R14). `/low-level-systems:defensive-assertions-and-invariant-guards`: the start's check as the one guard of a stored authority (EX-R4, EX-R13).


### 3.2 The gate and its table, the front's function, the door, the route, the delivery key and the held source (`EX-G1` to `EX-G14`)

Reading notes. `L/` stands for `main/crates/tod-listener-https/` and `T/` for `b550/crates/tod/`. The crates `tod-listener-https`, `tod-front`, `tod-core` and `tod-intake-spool` are equal in `main` and `b550`, and the door's and the route's files are equal in `b550`, `b551` and `b552`. In this section `main.rs` is the front's function (`main/crates/tod-front/src/main.rs`) and a bare `lib.rs` the spool's (`main/crates/tod-intake-spool/src/lib.rs`). (F) marks a fact read in the code, (C) a claim of a document, (R) a recommendation.

**The existing checks of this surface, each unaudited.**

| Test | File | What it asserts | Status |
|---|---|---|---|
| `gt_3_action_by_exact_pair::the_four_pairs_select_four_actions` | `L/tests/gate.rs:156` | each of the four pairs selects its action | unaudited |
| `gt_3_action_by_exact_pair::each_near_miss_selects_no_action` | `L/tests/gate.rs:219` | 43 near misses of method and target select none | unaudited |
| `gt_3_action_by_exact_pair::a_parsed_near_miss_reaches_the_pair_step_unchanged` | `L/tests/gate.rs:230` | 13 near misses, a query and an escape among them, pass `framing` with length 0 and select none | unaudited |
| `gt_3_action_by_exact_pair::each_near_miss_reads_the_refusal_through_a_wired_listener_on_a_verified_connection`, and its twin over the bound workers | `L/tests/gate.rs:259, 316` | each parsed near miss reads the refusal, seven unparsed lines close with no byte, the verified count equals the refusals, the handler ran four times | unaudited |
| `gt_2_one_refusal::every_cause_on_either_connection_gives_the_one_refusal` | `L/tests/gate.rs:129` | nine causes on two kinds of connection give one byte string of three head lines and no body | unaudited |
| `gt_2_one_refusal::the_gate_source_returns_on_direct_before_looking_up_the_principal` | `L/tests/gate.rs:93` | a source check: `judge` opens with the unwired and the direct return, and the principal's lookup stands once ahead of the admission | unaudited |
| `ls_3_head_bounds_and_framing::each_framing_fault_reads_its_fault_and_a_framed_head_its_length`, and the case of two faults | `L/tests/gate.rs:569, 653` | a table of targets and lengths: `#`, a bar, a broken escape and an absolute form read `Target`; `/v1%2F%7e%41` passes; the first fault in framing's order is read | unaudited |
| `ls_3_no_read_behind_the_head::a_refusal_takes_no_read_behind_the_heads_end`; `body_bytes_beside_the_head::a_refused_requests_body_beside_its_head_reaches_no_handler` | `L/tests/listener.rs:818, 5173` | by its name: a refusal reads nothing behind the head, and a refused request's body reaches no handler | unaudited |
| `ls_3_declared_length_on_a_verified_connection::a_length_at_each_actions_bound_is_admitted_and_one_past_it_reads_the_refusal` | `L/tests/listener.rs:3838` | the bounds read `[1_048_576, 0, 0, 4_096]`; a body at the bound is read whole, one byte past it reads the refusal | unaudited |
| `ls_3_declared_length_on_a_verified_connection::an_absent_length_refuses_a_post_and_admits_a_read_and_a_zero_length_admits_each` | `L/tests/listener.rs:3910` | six admitted rows of action and length form; a post with no length reads the refusal | unaudited |
| `gt_8_principal_on_verified_only::of_the_matrix_by_connection_and_header_one_cell_admits` | `L/tests/listener.rs:3360` | for each pair, of two kinds of connection and seven header rows only a verified connection with one value admits; counts 56 direct and 48 verified | unaudited |
| `gt_5_no_bypass::the_sources_build_an_admission_in_one_expression_that_admit_alone_hands_out` | `L/tests/listener.rs:1526` | a source check: each line that names `Admission`, one literal of three fields, three functions, no `Default` | unaudited |
| `gt_5_no_bypass::the_listeners_sources_read_no_environment_branch_on_no_feature_or_test_and_print_nothing` | `L/tests/listener.rs:1467` | the crate holds four source files that read no environment, hold no feature and print nothing | unaudited |
| `ls_7_closed_outcome_set::the_eight_probes_complete_the_handshake_and_read_the_refusal_over_tls_1_2_and_1_3` | `L/tests/listener.rs:507` (probes at `:420-431`) | by its name: an anonymous and a forged probe of each of four paths read the refusal | unaudited |
| `the_host_reads_the_event_s_caller_alone_and_its_answer_goes_back_in_the_gateway_s_form` | `main/crates/tod-front/src/main.rs:1026` | the bytes sent hold `resourcePath`, `userArn` and the body; the event's `path` and headers are not sent | unaudited |
| `a_caller_and_a_path_come_from_their_own_members_alone`; `each_visible_character_stands_in_a_text_of_the_request_head` | `main/crates/tod-front/src/main.rs:1107, 1059` | an absent, empty or spaced `userArn` or `resourcePath` is a fault whatever sibling members hold; every byte from `!` to `~` passes in the three texts | unaudited |
| `the_built_program_is_wired_to_its_peers` | `main/crates/tod-front/tests/wiring.rs:267` (scenes at `:60-115`) | the built program sends `POST /v1/intake`, `PUT /v1/operator` and `GET /v1/health` as the events name them | unaudited |
| `door::a_configured_door_refuses_what_the_other_refuses_and_appends_each_body_under_its_route` | `T/tests/start/door.rs:132` | ten refused rows read 400 and a body over the bound the refusal in both modes; eleven accepted rows stand under `triage` (three) or `intake` (eight) with key, kind, subjects and bytes, and all under `intake` when unconfigured | unaudited |
| `deliveries::of_ten_deliveries_the_two_of_triage_get_a_run_and_the_eight_others_stand_held` | `T/tests/start/deliveries.rs:118` | figures 2 and 0 for `triage`, 8 and 8 for `intake`; each held event is `Pending` with no task in the compartment of `intake` | unaudited |
| ten unit cases of the route, `a_bundle_goes_to_the_triage_source_under_its_finding` to `a_member_of_the_door_that_stands_twice_has_no_route` | `T/src/triage/route.rs:114-226` | source, key, kind, subjects and payload of each row; the key as sent; a body the door refuses has no route | unaudited |
| `ep_1_intake_reads_three_members::the_table_reads_202_for_the_rule_and_400_with_the_last_position_unchanged_for_the_rest` | `T/tests/endpoints.rs:797` | 23 refused rows leave the last position; 11 accepted rows are stored byte for byte with key and kind, an `id` of 256 bytes among them | unaudited |
| `ep_5_intake_repeat_is_one_event::two_bodies_under_one_id_and_a_third_post_after_handled_leave_one_event_and_one_task` | `T/tests/endpoints.rs:1118` | three posts under one `id` read 202 and take three positions; one event (id, task, payload hash, kind) and one task stand | unaudited |
| `the_posts_wait_for_the_settled_write::ahead_of_the_settled_write_a_post_reads_503_and_behind_the_start_line_its_answer`; `root::a_post_ahead_of_a_first_configured_start_s_settled_write_reads_503_over_both_pairs` | `T/tests/endpoints.rs:2199`; `T/tests/start/root.rs:99` | by its name: a post ahead of the settled write reads 503 | unaudited |
| `ep_14_no_clear_payload::a_marker_in_a_payload_a_refused_body_and_each_header_stands_in_no_answer_output_or_text_file` | `T/tests/endpoints.rs:2449` | a marker sent as the principal, as a header and as a payload stands in no answer, output or text file | unaudited |
| the three cases over `support::probes()` | `T/tests/serve.rs:8016, 8054, 8218` | each of eight probes, two a path of four, reads the refusal on an unwired and on a wired start | unaudited |
| one key under two sources on a served root | none found | | |

**The records.**

#### EX-G1 target-bytes-are-one-closed-alphabet
- **Guarantee**: (F) The gate refuses every request whose target does not start with `/` or holds a byte outside ASCII letters, digits, `-._~!$&'()*+,;=:@/?` and `%` with two hex digits behind it.
- **Quantification**: every parsed head on a verified connection of a wired gate; the rule reads the whole target and knows no query.
- **Check**: always: `framing(head) == Err(Framing::Target)` exactly for those targets, and `judge` answers it ahead of the pair. Always, because the function is total over a parsed head.
- **Faults and enabling state**: no fault; a wired gate and a verified connection, since every other request reads the same bytes one step earlier.
- **Evidence**: `L/src/gate.rs:120-131 framing`, `:332 judge`.
- **Existing check**: `ls_3_head_bounds_and_framing::each_framing_fault_reads_its_fault_and_a_framed_head_its_length` (`L/tests/gate.rs:569`), unaudited.
- **Confidence**: high; the function was read whole.
- **The increment**: relies on it, and narrows a project's word inside it. The rule admits `/`, `?`, `%HH` and `.`, so "a byte that the gate's rule admits" is no rule for one segment.
- **Open questions**: which bytes the head parser refuses ahead of the gate was not read; the cases show a space and a tab in a request line as malformed.
#### EX-G2 action-by-exact-method-and-whole-target
- **Guarantee**: (F) An action is selected only where the method and the whole target equal one of four literal pairs byte for byte.
- **Quantification**: every pair of method and target; no query split, no percent decoding, no case folding, no joining of slashes or dot segments.
- **Check**: always: `Action::select(m, t).is_some()` exactly for the four pairs, and over a wired listener every other parsed pair reads the refusal while the handler's call count stands.
- **Faults and enabling state**: no fault; the near-miss inputs.
- **Evidence**: `L/src/gate.rs:28-36 Action::select`, `:333 judge`.
- **Existing check**: the first four rows of the table above (`L/tests/gate.rs:156, 219, 230, 259, 316`), unaudited.
- **Confidence**: high.
- **The increment**: widens it by one exact pair a project with a word, `POST /v1/intake/<word>`, and relies on the whole-target compare: `/v1/intake/<word>/`, `/v1/intake/<word>?x` and an escaped spelling of a word stay outside the table.
- **Open questions**: whether `Action::select` stays a function of two texts, which the landed cases call, is the design's to say.
#### EX-G3 one-refusal-in-a-fixed-order
- **Guarantee**: (F) Every refusal of the gate is one 403 with `Content-Length: 0` and `Connection: close`, chosen in the order unwired, direct, framing, pair, principal, bound, with no body byte read and no handler run.
- **Quantification**: every parsed head, both kinds of connection, each of the nine causes.
- **Check**: always: the answer's bytes equal the constant for every cause; the count of the connection's kind rises by one; the handler's count stands. The order is a source check: `admit` is `pub(crate)` and the outcome `Refused` carries no cause (`L/src/server.rs:261`), so no caller observes which step refused.
- **Faults and enabling state**: a head with two faults; a direct caller that sends the principal's header; a body beside a refused head.
- **Evidence**: `L/src/gate.rs:11`, `:94-113 refusal`, `:313-345 admit, judge`; `L/src/server.rs:260-261 Listener::connection`.
- **Existing check**: `gt_2_one_refusal` (two cases), `ls_3_no_read_behind_the_head`, `body_bytes_beside_the_head`, `gt_8_principal_on_verified_only` (the table above), unaudited.
- **Confidence**: high for the code. The landed source check pins the direct return ahead of the principal's lookup alone; the places of the pair, the principal and the bound are read from `judge`.
- **The increment**: must leave it unchanged. A path outside the table, a project's path on a direct connection and a word that no project holds all read these bytes, and no `Cause` is added: the helper `causes` matches the nine exhaustively (`L/tests/gate.rs:11-38`).
- **Open questions**: none.
#### EX-G4 the-bound-is-the-action-s
- **Guarantee**: (F) A declared length above the action's bound, or no declared length on an action whose bound is above 0, reads the refusal; the bounds are 1,048,576 for the intake, 4,096 for the operator and 0 for the two reads.
- **Quantification**: every request of an exact pair with one valid principal.
- **Check**: always: admitted exactly where `length <= action.bound()` and either a `Content-Length` stands or the bound is 0.
- **Faults and enabling state**: a length one past the bound; an absent length.
- **Evidence**: `L/src/gate.rs:40-46 Action::bound`, `:335-338 judge`.
- **Existing check**: the two cases of `ls_3_declared_length_on_a_verified_connection` (`L/tests/listener.rs:3838, 3910`), unaudited.
- **Confidence**: high.
- **The increment**: widens it: a project's intake endpoint takes the intake's bound. `Action::bound` matches every variant, so a new variant states its bound or the crate does not build.
- **Open questions**: one case holds `ENVELOPE_MAX` equal to `Action::Intake.bound()` (`T/tests/acceptance_p7.rs:923`) and one holds that bound at 1,048,576 (`T/src/triage/envelope.rs:407`); none would hold a second intake variant's bound equal to it.
#### EX-G5 the-table-is-a-constant-of-the-listener-crate
- **Guarantee**: (F) The set of admitted pairs is the same for every gate value: the crate's source fixes it, and no value of the service reaches it.
- **Quantification**: every `Gate`, unwired or anchored over any bundle; every start.
- **Check**: always: any two wired gates admit the same four pairs of method and target.
- **Faults and enabling state**: no fault; any configuration of the service.
- **Evidence**: `L/src/gate.rs:28-36` (an associated function with no gate state), `:221-225 Gate`, `:229, 245` (the two constructors); `T/src/serve/wire.rs:226-235 bound`.
- **Existing check**: the wired cases that end `calls == 4` (`L/tests/gate.rs:312, 372`); `the_listeners_sources_read_no_environment_branch_on_no_feature_or_test_and_print_nothing` (`L/tests/listener.rs:1467`), unaudited.
- **Confidence**: high.
- **The increment**: contradicts it by design: a start builds further pairs from the configuration. The four landed pairs stay a constant of a gate built with no word.
- **Open questions**: SD5 has the landed path read the refusal on a root where every project has a word, which the table built at the start gives (settled by SD5: the table reaches the gate by a further constructor). Criterion C6's "landed four endpoints" for one project holds only where that project has no word (SV7).
#### EX-G6 an-admission-shows-action-length-and-principal-alone
- **Guarantee**: (F) Of an admitted request a handler learns the action, the declared length and the principal, and reads at most that length of body; the target, the headers and the connection reach no handler, and `judge` alone builds an `Admission`.
- **Quantification**: every call of the handler.
- **Check**: always, as a source check: one literal builds `Admission` with three fields, `impl Admission` holds three functions, and `Handler` takes `(&Admission, &mut dyn Read)`.
- **Faults and enabling state**: none.
- **Evidence**: `L/src/gate.rs:168-190`, `:339-343`; `L/src/server.rs:74`, `:264-266`.
- **Existing check**: `gt_5_no_bypass::the_sources_build_an_admission_in_one_expression_that_admit_alone_hands_out` (`L/tests/listener.rs:1526`), unaudited.
- **Confidence**: high.
- **The increment**: widens what the action says: the action type gains one variant, a project's intake, which carries the place of the admitted path in the table (SD5). The admission keeps its three members and three functions, so that landed case keeps its bytes, and the words of Q10's second sentence that the admission "shows the action and the declared length" stand.
- **Open questions**: none.
#### EX-G7 no-handler-reads-the-principal
- **Guarantee**: (C; F for the search) The admitted principal is read by no handler and reaches no log line, error value, health field, record, spool entry or sink line.
- **Quantification**: every admitted request; every file under the root and every output of the process.
- **Check**: unreachable: no call of `Admission::principal` stands under `crates/tod/src`. Observed as always: a marker sent as the principal stands in no answer, output or file.
- **Faults and enabling state**: a principal that holds a marker; a refused body beside it.
- **Evidence**: `L/src/gate.rs:188`; a search for `principal` under `T/src` finds no line; Q-218a, Q-218c.
- **Existing check**: `ep_14_no_clear_payload::a_marker_in_a_payload_a_refused_body_and_each_header_stands_in_no_answer_output_or_text_file` (`T/tests/endpoints.rs:2449`), unaudited.
- **Confidence**: high for the search; medium for the marker case, whose reach over the stores was not audited.
- **The increment**: must leave it unchanged (reading B). The door maps the admitted endpoint and never the principal.
- **Open questions**: none.
#### EX-G8 the-front-forwards-resource-path-method-caller-and-body-alone
- **Guarantee**: (F) The front's function sends the host one request whose method is `httpMethod`, whose target is `requestContext.resourcePath`, whose one `x-tod-principal` is `requestContext.identity.userArn` and whose body is the event's; it checks neither text against a table and reads no header, path or query of the caller.
- **Quantification**: every event whose three texts are non-empty visible ASCII; every other event gives its caller 502 with nothing sent to the host.
- **Check**: always: the bytes written to the host equal the request line of those two texts, `Host`, `x-tod-principal`, `Content-Length`, `Connection: close` and the body.
- **Faults and enabling state**: an event with a line end in a text; a caller's own `x-tod-principal`; an event whose `path` differs from its `resourcePath`.
- **Evidence**: `main/crates/tod-front/src/main.rs:392-413 request`, `:415-434 relayed`; Q-548.
- **Existing check**: the three rows of the front in the table above (`main.rs:1026, 1107, 1059`; `tests/wiring.rs:267`), and `a_name_that_could_write_a_header_of_its_own_goes_nowhere` (`main.rs:1073`), unaudited.
- **Confidence**: high.
- **The increment**: relies on it. The host sees the gateway resource's own path, so each project's path stands there as a literal resource; a resource with a path variable would send its braces, which EX-G1 refuses.
- **Open questions**: the gateway's rule for a literal path part was not read.
#### EX-G9 a-direct-call-of-the-function-names-path-method-and-caller
- **Guarantee**: (F; a stated limit) A party that can invoke the function with an event of its own gets any method, resource path and caller forwarded on the front's verified connection.
- **Quantification**: at least one such event a check; the gate's own rules (EX-G1 to EX-G4) are the only bound.
- **Check**: reachable: an event with a made `userArn` and a made `resourcePath` reaches `relayed` and is written to the host. Reachable, because this is a limit to witness and no invariant to hold.
- **Faults and enabling state**: the deployment's grant to invoke or to change the function.
- **Evidence**: `main/crates/tod-front/src/main.rs:392-400`; Q-548 (`:19-20`).
- **Existing check**: `each_visible_character_stands_in_a_text_of_the_request_head` (`main.rs:1059`), unaudited; no case crosses the function and a host.
- **Confidence**: high.
- **The increment**: widens the limit's reach: such a caller now also picks the project by naming its path. The deployment unit's exposure check reads who may invoke the function.
- **Open questions**: none in the code.
#### EX-G10 the-door-appends-one-arrival-under-the-route-s-source
- **Guarantee**: (F) For each accepted body the door appends exactly one arrival, under `triage` or `intake` as the route says on a configured service and under `intake` on the other, and answers 202 `{"v":1}` only behind an append that returned.
- **Quantification**: every admitted intake post behind the settled write.
- **Check**: always: behind a 202 the routed source's last position rose by one, and the arrival there holds the decoded `id` as key, `feed.<feed>` as kind, the body byte for byte and, for a bundle, its finding as the one subject; a failed append reads 503 with 0 bytes.
- **Faults and enabling state**: a dead or failing producer handle; a body short of its length; a kill between the append and the answer; a source at its last position.
- **Evidence**: `T/src/serve/endpoints/intake.rs:22-47 answer`; `T/src/triage/route.rs:54-68 route`; `main/crates/tod-intake-spool/src/lib.rs:944 append`.
- **Existing check**: the door case (`T/tests/start/door.rs:132`); the cases of `ep_3_intake_durable_before_202` (`T/tests/endpoints.rs:904-1091`), unaudited.
- **Confidence**: high. It restates EX-T1 and EX-T3 of the catalog for the door that calls the route.
- **The increment**: widens it: for a bundle and an empty delivery the source is the admitted endpoint's project source.
- **Open questions**: `answer` and `Shown::fail` take the two-variant `route::Source`, and `T/src/serve/health.rs:503` holds two failure slots indexed by it. Each source has a position range of its own (`lib.rs:958-961`), and the spool is one file with one size budget (`lib.rs:53-58` for the two refusals of a full log and a full file; section 2.11 of #533, the table of the two sources, C; the budget's code not read), so one project's burst can make another's path read 503.
#### EX-G11 three-members-pick-between-two-sources
- **Guarantee**: (F) The source of an accepted body is a function of its members `v`, `feed` and `body` alone and is one of two; no other member, known or unknown, and no header changes it.
- **Quantification**: every accepted body; the members `id`, `port`, `source`, `at`, `task`, `correlation_id`, `subjects` and any unknown one, once or repeated.
- **Check**: always: `route(b)` names `triage` exactly where `decode(b)` is a bundle with a finding or an empty delivery, and adding or changing any other member leaves the source.
- **Faults and enabling state**: no fault; bodies with unknown members and with values nested 100,000 deep.
- **Evidence**: `T/src/triage/route.rs:8-27`, `:61-65`, `:72-83 sort`; `T/src/triage/envelope.rs:33-45 decode`, `:54-70` (the two forms refuse no unknown member).
- **Existing check**: the route's unit cases at `T/src/triage/route.rs:114, 124, 140, 167`, unaudited.
- **Confidence**: high.
- **The increment**: relies on it and must leave it unchanged: the body still picks bundle or held, and the path alone picks the project (R3, KTD4). `Source` keeps its two variants: `main/crates/tod/tests/p7/world.rs:141-147 push` matches them exhaustively.
- **Open questions**: none.
#### EX-G12 one-refused-set-in-both-modes
- **Guarantee**: (F) The door answers 400 with 0 bytes and appends nothing for the same bodies whether or not it calls the route.
- **Quantification**: every body that is not UTF-8, is no one object, holds `v` other than the integer 1, lacks or repeats `v`, `feed` or `id`, holds a feed outside 1 to 59 label bytes or an `id` outside 1 to 256 bytes.
- **Check**: always: `route(b).is_none() == arrival(b).is_none()`, and the last position of each source is unchanged across a 400.
- **Faults and enabling state**: none.
- **Evidence**: `T/src/serve/endpoints/intake.rs:54-62 arrival`; `T/src/triage/route.rs:49-60`; `T/src/serve/endpoints/mod.rs:61-67 object`.
- **Existing check**: the door case, ten refused rows; the route's cases at `route.rs:181, 196, 214`; the table case of `ep_1_intake_reads_three_members` (`T/tests/endpoints.rs:797`), unaudited.
- **Confidence**: medium: two functions hold one rule by a comment (`route.rs:49-52`), and the cases compare rows and not the two functions over one generated input.
- **The increment**: must leave it unchanged, as U2's last scenario asks. A label ahead of a whole held id would contradict it for long ids; SD6 keys a held body by a digest of the id, which fits for every admitted id.
- **Open questions**: none.
#### EX-G13 a-key-is-unique-inside-its-source
- **Guarantee**: (F) A delivery's identity is its source with its key: a repeat of a key under one source reads 202, takes a position in the spool and stores no second event or task, and the same key under another source is another event.
- **Quantification**: every pair of accepted posts with one decoded `id`; inside one source the bytes, the feed and the first event's state may differ.
- **Check**: always: for one source and key the store holds one event whose id, task, payload hash and kind equal the first's. Sometimes: one key under two sources gives two events, the witness that the namespace is the source's.
- **Faults and enabling state**: a repeat behind `Handled`; behind a restart; a repeat whose first payload was lost, which puts the blob again.
- **Evidence**: `main/crates/tod-kernel/src/intake/mod.rs:190-202, 238, 279-287`; `main/crates/tod-core/src/records/text.rs:355-378 DeliveryId`; `T/src/serve/endpoints/intake.rs:22-47` (the door reads no stored row).
- **Existing check**: the case of `ep_5_intake_repeat_is_one_event` (`T/tests/endpoints.rs:1118`), unaudited; for two sources none found.
- **Confidence**: high.
- **The increment**: relies on it. One `id` posted on two projects' paths is two deliveries, two events and, for a bundle, two tasks, and each post reads 202. Q-219f then holds inside one source, as Q-550 says.
- **Open questions**: a bundle of equal build, seed and invariant on two paths has one finding, since `finding` takes no source (`main/crates/tod-core/src/ports/failure_bundles.rs:254`).
#### EX-G14 a-held-body-stands-pending-under-intake
- **Guarantee**: (F) A body of another feed, and a `dst` body that types as neither, is stored under the source `intake` with the decoded `id` as key and no subject, takes the scope and the compartment of the `intake` cursor, and stays `Pending` with no task.
- **Quantification**: every accepted body that `sort` reads as held, on a configured service.
- **Check**: always: the event's status, task and compartment equal `Pending`, none and the compartment of `intake`; with the control in the same history that the two deliveries of `triage` end `Handled` with a task.
- **Faults and enabling state**: no fault; a configured service, whose step takes `intake` in by a page of 64 a pass and binds none.
- **Evidence**: `T/src/triage/route.rs:61-66`; `T/src/serve/run.rs:83-85, 102-105`; `main/crates/tod-kernel/src/intake/mod.rs:240`; `T/src/serve/setup.rs:33, 275`.
- **Existing check**: the case of ten deliveries (`T/tests/start/deliveries.rs:118`); `root::the_held_source_s_take_in_stores_one_page_of_64_in_a_pass` (`T/tests/start/root.rs:691`, by its name), unaudited.
- **Confidence**: high.
- **The increment**: widens the key alone, by the project's label ahead of it on a root with projects; the source, the scope, the compartment, the absent subject and the absent task must stay. A held event's project is then read from its key and from no scope.
- **Open questions**: settled by SD6 (the separator `/` and the digest of the id); a held key stored before a root's first project carries no label (SL7).

**The maps and the hand-off.**

| Fault or enabling state | Records that need it | Reached by a landed or drafted case |
|---|---|---|
| A target that holds `/`, `?`, `%HH` or `.` behind a table path | EX-G1, EX-G2 | yes for the health path (43 near misses); no for an intake path with one further segment |
| A request on a direct connection, or on an unwired gate | EX-G3 | yes (`gt_8_principal_on_verified_only`, the probes) |
| A length one past the bound; an absent length | EX-G4 | yes |
| Two gates built from two configurations | EX-G5 | no: no configuration reaches a gate today |
| A marker sent as the principal | EX-G7 | yes |
| An event made by a direct caller of the function | EX-G8, EX-G9 | at the function's unit level alone; no case crosses the function and a host |
| A dead or failing producer handle; a short body; a kill behind the append | EX-G10 | yes (`ep_3_intake_durable_before_202`, `sv_30_kills_behind_a_202`) |
| A source at its last position; a full spool file | EX-G10 | one source (`T/tests/endpoints.rs:3188`, by its name); a second source on a served root: none found |
| A body whose `source`, `port`, `task` or unknown member names another source or project | EX-G11 | yes (`T/src/triage/route.rs:114-130`) |
| One key under two sources | EX-G13 | no |
| A held body whose `id` holds 256 bytes | EX-G12, EX-G14 | on the unconfigured door alone (`T/tests/endpoints.rs:728`) |
| A post ahead of the settled write | EX-T15 of the catalog, EX-G10 | yes; a new intake variant must stand in the guard arm (`T/src/serve/endpoints/mod.rs:38`) |

Relationships, by shared mechanism (twelve records are safety; EX-G9 is a reachability record and EX-G13 holds one reachability witness; this surface promises no eventual progress, so no liveness record stands):
- EX-G1, EX-G2 and EX-G4 are steps of one function, `judge`, and EX-G3 is their one answer. EX-G5 is the record that the increment changes; where the whole-target compare of EX-G2 stays, EX-G1 to EX-G4 likely hold for the new pairs as well (suspected, unproven).
- EX-G5 and EX-G6 share the seam: the table decides and the admission tells the handler. EX-G6 governs how the door can learn the path.
- EX-G7, EX-G8 and EX-G9 share the front: what arrives, who can make it arrive, and that the host ignores the caller. Together they say that the path is the host's only sign of the project and the front's authorization its only guard.
- EX-G10, EX-G11 and EX-G12 share `route`; EX-G13 and EX-G14 share the kernel's take-in (`DeliveryId`, the cursor's scope). EX-G13 answers the panel's note on a repeat across two paths.
- Against the catalog: EX-G10 extends EX-T1 and EX-T3, EX-G12 extends EX-T2, EX-G13 extends EX-T4, EX-G14 is the "always" form of EX-T5, and EX-T15 is left as it stands.
- Handoff: the form of each new case goes to `/testing:test-strategy`, with EX-G1 to EX-G6 as table and source cases of the listener crate and EX-G10 to EX-G14 as served-root cases through `/testing:stateful-workload-design`; every check of the table above goes to `/testing:invariant-test-review`; EX-G9 is a host-run reading of the deployment unit.

### 3.3 The judgment and the sink's line, the reports read, the health document, the readers of a source, and the judge's entry verb (`EX-J1` to `EX-J13`)

Reading notes. [F] marks a fact read in the code, [C] a claim of a document, [R] a recommendation. Kernel, core and file-destination files are equal at all four heads and are cited as `main/`. Short paths: `judgment.rs`, `course.rs`, `inputs.rs` and `route.rs` stand under `b552/crates/tod/src/triage/`; `health.rs`, `run.rs`, `setup.rs`, `wire.rs`, `layout.rs`, `agent.rs`, `status.rs`, `replace.rs` and `launch.rs` under `<head>/crates/tod/src/serve/`, with `reports.rs` and `endpoints/health.rs` under its `endpoints/`; `operator.rs` and `render.rs` under `crates/tod/src/`; a bare `lib.rs` in EX-J4 is the file destination's; `router/`, `intake/`, `gate/`, `ledger/`, `tasks/`, `tools/` and `operator/mod.rs` under `main/crates/tod-kernel/src/`; `p7/`, `start/`, `endpoints.rs` and `acceptance_p7.rs` under `crates/tod/tests/`. `b550 x:n` reads `b550/<that path>:n`; with no head said, `b552`. The campaign's judge and contract stand outside the repository; EX-J13 states what they do and names no file of theirs.

**The existing checks of this surface, each unaudited.**


| Test (`b552` paths unless `b550` is said) | File | What it asserts | Status |
|---|---|---|---|
| `a_report_holds_its_three_parts_apart_in_one_written_order`, `a_suppression_holds_its_ground_and_no_part_of_a_report`, `a_reproduction_is_the_job_its_completion_and_the_exit_code` | `src/triage/judgment.rs:186, 202, 258` | the whole bytes of each verdict's payload: member order, `v` 1, hex ids | unaudited |
| `a_cause_changes_its_own_member_alone` | `judgment.rs:230` | a cause that holds quotes, braces and a member's text changes `suspected_cause` alone | unaudited |
| `the_longest_report_fits_the_bound_of_its_read` | `judgment.rs:278` | the longest `new` payload holds at most 32,768 bytes | unaudited |
| `a_report_is_one_a_finding_and_a_suppression_one_a_task` | `judgment.rs:249` | the effect kinds `report` and `verdict.<task>` | unaudited |
| `a_confirmed_report_ends_repeat_and_an_absent_one_asks_a_session` | `src/triage/course.rs:524` | `Confirmed` gives `Repeat` naming the read row's id; `Denied` a session; another state or `Busy` an exit | unaudited |
| `a_checked_act_requests_its_judgment_from_host_values` | `course.rs:558` | the act chooses the verdict; every other member is the host's | unaudited |
| `the_ids_are_derived_in_the_tasks_compartment_where_its_scope_has_another` | `course.rs:714` | the read's key takes the task's compartment, and another task's id gives the same key | unaudited |
| `an_unsettled_judgment_is_requested_again_under_its_own_kind_with_its_bytes_where_intended`, `an_intent_whose_stored_bytes_were_not_read_ends_the_run`, `an_intent_of_exactly_the_bound_is_requested_with_all_its_bytes` | `course.rs:894, 920, 940` | an `Intended` row is re-sent with its stored bytes, a `Dispatched` one with none; bytes unread, of another hash or past the bound end the run | unaudited |
| `a_replay_is_one_tool_call_and_then_one_park`, `an_open_wait_parks_ahead_of_every_other_row`, `a_session_of_the_most_calls_fits_the_turn_cap_of_the_service` | `course.rs:1011, 864, 1134` | one tool call and one park; any reply to a park ends the course; 32 calls and 4 requests fit the turn cap | unaudited |
| `acceptance::p7::report::a_known_failure_ends_repeat_with_no_second_report`, `replay::two_tasks_of_one_finding_leave_one_report` | `tests/acceptance_p7.rs:306, 621` | through a worker: the second task of a finding writes `repeat` with the first report's id, byte-exact; the report's row keeps its task | unaudited |
| `one_line_holds_these_bytes`, `lines_stand_across_open_and_a_held_key_appends_nothing` | `main/crates/tod-destination-file/tests/conformance.rs:216, 267` | the five keys of a line; a held key gains no line | unaudited |
| `the_list_holds_the_complete_lines_alone`; `a_foreign_line_keeps_its_bytes_and_a_key_of_another_form_gives_three_nulls` | `src/serve/endpoints/reports.rs:182`; `tests/endpoints/facts.rs:342` | lines are copied verbatim, a torn tail is left out; a line of any other form keeps its bytes | unaudited |
| `ep_11_health_is_the_last_pass::{ahead_of_the_settled_write_the_document_holds_every_member_and_the_files_starting, the_handler_answers_the_slots_document_with_no_store_call, the_document_holds_every_member_from_the_first_connection_and_moves_with_each_pass_alone}` | `b550 tests/endpoints.rs:1832, 1854, 1986` | the document's 15 names, an entry's 10 names, the gate's 2; the bytes of `sources` and `gate` at the document's end | unaudited |
| `of_ten_deliveries_the_two_of_triage_get_a_run_and_the_eight_others_stand_held`, `the_figures_of_a_configured_stepper_are_those_of_the_row_that_the_document_names` | `b550 tests/start/deliveries.rs:118, 308` | `sources` is `triage` then `intake`; `Stepper::figures` is the row of `intake` | unaudited |
| `an_old_event_raises_an_alert_under_triage_alone_from_the_loop_and_from_the_status_word` | `b550 tests/start/deliveries.rs:384` | the loop records the old-work note of `triage` and none of `intake`; `tod status` prints `subject=triage` alone | unaudited |
| `the_spool_word_asks_its_drain_of_both_sources` | `b550 tests/start/root.rs:623` | `replace-spool` refuses on `triage` unacknowledged, then on `intake` | unaudited |
| `a_build_without_the_feature_refuses_a_start_that_names_the_agent` | `tests/agent_absent.rs:18` | a default build ends a start with any agent name at status 1 and makes no path | unaudited |
| any `measure::<name>` | none found | none found | none |


**The records.**

Each record is `active` and `Exercised: not yet`. Type and priority stand in the guarantee's brackets. Each guarantee is a fact read at the places under Evidence; a claim or a recommendation inside a record is marked.
#### EX-J1 judgment-payload-has-one-written-form-a-verdict
- **Guarantee** (safety, high): each judgment is written as one JSON object with `verdict` first, `v` 1 second and then exactly the members of its verdict in declared order (the three forms of 2.4).
- **Quantification:** every payload that `Triage::judge` composes, over the three verdicts and both values of each optional member.
- **Check:** `payload bytes == the expected text` for a judgment built from known values; `always`, since every composition goes through `Judgment::payload` and the bytes are hashed, stored and delivered as written.
- **Faults and enabling state:** no fault; each verdict, and `reproduction` and `suspected_cause` each null and set.
- **Evidence:** `b552 judgment.rs:9, 52-79, 88`; `course.rs:190-196, 218-225, 235-239, 242-249`.
- **Existing check:** `judgment.rs:186, 202, 258`; `acceptance_p7.rs` `Case::ends` with `p7/draws.rs:143-195`; `start/peer_loop.rs:889`; `unaudited`.
- **Confidence:** high; read at the type and at byte-exact cases.
- **The increment:** widens it on a root that holds projects (trailing members) and must leave it unchanged on a root with none (C6).
- **Open questions:** whether the members stand under `v` 1 or raise it (KTD8). No code of the repository reads a judgment's `v`, so the choice binds readers outside it alone.
#### EX-J2 every-member-but-the-cause-is-a-host-value
- **Guarantee** (safety, high): the session's document chooses the act and gives at most the text of `suspected_cause`; every other byte of a judgment comes from the task row, the stored event, the stored wait with its result, or the operation row the run read.
- **Quantification:** every judgment; every document the check admits.
- **Check:** two runs over equal stored rows whose documents differ write payloads that differ in the verdict's form and in `suspected_cause` alone; `always`.
- **Faults and enabling state:** a document whose cause holds quotes, braces, another member's text or a project's name.
- **Evidence:** `course.rs:205-232 judged` (the act is `New(cause)`, `Quiet` or `Replay`); `peer/document.rs check` (read at its call site alone).
- **Existing check:** `judgment.rs:230`, `course.rs:558`; `unaudited`.
- **Confidence:** high for the course; medium for `check`, not read whole.
- **The increment:** relies on it. The new members must be host values (brief decision 3), with the case "a model text that names another project changes no member".
- **Open questions:** none.
#### EX-J3 an-unsettled-judgment-is-resent-from-its-stored-bytes-inside-the-bound
- **Guarantee** (safety, with a liveness dependence; high): a run that wakes to its own `Intended` judgment re-sends the stored bytes and never composes again, and only where they hash to the row and hold at most 32,768 bytes; a `Dispatched` one is requested with no bytes.
- **Quantification:** every wake with an own unsettled row; every composed payload.
- **Check:** the request's payload equals the stored bytes under the row's hash; `always`. The longest payload a build composes holds at most `JUDGMENT_BYTES_MAX`; `always`, since a longer one is never read back and every later wake of that task exits.
- **Faults and enabling state:** a kill or a lost reply between a judgment's intent and its confirmation; a restart under a newer build with a row that the older composed.
- **Evidence:** `course.rs:83-87 holds`, `119-125`, `156-174 resend`; `b552 inputs.rs:159-187`; `judgment.rs:278-316`; `b551 inputs.rs:90-92` (the assertion `4 * JUDGMENT_BYTES_MAX + 6 * TEXTS_MAX as u64 + 1_024 <= INPUTS_MAX`, which b552's older copy lacks).
- **Existing check:** `course.rs:894, 920, 940`; `judgment.rs:278`; `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it: a row composed before a gain keeps its landed bytes at a later wake. It must keep the bound: the longest `new` payload today is about 13.2 KB (my arithmetic: 6 x 768 escaped text bytes, 2 x 4,096 for the cause, about 380 of frame), so the members need a stated greatest length and the longest-report case must take them in.
- **Open questions:** the greatest length of a project's name in a line (an alias holds at most 256 bytes, `main/crates/tod-core/src/records/text.rs`) and the greatest count of cited projects.
#### EX-J4 a-sink-line-holds-five-keys-and-one-line-stands-for-a-key
- **Guarantee** (safety, high): the sink holds at most one complete line for an operation id, the line is the five keys with the payload as hex, and a second delivery under a held key leaves the file's bytes whatever it carries.
- **Quantification:** every `deliver` on the service's sink.
- **Check:** the count of complete lines that open with `{"key":"<id>",` is at most 1, and the file's bytes are equal before and after a `deliver` under a held key; `always`.
- **Faults and enabling state:** a second delivery behind an unknown outcome; a torn tail, which a start's repair cuts.
- **Evidence:** `main/crates/tod-destination-file/src/lib.rs:8-15, 40-51, 148-221, 267, 292-322, 373-408`.
- **Existing check:** `tests/conformance.rs:216, 267`; 533's EX-T12, EX-T13, EX-V18; `unaudited`.
- **Confidence:** high.
- **The increment:** must leave it unchanged. The new members stand inside `payload`, so the line's own keys keep their names, and the first line of a key stands: the `report` line of a finding is the first reporter's, with that task's home.
- **Open questions:** none.
#### EX-J5 the-reports-read-copies-lines-and-reads-the-key-prefix-alone
- **Guarantee** (safety, high): `GET /v1/reports` answers each complete line of the sink byte for byte in file order, and its `facts` rest on the 64 hex digits behind `{"key":"` alone.
- **Quantification:** every answer and every line of it.
- **Check:** `reports[i]` equals line `i`'s bytes and `facts[i].key` is that line's digits or null; `always`.
- **Faults and enabling state:** a line of another form; a torn tail; a failed store read (503).
- **Evidence:** `reports.rs:38-47, 55-58, 60-100, 115-130, 157-178`.
- **Existing check:** `reports.rs:182`; `tests/endpoints/facts.rs:153, 342`; 533's EX-V17, EX-T11; `unaudited`.
- **Confidence:** high.
- **The increment:** relies on it and must leave it unchanged; a longer payload changes the answer's length alone.
- **Open questions:** the reader on the deployment's side (533 L608, HA2) stands outside the repository. [C] 533 L547 says a reader ignores a member it does not know.
#### EX-J6 a-task-shares-its-delivery-events-scope-and-a-result-stands-at-its-cursor
- **Guarantee** (safety, high): the event a judgment names under `delivery.event` carries its task's scope, and the event under `reproduction.event` carries the scope of the cursor its result was taken in under.
- **Quantification:** every event bound with no correlation; every completion event.
- **Check:** `event(delivery.event).scope == task.scope`; `always`. `event(reproduction.event).scope == cursor(triage).scope`; `always` as landed.
- **Faults and enabling state:** two cursors of different scopes in one compartment, which no landed root holds; a result taken in under the root for a wait of a task in another scope.
- **Evidence:** `main/crates/tod-kernel/src/intake/mod.rs:240`; `router/mod.rs:37-41, 61-68`; `tasks/mod.rs:50-58 completes`; `b552 run.rs:448`; `b552 inputs.rs:223-227, 244-278`.
- **Existing check:** none found for the scopes; `b552 inputs.rs:494` covers the task and the compartment; `unaudited`.
- **Confidence:** high for the path read; medium that no other writer names a task.
- **The increment:** relies on it: the delivery cites the home project, and a result at the root names no project (KTD6).
- **Open questions:** an arrival can name a task (`intake/mod.rs:243`), and such an event keeps its cursor's scope; the door's and the loop's arrivals name none today.
#### EX-J7 a-repeat-is-found-by-compartment-and-finding-and-its-confirmed-row-keeps-its-scope
- **Guarantee** (safety, high): a task of a finding whose `report` operation stands `Confirmed` in the task's compartment ends `repeat` naming that operation, and the row keeps the task and the scope of the last request stored before its dispatch.
- **Quantification:** every wake of a finding's task with no own operation and no barring wait; every operation row past `Intended`.
- **Check:** `repeats.operation == derive(task.compartment, Finding, "report", destination)` and the row read is `Confirmed`; `always`. A row past `Intended` keeps `task` and `scope`; `always`. Coverage: the reporter's scope differs from the repeating task's; `sometimes`, a precondition that holds on a correct build with two scopes in one compartment.
- **Faults and enabling state:** two tasks of one finding, in order and overlapping (a row short of `Confirmed` ends the second run, `course.rs:201`).
- **Evidence:** `records/operation.rs:33-74`; `failure_bundles.rs:254-269`; `course.rs:109, 145, 186-203`; `main/crates/tod-kernel/src/ledger/mod.rs:185-196, 234-240`; `gate/mod.rs:164, 197`.
- **Existing check:** `course.rs:524, 714`; `acceptance_p7.rs:306, 621`; `unaudited`.
- **Confidence:** high in one scope; medium across two scopes of one compartment, which the code admits and no case exercises.
- **The increment:** relies on it: this is what `projects_spanned` and `cross_project_changes` count (the specification's Outcome).
- **Open questions:** an `Intended` report row takes the task and scope of a later requester (`ledger/mod.rs:234-240`); no line cites a row in that state, since the course asks for `Confirmed`.
#### EX-J8 a-triage-run-asks-one-read-at-most-one-tool-call-and-parks-once
- **Guarantee** (safety, high): a course asks one read of the report's id at a wake, asks a tool call only where its task holds no wait, and ends at whatever reply a park gets; 32 calls and 4 requests bound a run.
- **Quantification:** every wake of a finding's task; every park.
- **Check:** at most one `Read` a wake; `RunTool` only where the context's waits are empty; behind `park()` every later event gives `Exit`; `always`.
- **Faults and enabling state:** a park refused `Invalid` or `Busy`; a wait that stands completed, timed out or cancelled; a refused tool call.
- **Evidence:** `course.rs:52-72, 89-92, 105-107, 145, 213-216, 274, 279, 285`; `b552 serve/agent.rs:24-25` (`TRIAGE_REQUESTS` 36).
- **Existing check:** `course.rs:864, 1011, 1040, 1134`; `unaudited`.
- **Confidence:** high.
- **The increment:** must leave it unchanged (SD10). A derivation that maps `Case.task.scope` and the read row's `scope` through a handed table touches the three composing sites (`course.rs:190-196, 218-225, 235-239`) and no request; the table is a fourth part of the inputs' private form, so `Triage::new` keeps its signature. One that reads a Scope row through the run adds a state and a request, and moves 36 and `SESSION_CALLS_MAX + 4`.
- **Open questions:** settled by SD10: a table handed at the launch.
#### EX-J9 the-health-document-holds-fifteen-members-and-lists-the-steppers-sources-in-order
- **Guarantee** (safety, high): the document is 15 members (`v`, `status`, `reason`, `at_ms`, `host_ms`, `store_ahead_ms`, `started_at_ms`, `pid`, `mode`, `region`, `paused`, `leases_held`, `passes`, `sources`, `gate`) with one entry of ten members (`source`, `state`, `accepted`, `pending`, `oldest_pending_age_ms`, `append_failure_kind`, `append_failure_age_ms`, `unread`, `pending_after_ms`, `old_work`) for each source the stepper lists, the worker's source first, and the handler answers the bytes the loop last posted.
- **Quantification:** every posted document and every answer of `GET /v1/health`.
- **Check:** the sorted names equal `DOCUMENT`, an entry's equal `SOURCE`, and the answer's body equals the slot's bytes; `always`.
- **Faults and enabling state:** none for the form; a failed store read gives nulls inside an entry.
- **Evidence:** `b550 health.rs:405-442, 456-497, 552-559`; `b552 run.rs:146-149, 236-257`; `endpoints/health.rs:6`.
- **Existing check:** `b550 tests/endpoints.rs:1832, 1854, 1986`; `b550 start/deliveries.rs:118`; 533's EX-V15; `unaudited`.
- **Confidence:** high.
- **The increment:** widens it on a root that holds projects alone (the member `projects`) and must leave it unchanged elsewhere. It ends 533 L425 and L554 as worded.
- **Open questions:** the member's place: only the last place keeps the bytes `"sources":[..],"gate":{..}` joined. The health file is another form (8 keys, `b550 health.rs:258`, read back inside 4,096 bytes, `308, 333`) and stays.
#### EX-J10 a-source-row-has-figures-only-where-its-cursors-scope-is-a-root
- **Guarantee** (existing behavior and a limit; high): an entry reads a `state` other than `unreadable`, a `pending_after_ms` and an `old_work` only where its cursor's scope is well formed and has no parent, and its pause is read from the store's scope and that one scope.
- **Quantification:** every figures read of every listed source.
- **Check:** for a cursor whose scope has a parent, `figures_of` gives `state == "unreadable"`, a null bound and a null `old_work`; `always`, as landed.
- **Faults and enabling state:** a cursor under a child scope, which no landed root holds.
- **Evidence:** `b550 setup.rs:69-83 root_of` (line 81: `scope.parent.is_none()`); `b550 run.rs:151-171`.
- **Existing check:** `b550 start/deliveries.rs:199, 264`, on roots alone; none found for a child scope; `unaudited`.
- **Confidence:** high.
- **The increment:** contradicts KTD7's "its source's figures in the landed form" until the read admits a project's scope.
- **Open questions:** which pauses a project's entry reads: the kernel's bind walks the whole chain (`router/mod.rs:43-50`), the figures read one scope.
#### EX-J11 alerts-are-raised-and-shown-for-the-workers-first-source-alone
- **Guarantee** (safety, medium): on a configured root the loop and `tod status` raise stale-intake and old-work alerts for `triage` alone, and `tod status` prints those two kinds for no other source.
- **Quantification:** every alert period of the loop; every `status` on a judged service root that holds `triage`.
- **Check:** a note of those kinds is recorded by the loop only for `sources[0]` and by `status` only for `triage`; `always`.
- **Faults and enabling state:** a cursor past its stale bound; an event older than its bound, under each source.
- **Evidence:** `b552 run.rs:395, 413-416`; `operator.rs:211-221`; `main/crates/tod-kernel/src/operator/mod.rs:63`.
- **Existing check:** `b550 start/deliveries.rs:384`; 533's EX-V13 with L442; `unaudited`.
- **Confidence:** high.
- **The increment:** widens it: each project's source joins `triage` (KTD2), and `intake` stays out.
- **Open questions:** how `status` knows a project's source. Today it compares with the one name `triage`; a project's source id is a derived label, so the rule needs the stored rows (a cursor whose scope's parent is the triage root) or the configuration, and `tod status` on a stopped root holds no configuration.
#### EX-J12 the-spool-word-refuses-on-intake-and-triage-and-reads-no-other-source
- **Guarantee** (safety, high): `replace-spool` exchanges the spool only where `intake` and `triage` are each acknowledged to their last position, and it reads the positions of no third source.
- **Quantification:** every run of the word.
- **Check:** an exchange implies `acked == last` for both names; `always`. As a limit: a third source with `acked < last` does not stop the exchange. The word holds a third read, `left` of the two sources: where `left` of `intake` and of `triage` each read the whole range, it ends with "nothing is to replace" (`b550/crates/tod/src/serve/replace.rs:93`).
- **Faults and enabling state:** an unacknowledged delivery under each source when the word runs.
- **Evidence:** `replace.rs:71-93, 119`; `serve/status.rs:17-33`; `main/crates/tod-intake-spool/src/lib.rs:1040`.
- **Existing check:** `b550 start/root.rs:623`; the cases of `tests/serve.rs` from 12393 (not read); `unaudited`.
- **Confidence:** high.
- **The increment:** widens it (KTD2), the third read among the rest (PO-27a). Without the widening an accepted delivery of a project is retired unread, which loses an accepted event.
- **Open questions:** the word's report line and the `spool` line of `tod status` name `intake` alone; whether either changes.
#### EX-J13 no-measure-case-exists-and-a-default-build-reaches-no-configured-root
- **Guarantee** (reachability, high): today the judge's command runs 0 cases for every entry name, and no code path of a default build makes a root that holds the `triage` pair through the service's set-up.
- **Quantification:** each of the seven names; every default-build start.
- **Check:** a case named exactly `measure::<name>` runs and prints one matching line on a default build; `reachable`, and unreached today, which the judge grades `fail`.
- **Faults and enabling state:** a test target with no required feature that holds `mod measure`; a default-build road to the registration.
- **Evidence:** a search of every head for `measure::` and `mod measure`, with no hit; the campaign's judge, its entry verb as SD13 states it; `b552 Cargo.toml:32-34, 102`; `b550 agent.rs:31-59`, `layout.rs:41`, `wire.rs:133`.
- **Existing check:** none found for a measure; `tests/agent_absent.rs:18` for the refusal; `unaudited`.
- **Confidence:** high; the 0 cases are inferred from the grep, and the command was not run.
- **The increment:** widens it: three cases appear in a default build. SU1's parse, registration's check and gain stand outside the feature `agent` (KTD7); no default-build road registers the `triage` pair, so each measure test plants it by a commit of its own (section 2.4), while `agent_absent` keeps its refusal. The grade passes on any printed value, so the word `made` reaches no grade (OQ-S4).
- **Open questions:** (OQ-S4, this specification's owner) whether a made load may print a value that the campaign's own programs then compare with the entry's threshold.


**The maps and the hand-off.**


| Fault or enabling state | Records |
|---|---|
| a kill or a lost reply between a judgment's intent and its confirmation; a restart under a newer build | J3, J4 |
| two tasks of one finding in one compartment, in order and overlapping; the same under two scopes (no landed case) | J6, J7 |
| a document whose text holds a member's form or a project's name | J2 |
| the longest key, build, invariant and cause, with the longest new members | J1, J3 |
| a torn last line of the sink; a line of another form | J4, J5 |
| a cursor whose scope has a parent; stale intake or old work under a source other than the first | J9, J10, J11 |
| an unacknowledged delivery under a third source at the spool word | J12 |
| a refused park; a wait in each state; a default build with an agent name set | J8, J13 |

- **Relationships.** J1, J3, J4 and J5 are one chain: the composed bytes are the stored bytes, the line's `payload` and the reports' answer, so where J1 holds byte for byte on a root with no project, J4 and J5 need no new case there. J6 and J7 give the cited set and rest on one compartment for both projects; J2 guards both from the session, and J8 bounds how the derivation may be built. J9 to J12 share the list of sources (`Stepper.sources`, `root_of`, the name `triage` in `operator.rs` and `replace.rs`). J13 reads through J9 and J4.
- **Handoffs (step 9).** `/testing:test-strategy`: J1 and J3 (byte-exact unit cases, the longest-report bound with the new members), J2 (a table of hostile documents), J10 and J12 (the widened reads), J13 (the form of the three cases). `/testing:stateful-workload-design`: J6 and J7 under two scopes of one compartment, on the in-memory world of `acceptance_p7`. `/testing:deterministic-simulation-testing`: J7's overlapping order and J3's kill points. `/testing:invariant-test-review`: the landed cases of J4, J5, J8, J9 and J11. No record asks a production assertion.


## 4. The proposed obligations (`PO`)

Thirty-four ids of design statements for code that does not exist, of which PO-22 is withdrawn. Each has its check with its semantics, the faults and states without which the check means nothing, a falsifier (a history or stored state that would show it broken) or a legal witness (a history that shows the required situation reached), its surface and the criterion it serves. None is a discovered fact of an implementation and none is a proof. PO-1 to PO-21 come from the design pass; PO-22 to PO-26 and PO-27a to PO-27c state the rules that the specification took from the two further readers and from the code; PO-28 to PO-31 come from the fresh evaluation of section 5.4; PO-32 comes from the approval of the specification. PO-27 was split into PO-27a, PO-27b and PO-27c, which replace it. The decision files have no non-trivial invariant of their own; the landed tree tests judge them.

**Notation.** R is the triage root scope (the scope of the cursor `triage`), H the held root (the scope of the cursor `intake`), a project cursor a cursor other than `triage` and `intake` whose scope is a child of R, P the set of stored project scopes (the scopes that the project cursors name), f the function from a name to its label (SD1), project_of(id) the member of P with that id or none, N the set of names over a judgment's `home` and `cited`, and A and B two projects with made names. "A target" is a request's method and path. [F] marks a fact read in the code, [D] a claim of a document.

### PO-1 project-rows-equal-the-root
- **Obligation** Each stored project scope names R as its parent and holds R's compartment, authority and goal version, its configured share as its cap, its name as its one alias and f(name) as `name`.
- **Quantification** Every scope that a project cursor names (a project cursor is a cursor beside `triage` and `intake`), on every root, at the end of each admitted start; the fields that need no configuration also at the registration's check of `tod status` and of `tod replace-spool`. `tod pause`, `tod resume` and `tod cancel` on a stopped root open it as today with no check.
- **Check** For each p in P: `p.parent == Some(R.id)`, `p.scope == p.id`, `p.compartment == R.compartment`, `p.authority == R.authority`, `p.goal_version == R.goal_version`, `p.aliases == {n}`, `p.name == f(n)`, `p.budget.cap == share(n)`. always: the gain is the one writer of such a row. A row that differs ends `serve` `unhealthy` with `stores` ahead of serving, and the two words print the refusal with the reason `stores` and write no health file.
- **Faults and enabling state** A stored root with one field changed a case, under a scope that a project cursor names: the scope's own compartment; a further publish id; an empty publish set; a parent other than R; a second alias. A root with one project; a root with none, which has no row to judge.
- **Falsifier or legal witness** Falsifier: a gain that reuses `register` stores `CompartmentId::of(p.id)` ([F] `b550/crates/tod/src/serve/setup.rs:374`). The project's events then stand in a compartment that R's grant does not read, and a job's result at R never settles the project task's wait ([F] `main/crates/tod-kernel/src/tasks/mod.rs:50 completes` compares compartments).
- **Surface** registration and gain
- **Criterion** C5; C1 and C4 rest on it
### PO-2 one-cursor-a-project-scope
- **Obligation** A *project cursor* is a cursor beside `intake` and `triage` whose scope is a child of R. Each names a scope that passes SV1, and a root holds at most 8 of them: each has the key f(name(p)), the scope p's id and R's compartment for one p. A cursor beside the two whose scope is no child of R reads the landed count line.
- **Quantification** All SourceCursor rows and the scopes they name, at each admitted start and at the registration's check of `tod status` and of `tod replace-spool`, with no read of the configuration. A project scope with no cursor is not looked for: the gain's one commit writes both rows (PO-3), so no state that a start leaves holds one without the other (SV2).
- **Check** Each scope that a project cursor names passes the fields of PO-1 that need no configuration. always(!X) at the end of every history that the service's own writers made, for X each of: two project cursors on one scope; a project cursor whose scope breaks SV1; more than 8 project cursors; a cursor beside the two whose scope is no child of R. always, planted by a case: a project cursor whose scope breaks SV1, or a ninth, ends `serve` `unhealthy` with `stores` and equal rows, and the two words print the refusal with the reason `stores`, write no health file and leave equal rows; a cursor beside the two whose scope is R, H or no stored row reads the landed line, "the store holds another count of source cursors than one", byte for byte. Two project cursors on one scope have no refusal of their own: the gain's one commit writes a project's two rows together, each expected absent (PO-3).
- **Faults and enabling state** Each planted state written into a store by a test's own writer; a kill at the gain, which yields none of them (PO-3). Two landed cases plant a third cursor that is a copy of the cursor of `intake` and assert the count line ([F] `main/crates/tod/tests/start/root.rs:367-375`, `:664-666`, read at the default branch's tip): both keep their bytes.
- **Falsifier or legal witness** Falsifier: a check that answers a third cursor whose scope is no child of R with a new line. The two landed cases that assert the count line then change, against SV7.
- **Surface** registration and gain
- **Criterion** C5
### PO-3 gain-is-one-commit
- **Obligation** A start commits the Scope and the SourceCursor of every project it gains in one transaction, each put `Expect::Absent`, and writes no row of a project outside that transaction.
- **Quantification** Every start on a standing configured root whose configuration names a project that P lacks; a fresh root, which is made as landed and gains its projects by the same commit; every kill point and every commit fault of this record.
- **Check** After the start ends by any road, for each configured name both rows stand or neither. always. always, for each kill point and each commit fault of this record: the next start without a fault reads `healthy` with one scope and one cursor a project.
- **Faults and enabling state** A kill at the stop behind the commit, one stop point that is new ([F] `b550/crates/tod/src/serve/stop.rs:7 Stop` holds none at a gain); a store that fails before it applies, which stands for the kill ahead of the commit, and one that applies then fails, at seam 2; a kill inside the adapter's commit is SH-6's; a sound pair of the same project committed by a wrapper of the store between the gain's read and its commit; a root with one project that gains the second; a root with none that gains two.
- **Falsifier or legal witness** Falsifier: scope and cursor in two commits with a kill between. With the cursor first, the cursor names no stored row, which PO-2 refuses at every later start, so the root starts no more. With the scope first, a scope stands with no cursor, which no check looks for (SV2), and the next start mints a second scope with the same alias. Witness: a root with A; a start with A and B; a store that fails before it applies; the store holds A's pair alone; the next start stores B's pair.
- **Surface** registration and gain
- **Criterion** C5
### PO-4 refusal-leaves-rows-unchanged
- **Obligation** A start that ends ahead of the gain's commit leaves every row of the record store and every delivery of the spool as it found them and writes no line to the sink, a refusal that stands ahead of the first health write touches no path, and every refusal of the start, the listener's among them, stands ahead of the gain's commit.
- **Quantification** Each refusal of SD3 and SD4, on a fresh root (the refusals ahead of the first health write) and on a standing root that an earlier start settled, with one stored project and one to gain (every refusal); each landed refusal of the start that follows the opening of the stores; the refusal of the registration's check also from `tod status` and from `tod replace-spool`, which print it with the reason `stores` and write no health file.
- **Check** A scan of every record kind and the spool's positions are equal before and after, and the sink holds no further line; for a refusal ahead of the first health write the root holds no `var` where it held none; the one line names the key. always. The one end of a start behind the commit is a settled write of the health file that fails: it leaves the gain committed and whole, and the next start writes no row (PO-23).
- **Faults and enabling state** Each refusal in turn; a listener that fails to bind, a refused descriptor check and a stored cap that differs ([F] `b550/crates/tod/src/serve/wire.rs:161, 171 wire`), each on a start that would gain; a settled write that fails behind the gain.
- **Falsifier or legal witness** Falsifier: the gain placed beside the registration's check in `open` ([F] `b550/crates/tod/src/serve/wire.rs:266`). A bind refused at line 161 then leaves the project's rows behind a refused start.
- **Surface** registration and gain
- **Criterion** C5
### PO-5 label-is-a-function-of-the-name
- **Obligation** The label of a project is one total function of the name's bytes alone, it is neither `intake` nor `triage`, and a start refuses a configuration in which one name stands twice. Two names that give one label, a collision of 96 bits, have no refusal of their own: the gain's commit expects each row absent and ends such a start.
- **Quantification** All configurations; all orders of their entries; all words and shares.
- **Check** f(n) passes the label's rule ([F] `main/crates/tod-core/src/records/text.rs:47 check_label`: 1 to 64 bytes of `a-z`, `0-9`, `_`, `-`, `.`) and is a source id; two configurations that differ in order, words or shares alone give byte-equal `name` texts and cursor keys; f of one made name equals a literal of 26 bytes in a unit case, which pins the function's bytes for the life of a root (SD1). always. always(!X) at the end of every history that the service's own writers made, for X: two project scopes with one `name` or one alias. always: a stored label that is not the label of its alias, planted by a case, ends a `serve` start `unhealthy` with `stores` and equal rows; this refusal is the guard of the label function across builds.
- **Faults and enabling state** Two orders of one configuration over a made root; one name twice.
- **Falsifier or legal witness** Falsifier: a label that holds the entry's position. A reordered configuration looks for another cursor key, reads the stored project as absent from the configuration and refuses, or gains a second pair for one name. A second falsifier: a later build that changes the digest or its length. Every gained root then refuses at the `serve` start's check of a stored label against its alias (SD3).
- **Surface** registration and gain
- **Criterion** none: internal (it carries KTD1's "configuration order is no input")
### PO-6 stored-set-equals-configured-set
- **Obligation** Each start that reaches `healthy` leaves the stored project names equal to the configured names with equal shares, and no start removes a project or changes a stored cap.
- **Quantification** All pairs of a stored P and a configuration C, among them an empty C on a root with a project, and a build from before the increment on that root. The comparison with C is made at a `serve` start alone, since `tod status` and `tod replace-spool` hold no configuration.
- **Check** `names(P after) == names(C)`; for each n, `cap(p_n) == share(n)`; `P before ⊆ P after`. always. A start whose C lacks a stored name, or holds another share for one, is refused with the line that names the key. The earlier build's `serve`, `tod status` and `tod replace-spool` are each refused by its count of cursors ([F] `b550/crates/tod/src/serve/wire.rs:346`) and write no row of a scope or a cursor; its `pause`, `resume` and `cancel` on a stopped root open it as today (SD12). always(!X) at the end of every history that the service's own writers made, for X: a project's Scope row deleted, or its budget rewritten. always: X planted by a case ends the start `unhealthy` with `stores` and equal rows.
- **Faults and enabling state** A share raised by 1 and lowered by 1; a stored project left out; no project named on a root with one; the earlier build started on that root.
- **Falsifier or legal witness** Falsifier: a start that follows the configuration and rewrites a stored cap. A project that spent its share gets a new one at a restart, and the sum of PO-7 bounds no history.
- **Surface** registration and gain
- **Criterion** C5; C4
### PO-7 shares-sum-under-root-cap
- **Obligation** The sum of the caps of the stored project scopes is at most the root scope's stored cap.
- **Quantification** Every committed state of the record store from the first gain on.
- **Check** `Σ p.budget.cap over P <= R.budget.cap`, summed with checked addition. always: R's cap has no writer behind the first configured build ([D] L19 of issue 533; [F] `b550/crates/tod/src/serve/wire.rs:288 capped` refuses another value), a project's cap has the gain alone, and the gain's guard sums the whole configured set, which holds the stored one (PO-6).
- **Faults and enabling state** Shares that sum to the cap (admitted), to the cap plus 1 (refused) and past the range of `u64` (refused); a third project whose share passes what the first two left.
- **Falsifier or legal witness** Falsifier: a guard that sums the entries it is about to gain alone. 60 parts stored and 60 gained, of a cap of 100, pass it.
- **Surface** registration and gain
- **Criterion** C5 (the box of the refusals; SU1)
### PO-8 gain-counts-root-spend
- **Obligation** A start gains only where the sum of all configured shares and of R's spend row (settled and held; an absent row reads 0) is at most R's cap, and the gain's transaction guards R's Scope row and R's Spend row at the versions read, absent included.
- **Quantification** Every gaining start; R's spend from 0 to its cap; a hold that a dead run left.
- **Check** `Σ share + Spend(R).sum() <= R.budget.cap` at the gain's commit; a row moved between the read and the commit answers a conflict at seam 2. always at a gain. Behind the gain a task bound under R ahead of it spends on under R's own cap, so R with the projects can pass the cap by what those tasks spend behind the gain, and by no more than the sum of the shares (SL6); from SU2's build on the door appends no bundle under `triage` (PO-13).
- **Faults and enabling state** R spent k: shares of the cap less k (admitted) and of one more (refused, rows unchanged); a hold standing on R's row with `settled` under the bound; a fresh root, which has no spend row; R's Spend row or Scope row moved by a wrapper of the store between the gain's read and its commit.
- **Falsifier or legal witness** Falsifier: a guard that reads `settled` alone. The standing hold is charged behind the gain ([F] `main/crates/tod-core/src/records/spend.rs:84 sum` counts holds), and R with P passes R's cap with no backlog at all.
- **Surface** registration and gain
- **Criterion** C5 (the box of the refusals; the approval's point on the cap of a gained root)
### PO-9 path-table-is-the-configured-set
- **Obligation** The listener's table holds the three landed endpoints other than intake and exactly one POST intake target a configured project, `/v1/intake` for the project with no word and `/v1/intake/<word>` for each other, each matched byte for byte; with no project configured it holds the landed `/v1/intake` alone. The listener's action type gains one variant, a project's intake, which carries the place of the admitted path in the table; the four landed variants, the admission's three members and the landed constructors keep their form, and the table reaches the gate by a further constructor (SD5).
- **Quantification** The configurations none, one with no word, one with a word, two with one wordless, two with words; every request target.
- **Check** The gate selects the intake of project p exactly where the target equals p's. Every other target reads the one refusal's bytes and the handler's count stands ([F] `main/crates/tod-listener-https/src/gate.rs:333 judge`, `:96 refusal`; the outcome of a refusal holds no cause, [F] `main/crates/tod-listener-https/src/server.rs:261 connection`): a trailing slash, a query, a percent-encoded spelling, another case, a second segment, one word that is a prefix of another, a word that no project holds, `GET` on a project's target, and `/v1/intake` where every project has a word. The body's bound and every other refusal on a project's target equal the landed intake's. No landed case of the listener changes. always.
- **Faults and enabling state** A root where every project has a word; two words of which one is a prefix of the other; an anonymous request, a request on a direct connection and a declared length over the bound, each on each project's target.
- **Falsifier or legal witness** Falsifier: a prefix match on `/v1/intake/`. The targets `/v1/intake/b/x` and `/v1/intake/b?x` reach B's project by a target that no resource of the front equals ([F] the gate's rule for a target admits `/`, `?` and `%`, `main/crates/tod-listener-https/src/gate.rs:120-131 framing`).
- **Surface** path and door
- **Criterion** C2; C6
### PO-10 path-alone-picks-the-source
- **Obligation** The door appends an accepted bundle or empty delivery under the source of the project whose target admitted the request, which it takes from the place that the admitted action carries, and no byte of the body and no header moves it.
- **Quantification** Every body that the landed route sends to `triage`, on every project's target, over configurations whose entry order, label order and name order differ pairwise: three projects, or two projects in both entry orders with names chosen so that label order is the reverse of name order.
- **Check** For the target of p and a body b, the spool gains one delivery under f(name(p)) whose key, kind, subjects and payload equal the landed route's for b ([F] `b550/crates/tod/src/triage/route.rs:54 route`). always. Two bodies on one target never differ in source. The arrival holds no task and no correlation id, whatever members the body holds.
- **Faults and enabling state** On A's target: a body with an unknown member that names B; a bundle whose `build` is B's name; envelope members `project`, `source` and `scope`; a principal that names B's sender. The three orders of the projects (the configuration's entries, the labels and the names) set apart as the Quantification says.
- **Falsifier or legal witness** Falsifier: a door that reads a member `project` of the envelope, or the principal. A's sender then binds a task under B and spends B's share. A second falsifier: the admitted path's place read against the list in label order or in name order. A's posts then bind under B, and a case with two projects catches it for about half of the name pairs, since a label's order is a digest's.
- **Surface** path and door
- **Criterion** C2; C1
### PO-11 held-body-keeps-held-source
- **Obligation** A held body of a project's target is appended under `intake` with the key label, `/`, and the 64 lowercase hexadecimal digits of the content hash of the decoded id (SD6), the separator a byte outside the label's alphabet and the label of one length for every project, and its event holds H's scope and compartment and no task.
- **Quantification** Every body that the landed route holds, on every project's target.
- **Check** The delivery is (`intake`, f(name(p)) + `/` + hex(hash(id))), 91 bytes for every admitted id, and the map (label, id) → key is injective up to a collision of the content hash; the event's `scope` is H's id and its `task` is none. One id on two targets gives two events; one id twice on one target gives one event and one dropped repeat. always.
- **Faults and enabling state** One id on A's and on B's target; an id on A's target that itself opens with B's label and the separator; an id of 256 bytes, which reads 202 and stores an event.
- **Falsifier or legal witness** Falsifier: the raw id as the key. A's held body `x` makes B's held body `x` a dropped repeat ([F] `main/crates/tod-kernel/src/intake/mod.rs:279 witness` finds the event by source and key), so one project's sender silences the other's deliveries.
- **Surface** path and door
- **Criterion** C2 (the box of the keys; the approval's point on the held body's key)
### PO-12 event-and-task-take-the-cursor-scope
- **Obligation** Every event taken from a project's source, and the task bound from it, holds that project's scope id and R's compartment.
- **Quantification** Every delivery of every project's source; every bind of such an event.
- **Check** `Event.scope == cursor.scope == p.id` ([F] `main/crates/tod-kernel/src/intake/mod.rs:240 take_chunk`) and `Task.scope == Event.scope` ([F] `main/crates/tod-kernel/src/router/mod.rs:66 bind_event`); both compartments are R's. always. A pause on R leaves a project's event unbound, since the bind walks p's chain to R ([F] `main/crates/tod-kernel/src/router/mod.rs:46 bind_event`). No word pauses R ([F] `b550/crates/tod/src/operator.rs:276-316 set_paused` writes the store's own scope row alone), so a paused R is a row that the case plants ahead of the start. That no line of the kernel and no port changes is read by the diff of criterion C7 and is no property of this record.
- **Faults and enabling state** Two targets with one bundle each, of different findings; a paused R, planted by the case ahead of the start; a root with one project.
- **Falsifier or legal witness** Falsifier: a door that appends every project's bundle under `triage` and marks the project elsewhere. Each task binds under R, and C4 fails. Witness: a bundle on B's target; its event, its task, its run's entries and its spend row all hold B's scope id.
- **Surface** bind and spend
- **Criterion** C1; C4
### PO-13 no-new-work-under-the-root
- **Obligation** On a root that holds projects the door appends nothing under `triage`, so behind the gain R's scope gains events from job results alone.
- **Quantification** From SU2's build on: every delivery appended under `triage` behind the gain's commit; every Task row whose scope is R's id. Under SU1's build a gained root keeps the landed door (SD12), and SA3 keeps the name off a served root ahead of SU3's build.
- **Check** Over the deliveries appended behind the gain's commit, the Task rows whose scope is R are equal by id at the gain's commit and at the history's end: none of those deliveries yields a Task row of R. A bundle that `triage` accepted ahead of the gain and that stood unread at the gain is bound under R behind it (SL6) and stands outside that equality. Every event of `triage` stored behind the gain holds a correlation id (the adapter's hand-over, [F] `b552/crates/tod/src/serve/run.rs:439-448 hand_over`). always.
- **Faults and enabling state** Behind the gain, a bundle on `/v1/intake` of a root with one project without a word, and a job's result of a project's task.
- **Falsifier or legal witness** Falsifier: a door that keeps `Source::Triage` for `/v1/intake` beside a wordless project, as the landed door routes ([F] `b550/crates/tod/src/serve/endpoints/intake.rs:27-35 answer`). Bundles behind the gain then spend R's cap beside the shares.
- **Surface** bind and spend
- **Criterion** C4
### PO-14 hold-reads-own-scope
- **Obligation** A provider call of a project's task is admitted against that project's cap and spend row alone, and a project at its cap denies its own calls and no other scope's.
- **Quantification** Every reserve and settle of every task whose scope is in P; each project spent and unspent.
- **Check** A reserve of A's task writes `Spend(A)` alone ([F] `main/crates/tod-kernel/src/spend/mod.rs:56-111 reserve_placed`). With `Spend(A).sum() == cap(A)`: A's next call reads `Denied(Budget)` and stores one budget alert at A's scope ([F] `main/crates/tod-kernel/src/spend/mod.rs:130 reserve_placed`); B's call behind it is admitted and `Spend(B)` alone moves; `Spend(R)` keeps its bytes. always. sometimes, in the same history ahead of the denial: `Spend(A)` exists and `Spend(A).sum() == cap(A)`.
- **Faults and enabling state** A's cap spent: a share equal to the holds of k calls of the scripted session, k at least 1, then call k + 1, since a first reserve that is denied puts no hold and writes no Spend row (EX-R12); B's bundle posted behind it; the service killed between the two targets' bundles.
- **Falsifier or legal witness** Falsifier: a host check that sums every project's spend against R's cap at each call. A's spend then denies B.
- **Surface** bind and spend
- **Criterion** C4
### PO-15 job-result-settles-across-scopes
- **Obligation** A job's result appended under `triage` settles the wait of the project task it names exactly once, and creates no task and no spend at R.
- **Quantification** Every job result of every project's task; a result appended twice.
- **Check** The result's event holds R's scope and compartment and the wait's correlation id. The bind gives it to the wait's task where the compartments are equal; it compares the task only where the event names one, and the adapter's hand-over sets none ([F] `main/crates/tod-kernel/src/tasks/mod.rs:50-58 completes`, `main/crates/tod-kernel/src/router/mod.rs:39 bind_event`, `b552/crates/tod/src/serve/run.rs:439-448 hand_over`). The wait reads `Completed`, one event `Handled`, a repeat dropped; no Task row at R is created. always.
- **Faults and enabling state** One tool call of a project's task; a stop between the result's append and its `sent` mark.
- **Falsifier or legal witness** Falsifier: PO-1's falsifier, or the result appended under a source whose cursor holds another compartment. The bind reads `NotCorrelated` and the wait times out. Witness: case 9.11 of issue 533, run with the task under a project.
- **Surface** bind and spend
- **Criterion** none: internal (KTD2; a task that replays reaches its line through it)
### PO-16 line-members-from-stored-rows
- **Obligation** A line's home is project_of(`Task.scope`), and its named set is the home with, for a `repeat`, project_of of the scope of the operation row that `repeats.operation` names, computed by host code from stored rows and from no byte that a model wrote; the table behind project_of is read from the stored project rows at each launch and equals P.
- **Quantification** Every judgment composed by a task whose scope is a project's, of each of the three verdicts; a task of R writes the landed bytes on every root (SD10).
- **Check** `N == {project_of(Task.scope)} ∪ {project_of(o.scope) : o the operation row that a repeat names}`, with none dropped; project_of gives none for R, H and the store's scope; `project_of(delivery.event.scope)` equals the home, and `reproduction.event` stands at R, so the two reads give the names of the three rows that a judgment names (section 2.5, reading 7); `|N| <= 2`. always. project_of also gives none for an id that the table lacks, and no run ends on it: that state is unreachable, since the gain is one way and the table is read at each launch, so the scope of each row that a judgment names is R, H, the store's or a row of the table. The table, at most 8 pairs of scope id and name, is a fourth part of the inputs' private form; the course's constructor keeps its signature, the step that reads the report's operation row keeps that row's scope, and the step that composes a judgment writes the two members around the landed judgment, whose three variants keep their members ([F] `b552/crates/tod/src/triage/inputs.rs:143 snapshot`, `b552/crates/tod/src/triage/course.rs:186-195 held`, `:242-249 judge`). The service and the peer are one binary and the launch writes the file for the peer it starts, so no inputs file of the older form meets a newer peer.
- **Faults and enabling state** A repeat whose earlier operation is of the same project (N = {A}), of another (N = {A, B}), of R (N = {A}); a task of R that repeats B's operation (the landed bytes, no member), placed at seam 3 as a task of R made by the case's own writer, or at the service's entry as a bundle bound under `triage` ahead of the gain and judged behind it; a session's result document whose text names B.
- **Falsifier or legal witness** Falsifier: members copied from the session's result document. A model's text names B, and `cross_project_changes` rises with no stored row of B cited.
- **Surface** report line
- **Criterion** C1; C3
### PO-17 members-fixed-at-first-composition
- **Obligation** A line holds the members exactly where its judgment was first composed by a task whose scope is a project's, they trail the landed members, and a resend writes the stored bytes.
- **Quantification** Every line of the sink; judgments composed ahead of and behind a gain; an operation left `Intended` across a restart.
- **Check** Composed by a task of R, on any root: the payload's bytes are the landed ones. Composed by a task of a project: both members stand behind the verdict's last landed member, written around the landed judgment, whose three variants keep their members ([F] `b552/crates/tod/src/triage/judgment.rs:55 Judgment`). A resend's bytes hash to the operation's stored `payload_hash` ([F] `b552/crates/tod/src/triage/course.rs:83 holds`, `:156 resend`). always for a judgment composed ahead of the gain and sent behind it: its line holds no member on a root that holds projects. The check is placed at seam 3, where the stored row is planted; a task bound under `triage` ahead of a gain reaches the same state at the service's entry.
- **Faults and enabling state** At seam 3: a stored `Intended` row with the landed bytes, planted under a task whose scope the handed table names; the resend's payload equals the stored bytes. A line of before the gain read behind it; a root with none.
- **Falsifier or legal witness** Falsifier: a composer that derives the members again at a resend. The line's bytes and the operation's `payload_hash` part, or one task's line differs across a retry.
- **Surface** report line
- **Criterion** C6; C3
### PO-18 health-lists-stored-projects
- **Obligation** The health document holds the member `projects` exactly on a root that holds projects, from a start's first document on, with one entry a stored project that holds its name and its source's figures, in ascending order of the names' bytes, and no path word.
- **Quantification** Every document that a start serves, from its first on; every pass; every order of the configuration.
- **Check** `names(projects) == names(P)` as committed, each once and in that order; an entry's figures are those of the cursor f(name), read through a scope whose parent is R, and each entry's `state` is other than `unreadable` on a sound root (EX-J10; the box of C6): the landed read answers `unreadable` for such a scope and SU3 widens it, and an entry's pause reads R's row as well (SD11). `sources` still lists `triage` and `intake`, and on a root with projects the `accepted` of `triage` counts what `triage` took ahead of the first gain and each job result since. The 15 landed names stand ([F] `b550/crates/tod/tests/endpoints.rs:1771`); every name in a line of the sink is a name of `projects`. always. A start refused ahead of the gain shows no project that the root did not hold.
- **Faults and enabling state** A gain whose commit is refused, then a read of the document; a start stopped at the new stop ahead of the gain's commit and at the one behind it (PO-3), each with a read of the document; a root with one project whose start would gain a second and is refused ahead of the gain; two orders of one configuration; a root with none, where the member is absent and not an empty list.
- **Falsifier or legal witness** Falsifier: a list built from the configuration ahead of the gain's commit. Behind a refused commit, and in the first document of a start that a refusal then ends, the document counts a project that holds no row.
- **Surface** health and measures
- **Criterion** C3 (R5)
### PO-19 measures-count-what-is-stored
- **Obligation** `projects_onboarded` is the count of the document's `projects`, `projects_spanned` the greatest size of a line's named set over the sink's lines that the test reads, 0 with no line, and `cross_project_changes` the count of lines whose named set holds two or more, each read from the document and the sink alone and printed with `"made":true`.
- **Quantification** The made root of the three tests and of the asserting case, wired as section 2.4 says; every line of the sink.
- **Check** On C3's root (a bundle on B's target, then an equal build, seed and invariant on A's): one finding ([F] `main/crates/tod-core/src/ports/failure_bundles.rs:254 finding` takes no project), B's line `new` with N = {B}, A's line `repeat` with N = {A, B}; the reads are 2, 2 and 1. On a root with none: 0, 0 and 0. always. reachable: a line with two names arises from a repeat across projects and from nothing else in this increment. The asserting case and each measure test call one function that makes the root and returns the reading, so a root that broke fails the asserting case in the same run; the measure tests assert no threshold (SV13). The root stands on disk, wired as the landed default-build cases of the service wire one: the test plants the `triage` pair by one commit of its own, since no default-build road registers it, calls SU1's gain, appends each bundle under its project's source and steps the service's worker over a scripted runner that drives the landed course. `projects` is read from the document that the health module builds over that root, through a public function of a default build that SU3's description names: the board that posts the document is public ([F] `b552/crates/tod/src/serve/run.rs:236 new`, `:253 post`) and the composer of a listing is not ([F] `b550/crates/tod/src/serve/health.rs:460 listing`). The two members are read from the sink's lines, whose `payload` the reader decodes as a JSON value. No reader counts stored rows. The cases of the target `start` read the same members through the service's entry.
- **Faults and enabling state** A repeat across projects; equal bundles on one target (N = {A}, and the third count stays 0); a line with no member; a root with none.
- **Falsifier or legal witness** Falsifier: a reader that counts the configuration's entries, the stored Scope rows or the distinct sources of events. It reads 2 spanned where no line cites B. Witness: the history of the Check.
- **Surface** health and measures
- **Criterion** C3
### PO-20 no-project-is-the-landed-service
- **Obligation** With no project configured on a root that holds none, every stored row, every answer of the listener, every line and the health document's member names equal the landed configured service's byte for byte.
- **Quantification** Every landed case of the package `tod`, in both builds; every landed case of `tod-listener-https` and `tod-front`; a gate built with no path word selects by the landed four pairs and builds the landed `Admission`; the rows of a fresh and of a standing root.
- **Check** The landed cases pass unchanged, but for the three test lines of SV7, two landed and one a case of the draft of #551. The two `READS` arrays of the closed-list case gain the one row of `TOD_PROJECTS` ([F] `b550/crates/tod/tests/serve.rs:885`, `b550/crates/tod/tests/serve_parts.rs:657`, 17 rows each at the head read). The helper `names()` of `crates/tod/tests/start/configured.rs` gains a tenth row `None`, forced by the type's length, since the value reaches a start as a tenth member of the list of the agent's nine names; `KEYS` and `rows` of `crates/tod/tests/start/configuration.rs` keep nine rows. The unit case of the longest inputs in `crates/tod/src/triage/inputs.rs` follows the bound of SD10. The Scope and SourceCursor rows are the landed two pairs; the table is the landed four endpoints; the document holds its 15 names; a line's bytes are the landed ones. always.
- **Faults and enabling state** The projects name unset; a root with none; the agent's configuration set and unset; the name set on a service that is not configured for the agent, which reads the landed refusal of an absent needed name or, in a build without the feature, of that build.
- **Falsifier or legal witness** Falsifier: `projects` written as an empty list on every root. The landed case of the document's 15 names turns red.
- **Surface** one-project and no-project compatibility
- **Criterion** C6
### PO-21 one-project-keeps-the-landed-door
- **Obligation** With one project that has no path word, the listener holds the landed four endpoints, the door refuses exactly the bodies the landed door refuses, and every accepted bundle binds under that project.
- **Quantification** Every body of the landed route's table (case 9.1 of issue 533) on `/v1/intake`; the root's rows.
- **Check** The refused set equals the landed set row by row, a held body under an id of 256 bytes among the accepted; a bundle goes to the project's source and a held body to `intake` with the label; the root holds the landed two pairs and the project's pair. always.
- **Faults and enabling state** A root with one project; ids of 256 bytes on held bodies and on bundles; a job's result under `triage`.
- **Falsifier or legal witness** Falsifier: the route's typing used as the door's refusal on a project's target. An untyped `dst` body then reads 400 where the landed door holds it (the wrong build of SW-1 of issue 533).
- **Surface** one-project and no-project compatibility
- **Criterion** C6

### PO-22 first-gain-over-a-drained-triage
- **Withdrawn** by the approval of this specification. The record asked a refusal of the first gain while `triage` held unread or pending work. No criterion observes that refusal, its guarantee was not shown (a course that handles its delivery at the park leaves `pending` at 0 over an unfinished task), and it made a deployment's first gain depend on a root whose drain has no proven end. SL6 states the limit in its place, with its bound, and PO-29 holds the caps. SH-1 or the deployment's watch reading the triage root's spend row moved behind a gain brings the refusal back.
### PO-23 a-failed-gain-ends-the-start
- **Obligation** Every error of the gain's commit ends the start `unhealthy` with `stores`, with one commit call and no second in the process, and for an answer of unknown outcome the line says that the root may hold the projects.
- **Quantification** Every gaining start; a store that fails before it applies, that applies and then answers an error, and that answers a conflict on a cursor's key; a settled write of the health file that fails behind the gain.
- **Check** At seam 2 the gain returns an error, the store saw one commit call, a second call over the same store commits the missing pairs or nothing, and a third nothing. At seam 1 a stop behind a failed gain shows the health file `unhealthy` with `stores` and no settled write. Where the next start reads none and its own commit answers a conflict, the start after it reads `healthy`. always. A settled write that fails behind a committed gain ends the start with the gain committed and whole. Assumed: one process under the root's lock, and the adapter's commit returns behind its apply (the SQLite adapter's commit was not read). The port's contract says of `Unavailable` that a "read that lacks the puts does not prove they never land" ([F] `main/crates/tod-core/src/ports/record_store.rs:426-430 CommitError`), so the start that finds all rows or none can be one start later.
- **Faults and enabling state** The three store faults above, placed through the simulation's store at seam 2; a kill at the stop behind the commit, placed through the one new stop point of the start (PO-3). A commit of unknown outcome has no case of its own in the acceptance box: it is the box's failed commit, placed here as the store that applies and then answers an error.
- **Falsifier or legal witness** Falsifier: a retry of the commit in the process. It mints a second scope id, so only the cursor's key can refuse it, and behind a busy answer nothing tells which attempt wrote the rows.
- **Surface** registration and gain
- **Criterion** C5
### PO-24 one-id-on-two-paths-is-two-deliveries
- **Obligation** One delivery id posted on A's target and on B's target stands as two deliveries and two events, one under each project's source, and a post on A's target changes no row and no delivery of B.
- **Quantification** Every id; bundles and held bodies; either order of the two posts.
- **Check** After id K with a bundle on A and then on B: the store holds events with the delivery ids (f(A), K) and (f(B), K) and a task under each scope; A's event row is byte-equal before and after B's post. K again on A with other bytes: still one event under A, and the first body and kind stand. K with a bundle of another finding on B: B's line is its own judgment. always.
- **Faults and enabling state** One id on two targets; a repeat on one target; equal and different findings behind the one id.
- **Falsifier or legal witness** Falsifier: one key namespace across projects. A sender of A that posts B's id first makes B's own delivery read 202 and store nothing, since the first stored body stands and no fingerprint is kept.
- **Surface** path and door
- **Criterion** C2 (the panel's note on a repeated delivery id)
### PO-25 members-have-one-byte-form
- **Obligation** In a judgment that holds the members, `home` is one name and `cited` a non-empty list of distinct names in ascending byte order that holds `home`; neither is ever `null`, and the payload's `v` stays 1.
- **Quantification** Every judgment composed by a task of a project; each of the three verdicts.
- **Check** `cited` is sorted, holds no name twice, holds `home`, and each of its names is a name of the health document's `projects`; the landed members keep their names, places and value forms; the payload is at most 32,768 bytes with both members at their greatest lengths. always. The inputs file holds a table of 8 names of 201 bytes inside its bound: the bound grows from 164,368 bytes by the table's greatest length, SU3 states the figure with its arithmetic, and the compile-time assertion of the launch's draft takes the table's term in ([F] `b551/crates/tod/src/triage/inputs.rs:90-92`).
- **Faults and enabling state** A repeat across projects in either order of the two names' bytes; a repeat inside one project; names of the greatest length.
- **Falsifier or legal witness** Falsifier: `cited` in the order the rows were read. Two compositions of one judgment then differ in bytes, and a resend's bytes part from the stored `payload_hash`.
- **Surface** report line
- **Criterion** C1; C3
### PO-26 a-measure-prints-one-parsed-line
- **Obligation** Each of the three measure tests prints exactly one line on standard error, `tod-measure {"measure":"<name>","value":<n>,"made":true}`, with `value` a JSON integer, and exactly one default-build target of the package holds a case `measure::<name>`.
- **Quantification** The three names; a default build; the composed text of each line. The judge's command for each name is a second process, which seam 3 does not give.
- **Check** The in-process case checks the composed text: one line that starts `tod-measure ` and ends at the object's closing brace, whose `measure` is the name and whose `value` is a JSON integer, parsed by the judge's rule. A tree case holds the one-target rule: exactly one default-build target of the package holds a case `measure::<name>`. SU3's pull request records one run of the judge's command for each name, with `RUST_TEST_THREADS=1` and without, read with the two streams apart and joined; where the joined read fails, the line is written behind a line end. always. The tests assert no threshold: a reading of 0 prints and passes.
- **Faults and enabling state** A build with default features and one with the feature `agent`; the harness's own lines on standard output: with one test thread the harness writes `test measure::<name> ... ` with no line end ahead of the test's own output (the pretty formatter of the toolchain's test harness), so a reader that joins the two streams sees the line behind that text.
- **Falsifier or legal witness** Falsifier: the line written to standard output. Under the harness's capture setting the harness can write its own text ahead of it on one line, and the judge's rule then matches nothing.
- **Surface** health and measures
- **Criterion** C3 (SD13)
### PO-27a the-spool-word-reads-every-source-with-a-cursor
- **Obligation** `replace-spool` exchanges only where every source with a cursor is acknowledged to its last position, and reads `left` of every such source; a refusal leaves the rows.
- **Quantification** Every run of the word; every project's source; a root with one project and with two.
- **Check** An exchange implies `acked == last` for `intake`, for `triage` and for each project's source. The word ends with "nothing is to replace" only where `left` of every source with a cursor reads the whole range: the landed word reads `left` of the two landed sources ([F] `b550/crates/tod/src/serve/replace.rs:93 replaced`). A refusal leaves every row and the spool's positions equal. always.
- **Faults and enabling state** An unacknowledged delivery of a project's source at a stopped root; a spool whose only used or exhausted range is a project's.
- **Falsifier or legal witness** Falsifier: `replace-spool` reading `intake` and `triage` alone. Unacknowledged deliveries of a project's source then go with the retired spool unread, and their senders, answered 202, never send them again. With the third read left at two sources, a spool whose only used or exhausted range is a project's reads as nothing to replace and cannot be exchanged.
- **Surface** path and door
- **Criterion** the box of the readers of a source (SD7; SU2; the safety half of the former PO-27)
### PO-27b a-project-source-shows-its-alerts-and-its-failed-append
- **Obligation** Old work under a project's source raises its alert from the loop and from `tod status`; the stale alert of a project's source is read by `tod status`; the operator's `status` and the record of a failed append show under the project.
- **Quantification** Every project's source; a root with one project and with two.
- **Check** Old work under a project's source raises its alert from the loop and from `tod status`, placed as the landed case places it for `triage` (a pause, a post, the store clock advanced). The stale alert is read by `tod status` over a stopped root whose cursor's `checked_at` a case planted, since a correct loop takes each listed source in at each pass and never leaves one past its stale bound. The operator's `status` and a failed append show under the project. `tod status` with no name in its environment reads a root with projects at status 0 and shows each project's source. always.
- **Faults and enabling state** A pause, a post on a project's target and the store clock advanced; a project cursor's `checked_at` planted at a stopped root; a failed append on one project's target.
- **Falsifier or legal witness** Falsifier: a loop that raises alerts for its first listed source alone and a `status` that compares the one name `triage`, as landed ([F] `b552/crates/tod/src/serve/run.rs:395, 413-416 run`; `b552/crates/tod/src/operator.rs:211-221 status`). Old work of a project then raises no alert and shows in no word.
- **Surface** path and door
- **Criterion** the box of the readers of a source (SD7; SU2; the observability half of the former PO-27)
### PO-27c a-moved-project-cursor-takes-no-idle-wait
- **Obligation** An idle step that moved a project's cursor with deliveries left takes no idle wait.
- **Quantification** Every project's source; every step of the loop that reads idle.
- **Check** With more deliveries under a project's source than one pass takes, the step that moved its cursor is followed by the next step with no idle wait between, counted through the loop's injected wait. always. The record owns no case group: the case of the box of the readers of a source observes it.
- **Faults and enabling state** 65 deliveries under one project's source, one more than a page of a pass; no work of any task.
- **Falsifier or legal witness** Falsifier: the landed rule left as it stands, which reads the position and the flag of the first or of the last held source alone (EX-R15). A project's deliveries past the first page then wait one idle wait a page.
- **Surface** path and door
- **Criterion** the box of the readers of a source (SD7; SU2; the progress rule of the former PO-27)
### PO-28 a-project-path-waits-for-the-settled-write
- **Obligation** On every project's target a post ahead of the settled write reads 503 with 0 bytes and appends nothing.
- **Quantification** Every project's target; every start, from the listener's bind to the flag behind the settled write of the health file; a start that gains and a start that ends ahead of the gain.
- **Check** The last position of every source of the spool is equal before and after the post. always.
- **Faults and enabling state** A stop between the bind and the gain; a start whose gain is refused; a start whose gain's commit fails.
- **Falsifier or legal witness** Falsifier: the project's intake arm outside the settled guard. The landed guard is one match arm by action ([F] `b550/crates/tod/src/serve/endpoints/mod.rs:38 handler`) and the listener is bound ahead of the last refusal ([F] `b550/crates/tod/src/serve/wire.rs:161 wire`), so the gate admits a project's path ahead of the gain, and a new arm outside that guard compiles. A post then reads 202 under a source with no cursor; where the gain is then refused, the spool's positions of PO-4 differ and `replace-spool` never reads that source.
- **Surface** path and door
- **Criterion** C2; C5 (SD4; SU2)
### PO-29 total-spend-under-the-root-cap
- **Obligation** In every stored state the sum of the projects' caps and of what R had spent and held at the gain is at most R's cap, and each project spends under its own cap. Where no task of R spends behind the gain, what R and the projects have spent sums to at most R's cap.
- **Quantification** Every stored state from the first gain on. For the total: from SU2's build on, the end of every history in which no task bound under R spent behind the gain and no charge passed its hold.
- **Check** `Σ cap(p) over P + Spend(R).sum() at the gain <= R.budget.cap`, and `Spend(p).sum() <= cap(p)` for each p. always. For the total, in the histories named: `Spend(R).sum() + Σ Spend(p).sum() over P <= R.budget.cap`. always. sometimes, as the enabling state in one history: R spent above 0 ahead of the gain and each project denied at its cap. Where a task bound under R ahead of the first gain spends behind it, the total passes the cap by what that task spends and by no more than the sum of the shares (SL6); that history is a stated limit and no failure of this check.
- **Faults and enabling state** R spent above 0 ahead of the gain; each project denied at its cap; a gain at spend 0.
- **Falsifier or legal witness** Falsifier: a door that still appends a bundle under `triage` behind the gain, as a gained root under SU1's build does (SD12). R then spends on to its cap and the projects add their shares: with a cap of 100, shares of 50 and 50 and a gain at spend 0, the root can spend 200. Under SU1's build the guard is SA3 alone, and SH-1 reads R's spend row equal at the gain and at the end of SH-2.
- **Surface** bind and spend
- **Criterion** C4 (SV5; SU2)
### PO-30 the-projects-name-has-one-form
- **Obligation** A text of `TOD_PROJECTS` is admitted exactly where it is 1 to 8 entries split at single spaces, each of SD2's form, and an admitted entry's name, share and word equal the text's.
- **Quantification** Every text of the name, as a table; SU1's build, which refuses a third part, and SU2's, which admits it.
- **Check** For each row of the table the text is admitted or refused as SD2 says, and for an admitted text the parsed name, share and word equal the text's parts byte for byte. always, as a table. A refused text ends the start at status 1 ahead of any path with the one line that names `TOD_PROJECTS` (PO-4). The value reaches a start as a tenth member of the list in which the nine names of the agent's configuration reach it; set on a service that is not configured for the agent it reads the landed refusal of an absent needed name or, in a build without the feature, of that build.
- **Faults and enabling state** The rows: an empty entry from two spaces; a leading and a trailing space; the shares `0`, `+5`, `1.5`, ` 7` and 2^64; a part of 101 bytes; a name with no `/` and with two; a word with an uppercase letter, a dot, a slash and 65 bytes; a ninth entry; a third part under SU1's build; under SU2's build two entries with one word and two entries with no word, which SU1's build does not judge.
- **Falsifier or legal witness** Falsifier: a share read by a parser that admits a sign or a leading space. The texts `5` and `+5` then store one cap, so SD3's comparison of a share with the stored cap admits a text outside SD2's form. A word read with a dot or a slash names a target of another segment count than the one path segment that the front's resource holds.
- **Surface** registration and gain
- **Criterion** C5 (SD2, SD3; SU1)
### PO-31 a-project-delivery-becomes-an-event-within-one-pass
- **Obligation** Each delivery answered 202 on a project's path is one event within one pass without a fault, also with 65 deliveries on the sibling's source.
- **Quantification** Every project's source on a root with two projects; the worker's list of `triage` and each project's source in ascending order of the labels, each source with its own budget of deliveries a pass (SD7).
- **Check** Behind the 202 and one pass of the worker without a fault, the store holds one event with the delivery id (f(name(p)), key) under p's scope. reachable: this is a liveness witness over one pass and no promise of progress under faults. SL8 and SD9 stay host-read (SH-6). The record owns no case group: the case of box C1 observes it.
- **Faults and enabling state** 65 deliveries on the sibling's source, one more than a page of a pass, ahead of one delivery on the project's path; either order of the two labels.
- **Falsifier or legal witness** Falsifier: a worker's list that lacks a project's source, or one budget of deliveries a pass for all sources. The project's delivery then stays unread behind the sibling's page, and PO-12's check passes on no event. Witness: 65 bundles on B's path and one on A's, then one pass; A's event stands under A's scope.
- **Surface** bind and spend
- **Criterion** C1 (SD7; SU2)
### PO-32 the-launch-reads-the-task-scope
- **Obligation** At the handover the launch reads the task's scope row once and refuses unless its publish set is exactly the private sink's id and its read set is exactly the task's own compartment.
- **Quantification** Every launch of a task whose scope is a project's, from SU2's build on; a project scope as the gain wrote it, and one changed in the store behind the start.
- **Check** A launch under a project scope as the gain wrote it runs to its line. A launch under a project scope that holds a second read grant ends in the launch's refusal with no session started, no provider call and no spend row moved. always. The registration's check judges a project scope at a start alone (SV1), and the launch of the draft of #551 reads the task's own scope row with no walk of its parents, so the check stands at the handover.
- **Faults and enabling state** A project scope that a case gives a second read grant behind the start, ahead of that project's bundle.
- **Falsifier or legal witness** Falsifier: a launch that trusts the start's check and reads no scope row at the handover. A project scope widened behind the start then runs a session whose read set passes the compartment. Witness: where #551 lands with this check for every scope, SU2 adds no production line for it and keeps the refusal case alone, and says so.
- **Surface** bind and spend
- **Criterion** C1 (SD8; SU2; the approval's question on the launch's check)

## 5. Maps, the fresh evaluation and the skills applied

### 5.1 Each invariant, decision and criterion with its records

| Rule of the specification | Proposed obligations | Implemented claims it rests on or widens | Milestone |
|---|---|---|---|
| SV1, a project scope equals the root but for its cap and names (SD1) | PO-1, PO-5 | EX-R4, EX-R7, EX-R13 | SU1 |
| SV2, one cursor a project | PO-2, PO-3 | EX-R3, EX-R8 | SU1 |
| SV3, the path alone decides the project (SD5, SD6) | PO-9, PO-10 | EX-G2, EX-G5 to EX-G9, EX-G11 | SU2 |
| SV4, the kernel and the ports keep their bytes, and the launch's check (SD8) | PO-12, PO-15, PO-32 | EX-R9, EX-R11, EX-R14 | SU2 |
| SV5, caps (SD3, SD4) | PO-6, PO-7, PO-8, PO-13, PO-14, PO-29 | EX-R5, EX-R12 | SU1, SU2 |
| SV6, the members are host values (SD10) | PO-16, PO-17, PO-25 | EX-J1, EX-J2, EX-J6, EX-J7, EX-J8 | SU3 |
| SV7, no project, no change | PO-20, PO-21 | EX-R1, EX-R6, EX-G12, EX-J9 | SU1 to SU3 |
| SV8, a refused start writes nothing of the increment | PO-4 | EX-R2 | SU1 |
| SV9, the gain is one way (SD12) | PO-6 | EX-R3 | SU1 |
| SV10, keys do not cross projects (SD6) | PO-11, PO-24 | EX-R10, EX-G13, EX-G14 | SU2 |
| SV11, the gate is the same gate | PO-9 | EX-G1, EX-G3, EX-G4 | SU2 |
| SV12, a path word is configuration alone (SD11) | PO-18 | EX-J9 | SU2, SU3 |
| SV13, the measure tests read and judge nothing (SD13, SD14) | PO-19, PO-26 | EX-J13 | SU3 |
| SD2 and SD3, the form of `TOD_PROJECTS` and what a start refuses | PO-30, PO-4, PO-5, PO-6 | EX-R3, EX-R6 | SU1 |
| SD4, the gain, its refusal over the cap and the posts ahead of the settled write | PO-3, PO-8, PO-23, PO-28 | EX-R1, EX-R8 | SU1, SU2 |
| SD7, the worker and the readers of a source | PO-27a, PO-27b, PO-27c, PO-31 | EX-R14, EX-R15, EX-J11, EX-J12 | SU2 |
| SD11, the health member | PO-18 | EX-J9, EX-J10 | SU3 |
| SD12, stored forms | PO-6, PO-17, PO-20 | EX-R3, EX-J3, EX-J4, EX-J5 | each |

| Criterion | Obligations | Acceptance box |
|---|---|---|
| C1 | PO-10, PO-12, PO-16, PO-25, PO-31, PO-32 | C1 |
| C2 | PO-9, PO-10, PO-11, PO-24, PO-28 | C2, the body; the keys; the gate |
| C3 | PO-16, PO-17, PO-18, PO-19, PO-25, PO-26 | C3 |
| C4 | PO-6, PO-12, PO-13, PO-14, PO-29 | C4 |
| C5 | PO-1 to PO-4, PO-6, PO-7, PO-8, PO-23, PO-28, PO-30 | C5, the gain; C5, the refusals |
| The readers of a source (SD7) | PO-27a, PO-27b, PO-27c | the box of the readers of a source |
| C6 | PO-9, PO-17, PO-20, PO-21 | C6 |
| C7 | none: the repository's checks and the bench measures | C7 |

**Suspected dominance, kept as a note and not resolved.** PO-7 follows from PO-8 with PO-6, but for the refusal ahead of the first health write. EX-R10 and EX-G13 are one claim on one evidence. PO-12 restates EX-R9 and EX-R11 for a project's cursor.

### 5.2 Each fault or state of the new behavior with the obligations that need it

| Fault or state | Obligations | How a case places it |
|---|---|---|
| a kill at the stop behind the gain's commit | PO-3, PO-18, PO-23 | one new stop point of the start, as the landed stop point of the registration; the kill ahead of the commit is the store that fails before it applies (seam 2); a kill inside the adapter's commit is SH-6's |
| a store that fails a commit before it applies, applies and then fails, or answers a conflict | PO-3, PO-23 | the simulation's store under the gain as a function (seam 2); the conflict is a sound pair of the same project committed by a wrapper of the store between the gain's read and its commit |
| a project cursor whose scope has one field changed; more than 8 project cursors; a third cursor whose scope is the triage root, the held root or no stored row | PO-1, PO-2 | rows written by the case's own writer; the third cursor reads the landed count line, as the two landed cases that plant one assert |
| each refusal of the configuration and of the registration's check | PO-4, PO-5, PO-6, PO-7, PO-30 | the service's entry over a made root; the registration's check also through `tod status` and `tod replace-spool`; the form of the name as a table of texts |
| the triage root's spend at 0, under and at its cap; a standing hold | PO-8 | a spend row written by the case |
| the triage root's Spend row or Scope row moved between the gain's read and its commit | PO-8 | a wrapper of the store at seam 2 |
| a task bound under the triage root ahead of the first gain that spends behind it | PO-29 (a stated limit, SL6) | no case: SH-1 reads the triage root's spend row equal at the gain and at the end of SH-2 on the deployment |
| a project scope given a second read grant behind the start | PO-32 | a row written by the case ahead of that project's bundle |
| a post on a project's path ahead of the settled write | PO-28 | a stop between the bind and the gain; a start whose gain is refused; a start whose gain's commit fails |
| a spent cap of one project | PO-14, PO-29 | a share equal to the holds of k calls of the scripted session, k at least 1, then call k + 1 |
| the triage root spent above 0 ahead of the gain and each project denied at its cap | PO-29 | a spend row written by the case, then PO-14's placement for each project |
| a body that names the other project; a principal that names the other sender | PO-10 | the service's entry, both paths |
| entry order, label order and name order that differ pairwise | PO-10 | three projects, or two projects in both entry orders with names whose label order is the reverse of their name order |
| one delivery id on two paths; a repeat on one path | PO-11, PO-24 | the service's entry, both paths |
| a target outside the table, one word a prefix of another and `GET` on a project's target among them; an anonymous request; a direct connection | PO-9 | the listener's gate, each project's path |
| two targets with one bundle each; a paused triage root | PO-12 | the service's entry; the pause is a row that the case plants ahead of the start |
| behind the gain, a bundle on the landed path of a root with one project without a word; a job's result of a project's task | PO-13, PO-15 | the service's entry with a scripted session that asks one tool call |
| a stop between a job result's append and its `sent` mark | PO-15 | a kill of the service between the two, then a start |
| 65 deliveries on one project's source | PO-27c, PO-31 (no case group of their own: the cases of the readers' box and of C1) | 65 posts ahead of one pass; the loop's injected wait counts the idle waits |
| a repeat across projects, inside one project and of a task of the root | PO-16, PO-19, PO-25 | two bundles of one finding; the task of the root is made by the case's own writer at seam 3 |
| a model's text that names another project | PO-16 | a scripted peer's result document |
| names of the greatest length | PO-25 | two made names of 201 bytes; a table of 8 such names for the inputs' bound |
| a judgment stored ahead of a gain and sent behind it | PO-17 | at seam 3: a stored `Intended` row with the landed bytes, planted under a task whose scope the handed table names; the resend's payload equals the stored bytes. A task bound under `triage` ahead of a gain reaches the same state at the service's entry |
| a refused gain's commit and a start refused ahead of the gain, each with a read of the health document; two orders of one configuration | PO-18 | the service's entry; the stop points of the first row |
| the harness's own lines on standard output; a default build and one with the feature | PO-26 | the in-process case on the composed text; a tree case; one recorded run of the judge's command a name, with one test thread and without |
| a root with one project and no word; a root with none | PO-20, PO-21 | the landed cases, unchanged but for the three lines of SV7 |
| an unacknowledged delivery of a project's source at a stopped root; a spool whose only used or exhausted range is a project's | PO-27a | `replace-spool` over a stopped root |
| old work under a project's source; a failed append | PO-27b | a pause, a post and the store clock advanced, as the landed case places it for `triage`; a full spool |
| a stale project source | PO-27b | `tod status` over a stopped root whose cursor's `checked_at` a case planted |

### 5.3 Wrong builds by milestone, and cases not written

The wrong builds of SU2 are the list of its mutation stage, and SU4's stage plants its own (SH-6); each lane's probe plants what it chooses. A plant that turns no case red is a finding. No list is kept for SU1 and SU3: their boxes and their lane's probe carry them.

- **SU2.** Every project's bundles under one source; a prefix match of a path; the landed path left in the table where every project has a word; a door that reads a member of the envelope or the principal; the admitted path's index read against the list in label order or in name order; the project's intake arm outside the settled guard; a door that still appends a bundle under `triage` behind the gain; the held key without its label, with the label behind the id, and with the bare id behind the label; a worker's list that lacks a project's source; `replace-spool` reading two sources alone in its acknowledgment check or in its read of `left`; a host check that sums every project's spend at a call.
- **Cases not written, and what is given up.** No case starts an earlier binary on a gained root: the code at the default branch's tip shows the refusal (the check admits `intake` alone or the pair and reads one page of three cursors), and SU1's case asserts the condition that the landed check refuses. No case kills the service inside the adapter's commit: SH-6 reads it. No case reads the front's statements: SH-3 does. No case measures a pass: SH-6 records the stale alerts of the deployment's two projects under the stress stage, and a third to an eighth project has no measurement.

### 5.4 The fresh evaluation of the merged catalog

A fresh reader that saw none of the catalog's writing evaluated the merged catalog and the specification's body as they stood before the edits recorded here. It counted gaps: 1 high, 2 medium, 1 low; refinements: 1 high, 11 medium, 10 low; biases: 3 medium. Its verdict: the catalog can carry the four tickets once its findings F1 to F4 are applied; as it stood, SU2 would have shipped two unchecked behaviors on the top risk and SU1 would have met a stop condition at its first changed test.

- **F1, applied.** Three orders of the projects stand in the design (the entries, the labels, the names). PO-10 now quantifies configurations in which the three differ pairwise and checks that the arrival holds no task and no correlation id; section 5.3 holds the wrong build.
- **F2, applied as PO-28.** A post on a project's path ahead of the settled write reads 503 and appends nothing. The landed guard is one match arm by action, so a new arm outside it compiles; sections 5.2 and 5.3 hold its row and its wrong build.
- **F3, applied.** PO-13 holds from SU2's build on, PO-29 states the total spend under the root's cap, and SH-1 reads the triage root's spend row equal at the gain and at the end of SH-2.
- **F4, applied.** PO-20 names the three test lines that change (SV7) and quantifies the landed cases of the listener and of the front as well.
- **Applied as worded:** F5 (PO-14 and its row), F6 (PO-13), F7 (PO-16, PO-17 and their row, at seam 3), F8 (PO-23), F9 (PO-3), F10 (PO-27 split into PO-27a to PO-27c), F11 parts 1 and 3 and the one function of part 2 (PO-19), F12 (PO-30), F13 (PO-5), F14 (PO-26), F15, first sentence (PO-16), F19 (PO-2, PO-5, PO-6), F20 (PO-8), F21 (PO-9), F22 (PO-12), F23 (PO-18), F24 (the rows of section 5.2), F25 (PO-4), F26 (PO-25, Q8), F27 (PO-22), F28 (the note of section 5.1), F29 (SL1), and four differences of citation (PO-9, EX-R1, EX-R8, EX-J12).
- **Not taken, two.** Of F11 part 2, "each measure test fails where its own reading differs": the measure tests read and judge nothing (SV13), and the asserting case fails on a broken root through the same function. Of F15, "an unknown id ends the run": the state is unreachable, since the gain is one way and the table is read at each launch, and a new way for a run to end needs a criterion; PO-16 says why the derivation names no project for such an id.
- **Three judgments asked.** F16, no obligation stated progress: taken as PO-31, a liveness witness over one pass. F17, the two cross-project measures count a collision of findings and their root bypasses the path: taken in SL3 and in the box of C3, which reads through the service's entry. F18, the landed cases that criterion C6 leans on were judged by nobody: the approval kept them out of SU1's gate, since C6 is observed by those cases passing unchanged, and an audit of them by `/testing:invariant-test-review` is left to this specification's owner. **Behind the evaluation,** the approval of the specification withdrew PO-22 with the refusal of the first gain (SL6 states the limit), folded the cases of PO-27c and PO-31 into the box of the readers and box C1, added PO-32 for the launch's check, and cut two refusals of the registration's check that the gain's one commit already holds.

| Risk | Obligations | Claims, limits, host lines | After the edits |
|---|---|---|---|
| (a) one sender binds or spends under another project | PO-9, PO-10, PO-11, PO-12, PO-14, PO-24, PO-30 | EX-G1 to EX-G3, EX-G5 to EX-G9, EX-G11, EX-R9; SL4, SL5; SH-2, SH-3 | The order that carries a path to a source (PO-10) and the form of a word (PO-30) have records; the front's side stays host-only |
| (b) a root no build starts, or a half-written refused start | PO-1 to PO-8, PO-23, PO-28 | EX-R1 to EX-R5, EX-R8 | The label's bytes are pinned (PO-5) and the recovery holds for each kill point (PO-3); a kill inside the adapter's commit is SH-6's, and the SQLite adapter's commit stays unread |
| (c) spend past the root's cap | PO-6, PO-7, PO-8, PO-13, PO-14, PO-29 | EX-R5, EX-R12; SL6; SA3; SH-1 | The total is stated (PO-29) and PO-14's placement runs; under SU1's build the guard is SA3 with SH-1's read |
| (d) a delivery lost, dropped or doubled | PO-11, PO-13, PO-15, PO-24, PO-27a, PO-28, PO-31 | EX-R10, EX-G10, EX-G13, EX-G14, EX-J12; SL7, SA2; SH-1 | The spool word and the post ahead of the cursor have records of their own; the first gain's doubling stays a deployment's assumption (SL7) |
| (e) a line or a measure that names an unsupported project | PO-16 to PO-19, PO-25, PO-26 | EX-J2, EX-J3, EX-J6, EX-J7; SL3 | Medium: the made load is checked by the asserting case alone (SV13) |
| (f) a service with no project changes | PO-17, PO-20, PO-21 | EX-R1, EX-R6, EX-G12, EX-J1, EX-J4, EX-J5, EX-J9 | Thin: unaudited landed cases are the whole oracle (F18) |
| (g) an operator's word misreads a root with projects | PO-27a, PO-27b, PO-27c; PO-1 and PO-2 at each of the three openers | EX-R3, EX-J10, EX-J11, EX-J12; the box of the readers of a source | Three records in place of one; each reader has a check |

No test was run for the evaluation or for these edits, and each existing check stays unaudited. A path word swapped between two entries is still read by SH-2 alone (SL5).

### 5.5 The skills applied to the specification

- Routing mode: `contract-applied; nested invocation unavailable`. The router's contract and its route map were read and applied in context; each owner ran as a fresh read-only reader with the owner request.
- `/software-design:invariant-driven-domain-modeling`, the route and the required pass on the new behavior: the model of the project, the start, the gain, the post, the bind and the composition; PO-1 to PO-21; and four places where an accepted decision could not hold as worded, each resolved inside the decision (the held key's length, the one-project and no-project readings, the cap that a fresh root cannot read) but the first gain's backlog, which the approval made a stated limit (SL6).
- `/systems-design:schema-and-wire-compatibility`: the judgment and the health document stay at `v` 1 with the payload's rule stated; presence by the task's scope; the health member's place, order and first appearance; the registration's check in two parts, since `tod status` holds no configuration; the one-way gain with its copy and its order of deployment; the frozen label function.
- `/systems-design:idempotency-and-unknown-outcomes`: one id on two paths is two deliveries; the held key's digest form with one separator and one label length; one commit a gaining start; every error of that commit ends the start; the first gain's backlog, whose refusal the approval left for a stated limit (SL6); the resend across the first gain as a stated limit.
- `/testing:property-discovery-and-catalog`: sections 3.1 to 3.3, three passes, and the evaluation of section 5.4 by a reader that saw none of the writing.
- Weighed and not routed: `/systems-design:multi-tenant-fairness` (its quotas and shards are a fleet's; SL8 states what two projects share). No installed skill owns the authorization design of a path table; the security policy's rules `listener-private`, `gate-fail-closed` and `anonymous-refused`, SU2's security review and SH-3 carry it.
