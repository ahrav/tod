# Sharing, revocation and the life of a workspace are three contracts held against the code
Area: Tasks, ledger and gate

Ticket 751 writes down requirements 3, 5 and 6 of the workspace text. File 402 took the other four. *Workspace*,
*principal*, *organization* and *membership* are its four terms, and its limits L1 to L6 hold here. This file changes no
code, adds no record kind, field or word, decides no stored form and picks no layout. It replaces no landed sentence. The
code was read at `9c3cd5d312c3`.

## How a row reads

A row is one sentence of a contract, its word and its ground.

- **held**: the code does it. The ground names the place and a landed case, and behind *Not shown* what the case leaves
  out.
- **held in part**: the same, and behind *Missing* the part that no code does.
- **open**: no code does it. The ground says what is missing, and behind *Opens* what starts the building. No row
  promises a date.
- **By reading** marks a fact that no case holds.

*The giver* and *the taker* are the two workspaces of a grant. *A right* is today an entry of a scope's `Authority`: a
compartment to read or a destination to send to. *A revoke* is today a store commit that puts a scope row with a narrower
`Authority`, and no word of the binary makes one. *The gate* is `crates/tod-kernel/src/gate/mod.rs`. A case stands under
`crates/tod-kernel/tests/` where its row names no other directory. The landed files are cited by number:

- *402*: `402-every-task-s-execution-workspace-and-principal-derive-from-i.md`
- *405*: `405-evidence-is-priced-inside-the-turn-s-quote-and-expires-at-it.md` for L8 and L20, and
  `405-the-retrieval-consumer-is-a-writer-of-the-task-fact-exposed.md` for L7 and L13
- *450*: `450-a-question-answers-from-a-task-s-kept-reads-under-current-ac.md`
- *605*: `605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`
- *84*: `84-model-handoffs-check-the-task-and-scope-versions-together.md`

## 1. Sharing by explicit grants

| # | Sentence | Word | Ground |
|---|---|---|---|
| 1.1 | Nothing is shared by default. | held in part | `Authority::empty` grants nothing, and `register` in `crates/tod/src/serve/setup.rs` gives a new root the read of its own compartment alone. Case: `two_organizations_with_equal_names_read_nothing_of_each_other` in `identity.rs`. *Missing:* no check ties a compartment to a workspace, an event that names a task binds to it from any workspace (402, L6), and two workspaces that register one source name in one store share its cursor (402, L5). *Not shown:* those three. |
| 1.2 | A party in two workspaces holds the sum of neither: a task reads and sends by its own scope chain alone. | held | `chain_reads` and `admission` of the gate ask every scope of the task's chain for the right, and no other scope, so a right narrows on its way down. Cases: `the_gate_denies_a_broken_chain_and_every_scope_of_the_chain_narrows` and `a_parent_scope_without_the_destination_denies_a_child_task_its_send` in `verbs.rs`. *Not shown:* that one party stands behind two workspaces, since no value names a person (402, L4). |
| 1.3 | A grant names its two sides, one act on named material, its end, and who decided it. | open | By reading, an entry of an `Authority` names a whole compartment or a destination. The scope that holds the entry is its taker, and no row names a giver, an end or who decided. *Opens:* a second owner of work. |
| 1.4 | A grant ends by its time, by a revoke, or with either workspace. | held in part | A revoke counts from the next read on. Case: `a_revoked_access_denies_the_next_read_and_keeps_the_identity` in `identity.rs`, which empties the authority of the taker's root. *Missing:* an `Authority` holds no time, and no workspace ends (3.10). *Not shown:* an end that the giver decides, and the revoke of a membership, which has no record. |
| 1.5 | Each side admits the grant: the giver cannot give more than it has, and what the taker gains is judged by the taker's own chain. | held in part | The taker's half is 1.2. Case: `a_read_that_overlaps_a_scope_change_admits_only_what_one_state_grants` in `verbs.rs`, where a child's entry without its root's reads nothing. *Missing:* the giver's half. An entry in the taker's own scope row is the whole grant: in the case of 1.4 the second root first reads the first root's subject by such an entry. *Not shown:* a giver that is asked. |
| 1.6 | Where the two sides are of two organizations, each authorizes for itself, by an explicit agreement. | open | An organization has no stored form (402), so no row says that two workspaces are of two organizations, and none holds an agreement. *Opens:* a second owner of work. |
| 1.7 | A shared member or a shared name authorizes neither side. | held in part | No judgment of a right reads a name, an alias or a purpose. Case: that of 1.1, whose roots have equal names, aliases and purposes. *Missing:* a member, since no record holds a membership. *Not shown:* one source name under two organizations. |
| 1.8 | Two forms of sharing stay apart. The first, a read grant, lets a task of the taker read the named material. | open | The nearest thing is the read of a compartment, and a compartment is the least that can be named. Two projects of one root share its compartment, so each reads the other's rows (605, SL1). The gate holds back a flagged claim of another scope there, and a note that cites one, by `flagged_claim_is_not_served_to_another_project` in `acceptance_p6.rs`. The two facts of a task hold back no send there, since a row of the reader's own compartment never sets `read_private`, by `every_other_compartment_is_private` in the same file. *Opens:* a second owner of work. |
| 1.9 | The second, a delegation, lets the taker ask a question that a task of the giver answers under the giver's own authority, and what crosses is a verified finding with its origin. | open | By reading, no verb takes a question from another workspace. A task in a child scope runs in the workspace of its root (402, L2). *Opens:* a second owner of work. |
| 1.10 | Who made a statement, who may read it and whom it applies to are three facts. | held in part | A `Claim` names the run that made it, `origin_run`, apart from the `compartment` and the `scope` that decide who reads it. Case: that of 1.8, where a flagged claim of another scope is denied in the reader's own compartment and its unflagged twin is served. *Missing:* no field says whom a statement applies to. *Not shown:* who made it. |

## 2. Revocation

Each of the four states has one row that gives all three answers: the place that judges, what may still end, and what
stays at rest. These rows are 2.2, 2.5, 2.7 and 2.9. The rows between them hold the further sentences of a state.

| # | State and sentence | Word | Ground, with the place that judges | May still end | Stays at rest |
|---|---|---|---|---|---|
| 2.1 | From the commit of a revoke on, the host admits nothing that depends on the revoked right. | held in part | Rows 2.2 to 2.9. Case: that of 1.4. *Missing:* what 2.2, 2.3, 2.7 and 2.9 name. *Not shown:* a right that more than one state uses. | as below | as below |
| 2.2 | *A running task.* No read, no effect and no model request that depends on the right is admitted. | held in part | A read is judged by `Kernel::read` on the current rows, by the case of 1.4. An effect is judged at the dispatch mark, by `denied_publish_never_reaches_destination` in `crates/tod-core/tests/invariants.rs`. A model request is judged ahead of its quote and again by the commit of its request entry, by `model_authority_follows_a_parent_scope_alone` in `acceptance_p5_takeover.rs`. *Missing, by reading:* `reads_own` in `crates/tod-kernel/src/model/mod.rs` judges the task's own compartment alone, so a request whose history holds text of another compartment is admitted behind the loss of that one. `Kernel::run_tool` judges the lease and the store's pause, and no grant. *Not shown:* those two, and a read under a lease, for which the gate does not ask. | A send whose mark is committed, a model call whose request entry is committed, a tool job that is submitted. Renewals and continuing steps go on. | An intent stays `Intended`, and a send that was marked with no known outcome stays `Dispatched`. |
| 2.3 | *A running task.* A call that was admitted ahead of the revoke may end and is charged, and its answer is not handed on. | held in part | `Turn::admit_reply` in the same file judges again ahead of the answer's release. Case: `model_authority_changes_during_call` in `acceptance_p5_takeover.rs`. *Missing, by reading:* it too judges the own compartment alone, and `Kernel::read_connector` judges the grant ahead of the source's call and not behind it. *Not shown:* those two. | The call, with its charge. | The stored output. A later prompt of the run carries it once the grant stands again (84). |
| 2.4 | *A running task.* No time is promised for the end of a session that asks nothing. | held | No code ends a run because of a revoke. Case: `model_authority_follows_a_parent_scope_alone` in `acceptance_p5_takeover.rs`, where the run of a denied call asks again under its lease. *Not shown:* a session that asks nothing. The run's own deadline, `RunLimits::deadline_ms`, ends it with or without a revoke. | The run. | - |
| 2.5 | *Queued work.* It is judged when it is claimed or when it first asks, and not at its queueing. | held | The first ask judges. `Kernel::bind` and `Kernel::claim` read a pause and no right. Ahead of a run `Kernel::wake_context` judges the own compartment, by `wake_context_projects_task_record` in `acceptance_p3.rs`. On a service configured for the agent the launch judges the scope's whole authority, by `a_task_whose_scope_reads_another_set_than_its_own_compartment_is_not_launched` in `crates/tod/tests/start/launch.rs`. Every other right is judged at its first use, as in 2.2. *Not shown:* a revoke between the queueing and the claim. | The claim. It is granted, and it counts toward the restart bound. | The task's row and its event, which stays `Pending`. |
| 2.6 | *Queued work.* The denial names its rule and its scope. | held in part | For a send `Kernel::publish_denial` names the rule and the first scope that lacks the destination. Case: `denial_names_the_rule_and_what_is_allowed` in `acceptance_p6_denial.rs`. *Missing:* `Denied(Read)` names no scope, and a run is told `RunRefusal::Denied` alone. By reading, no code outside the tests asks `publish_denial`. *Not shown:* a task that waited in the queue. | - | - |
| 2.7 | *Cached context.* A prompt, a kept read or a part of a manifest that came by the right is handed to no later turn and no later run. | held in part | For a kept read the gate judges the note and the connection that it cites, at each use. Cases: `a_revoked_reader_is_handed_nothing` in `acceptance_reuse.rs` and `a_grant_that_leaves_before_the_walk_hands_nothing` in `connectors.rs`. *Missing:* a prompt. Every later turn of a run sends the run's history again (450, L10). By reading, `history` in `crates/tod-kernel/src/model/mod.rs` takes the entries of its own run alone, so no later run is handed them. By reading too, a session on `Kernel::provider_call` writes the body itself and sends what it still holds. *Not shown:* a later turn of one run, and a service, since no code outside the tests asks a connector's question. | The turn whose request entry is committed. | The kept blob and a run's stored inputs (450, L12), and Tod's own copy of a memory (405, L13). |
| 2.8 | *Cached context.* That needs each of them to know where it came from. | held in part | A kept note cites its connection in `sources`, and the gate follows the citation. Case: the second of 2.7. *Missing:* a stored turn names no source, key or revision of its evidence, and nothing records where the caller's bytes end (405, L20). *Not shown:* a part of a manifest. | - | - |
| 2.9 | *Later retrieval.* Each bind and each read is judged anew, ahead of the hand-over. | held in part | `Retriever::gather` derives the identity ahead of a Bind, judges again behind the Bind, behind the Find and ahead of each Read, and rereads each Tod record through the gate behind the last Read. It offers a provider's memory to a task in its workspace's home compartment alone (405, L7). Case: `a_claim_revoked_after_the_ranking_and_a_memory_changed_twice_are_in_no_prompt_and_no_quote` in `acceptance_retrieval.rs`. *Missing:* a grant that narrows between the gathering and the turn can still reach the prompt (405, L8). *Not shown:* that window, and a service, since the module stands behind the feature `retrieval` and no code outside the tests turns it on. | A Find that left ahead of the revoke, and a turn whose evidence stands inside its call's deadline. | The provider's entry and the copy of 2.7. |
| 2.10 | *Later retrieval.* A provider's index can go on holding the text. | held | The port `Retrieval` has the verbs `bind`, `find` and `read`, and none takes an entry out. Case: `a_principal_moved_to_a_sibling_scope_is_denied_ahead_of_its_read` in `acceptance_retrieval.rs`, where the provider holds an entry of the task's former principal and the result denies its source with no Read. *Not shown:* what a real provider keeps. | - | The provider's entry. |
| 2.11 | What a model, a person or a store outside was sent is out of reach. A refusal of use is no erasure. | held | A revoke behind the commit of a request entry does not recall the send (84), and no port takes back what it sent. Case: `model_authority_revoked_at_final_observation` in `acceptance_p5_takeover.rs`, where a grant that leaves between that commit and the send stops no send. *Not shown:* a person and a store outside. | - | - |

## 3. The life of a workspace

| # | Sentence | Word | Ground |
|---|---|---|---|
| 3.1 | Each act is one record with who decided it. | open | No record kind holds such an act. By reading, `set_paused` in `crates/tod/src/operator.rs` writes a time and no name, on the store's own scope row and so for every workspace at once. *Opens:* package 11. |
| 3.2 | Each act is done to one execution workspace with no stop of another. | open | No such act stands. A start alone reads `TOD_PROJECTS`, so a new project already asks for a stop of the one service (605). *Opens:* package 11. |
| 3.3 | *Create:* a root scope with a home of its own and no right that crosses a workspace. | held in part | The first start makes the root scope of `intake`, and where it is configured for the agent that of `triage` too, each with a compartment of its own and the read of it alone. Case: `a_first_configured_start_registers_both_pairs_in_the_staged_store` in `crates/tod/tests/start/root.rs`. *Missing:* an act that makes a further workspace. A project is a child scope in its root's compartment (605), so it is none. *Not shown:* a second owner's root. |
| 3.4 | *Archive:* the workspace starts no new work by itself, its waits and timers rest, its history stays readable, and the reverse act brings it back. | open | `ScopeState::Archived` is stored, and no verb reads it. A pause of a scope is the nearest act and does less. It holds new tasks and sends, by `paused_chain_binds_no_new_task` and `paused_chain_sends_nothing_and_resumes` in `acceptance_p8_alerts.rs`. It refuses no claim, by `a_pause_on_the_tasks_own_scope_refuses_no_claim` in `acceptance_claim_bound.rs`, and a wait still ends at its deadline under it, by `a_pause_changes_no_other_verb` in `acceptance_p8_alerts.rs`. *Opens:* package 11. |
| 3.5 | A grant that was revoked or that ran out while the workspace was archived stays ended. | open | It waits for 3.4 and for the end by time of 1.4. By reading, a resume changes the pause's time alone, so it brings no right back. *Opens:* package 11. |
| 3.6 | An archived *scope* keeps the owner's rule of 12 December: it takes new work only when addressed by name. | open | No verb of the kernel finds a scope by its name, and `136-scope-gains-four-fields-in-its-level-1-shape.md` leaves what an archived scope may do to package 11. *Opens:* package 11. |
| 3.7 | *Transfer:* another party decides for the workspace. | open | No row says who decides for a workspace. *Opens:* a second owner of work. |
| 3.8 | The ids, records and receipts of a transferred workspace stay. | open | No act transfers one. A scope's `parent` and a task's `scope` are written once (402, L3), so a transfer that keeps L3 keeps each task's identity. *Opens:* a second owner of work. |
| 3.9 | The rights that came from the former ownership of this workspace end, and what the former party holds elsewhere stays. | open | No right says what it came from (1.3). *Opens:* a second owner of work. |
| 3.10 | *Delete:* the host gives no more access, and each copy that the host controls goes by its rule of retention. | open | No word deletes, and no rule of retention is written for a copy. By reading, the copies stand in the record store, the compartment's payload file, the spool, `sink.jsonl`, the directories of the sandbox and of the sessions, and each copy of the data directory. *Opens:* the first workspace that has to be deleted apart. |
| 3.11 | What was sent outside is named and not recalled. | open | An operation and its receipt name one effect, and a request entry names one model call. By reading, nothing lists them by workspace. *Opens:* the first workspace that has to be deleted apart. |
| 3.12 | A finding that crossed by a grant belongs to the workspace that took it. | open | Nothing crosses yet (1.9). *Opens:* a second owner of work. |
| 3.13 | What stays names no content: that the workspace stood, when it was deleted, by whom, and the receipts of effects outside. | open | No record says when a workspace was deleted or by whom. A scope row that stays keeps its name, aliases and purpose too, which are content. *Opens:* the first workspace that has to be deleted apart. |
| 3.14 | Two areas of work that have to be deleted apart need a separation that no build has inside one root. | open | The rows of all compartments stand in the one table `record` of `crates/tod-store-sqlite/src/layout.rs`. Payloads stand in one file for each compartment, and the projects of a root share one (605, SL1). Neither `RecordStore` nor `BlobStore` has a verb that erases. This file picks no separation. *Opens:* the first workspace that has to be deleted apart. |

## 4. Where the contracts meet

- **A finding that crossed is no cached context.** Under a read grant nothing crosses. What a prompt or a kept read of the
  taker holds of the giver's material is cached context, and 2.7 ends its use. Under a delegation the finding crosses and
  is the taker's own. A revoke, an archive, a transfer or a deletion on the giver's side ends the next question and takes
  back no finding.
- **A crossed finding has to stand without the giver's rows.** The gate denies a note with a cited row that is absent or
  out of reach, and it walks no evidence of a claim (`63-two-facts-on-a-task-record-what-it-took-in-and-read-and-read.md`).
  The builder of 1.9 owes a form that the gate still serves behind the giver's deletion. Its origin then names the id of a
  workspace of which 3.13 alone is left.
- **A deletion ends grants as a revoke does.** Each grant of the deleted workspace, given or taken, ends with it (1.4) in
  all four states of table 2.
- **A transfer moves no scope.** It changes who decides, and 402's L3 stands. The rights of 3.9 end by table 2.
- **An archive holds no grant open.** A revoke and an end by time count in an archived workspace as in an active one.
- **No row promises a time that nothing enforces.** Table 2 says what the host admits from a commit on. The deadlines that
  the code does enforce, those of a run, of a lease and of gathered evidence, run with or without a revoke.

## 5. The five tests

The owner named five tests. None is built here. Each has one assertion, and the builder of the rows that it needs writes
it.

| Name | Set-up | Assertion | Nearest landed case | What that case does not show |
|---|---|---|---|---|
| `two_users` | Two people of one organization, each with a workspace, a subject and a task of their own. | The task of each is denied the other's subject. | `a_revoked_access_denies_the_next_read_and_keeps_the_identity` in `identity.rs` | A person, since no value names one (402, L4). It also starts from an entry that lets the second root read the first. |
| `two_teams_that_share_a_member` | Two team workspaces of one organization, a subject in each, and one member with a task in each. | The member's task in one team is denied the other team's subject, which the member's other task reads. | `every_task_names_one_execution_workspace` in `identity.rs` | A member. It shows two roots of one organization as two workspaces and two principals, and it reads no subject. |
| `two_organizations_with_equal_names` | Two organizations in one store with equal names, aliases and purposes, which register one source name. | A task of one is denied the event that the other's source delivered. | `two_organizations_with_equal_names_read_nothing_of_each_other` in `identity.rs` | One source name for both. It gives each its own, since two registrations of one name share a cursor (402, L5). |
| `a_shared_project` | Two workspaces, two projects of the giver with a row in each, and a read grant that names the first project. | Of the two rows, the taker's task is served the one of the named project alone. | `flagged_claim_is_not_served_to_another_project` in `acceptance_p6.rs` | A grant between two workspaces. Its projects stand under one root, and in one compartment it serves every claim that is not flagged. |
| `a_revoked_membership` | One membership on which a running task, a queued task, a cached context and an item that can be retrieved all rest. It is revoked once all four stand. | Behind the revoke nothing that depends on it is admitted or handed on, on any of the four ways. | `a_revoked_access_denies_the_next_read_and_keeps_the_identity` in `identity.rs` | A membership, which has no record: it empties a scope's authority. It judges reads alone, with no queued task, no cached context and no retrieval. The cases of 2.7 and 2.9 each hold one further way. |
