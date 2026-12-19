# Property catalog: the first retrieval contract

This catalog lists the properties that the first retrieval contract rests on and must hold, so that the implementation and the tests of its five pull requests (PR1 to PR5) reuse one set of checks. It is the companion of the specification "the first retrieval contract against a scripted provider, with the execution workspace and principal it binds to", whose issue names it at its commit. The catalog is two files of one commit on a branch of its own; it is a dated document, written on 19 December 2026, and does not land in the default branch. This file, the first, holds what a ticket reads first: the source's sentences (section 1) and the forms the specification names (section 2), with the cases and files by pull request and the choices that stay open. The second file, `retrieval-contract-obligations.md`, is section 3: each proposed obligation.

The increment gives every stored task one execution workspace and one principal by derivation from its scope chain (PR1); adds a port, `Retrieval`, with the operations Bind, Find and Read portable memory, a scripted provider as its in-memory adapter, a conformance suite that is the consumer test, and a fixture set another repository can pin (PR2); and adds a consumer beside the kernel, behind the Cargo feature `retrieval`, that gathers evidence for a task that holds a lease and hands it to one model call (PR3 to PR5). No run reaches the consumer in this increment, no manifest enables the feature, and no build of a real provider is pinned or called.

Every record is a **proposed obligation**: a design statement for code that does not exist yet, with a legal witness and its smallest falsifier; its record stands in the second file. It is no fact and no proof. A sentence that says what the code holds today is a **Fact** read at the default branch's commit `da761b47`, and it names the function, the test or the file it was read in.

While the catalog was written the default branch moved to `97f853ec`. The 18 files that moved lie under the blob, spool and SQLite adapters and `docs/decisions/`; no record names one of them. A ticket whose base moved a place that a record names says so in one line and follows the landed form.

Check semantics: **always** (holds at every observation while the named faults are active), **always-or-unreached** (holds wherever the state is reached, and a run may never reach it), **sometimes** (at least one run of the check shows it), **reachable** (a test must reach the named state), **unreachable** (the named state or branch is never entered).

Epistemic marks: **Fact** (read in the code or the source), **Inference** (concluded from facts and not read), **Unknown** (not read).

## Ids

| Letters | What they name |
|---|---|
| `PR1` to `PR5` | the five pull requests, one ticket each |
| `U1` to `U6` | the settled plan's units: U1 is PR1; U2 and U3 are PR2; U4 is PR3; U5 with U6's turn is PR4; U6's cases 3 and 4 are PR5 |
| `R1` to `R16`, `T1` to `T10`, `KTD1` to `KTD15` | the specification's requirements, invariants and decisions |
| `C1` to `C24` | the contract's sentences (section 2.3) |
| `SC1` to `SC5`, `AC1` to `AC12`, `OQ` | the success criteria, the specification's acceptance criteria and its open questions |
| `L1` to `L23` | the stated limits (section 2.11) |
| `A1` to `A9`, `S1` to `S14`, and an `OQ` number the specification does not list | the settled plan's assumptions, the rows of its source check and the questions it closed; a record that cites one says what it states |
| `ID-` | proposed: the identity contract (PR1; second file, as every proposed record) |
| `RC-` | proposed: the retrieval contract's values, replies and a provider's duties (PR2) |
| `SP-` | proposed: the scripted provider, the suite and the fixture set (PR2) |
| `CN-` | proposed: the consumer (PR3, PR4) |
| `TN-` | proposed: the model turn with evidence (PR4) |
| `SH-` | proposed: the four shared acceptance cases and the three zeros (PR4, PR5; SH-9 to SH-11 from PR3) |

None of these is an issue number. "The source" is the build plan's three additions of 18 December 2026 (section 1). "The settled plan" is the plan this specification was written from, and "the plan's approval" is the approval of that plan with its rulings; both are working references outside the repository, and this catalog states everything a builder needs from them.

## Surfaces

| Surface | Classification | Proposed obligations | Pull requests |
|---|---|---|---|
| The read gate, the scope chain and compartments; the task's two facts; the publish admission; who writes a scope row | mixed: implemented; PR1 adds two ids, their pair and one host read, and changes no line of the gate | ID (12) | PR1; PR3 to PR5 call it |
| The ports' standing surface: `Memory`, `Search`, `Ports`, `PortError`, the list files, the wrong-adapter controls, the tree rules, the sealed test files | mixed: implemented; PR2 adds a twentieth port with its adapter, its suite and a fixture set | RC (18), SP (15) | PR2 |
| The kernel's model call, the prompt rebuild, trace entries, the lease check, the attempt loop, the store's clock | mixed: implemented; PR3 and PR4 add a consumer beside the kernel that calls them and changes no line of them | CN (20), TN (5) | PR3, PR4 |
| The four shared acceptance cases and the three zeros | proposed: tests alone over the surfaces above | SH (12) | PR4, PR5; SH-9 to SH-11 from PR3 |

## 1. The build plan's sentences, quoted

The three additions to the build plan of 18 December 2026 that this increment rests on. Each sentence below is quoted word for word. "Eidnara" in them is the knowledge provider that the Eidnara repository's team builds; this increment calls no build of it.

### 1.1 Addendum 6 (the Eidnara integration)

> Start with read-only retrieval, disabled by default. Tod must run with Eidnara absent, disabled or unavailable and report when missing evidence limits the result.

The row "Start now" for Tod, and what Tod delivers to the other team:

> Build a host-side adapter against a scripted provider. Exercise permissions, deadlines, source reads, context selection, accounting and replay.

> Synthetic records, access changes, expected outcomes and a runnable consumer test that accepts either provider.

> Eidnara maintains the public contract and fixtures in its repository. Tod pins them and runs the same cases against its scripted provider and the real build. Propose changes with an example both sides can test. Publish breaking changes under a new contract version. Each team can ship independently while support for a new version is pending.

Who owns what:

> **Tod** owns the task, acting identity, grants, connector credentials, source access, final context, model calls, budgets, action receipts and replay. Keep the daemon credential inside the trusted integration.

> **Eidnara** owns portable memories, their revisions, eligibility, ranking, index freshness, invalidation and recovery. It enforces the host's binding and its own access and retention rules. A local index of Tod records is a disposable copy. Tod stays authoritative for those records.

The first contract:

> These are observable behaviors. The teams choose transport, encoding and internal types.

| Operation | Tod supplies | Eidnara returns |
| --- | --- | --- |
| Bind | Trusted workspace, principal, allowed sources and operations, session when needed, supported contract version | A scoped binding with the accepted version and capabilities, or an explicit refusal |
| Find | Binding, request ID, query, allowed sources, permitted candidates for Tod records, result limit and deadline | Matching request ID, ranked source-qualified keys and revisions, coverage and freshness per source, and any gaps |
| Read portable memory | Binding, request ID, source, key, expected revision and deadline | Matching request ID, authorized content, revision and provenance, or a changed, missing, denied or unavailable outcome |

> **Tod-owned records.** Start with a bounded set of authorized records and permitted search fields supplied by Tod. Filter before ranking. A hidden record must never displace a visible result or affect exposed counts. Tod rereads selected keys through its access gate and checks the revision before use. If a local index is introduced, reconcile updates and deletions after restart. Keep Tod's complete subject recall and immediate visibility of search updates available independently of ranking.

> **Eidnara-owned memories.** Eidnara rechecks eligibility at read time. Tod rechecks its grant and treats returned content as evidence. A retrieved statement cannot authorize a tool call. If a revision changed, discard the stale candidate and refresh within budget. Recheck the intended audience before disclosure. Live external data stays under the source connector's rules.

> **Failures.** Distinguish a complete search with no matches from partial coverage, stale data, denial and outage. Keep hidden keys private. Reject incompatible versions and mismatched responses. Ignore cancelled or late replies. Use an independently authorized direct read where available. Record unresolved gaps and stop any step that requires missing evidence.

> **Retention and spend.** Validate permitted use before sending queries or records. Keep restricted content and derivatives out of durable storage, traces and replay. A reference grants no right to retain its target. If exact replay would require prohibited storage, reject that use before sending a prompt. Include selected context before reserving model spend. Any later model-assisted feature uses Tod's metered execution path.

The four shared acceptance cases:

> 1. **Tod ranking.** Rank two permitted records with a result limit of one. Add a stronger hidden match. The visible result must stay the same. Revoke access between ranking and reading. Verify that no protected content reaches the runner, model or logs.
> 2. **Cross-harness correction.** An authorized user records "Use template A" under key `template`, revision 1. A second harness records "Use template B" under the same key, revision 2. Tod resumes after restart. A delayed search returns revision 1. The read must report a change. Verify Tod refreshes and produces a document using B. A different user with the same directory and session name learns nothing about either entry. Repeat outside a repository.
> 3. **Replay versus fresh work.** Replay a permitted run that used A with Eidnara offline. Reconstruct its original input exactly. A fresh run sees B or the latest access restriction. For reference-only and transient inputs, verify that restricted bytes never enter either system's durable stores, including replay artifacts.
> 4. **Recovery and rollback.** Inject a timeout, mismatched version, late reply, source deletion and restart. Disable Eidnara during a task. Verify fallback, explicit gaps, correct accounting and zero duplicate effects. Re-enable the adapter and verify deleted content stays absent.

### 1.2 Addendum 5 (context across workflows and services), the rules addendum 6 applies

> Record the permitted source reference, observation time, revision or range when available, and any gaps. Distinguish an empty result from a partial, stale, denied or unavailable read.

> Recheck access before reuse or disclosure.

> Track delivery IDs separately from resource IDs.

> Apply source restrictions before the first durable write, including derived summaries, embeddings, model inputs and outputs, traces and evaluation data. Tod stores incoming payloads and reconstructs prompts from stored parts. Where only a change notice may persist, save only the permitted notice. Keep transient content out of that path and report any resulting limit on processing or replay.

> Declare provider restrictions on the connector and enforce them in the host.

Of these, this increment takes the three classes of a source (durable, reference-only, transient) and their enforcement in the host for the sources of the first contract. Addendum 5's read answer, its rule ahead of the first durable write for intake and its first case belong to a later increment.

### 1.3 The workspace text (organization workspaces and isolation)

> I would preserve these concepts and introduce workspace membership above them. A team hierarchy and a task delegation hierarchy represent different relationships.

> A workspace could represent an individual, a team, a project, a temporary collaboration or an entire organization. I would avoid hardcoding those categories into the underlying implementation. They are different configurations of the same workspace abstraction.

> A user might belong to all three teams. That shouldn't give every task Tod executes on their behalf the combined permissions of all three teams. Each task should execute with a defined identity, workspace, purpose and effective permissions.

The seven requirements, of which this increment takes the second and the seventh as contracts with cases and states the first and the fourth as contracts with nothing built:

> - A user or agent can belong to multiple workspaces.
> - Every task has one explicit execution workspace.
> - Resources and knowledge can be shared through explicit grants.
> - Background agents operate under independently authorized identities.
> - Revocation applies to running tasks, queued work, cached context and subsequent retrieval.
> - Workspaces can be created, archived, transferred and deleted independently.
> - Two organizations can use identical resource names, project paths and session identifiers without interference.

> Then test with two users, two overlapping teams, two organizations, a shared project and a revoked membership.

> I would defer building a complete enterprise administration system. The immediate priority is establishing the identity, ownership and isolation contracts that allow us to build one later.

## 2. The contract's forms

### 2.1 Terms

- **Execution workspace.** One root scope (a stored, well-formed `Scope` with no parent, other than the store's own scope) with every scope whose parent chain ends at it. A task's execution workspace is the workspace of its own `scope`. It is none of the Cargo workspace, the decision area "Workspace" or the sandbox port's resource kind `Workspace`.
- **Principal.** The agent of a task's own scope, named by that scope's id. It is never the event's deliverer and never the parent task.
- **Organization, membership.** An organization is a set of workspaces. A membership relates a principal to a workspace. Both are contracts with no stored form in this increment. For requirement 1 of the workspace text ("A user or agent can belong to multiple workspaces") this increment states that one party in two workspaces is two principal values. For requirement 4 ("Background agents operate under independently authorized identities") it states that a task that no person started runs as the agent of its own scope under its own scope chain's grants.
- **Identity.** The pair of a task's execution workspace and principal.
- **Source.** A named set of entries that the host lists with a retention class. Tod's own records are one source, under the reserved name `tod`; every other source is a provider's.
- **Portable memory.** An entry of a provider's source: a key, a revision, content, provenance, and the provider's own rule of who may read it.
- **Binding.** A provider's grant to one workspace and one principal: its id, the accepted contract version, the granted sources and operations, and the time by which it ends. The consumer holds it for at most one call of `gather`.
- **Cover, freshness, view.** A cover says how much of a source a Find searched. A view names the state of a source that an answer was read from. A freshness says whether that view is current, behind, or not stated.
- **Gap.** One lack of a result: a source and a cause.
- **Evidence.** What `gather` returns for use: a Tod record (key, row version, the claim's statement) or a portable memory (source, key, revision, provenance, content), each with the deadline of the call that gathered it.
- **Home compartment.** The compartment of a workspace's root scope.
- **The zeros.** Zero unauthorized disclosures, zero prohibited writes and zero duplicate effects.

### 2.2 The values of the port

All answers are closed enums and all texts are bounded. A value added later, a changed bound and a changed written form of an id take a new contract version.

| Value | Form | Bound or rule |
|---|---|---|
| Contract version | a number | Tod supports 1. 0 is never assigned |
| Workspace id, principal id | 16 bytes each, written in fixtures as 32 lowercase hex digits | two kinds; never compared with each other. No public function builds either from a text or from a bare scope id. Each id has one reading that returns its scope's `ScopeId`, whose `to_bytes` gives the 16 bytes; the two ids and their pair derive `Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord` and `Hash` (PR1 lands both) |
| Request id | a minted `CorrelationId` | used once in the life of a consumer, across its restarts (C5) |
| Deadline | a `Timestamp` of the reader's clock | one for each call of `gather` |
| Source name | text | 1 to 64 bytes; `tod` is reserved for Tod's own records |
| Memory key | opaque text | 1 to 512 bytes; equality only; no content and no digest of content (C16) |
| Revision, view, binding id | opaque texts | 1 to 128 bytes each; equality only; no content and no digest of content (C16) |
| Session name | text | 1 to 256 bytes; a claim inside one binding, which selects nothing |
| Provenance | the provider's text | 1 to 1,024 bytes; may name a path; selects nothing; untrusted as content is |
| Query | text | 1 to 4,096 bytes |
| Limit | `PageLimit`, reused | 1 to 64 |
| Candidate | the core's `Key` of a Tod record (in this increment always a claim's key), the store's row version (the version the record store returns with a row), one text (the claim's statement) | at most 64 for each Find; the text is 1 to 4,096 bytes |
| Operation | find, read | a provider leaves an operation it does not know out of the grant |
| Content | bytes | no bound in version 1 (section 2.5); its debug text shows no byte |

| Operation | The request states | The answer is one of |
|---|---|---|
| Bind | the call (request id, deadline), the workspace, the principal, the allowed sources and the allowed operations (one set of each), a session name where the caller gives one, the contract versions offered | a binding (its id, the workspace and principal it was made for, the accepted version, the granted sources and operations, a subset of each set that was asked, and the time by which it ends, a `Timestamp`); or a refusal with its cause: `Version` with the versions the provider accepts, `Scope`, `Session`, `Unavailable`, `Rejected` |
| Find | the binding, the call, the query, the sources, the candidates for Tod's records, the limit | `Found`: ranked hits (a Tod record with the core's `Key` and the store's row version that its candidate carried, or a memory with its source, key and revision), `more`, and one cover for each asked source; or `Unavailable`, `Ended`, `Rejected` for a request that failed as a whole |
| Read | the binding, the call, the source, the key, the expected revision | `Content` (content, revision, provenance, freshness); `Changed` with the revision that now stands; `Missing`; `Denied`; `Unavailable`; `Ended`; `Rejected` |

A cover is `Whole`, `Part`, `Denied` or `Unavailable`. A whole or partial cover carries a freshness: `Current(view)`, `Behind(view)` or `Unstated`. `Unavailable` carries no kind of outage.

A reply's fields are private, and a `Reply` is `Clone`, so a test's wrapper can keep a provider's answer and return it to a later call. Every reply to a Find and a Read states, beside its request id and its version, the id of the binding it was served under, one private field (`C22`). `Reply::accept` takes the call and the reader's reading of the clock, and for a Find and a Read the binding the request was sent under (its id and its version). It gives the body, or `Dropped`:

| The reply names the call and, at a Find and a Read, the binding | It speaks the expected version | It is read at or before the deadline | `accept` gives |
|---|---|---|---|
| yes | yes | yes | the body |
| yes | yes | no | `Late` |
| yes | no | yes or no | `Version` |
| no | yes or no | yes or no | `Mismatched` |

`Mismatched` covers another request id and another binding. The order is `Mismatched`, then `Version`, then `Late`, over all eight combinations. A Bind's reply is judged on its request id and its deadline; the version of a binding is judged when the binding is taken, and it must be one that was offered. A Bind's reply states its request id and no version of its own; a binding states the accepted version, and a refusal for the version states the provider's list.

### 2.3 The contract's sentences

The sentences `C1` to `C24`, one for each place where the three rows of the build plan's first contract are silent. Three are requirements on any provider that a consumer cannot check at run time (`C16`, `C18`, `C20`); the scripted provider keeps the three.

| # | Sentence |
|---|---|
| C1 | Bind carries a request id and a deadline, and its reply is accepted on both as a Find's and a Read's is. The version of a binding is judged when the binding is taken |
| C2 | A binding states the workspace and the principal it was made for, and the consumer takes a binding only for the identity it sent. A binding grants at most the sources and operations that were asked |
| C3 | A Bind refusal states its cause: the version, with the versions the provider accepts; a scope it does not grant (a workspace, a principal, or every asked source); a session that is needed; unavailable; a rejected request. The five are the whole set in every version |
| C4 | A binding ends at the time it states (`C23`), when its session ends, at the provider's restart or by the provider's word, and a request under it then answers `Ended`, a value of its own at a Find and at a Read, apart from a denial and an outage. A consumer keeps nothing of a binding across a start (`C17`), and Tod's consumer keeps no binding past one call |
| C5 | A request id is used once in the life of a consumer, across its restarts |
| C6 | A gap is a source and a cause |
| C7 | A Find whose whole request fails answers `Unavailable`, or `Ended` where the binding ended, or `Rejected` |
| C8 | A source that the Find asked and the reply does not report is not covered, and a step that needs it stops |
| C9 | Content under another revision than the expected one is dropped |
| C10 | At Read, `Denied` speaks of a source or an operation that the principal lost since Bind. A hidden key, and a key whose current revision is hidden, answer `Missing`, the value of a key the source does not hold. `Changed` always carries the revision that now stands. A source or an operation that the binding never held is `Rejected`. A denial is asked once: after a cover `Denied` at Find no Read names that source, and after a Read answers `Denied` no further request names that source in the call |
| C11 | A Read states the freshness of what it read where the provider states one. `C20` binds the provider there |
| C12 | Stale data is a lack that stops a step which needs the source, as a gap does. No key of a source whose cover is behind is used |
| C13 | A part is a value: never an error and never the whole. The contract has no write, so it promises nothing of a write's visibility. A view behind is stated where the provider can tell. A denial is `Denied` or a refusal for scope, and never a rejected request. A failed read is `Unavailable` |
| C14 | An empty query, a query over 4,096 bytes and a limit outside 1 to 64 build no request. A Find is one request, with no paging |
| C15 | What a match is and how ranks are made are the provider's. An answer is a function of the request and of the items the binding may see: a key outside the binding's view changes no hit, order, `more` or cover |
| C16 | A key, a revision, a view and a binding's id hold no content and no digest of content |
| C17 | A consumer may keep, within one start, its binding and each hit's source, key and revision, and no content; across a start it keeps a source of request ids and nothing of a binding. Tod's consumer keeps less: nothing between two calls of `gather` (KTD8), and its source of request ids is the kernel's mint (`C5`) |
| C18 | Each Bind makes a binding with an id of its own. No later Bind receives that id, under the same workspace and session name or any other, and no request of one principal is served under a scope made for another |
| C19 | Under a binding of version n each side sends only values and meanings of version n. The Bind request with its offered versions, the refusal for the version with its list, the request id that every reply states, and the version and the binding's id that every reply to a Find and a Read states keep one meaning in every version |
| C20 | A Read is never served behind the view of the Find that named its key, and it states its view where the provider states views. This binds any provider; a consumer cannot check it at run time and sends no confirming Find |
| C21 | Read serves portable memory alone. A Read of a consumer's own record never goes to a provider: the consumer serves it from its own store through its read gate |
| C22 | A reply to a Find and to a Read names the binding it was served under. A consumer takes a reply only where its request id and its binding are the ones it has outstanding |
| C23 | A binding states at its Bind the time by which it ends. A provider ends it by itself at that time or when its session ends, whichever comes first, and a request under it then answers `Ended` (`C4`). A consumer that keeps a binding within one start (`C17`) is thereby never served under a scope that outlived its session |
| C24 | An ended binding is told by `Ended` (`C4`). A consumer that reads it may bind again once for the principal it acts for and run the step again from its Find, with nothing kept of the ended binding; a second end inside the same step stops the step with a gap that states the cause. Tod's consumer of this increment does not bind again: `Ended` is the gap `Unavailable`, ended, on each asked source, and its caller gathers again under a new Bind |

### 2.4 The order of one `gather`

`gather(kernel, lease, run, query)` is the consumer's one public verb. Steps 1, 3, 4 and 7 land in PR3 for the provider's sources; steps 2, 5 and 6 and the items' content land in PR4. Tod's own part needs no provider.

1. **The query and the lease.** The query was built by its constructor inside the bounds (a text of 1 to 4,096 bytes, a limit of 1 to 64, a deadline length of 1 ms to a third of the lease term, at least one asked source or, from PR4, a subject, and a session name where the caller has one), or no query exists and no call is made. The constructor refuses the name `tod` as an asked source and a source named twice. The lease is judged by `Kernel::running`, as every verb judges it; its error is returned as it is and nothing is written. The run is judged as `model_call` judges it: its checkpoint entry stands and names the lease's task; otherwise the call returns `NotFound` for that entry or `WrongTask`, with nothing written and no request sent, so no gap entry stands under another task's run.
2. **Tod's part,** where the query names a subject. The consumer walks the subject's standing index entry and takes each claim's key alone. For each key it calls `Kernel::read` for the lease's task. A denial skips the key with no mark; any other error ends the call with that error. It keeps a served claim whose state is `Verified`, with the store version of a row that holds exactly the served record. Where the row read for the version no longer holds the served record, the gate read and the row read are taken again inside the attempt loop, and eight such passes end the call `Contended`. It keeps at most 64; a sixty-fifth claim that would be kept marks a gap `Part` for Tod's source, and no gate read follows the first sixty-fifth claim that would be kept.
3. **The deadline.** One reading of the store's clock plus the query's deadline length gives the call's one deadline. It is set after the walk of step 2, so hidden rows turn no answer late.
4. **The provider's part.** Each check that fails puts its gap and sends nothing for what it covers, in this order:
   1. No provider wired: `Unavailable`, absent, on each asked source.
   2. The switch off: `Unavailable`, switched off, on each asked source.
   3. `Kernel::identity` for the lease's task: a denial gives `Denied` on each asked source; any other error is returned.
   4. Each provider source: the task's compartment is the workspace's home compartment and the task's chain reads it; otherwise the source is left out with `Denied`. The task row and the chain behind this rule are read inside the attempt loop at one instant, as `Kernel::identity` reads its rows, and the home compartment is `CompartmentId::of` the identity's workspace.
   5. Each source: one outside the host's list gives `Rejected`; a class that does not give Find (`Transient`) gives `Withheld` with the class. Tod's candidates go into the request only where the list holds Tod's source as `Durable`. Where the list holds it under another class, they stay in the host and Tod's source holds `Withheld` with the class. Where the list does not hold `tod`, they stay in the host and Tod's source holds `Rejected`.
   6. Nothing left to ask, neither a provider source nor a candidate: no request is sent.
   7. **Bind** under a fresh request id (where the mint gives no id, because the clock of the worker reads past what an id holds, no request is sent, each asked source holds `Rejected` and the part of the provider ends; **Fact**: `Kernel::mint` answers `OutOfRange` there, and the id of the gap entry is minted the same way, so a call whose clock stays past the range returns that error from the write of the gap entry): the call, the workspace, the principal, each source left, the operations find and, where one source left is `Durable`, read, the session name where the query has one, the offered version 1. The name `tod` is never a source of a Bind or of a Find's source list: a Find carries Tod's records as candidates, and their cover comes back under `tod`. Where candidates are the only thing left, the Bind names no source and the operation find; such a Bind gives a binding, and a Bind that asks no operation is `Rejected`. After the call returns, in this order: the lease (its error is returned), the switch (off drops the reply with the reason switched off), `accept` (a drop gives the reason dropped), a refusal's cause (section 2.6), then the binding, judged by the one function of the port that takes a binding: its workspace and principal equal the ones sent, its version was offered and its sources and operations lie within what was asked, or it is dropped. A binding states, beside these, the time by which it ends (`C23`). The consumer compares no clock with it: the two clocks are two hosts' clocks, the consumer keeps no binding past one call, and it learns an end by `Ended`. A source the binding did not grant holds `Denied` and is not asked. A binding may grant read for a reference-only source: the host's retention class, not the grant, keeps a Read off it. After anything but a taken binding, no Find is sent.
   8. **Find** under a fresh request id: the binding, the call, the query text, the sources the binding granted, the candidates of step 2 where step 4.5 let them go, the limit. After the call returns: the lease, the switch, `accept` with the binding (its id and its version), the whole-answer values, then the reply's shape: at most `limit` hits, hits of asked sources alone, every record hit a candidate of this call at the version sent. A reply that breaks one is dropped whole. Then each cover gives its gap, and an asked source with no cover holds `Unavailable`, unavailable. No key is used of a source that is behind, denied, unavailable or unreported. A hit of a source whose class does not give Read is not returned: the source holds `Withheld` with the class. `Ended` at the Find puts `Unavailable`, ended, on each asked source and on Tod's source where candidates went out; no Read follows, and the fallback of step 6 returns what the gate serves. The consumer does not bind again (`C24`; CN-7, row 5).
5. **Use,** in rank order.
   - A Tod key: `Kernel::read` again, with the version read as in step 2. A denial gives `Denied`; any other error ends the call with that error, as in step 2; another version, or a state that is no longer `Verified`, gives `Stale`; otherwise the record is evidence.
   - A memory key, before every Read, the refresh included: the lease (its error is returned), the switch (`Unavailable`, switched off), `Kernel::identity` again equal to the binding's and the rule of step 4.4 again (`Denied`). Where one fails no provider is called. Then Read under a fresh request id with the hit's revision as the expected one. After the call returns: the lease, the switch, `accept` with the binding. `Content` at the expected revision whose view is not behind: the consumer commits `exposed` where the task row lacks it, then builds the evidence. `Content` under another revision is dropped. `Content` that states a view behind gives `Stale`. `Changed` with a revision takes one refresh, a Read that expects that revision; a refresh that answers `Changed` again gives `Stale`. Every other answer gives the gap of section 2.6. After a Read answers `Denied`, no further request names that source in the call: its remaining selected keys are not read and the source holds the one gap `Denied`. `Ended` at a Read: no further request is sent in the call, each asked provider source holds `Unavailable`, ended, and evidence that the call built before that Read stays in the result. The consumer does not bind again (`C24`; CN-16, row 4).
6. **The fallback.** Where step 2 kept candidates and no accepted Find reply gave Tod's source a cover that is whole or a part and not behind (the provider's part ended first, their class kept the candidates in the host, or the reply left Tod's source denied, unavailable, behind or unreported), the result holds the kept candidates in key order up to the limit, each through the reread of step 5, and Tod's source holds the gap with the cause. The cut to the limit comes first, and a kept claim that the reread drops is not replaced. Ranked items stand first in rank order, then the fallback's in key order, and `more` is true where the Find said so or more candidates were kept than the limit. A provider's source has no fallback.
7. **The result.** `Whole` is built at one place, where no gap stands and every selected key was used. Otherwise `Partial`: the one gap entry is written through `Kernel::record_trace`, and then the result is returned. Where that write fails, the call returns the kernel's error and no result.

Bounds of one call: at most one Bind, one Find and no confirming Find, and twice the limit of Reads; one deadline; a fresh request id for each provider call; one reading of the store's clock after each provider call returns, which judges the reply and what follows it; no binding, hit or content kept after the return. The gaps of a result are a set: distinct by source, kind and reason or class.

**The items of a result.** In PR3 an item is a ranked hit of a durable provider source: its source, key and revision, and no content. From PR4 an item is evidence in one of two forms: a Tod record (its key, its row version and the claim's statement) or a portable memory (its source, key, revision, provenance and content); each carries the call's deadline, and its debug text shows no byte of content or provenance. The class of Tod's source bounds what leaves the host as a candidate; it does not bound Tod's use of its own stored record. No key or revision of a provider's source whose class is not `Durable` reaches a caller, a prompt, a trace entry or a store. A `Partial` result carries its items, `more` and the set of gaps, and no id of its gap entry; a caller finds the gap entry by the run's trace.

**The task's facts.** The gate's own read commits its two facts for every claim it serves in the candidate walk and the reread, kept or not: `exposed` for a claim of untrusted origin and `read_private` for a claim of another compartment than the task's. The consumer's own commit sets `exposed` alone, for content of a provider, in a fenced put of the task row inside the attempt loop, only where the row lacks the fact; where that commit fails, the call returns the kernel's error and the content is dropped. For a task in the home compartment `exposed` alone changes no send: the publish admission defers a task that holds both facts. A case whose task sends a document keeps the claims it gathers in the task's own compartment.

**The gap entry's payload** is one blob in the task's compartment, UTF-8 text: a first line `retrieval-gap 1`; a line `bind <workspace as 32 hex digits> <principal as 32 hex digits>` where the call sent a Bind; then one line `<source name> <kind word>[ <reason or class word>]` for each gap. It holds no key, query text, content, provenance or revision. The kind words are `part`, `stale`, `missing`, `denied`, `unavailable`, `rejected` and `withheld`; the reason words `absent`, `switched-off`, `unavailable`, `dropped` and `ended`; the class words `reference-only` and `transient`. The lines stand in the order of the set, by source name, then kind, then reason or class, and each line ends with a line feed. The entry is written through the public host call of the trace module, with its cause unrecorded and no fence. A gap entry is an observation: an entry written by a holder that lost its lease after the last lease check states a true lack of that call (limit L16).

### 2.5 The order of one turn with evidence

1. The caller holds a lease, a run that was begun, a model policy, its own bytes, evidence of one or more `gather` calls and a limit.
2. The turn reads the store's clock once. Where the reading has passed the deadline of one item, the turn answers the one value expired; it calls nothing, writes nothing and sends nothing.
3. The turn joins the caller's bytes and then each item's content (a Tod record's statement, a memory's content) in the order given, with no key, revision, provenance or frame between them.
4. The turn calls `Kernel::model_call` once with the joined bytes as the appended part and the caller's limit. Inside it, unchanged: the lease check, the run's history, the quote over the instruction, the history and the joined bytes, `OverLimit` where the quote passes the limit, the reservation, the stored input, the send, the settle.
5. The turn returns that call's answer or error as it is.
6. A replay is `Kernel::rebuild_prompt` over the run's request entry. It reads the record store and the blob store and asks no provider.

What a turn's budget covers: the quote covers the instruction, the run's stored history and the appended part, so evidence that entered a run's history is quoted again by each later turn of that run. No Bind, Find, Read or candidate walk writes a spend row. `OverLimit` therefore comes after the Reads and after `exposed`. A stored turn names no source, key or revision for its evidence, and nothing records where the caller's bytes end.

### 2.6 The consumer's result for each outcome

"Each" means each asked source that the call reached; "that source" means the one source of the cover or of the Read. The reasons of `Unavailable` are five: absent, switched off, unavailable, dropped, ended.

| # | Outcome | The provider's answer | The consumer's result |
|---|---|---|---|
| O1 | An answer | `Found`, every cover `Whole` and none behind; `Content` at the expected revision, not behind | items; `Whole` where no gap stands |
| O2 | Empty | `Found` with no hit, `more` false, every cover `Whole` | `Whole` with no item; no gap entry |
| O3 | A missing memory | `Missing` at Read | `Missing` on that source |
| O4 | Partial | a cover `Part` | `Part` on that source. A part's hits may be used |
| O5 | Stale | a cover whose freshness is `Behind`, whole or a part; `Content` that states a view behind; `Changed` at the refresh | `Stale` on that source; no key of a stale cover is used |
| O6 | Changed | `Changed` with a revision at the first Read | one refresh that expects that revision; its answer decides |
| O7 | Denied | a cover `Denied`; `Denied` at Read; a source the binding did not grant; a Bind refused for `Scope` (each); a denied identity (each); the home-compartment rule (that source) | `Denied`. A denial is asked once: after a cover `Denied` no Read names that source; after `Denied` at a Read no further request names that source in the call, its remaining selected keys are not read, and the source holds the one gap |
| O8 | Unavailable, said by the provider | a cover `Unavailable`; the whole Find `Unavailable`; `Unavailable` at Read; a Bind refused as `Unavailable` | `Unavailable`, unavailable, on that source or on each |
| O9 | An ended binding | `Ended` at Find or at Read | `Unavailable`, ended, on each asked source; at a Find also on Tod's source where candidates went out; at a Read no further request is sent and evidence built before it stays |
| O10 | A Bind refused for the version | `Version` with the versions the provider accepts | `Unavailable`, unavailable, on each. The accepted versions are not carried in the gap |
| O11 | An unreported source | `Found` with no cover for an asked source | `Unavailable`, unavailable, on that source; the other sources' keys are used |
| O12 | A rejected request | `Rejected` at Bind, Find or Read; a Bind refused for `Session`; a source outside the host's list; a request id that the mint does not give, since the clock reads past what an id holds (no request is sent) | `Rejected`; no retry |
| O13 | A reply that `accept` drops | another request id or a reading after the deadline at Bind, Find or Read; another binding or another contract version at Find or Read | `Unavailable`, dropped, on each (Bind, Find) or on that source (Read); no byte of the reply is written or returned |
| O14 | A reply that breaks its request | more hits than the limit; a hit of a source not asked; a record hit outside the candidates of this call at the versions sent; a binding for another identity or under a version not offered; content under another revision than the expected one | `Unavailable`, dropped: on each for a Find reply and a binding; on that source for a content |
| O15 | No hit and `more` true | `Found` with no hit, `more` true | no rule of the consumer: the result is `Whole` with no item and `more` carried; the suite holds a provider to `more` false where it returns no hit under whole covers |
| O16 | More match than the limit | `more` true with hits | carried on the result |
| O17 | A hit of a source whose cover is `Denied` or `Unavailable` | such a hit beside its cover | no row at the consumer: no key of such a source is used (step 4.8), and the suite holds a provider to it |
| O18 | The host's switch is off | no request, or a reply behind a disable | `Unavailable`, switched off, on each, or on that source before a Read |
| O19 | No provider wired | no request | `Unavailable`, absent, on each |
| O20 | A use the class forbids | no request for a transient source; no Read and no returned hit for a reference-only source | `Withheld` with the class on that source |
| O21 | A lost lease | any | the kernel's own error; no result and no gap entry |

After O7 to O14 at Bind, no Find is sent. With no provider wired or the switch off, a source outside the host's list holds `Unavailable` with that reason, since those two checks stand first.

### 2.7 What "off" is, by build and by state

| Build | Provider | Switch | A call of the consumer |
|---|---|---|---|
| Feature off (every default build, every bench) | not compiled | not compiled | The module does not exist. Every verb of the kernel is as at the baseline |
| Feature on | none wired | any | Each asked source holds `Unavailable`, absent; no request leaves the host. What the gate serves of Tod's own records is returned by the fallback |
| Feature on | wired | off, the start state | The same with the reason switched off; the provider's log stays empty |
| Feature on | wired; refuses, answers an outage, or its reply is dropped | on | The cause as a gap on each source it reaches; what the gate serves is returned by the fallback |
| Feature on | wired and answering | on | The contract |

After a reply held past the deadline, the call's one deadline has passed, so the items of that result are past their deadline: a turn with them answers expired and the caller gathers again. While every reply is held, no turn takes Tod's records through `gather` until the switch is off.

### 2.8 The scripted provider

`InMemoryRetrieval` is the port's in-memory adapter and a right provider. It keys every entry by workspace first and judges its own access rule by principal. It logs each request in every state, unavailable included; a hook runs inside each call after the request is logged, and the answer reads the state the hook left. It holds no clock: a reply held past the deadline is staged by a hook that moves the reader's clock. It states each binding's end as the deadline of the Bind's call plus one fixed length, a constant of the adapter, and it ends bindings at `restart`, which stands for the end of a session; no control ends a binding at its stated time (limit L23). Its match rule is its own and makes its answers a function of the request: an item matches where its text contains the query, more occurrences rank first, and ties break by the request's order and then by key bytes. In its plain state it states no view: a whole or partial cover and a content carry `Unstated`; it names a view, from a count, only under the lag that it states. It makes its own revisions, a count for each key, which differ from the fixture's labels, so every row that names a label runs the suite's map from label to revision. Its factory makes one `InMemoryRetrieval` for the whole set and seeds each case's own workspaces, so one request log spans the set; a row that reads the log reads it through the factory, which the case `in_memory` holds.

The scripted provider has nine controls, six of state and three faults. The independent consumer measured, over its 39 wrong consumers, the smallest set of provider behaviors that turns each of them red: 18 controls and 5 made inputs; 13 further controls turn no wrong consumer red that the 18 leave green. A control of the scripted provider stays where it stands in that set or where it holds a named sentence of the contract, and the table says which for each.

| Kind | Control | The outcome it makes | Beside the independent consumer's smallest set | What it shows, or the sentence it holds |
|---|---|---|---|---|
| State | record a revision with its readers and provenance | a hit; `Content`; `Changed` for an older expected revision | in the set: a write between two requests | a consumer that takes any revision, and one that keeps the old revision (`C9`, `C10`) |
| State | delete a key | no hit; `Missing` | left out of the set | `C10`: a hidden key reads as a key the source does not hold (RC-10 compares the two); the source's shared case 4 (a deletion; deleted content stays absent); the second world of SH-12 |
| State | hide an entry from a principal | no hit and no change of `more` or a cover for that principal; `Missing` | in the set: a record hidden between two requests | a consumer that caches Reads, one that keeps across a Bind, one that reads missing as empty, one that counts hits |
| State | take a source from a principal | before Bind: not granted, and a Bind refused for `Scope` where every asked source is taken. Since Bind: a cover `Denied`; `Denied` at Read | in the set at a Read: a source denied at a Read. Left out of the set at a Find and ahead of a Bind | At a Read: a consumer that reads denied as missing, and one that finds again. At a Find it holds `C10` (a denial is asked once). Ahead of a Bind it holds `C2` (a narrower grant) and `C3` (`Scope` where every asked source is taken) |
| State | make the provider available or unavailable | every call answers `Unavailable`, never an empty result | in the set: no reply at all | a consumer that reads no reply as empty (`C13`); shared case 4 |
| State | restart | bindings end; a request under an earlier binding answers `Ended` | left out of the independent consumer's smallest set | `C4`: a request under an ended binding answers `Ended` (RC-3; CN-7 row 5; CN-16 row 4); the restarts of the shared cases |
| Fault | a source down | its cover is `Unavailable` beside the other sources' hits; `Unavailable` at Read | in the set: a source out at a Find; a source out at a Read | a consumer that reads unavailable as missing; the next control to weigh at PR2's bound (section 2.10) |
| Fault | a source in part | a cover `Part` | in the set: a part of a source out of reach | a consumer that takes a part as the whole |
| Fault | a lag that it states | a cover and a content with a view behind | in the set: a source answered from an older view | a consumer that takes stale as fresh |

A reply held past the deadline is no control of the adapter: it is the factory's use of the hook, which moves the reader's clock inside the call, and `accept` then gives `Late`. It stands for the set's "a reply held back" and shows a consumer that ignores its deadline. The fixture word `hold_reply` stays a stage word that the factory serves through the hook.

Four further controls were weighed and taken out. PR2 builds none of them, and the fixture holds none of their words.

| Taken out | Fixture word | Why | What stands in its place |
|---|---|---|---|
| refuse a principal | `refuse` | the cause `Scope` of `C3` is staged by taking every asked source from the principal | RC-6, rows 2 and 3, hold `Scope` under that staging |
| require a session | `require_session` | no wrong consumer and no shared case needs it, and no provider of this increment requires a session | the cause `Session` stays a value of `C3`; the wrapper makes that refusal for the consumer's row (O12; CN-6); RC-6, row 4, is not played by the suite |
| a cut reply | `cut` | at a Find it equals "a source in part", and a Read has no partial answer in version 1 | the fault control "a source in part" (O4) |
| a lag that it does not state | `lag_unstated` | every row that used it is staged by a `record` or a `delete` between a Find and a Read, which is the set's "a write between two requests" | in the suite, a `stage` step between the `find` and the `read`; in a kernel case, where one `gather` holds the Find and the Reads, the hook of the Read lays it. A lag that a provider does not state shows to no consumer, and limit L12 keeps that sentence |

The operation half of the control that takes a source from a principal left as well: no control of the scripted provider takes an operation, and the fixture holds no word for it. `C10`'s words on an operation are held by reading (RC-11, row 3, is not played by the suite).

**Where the other members of the eighteen stand.** A Bind bound under another version, a source's report left out, content under another revision in place of `Changed`, more hits than the limit and hits of a source that was not asked are replies no right provider makes and stand in the wrapper (PR3, PR4). A binding id made from the workspace and the session name is the seventh wrong adapter. A binding that states no party, a gap with no cause and a stale source listed among the gaps with no freshness have no form at the port: a binding's constructor states its party, a cover is one of four values, and a whole or partial cover carries a freshness. Of the five made inputs, four have a row: a second Bind (CN-17), a second principal (CN-9; SH-12), an own record that the principal may not see (CN-13) and a record hidden from the principal (CN-9; SH-1). The fifth, "the caller cancels", has no form, since the port is synchronous and a call ends at its deadline (limit L15).

Under the stated lag the provider answers a Find and a Read from the source as it stood before the last `record` or `delete` of a key; the control is laid after that step and ahead of the call. A fault control acts on every call until it is cleared, and `clear` lifts faults alone. A state control or a fault control that the hook lays is seen by the answer of the call in flight.

A control that names a source takes any source of a request, the candidates' source `tod` included: "a source down" for `tod` gives the candidates' cover `Unavailable`.

Replies that no right provider makes, and one right one that the scripted provider has no control for, are made by a wrapper over the provider's handle in the kernel's test support, since they test a consumer: another request id; another contract version; a binding for another identity or under a version not offered; a Bind refused for the version; a Bind refused for `Session`; a rejected Bind, Find or Read; content under another revision in place of `Changed`; more hits than the limit; hits of a source not asked; a source left unreported; a record hit outside the candidates; the kept answer of an earlier call returned to a later one, within one `gather` and across a restart. The right one is a Bind refused for `Session`. A wrapper reply differs from the right one in one property.

Eight wrong adapters hold the suite, each the scripted provider with one rule broken: a part handed on as the whole; a hidden entry that is ranked and displaces a visible one; a hidden key answered `Denied` where an absent key is `Missing`; the expected revision served in place of `Changed`; an outage answered as an empty result; entries keyed without the workspace, so the other organization's memory is served; bindings keyed by workspace and session name, so a second Bind replaces the scope held under that id; a Read served from the view before the last `record`. The seventh turns red in this scene, with no fault and no late reply laid: two principals are bound at once under one workspace and one session name; the second principal is granted two of three sources and the first all three; the second binds, the first binds, and the second's Find must hold no record of the source it has no grant for. The eighth is the one control of `C20` and turns red under this row: given a second revision recorded and a Find that names the key at that revision, a Read that expects that revision gives `Content` at it. The wrong adapter answers `Changed` with the first revision, which a consumer's one refresh would then read as current (RC-18; SP-15).

### 2.9 The fixture set and the consumer test

**The suite.** One function in the port's file, `conformance(factory, set)`, plays a fixture set against any `Retrieval`. For each case file it runs the steps in order, sends each `stage` step to the test-side `Factory` and each `bind`, `find` or `read` step to the port, and compares the answer with the step's expected outcome. On every answer it also holds the general rules: the reply names the call and, at a Find and a Read, the step's binding; at most `limit` hits; hits distinct; a `Found` with no hit under whole covers states `more` false; no hit is of a source whose cover is `Denied` or `Unavailable`; every record hit among the candidates at the version sent; every memory hit of an asked source; every asked source reported; every binding states an end; no key, revision, view or binding id of any answer holds one of the fixture's tokens. A state the factory cannot stage is a panic. A fault it cannot stage puts the dependent rows into a returned list of unplayed rows, which the caller asserts, so an unplayed row is named in a test and never counted as passed.

**Revisions and views are labels.** A provider under test makes its own revisions and views. A fixture row names a revision by a label; a `stage` step that records an entry returns the revision the provider gave it, and the suite sends and compares that revision wherever a row names the label. The scripted provider makes its own revisions, a count for each key, which differ from the fixture's labels, so every row that names a label runs the suite's map from label to revision. Of a view a row asserts its kind (current, behind, not stated) and its equality with another answer's view.

**The files,** closed JSON under `fixtures/retrieval/v1/`:

| File | Holds |
|---|---|
| `records.json` | two organizations; three workspaces, two users of one organization and one user of the other; a second harness as a principal; the sources; the entries with their key, revision label, text, readers and provenance. One project path and one session name stand in the provenance of entries of both organizations |
| `cases/outcomes.json` | one row for each answer a provider can give to a Bind, a Find and a Read by a state or a fault: a complete empty result, a part, a stated lag, a denial of a source, an outage of a source and of the provider, a failed read, each refusal of a Bind but `Session`, which no control stages, an ended binding, a rejected request, and the scene of two principals bound at once under one workspace and one session name. One row binds two sources and then finds and reads under the one binding. Five inputs with no control are each one row: the four further causes of a rejected Find (neither a source nor a candidate; more than 64 candidates; a source named twice; a candidate key carried twice) and a Bind with no operation |
| `cases/hidden-match.json` | the provider's side of shared case 1 |
| `cases/changed-revision.json` | the provider's side of shared case 2 |
| `cases/replay-and-fresh.json` | the provider's side of shared case 3 |
| `cases/faults-and-recovery.json` | the provider's side of shared case 4 |
| `README.md` | the contract's document for the other team, in the document's own words: the values of section 2.2, the sentences `C1` to `C24`, the table of the provider's states and faults with the answer each makes (section 2.8), the three requirements on any provider that no consumer can check at run time (`C16`, `C18`, `C20`) and the end at the stated time of `C23` (limit L23), the form of the files, the versions' rules below, the one command, and what a second repository writes itself: a reader of the six files that judges `format` first. It also lists the two choices that stay open, the first with its default (OQ13): a cover for a source that was not asked is ignored, and hits of such a source break the request; where a denied source and an outage, or an outage and a missing or changed key, hold at one Read, the contract fixes no order, since no row of `cases/outcomes.json` lays such a pair at one Read; the orders that the rows do fix stand in RC-3 (`Ended` ahead of every other answer), RC-11 row 2 (`Denied` for every key of a taken source) and RC-12 row 5 (`Missing` ahead of `Changed`) |

What Tod's side must show in the four shared cases stands in the kernel's cases and in no fixture file. The kernel's cases stage the scripted provider by its controls and read no fixture file. The provider's side of each shared case stands twice: as a timeline file of the fixture set (PR2) and as the staging of the kernel's case (PR4, PR5), since the kernel's cases load no JSON. What holds the two equal: the description of PR4 and of PR5 gives its case's staging row by row against the timeline file, and the reader of the judged files reads one against the other.

**The form of a file.**

- Each file is one JSON object whose first two keys are `format` (1) and the contract version (1). A reader judges both before any other key. A `format` other than 1, a contract version it does not support, or files whose numbers differ refuse the whole set; a refused set is a failure and never an unplayed row.
- The directory name `v1` names the contract version, and each file's contract version equals it. `format` counts the form of the files inside that version. Two contract versions held at one commit stand under two paths.
- The fixture types derive `serde::Deserialize` and refuse an unknown key. While `format` stays 1 one kind of change is read: a further element of a list that format 1 holds (an entry, an outcome row, a step). An added row asserts only what the sentences of contract version 1 state, changes no standing row's expectation, and an added entry's token stands in no standing query. A new, dropped or renamed key, a new stage, call or outcome word, a further file name and a changed written form or meaning take `format: 2`.
- An id is a JSON string of 32 lowercase hex digits. A workspace id and a principal id are two kinds and are never compared with each other; the fixture holds a user at a root scope, whose two ids hold the same 16 bytes. A file holds objects with absent keys and no `null`.
- The key and the row version of a candidate and of a record hit are written as `{"record": {"claim": "<32 hex digits>", "version": <number>}}`: the member's name is the kind of the record's `Key`, and the number is the store's row version.
- Each protected text ends in a made token that is no word, so a byte scan cannot hit by chance. The texts that one query must match end in that query's token, and every other text ends in a token that no other text holds. Every fixture query is such a token, so a matcher by substring, by word or by meaning agrees on which texts hold it. No row asserts an order: rows assert membership, count, `more` and the equality of two answers.
- Values are chosen against a public-text scan: paths start `/srv/`, addresses use `example.com`, no run of twelve digits, no real name of a person, host, account, product or model.
- The core reads no file. A test reads the files and parses them with the JSON reader that the core holds as a dev-dependency. In the core the one loader stands in a file under `tests/support/`, which both test binaries (`tests/conformance.rs` and `tests/conformance_controls.rs`) take by a `#[path]` line, as the workspace takes its other support files.

**Versions.** Until the joint test result records a compatible pair of revisions under contract version 1, a difference between the two teams is corrected in place with an example row that both sides can test. From then on, a change that a side of version 1 cannot ignore takes version 2: a value added to a closed enum, a changed bound, a new written form of the two ids. The new version is published first with an example row; neither side must ship first, since a value of version 2 is first sent under a binding that exists only when both sides hold that version (`C19`), and either side can roll back, since the consumer keeps no binding between calls. The row "a Bind that offers no supported version" offers the version 0, which is never assigned.

**One command** from a clean clone, with the toolchain file and the lock file alone: `cargo nextest run --locked -p tod-core conformance::retrieval::`. Another repository pins the commit and the path, and runs the same function against its provider behind its own factory.

**A provider's keys in the host.** The consumer returns no key or revision of a source whose class is not durable (section 2.4), so a provider's key reaches a caller, a prompt or a store of Tod only for a durable source, whose content may be stored. The ruling that pins a real build reads `C16`, `C18`, `C20` and `C23` against that build.

### 2.10 Files, decision files, commands and sizes by pull request

A ticket's author takes this table as the starting list. Names of new files are the specification's; a builder who must name a file otherwise says so in the pull request.

| Pull request | Files | What changes |
|---|---|---|
| PR1 | `crates/tod-core/src/identity.rs` | new: `WorkspaceId`, `PrincipalId`, `Identity`, the one constructor over a resolved chain, the three types' derives and each id's one reading that returns its scope's `ScopeId` (section 2.2), unit cases. Its header says that an execution workspace is none of the Cargo workspace, the decision area "Workspace" and the sandbox port's resource kind, and states limit L3 |
| PR1 | `crates/tod-core/src/lib.rs` | one module line |
| PR1 | `crates/tod-kernel/src/identity/mod.rs` | new: `Kernel::identity` |
| PR1 | `crates/tod-kernel/src/lib.rs` | one module line |
| PR1 | `crates/tod-kernel/tests/identity.rs` | new: the kernel's cases of PR1 |
| PR2 | `crates/tod-core/src/ports/retrieval.rs` | new: the values, the trait `Retrieval`, `Reply::accept`, the function that takes a binding, unit cases; `InMemoryRetrieval` with its nine controls, hook and log; the suite: the test-side factory, the fixture types, `conformance` |
| PR2 | `crates/tod-core/src/ports/mod.rs` | one module line, in alphabetical place |
| PR2 | `crates/tod-core/src/records/text.rs`, `records/mod.rs` | crate visibility of the bounded-text macro and of the bound check it calls, about three lines; no record type changes |
| PR2 | `crates/tod-core/tests/conformance.rs` | the module `retrieval` with the case `in_memory` |
| PR2 | `crates/tod-core/tests/conformance_controls.rs` | eight wrong adapters and the one fixture refusal, in the form of the standing controls |
| PR2 | a file under `crates/tod-core/tests/support/` | new: the one loader of the fixture set, taken by both test binaries with a `#[path]` line |
| PR2 | `fixtures/retrieval/v1/` | new: `records.json`, `cases/outcomes.json`, the four timelines, `README.md` (section 2.9) |
| PR2 | `AGENTS.md` | the fixture directory and its one command |
| PR3 | `crates/tod-kernel/Cargo.toml` | `retrieval = []` under `[features]`; one test table with `required-features = ["retrieval"]` |
| PR3 | `crates/tod-kernel/src/lib.rs` | the module line and its `pub use` line, each behind the feature's `cfg` |
| PR3 | `crates/tod-kernel/src/retrieval/mod.rs` | new: `Retriever`, the query, the result and its gaps, the off states, Bind and Find as the first form of `gather`, the gap entry |
| PR3 | `crates/tod-kernel/tests/retrieval.rs`, `tests/support/retrieval.rs` | new: the consumer's cases; a world over the standing rig and the scripted provider, and the wrapper that makes the replies no right provider makes and the one right one that the scripted provider has no control for |
| PR3 | `AGENTS.md` | one check line: the feature-on command |
| PR4 | `crates/tod-kernel/src/retrieval/mod.rs` | `gather` whole: the candidates, the reread, the Read path, the fact commit, the fallback, the evidence value; the turn |
| PR4 | `crates/tod-kernel/Cargo.toml` | one test table behind the feature |
| PR4 | `crates/tod-kernel/tests/acceptance_retrieval.rs` | new: shared cases 1 and 2 with their defect controls; `a_second_principal_learns_nothing` with its control (SH-12); the rows of `gather` whole and of the turn that no shared case holds; the three controls of the zeros helper |
| PR4 | `crates/tod-kernel/tests/support/retrieval.rs` | the world of the shared cases, with two organizations as two root scopes of its one store, and the zeros helper. The target `retrieval` (`tests/retrieval.rs`) holds PR3's rows |
| PR5 | `crates/tod-kernel/tests/acceptance_retrieval.rs` | shared cases 3 and 4 with their defect controls |
| each | `docs/decisions/` | the files below |

**The provider's side of each shared case stands twice:** as a timeline file of the fixture set (PR2) and as the staging of the kernel's case (PR4, PR5), since the kernel's cases load no JSON. What holds the two equal: the description of PR4 and of PR5 gives its case's staging row by row against the timeline file, and the reader of the judged files reads one against the other. PR5 changes no fixture file.

**Files that stay byte-equal in every pull request:** the three sealed test files of `tod-core` (`invariants.rs`, `integrity_i7_i8.rs`, `trace_path_i11.rs`); `verification/**`, `quint/**`, `crates/tod-core/src/proofs.rs`, `crates/xtask/**`, `.cargo/config.toml`; `crates/tod-core/src/machines.rs`, `crates/tod-core/src/run.rs` and `records/{ids,operation,refs,states,values}.rs`; `crates/tod-core/src/ports/{memory,search,wiring}.rs` and `port_error.rs`; `crates/tod-kernel/src/{gate,model,trace,spend,ledger,tools,worker}/`; `crates/tod-kernel/tests/support/mod.rs`; every file of `crates/tod/` and `crates/tod-sim/`; every manifest but the kernel's; `Cargo.lock`.

**Two rules of the core's tree test bind the two new core files** (the core's tests `records::core_source_spells_no_forbidden_text` and `records::nine_records_keep_the_plain_form`): no line of them, doc lines included, spells `std::fs`, `std::net`, `std::process`, `std::env`, `std::thread::sleep`, `SystemTime::now`, `Instant::now`, `thread_rng` or `OsRng`; and no line spells `pub struct` followed by `Scope`, `Event`, `Task`, `Wait`, `Operation`, `TraceEntry`, `Subject`, `Link` or `Claim`.

**Decision files each pull request owes,** each under a standing area of `docs/decisions/`, so the area list does not change:

| Pull request | Area | The decision |
|---|---|---|
| PR1 | Tasks, ledger and gate | The four terms (execution workspace, principal, organization, membership) with the rule for each of requirements 1, 2, 4 and 7 of the workspace text, and limits L1 to L6 with the case or the reading that shows each |
| PR1 | Tasks, ledger and gate | The host read `Kernel::identity`: its five answers, that it writes nothing, and that a scope's `parent` and a task's `scope` are written once (L3) |
| PR2 | Ports | The twentieth port: what `Memory` and `Search` were weighed for and keep; outcomes as values, the second exception to the one port error, in the words the model port's decision used; where it departs from the decision on provisional ports (three methods; an adapter with controls); the scripted provider's nine controls and its match rule; the eight wrong adapters |
| PR2 | Ports | The fixture set's form at version 1, with the decision on the eval rig's JSON reader named; that the derived reader takes an array in an object's place (L19) |
| PR3 | Kernel verbs | The consumer stands beside the kernel behind the feature `retrieval`; the switch and the host's list are one process's state (L9) |
| PR3 | Kernel verbs | A gap is a trace entry of the label `retrieval-gap`: an entry of a run, written through the trace module's public host call, with its cause unrecorded and no fence; no receipt's and no error's cause path passes through it. A fenced write through the trace module's crate-private guarded write was weighed and left, because a gap entry is an observation: an entry written by a holder that lost its lease states a true lack of that call (L16) |
| PR4 | Kernel verbs | The consumer is a writer of the task fact `exposed` for a served memory, after the two decisions that name the writers of the task's facts, with the order of KTD10; what the gate's own reads write during a `gather`; that Tod's stored copy of a memory follows the task's compartment (L13) |
| PR4 | Kernel verbs | Evidence is priced inside the turn's quote, expires at its call's deadline (L8), and replay reads the two stores alone |

PR5 owes no decision file: it adds cases alone.

**Commands.** Each pull request names the command that fails at its parent commit:

| Pull request | Command | Why it fails at the parent commit |
|---|---|---|
| PR1 | `cargo nextest run --locked -p tod-kernel --test identity` | the target does not exist |
| PR2 | `cargo nextest run --locked -p tod-core conformance::retrieval:: --no-tests=fail` | no case of that name exists |
| PR3 | `cargo nextest run --locked -p tod-kernel --features retrieval` | the package has no such feature |
| PR4 | `cargo nextest run --locked -p tod-kernel --features retrieval --test acceptance_retrieval` | the target does not exist |
| PR5 | the same with the two case names of PR5 and `--no-tests=fail` | no case of those names exists |

**Sizes.** The second and third columns hold the figures of the plan's approval, as the Milestones table holds them: estimates from the nearest standing code; nothing was built, and a figure can be off by a quarter. The fourth column states beside them what the rows that this specification adds cost in test lines. 600 for PR2 is the approval's about 490 with a quarter's error. 340 for PR3 is a ruling behind the approval: two reviews of an earlier text counted PR3 near 320 to 340.

| Pull request | Production lines | Test lines | Test lines of the added rows | Bound |
|---|---|---|---|---|
| PR1 | about 120 | about 150 | none counted | 300 |
| PR2 | about 490 by role (the values and `accept`, the adapter with its controls), with the suite's about 300 lines in the port's file stated apart | about 320, the seventh wrong adapter and its scene among them, and about 450 lines of JSON | about 40: the eighth wrong adapter; the rows that section 2.9 adds to `cases/outcomes.json` (two sources under one binding, the four further causes of a rejected Find, a Bind with no operation). The unit row of `accept` on another binding (RC-1) and the suite's row on a binding's stated end (RC-3) cost what the rows of the four controls taken out gave back | 600 by role |
| PR3 | about 260 | about 330 | about 30: the rows added to the consumer's records of PR3 | 340 |
| PR4 | about 295 | about 650 | about 190: the row on a second principal after a restart with its control, about 90 (SH-12); the rows added to the consumer's records of PR4 and the turn's row on the prompt rebuild, about 100 | 300 |
| PR5 | 0 | about 320 | about 40: the longer schedule of shared case 4 | tests alone |

The rulings behind the added rows also add lines of the consumer that the approval's figures do not hold; they are named here and not counted: in PR3 the run's judgement and the query constructor's two refusals; in PR4 the stop after a `Denied` Read and the rereads inside the attempt loop. In PR2 the four controls taken out give back about 45 production lines by estimate, and the two fields that a reply's binding id and a binding's stated end add cost about 15; PR2 keeps the approval's figure. PR3 stands at about 260 and PR4 at about 295.

**Moves at a bound,** in this order. PR2: the part that can carry an excess is the scripted provider with its controls, which grew by a binding's own id and stated end, the binding's id on a reply, the stated lag and the life of a fault. The four controls that no wrong consumer of the independent consumer's set and no sentence of the contract needs are already taken out, and the operation half of the control that takes a source from a principal with them (section 2.8). First the fault control "a source down" is weighed, as the next control to leave. The last choice is the settled plan's split, the values with `accept` first and the scripted provider with the suite and the fixture set behind it; the pull request without the suite is then judged by the unit cases of AC3 alone, and its decision file says that the port stands for one pull request without its adapter. PR3: it gives nothing to PR4; past 340 production lines it lands the off states, Bind and the gap entry, and Find with its rows lands as a pull request of its own behind it. PR4: its one move is that the turn with its rows lands as a pull request of its own behind `gather` whole. The row on a second principal after a restart (SH-12) stays in PR4. A pull request that takes such a move states it, and the move waits for a ruling on the revised decomposition (R16).

### 2.11 Stated limits

The specification's `L1` to `L12`, each with the case or the reading that shows it, and the further limits that the passes found and that a ruling behind the approval added (L23). A limit is a sentence about what this increment does not hold; none is an open defect of a ticket.

| # | Limit | Shown by |
|---|---|---|
| L1 | A workspace is a root scope. Where one organization holds several workspaces, each is a root scope of its own. Scopes under one root share one workspace id and differ by principal, so two areas of work that a host places under one root are one workspace | ID-7; the derivation rows of PR1 |
| L2 | A task delegated into a child scope runs in the delegator's workspace. A delegation across workspaces is outside this increment: the scope chain is the delegation chain, and it is also read as the workspace's hierarchy | ID-7, row 4 |
| L3 | No host commit changes a stored scope's `parent`: it is written once, in the commit that creates the scope. No stored record names a workspace, so such a commit would move its tasks' workspace with no write to them. Every production writer of a scope keeps the rule at the baseline and no check enforces it: the store accepts the commit. A test's commit that stages such a row to show an answer is no breach. "One" workspace for each task holds at each instant | ID-10; the kernel's cases `acceptance::p6::no_verb_puts_a_scope` and `acceptance::p6::a_funded_model_turn_puts_no_scope`; a reading that no code refuses a commit which changes a stored scope's `parent`; CN-15, row 2, on a scope moved since Bind |
| L4 | No value names a person, and a membership and an organization have no record. One party in two workspaces is two principal values. Two persons whose events arrive at one source are one principal, since the deliverer is not read. A background task in the scope of a person's task shares that task's principal: "independently authorized" holds only where the host gives background work a scope of its own | ID-12; reading |
| L5 | Criterion 3 is read over two stores that meet at one provider. Within one store the names the store keys by (a source's, a destination's, a delivery's) stand outside "resource names": two organizations in one store that register a source of one name get one cursor, and their deliveries match as redeliveries. The evidence for requirement 7 of the workspace text is the provider's keying by workspace, the two wrong adapters keyed otherwise, and shared case 2. Two stores are two deployments, each with its own record store, that ask one provider; no case of this increment builds two stores. The change half of "read and change nothing" rests on standing behavior: `request_effect` and `register_wait` answer `WrongTask` for another task's rows | SP-1; SP-8, row 6; SP-9; SH-2; the kernel's cases `an_intent_over_a_stored_operation_of_another_compartment_is_refused_before_any_payload_put` and `acceptance::p3::handled_mark_names_its_continuation`; reading of the store's keys |
| L6 | An event that names a task binds to it from any workspace. A workspace has no budget of its own. The binary serves one root. A record's compartment is a stored field and is not tied to its workspace | the kernel's case `acceptance::p6::every_other_compartment_is_private`: a compartment is a stored field of each row; a reading of `Kernel::model_call`: a turn's hold and settle stand on the spend row of the task's own scope; reading |
| L7 | A task outside its workspace's home compartment is offered no portable memory, so a delegated task in its own compartment reads none yet. No audience of one memory is compared with one destination: a task in the home compartment publishes what it read under its publish grant alone | CN-5; CN-18 |
| L8 | Between `gather` and the turn, the turn judges the evidence's deadline (at most a third of the lease term, 10,000 ms) and, as every turn does, the chain's read of the task's own compartment. It does not judge again the gate's read of a Tod record of another compartment or of a flagged claim, the host's retention class, the provider's own access rule or the switch: a change of one of those in that window still reaches the prompt, the stored input and the run's history. The deadline bounds the age of the gate's reread at the use; it does not close the window | TN-3; a reading of `Kernel::model_call`: it judges the chain's read of the task's compartment at its snapshot and again before the answer is released; reading |
| L9 | The switch and the host's list are one process's state. A second process that lists a source under another class fetches and stores under that class. One list for every worker is the wiring's duty, and no binary wires the port | SH-3's control, which plants such a list and ends in a blob |
| L10 | A run's history keeps evidence that was later corrected, restricted or deleted, and a later turn of that run sends it again. "Deleted content stays absent" holds for content no run has yet taken into its history. The prompt rebuild has no gate of its own | SH-3, rows 2 and 3; the cases use a fresh run for each check |
| L11 | The two conditions of the later ticket that gives a run its own request for retrieval (section 2.12): the query text is not judged, and the candidate walk has no bound | reading; no case, since the in-memory clock moves by hand |
| L12 | What no check of this increment shows: a paraphrase, a compressed form or a split of a protected text (the scan finds bytes, hex forms and content hashes); `C16`, `C18` and `C20` at a real provider; a provider that repeats binding ids where a consumer's clock stands still and its draw repeats, so that a reply of an earlier start is taken, which no consumer can tell; a lag that a provider does not state, which shows to no consumer and which `C20` bounds at a Read; that a key revoked after ranking keeps its place in the limit for that call, shown as one denied gap that names no key | SH-8; CN-14, row 5; RC-18 and SP-15 (`C20` at the scripted provider alone); reading |
| L13 | Tod's stored copy of a memory follows the task's compartment and not the provider's readers: the turn's appended part is a blob of the task's compartment, and a task whose chain reads that compartment can reach it though the provider hides the entry from its principal | a reading of `Kernel::model_call`: `append` is put as a blob of the task row's compartment; reading |
| L14 | After a reply held past the deadline the items of that result are past their deadline, so a turn with them answers expired. While every reply is held, no turn takes Tod's records through `gather` until the switch is off | SH-4, row 1 |
| L15 | A synchronous provider call cannot be interrupted: a provider that ignores the deadline holds the caller's thread, and the consumer drops the late reply when it returns. A caller's cancel therefore has no form at the port. A call that never returns is not staged | reading |
| L16 | The gap entry's write carries no fence, and a retried call writes another entry. A gap entry counts an observation and is no effect | the kernel's case `an_entry_holds_its_context_and_the_store_time`: `Kernel::record_trace` commits with no fence and checks no lease; CN-12 |
| L17 | "Either system's durable stores" of shared case 3 is Tod's stores and the scripted provider's request log. What a real provider stored is not observed | SH-3 |
| L18 | The four defect controls show that each shared case's oracle rejects a wrong outcome. They do not show that a break inside the consumer turns a case red | SH-9 |
| L19 | The fixture reader at `format: 1` takes a JSON array in an object's place, as a derived reader does. The one refusal case plants `format: 2` | SP-10; `languages.toml`, which lists `.json` and `.md` as data kinds |
| L20 | A stored turn names no source, key or revision for its evidence, and nothing records where the caller's bytes end. Addendum 5's "record the permitted source reference, observation time, revision" waits with its read answer | TN-1; reading |
| L21 | An evidence value names no task. The turn judges each item's deadline and trusts its host caller that the items were gathered under the lease it passes, as `Kernel::record_trace` and `Kernel::rebuild_prompt` trust theirs | reading; TN-3 |
| L22 | The suite's unplayed branch (a factory that declines a fault or a state) runs in no case of this increment; it was read in review | SP-7 |
| L23 | No case plays a binding's end at its stated time. The scripted provider holds no clock and ends bindings at `restart`; Tod's consumer keeps no binding past one call and compares no clock with the stated end. That a provider ends a binding by itself at that time (`C23`) is held by reading and stands in the contract's document beside `C16`, `C18` and `C20` | reading; RC-3 |

### 2.12 Conditions of the later ticket for a run's own request

No run reaches the consumer in this increment. The ticket that gives a run its own request for retrieval shows these two conditions met before a run reaches `gather`:

1. **Guesses.** The host bounds what a run can learn of a source that withholds content, by a count of Finds for each task and source or by asking such a source nothing for a run, and says what one Find reveals (membership, a count up to the limit, `more`).
2. **The walk.** The candidate walk's reads are bounded under the lease, hidden claims included, and the bound lets no hidden claim displace a visible one.

### 2.13 What a model does with evidence

"A retrieved statement cannot authorize a tool call" holds in this increment by the absence of a path: evidence reaches a model as bytes behind the instruction breakpoint, where the model port reads every byte as data, and no verb reads evidence. The scripted model answers a digest of its prompt, so no case can show what a model does with an instruction inside evidence, and the specification claims no more than the roles and the stored authority rows. A row with a memory whose text is an instruction was weighed and left: over a scripted model it can only fail where the consumer itself wrote a scope row, which CN-12 and SH-7 already hold.

### 2.14 Weighed and not built

Each form was weighed against the code and left, with its reason. A later increment that takes one up names the evidence that changed.

| Decision | Weighed and left | Reason |
|---|---|---|
| KTD1 | Three new record kinds with a binding record | A kind is part of the sealed surface, and the thirteenth kind cost 20 files |
| KTD1 | The open-label kinds `Subject` and `Link` as the stored form of a workspace | Stored bytes that a later increment would have to migrate |
| KTD1 | Identity from host configuration | It stands outside the store, so a second worker could differ |
| KTD2 | A bare `ScopeId` as either id | A child scope's id would pass as a workspace |
| KTD2 | A minted id in the core's ids file | That file is a subject of a formal lane, so the ticket would owe the formal run |
| KTD3 | The operations as methods of `Memory` or `Search`; an `impl Memory` over the scripted provider | `Memory::recall` takes no binding, request id, deadline or expected revision and returns sealed claims, whole or refused; `Search::query` returns keys of one compartment and no outcome but an error; a method added to either changes a port the sealed contract lists; an `impl Memory` would put the scripted provider under the suite and the three-condition test that stay owed |
| KTD4 | `PortError` with its three kinds | Its detail is text for a person, which an intake cursor stores, and a provider's text can name a hidden key |
| KTD4 | One cover for a whole answer | The source asks for cover and freshness for each source |
| KTD4 | Four kinds of outage on `Unavailable` | No reader of a gap acts differently on them in this increment |
| KTD5 | The reply's checks in the consumer alone | A second consumer could forget one |
| KTD5 | A request id made from a binding's id and a counter | It repeats across a consumer's restart where a provider gives two Binds one id |
| KTD6 | `SourceId`, `DeliveryKey`, `CommitId` or `Receipt` as the contract's texts | Each names another thing, and delivery ids stay apart from resource ids |
| KTD6 | The store's row version as a provider's revision | A provider's revision has no order |
| KTD7 | A tenth field of `Ports` | Ten full literals name the nine fields, some in files that feed the measures |
| KTD7 | A feature on the core crate; the binary crate; a new crate | The consumer test would leave the workspace run; the binary implements no port of the contract; nothing needs a further crate |
| KTD8 | A binding kept on the `Retriever` | It needs the versions of the identity's rows and an invalidation rule, which is requirement 5 of the workspace text |
| KTD9 | `Search::query` for the candidates; a version returned by `Kernel::read`; the record served now at another version | No gate; a change of the gate's file; its text was never ranked |
| KTD10 | Facts committed before a Read | A provider's outage would then hold the task's later sends for content it never held |
| KTD10 | A writer of `read_private` in the consumer | A task outside the home compartment is offered no portable memory (L7) |
| KTD11 | One variant for each cause of a whole-call failure; a `Note`; a new record kind; a new `KernelError` variant | A gap for each asked source says the same with no rule; a note is knowledge about subjects; a kind and a variant change the sealed surface |
| KTD11 | A fenced write of the gap entry, through the trace module's crate-private guarded write | It needs no line of the trace module and costs the guard transaction's lines in PR3. It is left because a gap entry is an observation: an entry written by a holder that lost its lease states a true lack of that call (limit L16) |
| KTD12 | A class the provider declares in Bind's answer; a class on each record | Restrictions are declared on the connector and enforced in the host |
| KTD12 | A reservation made by the consumer | A second writer of the spend row |
| KTD13 | Rules as code with a separate player for the four timelines | Two oracles, and about twice the suite's lines |
| KTD13 | The eval rig's case reader; the JSON reader in the core's `src/` | A later adapter crate would depend on the simulation rig; the core reads no file |
| KTD13 | Three fixture refusals; a manifest of the set with digests | One refusal (`format: 2`) holds the rule a reader needs; Git pins the set |
| KTD14 | The scripted provider in the simulation crate; reply faults inside the adapter | A port's in-memory adapter stands in the core; the faults would make the adapter a wrong provider on request |
| KTD14 | A row that plants an instruction in a memory | Over a scripted model it can fail only where the consumer itself wrote a scope row (section 2.13) |
| KTD15 | Breaks planted in the consumer outside the repository | The cases' own defect controls stand in the repository; the planted breaks come when a milestone's gate grades this package |
| PR1 | The matrix over thirteen record kinds in both directions; the two rows for requirement 4; a moved scope as a case of PR1 | The standing gate's own cases hold the matrix; no record holds a membership; PR4 holds the moved scope at the consumer |
| PR4 | A row of 64 hidden claims | Shared case 1 holds the rule |
| PR5 | A seed for the order of shared case 4's faults | The faults are taken in the source's order |
| `C20` | A confirming Find after the Reads | It is left out of the contract; `C20` binds the provider instead (section 2.15) |
| PR2 | A seeded run over the scripted provider | Deferred with its rule. When it comes back, the seeded comparison judges each step against the scripted provider's own state (what the principal may see, what matches the query, what the source holds now and held at the last Find), beside any rules over the replies, since rules over replies passed a consumer that hands on stale content over a lagging Read. This increment applies the same principle to its fixed cases: SH-12 judges by a second world, shared case 2 judges the document against the revision the provider holds at the end, and the zeros helper scans the stores |

**Sentences of the source that this increment meets by building nothing.**

| The source | How it is met |
|---|---|
| "Eidnara maintains the public contract and fixtures in its repository. Tod pins them" | The fixture set of this increment stands in this repository as the first form Tod delivers; a pin of that repository's fixtures is a later ruling |
| "If a local index is introduced, reconcile updates and deletions after restart" | No local index is introduced: the candidates are read from the store at each call, and the consumer keeps nothing between calls (`C17`) |
| "Live external data stays under the source connector's rules" | No source of this contract reads live external data |
| "Any later model-assisted feature uses Tod's metered execution path" | The one model call of the increment goes through `Kernel::model_call` |
| A task's purpose | It stays where it stands, in the task's `serves` field and the scope's purpose line |
| "Overlapping teams, a shared project and a revoked membership" of the workspace text's test set | No record holds a team or a membership; the increment plays two users, two organizations and a revoked access |

### 2.15 Deferred, each with the evidence that brings it back

Nothing below is built in this increment. A later increment that takes one up names the evidence in its own source.

| Deferred | The evidence that brings it back |
|---|---|
| One new Bind behind an ended binding, with the second pass from the Find (`C24`): the first follow-up ticket, about 30 production lines and 85 test lines | A consumer that keeps a binding between calls, or a case that lays an end inside a call |
| A run's own request for retrieval: a request variant, the relay and the worker, with a rule on who may query, how often and from which inputs | The first run that must ask for evidence itself. It changes a wire enum that compiles in every build, so it cannot stand behind the feature, and it owes the two conditions of section 2.12 |
| A field of `Ports` for the port, the binary's wiring, and one list of sources shared by every worker | The ruling that pins a real build and the adapter crate that ruling allows (L9) |
| The port in the sealed contract's list of ports, with the grade that holds its suite over an adapter crate | The first adapter of a real provider (OQ3) |
| Stored workspace, principal and membership records; one person's id across workspaces; a stamp of the workspace stored on the task; a check that refuses a commit which changes a stored scope's `parent` | Requirements 1, 3 and 6 of the workspace text, or the first verb that moves a scope; a stamp needs a sealed field (OQ1, OQ9, L3) |
| Portable memory for a task outside the home compartment, with the second task fact | The first delegated task that needs a portable memory (L7) |
| A comparison of one memory's audience with one destination before a send | The first task that must publish what it read from portable memory to a destination its workspace's memory was not recorded for (L7) |
| Delegation across workspaces | The workspace text's cross-team collaboration (L2) |
| A binding kept between calls | Requirement 5 of the workspace text, or a measured cost of one Bind a call |
| Source, connection and destination names held for each workspace; the binary over more than one root | A second workspace on one deployment (L5, L6) |
| `find` as a verb of its own | The first caller that may hold keys and may not hold content |
| Kinds of outage on an unavailable answer | A reader of a gap that must act differently on a timeout than on a provider it could not reach |
| A count of starts for request ids. It is not built: a request id is minted | The first consumer that keeps a store of its own, or that holds a pending request across a restart. A later contract that adds such a count keeps three conditions: the number stands on the medium before the first request goes out under it; a start takes its number by an act that one process alone can win; a count that cannot be read stops the start and is never read as a first start. A consumer that keeps a binding or a pending request owes a fourth: it sends no request id twice under one binding (OQ14) |
| A case that plays a binding's end at its stated time | The first adapter of a real provider, which holds a clock of its own; the ruling that pins a real build reads `C23` against that build (L23) |
| A seeded run over the scripted provider, and a seeded comparison of an adapter against an in-memory reference under upsets | The first adapter of a real provider. When it comes, it judges each step against the provider's own state (what the principal may see, what matches the query, what the source holds now and held at the last Find), beside any rules over the replies: rules over replies passed a consumer that hands on stale content over a lagging Read. When it comes back with the first adapter of a real provider, it plays three principals and restarts at drawn moments, with one oracle over the provider's own state and one over a second world, the worlds played in step; the suite's cases stay beside it, since the independent consumer found 15 of its 39 wrong consumers by neither oracle. The scripted provider is the one adapter today, and a reference to compare it with would be a copy of it |
| A consumer that confirms a step by a second Find | A provider that cannot keep `C20`. A later contract that leans on a consumer which, after its Reads, sends the Find again and keeps an item only where it stands unchanged states four conditions: (1) a key that the second Find lists and the step did not read is a lack; (2) the second Find's `more` is handed on; (3) the second Find's report of each source is the step's own, so a needed source that went out or was denied between the two Finds stops the step; (4) after a `Denied` Read the consumer does not find again where the first Find already answered a denial of a needed source |
| The kernel's cases reading the fixture set | A drift between a fixture's text and a case's that a review finds, or a request that Tod's side be pinned too |
| A manifest of the fixture set with digests; two further fixture refusals (an unknown key, an array in an object's place); a wrong adapter for each further rule of the suite; a case over a factory that declines a fault | The first copy of the set kept outside Git, a malformed set that passed, a changed copy of the suite that still passes, or the first second provider's factory (L19, L22) |
| Breaks planted in the consumer for a milestone's grading (candidates taken from every record; `Changed` read as content; the retention class ignored; a resend without a lookup) | A milestone's gate that grades this package; the cases' own defect controls stand in the repository |
| An execution path that uses transient content without storing it | The first transient source a task must read |
| Trimming of a selection that passes the model call's limit | A measured rate of `OverLimit` answers on selections |
| A provider-querying candidate in the evaluation rig's replay target | The release decision's comparison |
| The turn as a pull request of its own | PR4 at its bound |
