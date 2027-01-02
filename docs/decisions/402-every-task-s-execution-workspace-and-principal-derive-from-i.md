# Every task's execution workspace and principal derive from its scope chain
Area: Tasks, ledger and gate

Ticket 402 is the first pull request of the first retrieval contract: it gives every stored task one execution
workspace and one principal, derived from rows the store already holds, and stores neither. The core holds the
two ids and their pair in `crates/tod-core/src/identity.rs`: `WorkspaceId`, `PrincipalId` and `Identity`, with one
constructor, `Identity::of_chain`, over a resolved scope chain, the two readings `Identity::workspace` and
`Identity::principal`, and one reading of each id, `WorkspaceId::scope` and `PrincipalId::scope`, that returns
its scope's `ScopeId`. The kernel's host read `Kernel::identity` stands in `crates/tod-kernel/src/identity/mod.rs`;
`402-the-host-read-kernel-identity-answers-five-ways-and-writes-n.md` records it. Later pull requests of the
retrieval contract key a provider's entries by the workspace and judge by the principal; they build each identity
through this one constructor.

## The four terms

- **Execution workspace.** One root scope, a stored, well-formed `Scope` whose `parent` is `None` and whose id
  differs from `ScopeId::STORE`, with every scope whose parent chain ends at it. A task's execution workspace is
  the workspace of its own `scope`. The term names a set of scopes. The Cargo workspace, the decision area
  "Workspace" of this directory and the sandbox port's resource kind `ResourceKind::Workspace` are three other
  things that share the word.
- **Principal.** The agent of a task's own scope, named by that scope's id. It is never the event's deliverer and
  never the parent task. The HTTPS listener's `Admission::principal` names a delivery's caller, a separate value
  that no identity reads.
- **Organization.** A set of workspaces. It is a contract with no stored form: no record holds an organization.
- **Membership.** A relation of a principal to a workspace. It is a contract with no stored form: no record holds
  a membership.

The identity of a task is the pair of its execution workspace and its principal. It is a function of the task's
`scope` field and of the `id`, `scope` and `parent` fields of the scope rows of its chain. Which answer the read
gives also reads that the task row stands and that it is well-formed. No name, alias, purpose, path, session text,
payload, compartment, grant, pause, parent task or event enters it.

The three types derive `Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `PartialOrd`, `Ord` and `Hash` and no serde
trait, so a record field of one of them does not build: nothing can be stored by a later slip. Their fields are
private, and the core offers no conversion into any of the three from a text, from bytes or from a `ScopeId`.
The constructor is the one way to an id, so every id comes from a chain that passed its five rules. The constructor
judges the form of the chain it is handed and reads no store: a hand-built chain of well-formed scopes gives an
identity as a stored one does. The identity of a stored task comes from `Kernel::identity` alone, and hand-built
chains belong to tests and fixtures. Two
doc cases marked `compile_fail` parse a text of 32 hex digits into each id, and each stands beside a twin that
parses the same text into a `ScopeId` and builds; a `compile_fail` case passes for any build error, so the twin
ties the failure to the missing parse.

`Identity::of_chain` takes the scopes by reference, the task's own scope first and the root last, so the kernel
hands it the rows of the gate's `scope_chain` by a map over its pairs and copies none. It gives nothing for an
empty chain, a chain whose last scope has a parent, a chain with a scope whose `parent` differs from the id of the
scope after it, a chain that holds an ill-formed scope, and a chain that holds the store's own scope. A hand-built
chain that repeats an id, such as `[x, y, x2]` where `x2` holds the id of `x` and no parent, keeps those five
rules. The constructor takes a chain of distinct scopes from its caller: `scope_chain` stops at a scope it already
holds, so the kernel's walk yields none that repeats, and the constructor holds no sixth check.

## The requirements of the workspace text

The workspace text (organization workspaces and isolation) lists seven requirements. This increment takes four:

- **Requirement 1, "A user or agent can belong to multiple workspaces."** Stated as a contract with nothing built:
  one party in two workspaces is two principal values, one for each workspace's scope, and no read relates them.
  No record holds a membership.
- **Requirement 2, "Every task has one explicit execution workspace."** Every stored task answers one workspace and
  one principal through `Kernel::identity`, or a denial where its row is ill-formed or its chain does not resolve.
  The cases `every_task_names_one_execution_workspace` and `a_task_without_a_resolved_chain_is_denied` of
  `crates/tod-kernel/tests/identity.rs` and the unit cases `a_chain_names_its_root_and_its_first_scope` and
  `a_chain_that_breaks_one_rule_names_nothing` of the core file show it.
- **Requirement 4, "Background agents operate under independently authorized identities."** Stated as a contract
  with nothing built: a task that no person started runs as the agent of its own scope under its own scope
  chain's grants. A task's reads and sends are judged from its own scope chain alone, so a task holds its own
  chain's grants and never the sum of what its principal or its organization may do elsewhere.
- **Requirement 7, "Two organizations can use identical resource names, project paths and session identifiers
  without interference."** Workspaces are told apart by minted ids and by nothing else, and the gate judges a read
  by compartment. The case `two_organizations_with_equal_names_read_nothing_of_each_other` plants three roots of two
  organizations with equal names, aliases and purposes and two subjects with one alias: a task of one
  organization is denied the other's subject and the event that names the other's blob, the blob store answers
  nothing under the reader's compartment for the other's hash, and each workspace of one organization differs from
  the other's. The case `a_revoked_access_denies_the_next_read_and_keeps_the_identity` holds the two users of one
  organization: a host commit that leaves the second user's root with no read denies that user's next read of the
  first user's subject, and both identities stand as before.

No verb of the kernel takes an `Identity`, a `WorkspaceId` or a `PrincipalId` as an input of an admission, and the
gate's file reads none of them.

## The limits L1 to L6

A limit says what this increment holds and where it stops. None is an open defect.

- **L1.** A workspace is a root scope. Where one organization holds several workspaces, each is a root scope of its
  own. Scopes under one root share one workspace id and differ by principal, so two areas of work that a host
  places under one root are one workspace. Shown by `every_task_names_one_execution_workspace`: the four tasks under
  `a1` answer the workspace `a1`, and the seven tasks answer the three roots as the set of workspaces.
- **L2.** A task delegated into a child scope runs in the delegator's workspace. The scope chain is the delegation
  chain, and it is also read as the workspace's hierarchy; a delegation across workspaces stays outside this
  increment. Shown by the same case: the tasks at the child `a1c` and the grandchild `a1g` answer the workspace
  `a1` with their own scopes as principals.
- **L3.** A scope's `parent` and a task's `scope` are written once, in the commit that creates the row, and no host
  commit changes a stored scope's `parent`. No stored record names a workspace, so such a commit would move its
  tasks' workspace with no write to them. Every production writer of a scope keeps the rule and no check enforces
  it: the store accepts the commit. `402-the-host-read-kernel-identity-answers-five-ways-and-writes-n.md` states
  the rule with the host act it rules out. Shown by a reading of the diff of ticket 402, which adds no put of a
  scope row and no assignment to a scope's `parent` outside test code, and by the standing cases
  `acceptance::p6::no_verb_puts_a_scope` and `acceptance::p6::a_funded_model_turn_puts_no_scope`.
- **L4.** No value names a person, and a membership and an organization have no record. One party in two
  workspaces is two principal values. Two people's tasks share a principal when the tasks have the same scope.
  Events from one source can bind to existing tasks in different scopes, each with its own principal.
  A background task in the scope of a person's task shares that task's principal:
  "independently authorized" holds where the host gives background work a scope of its own. Shown by reading: the
  constructor reads the `id`, `scope` and `parent` fields of scope rows alone.
- **L5.** Requirement 7 is read over two stores that meet at one provider. Within one store the names the store
  keys by (a source's, a destination's, a delivery's) stand outside "resource names": two organizations in one
  store that register the same source name share one cursor. Their deliveries match as redeliveries only when the
  delivery keys also match. The two events of `two_organizations_with_equal_names_read_nothing_of_each_other`
  hold one delivery key under two source names for that reason. The change half of "read and change nothing"
  rests on standing behavior.
  `register_wait` answers `WrongTask` where the wait stored under the requested correlation id names another task.
  `request_effect` derives its operation id from the compartment, effect kind, destination and what the task
  serves: a goal uses the goal tag and task id; a finding uses the finding tag and subject id. It answers
  `WrongTask` when the operation stored under that id belongs to another compartment, even if it names the
  caller's task. A running task can replace a same-compartment `Intended` operation when the store has room for
  the replacement and send. The replacement keeps the operation id and names the caller as its task. With fewer
  versions left, a matching repeat returns the stored id
  without a write; a different request returns `OutOfRange`. Shown by the standing cases
  `an_intent_over_a_stored_operation_of_another_compartment_is_refused_before_any_payload_put` of
  `crates/tod-kernel/tests/verbs.rs` and `acceptance::p3::handled_mark_names_its_continuation` of
  `crates/tod-kernel/tests/acceptance_p3_finish.rs`, and by reading the store's keys; the provider's keying by
  workspace is a later pull request's.
- **L6.** An event that names a task binds to it from any workspace. A workspace has no budget of its own. The
  binary serves one root. A record's compartment is a stored field and is not tied to its workspace. Shown by the
  standing case `acceptance::p6::every_other_compartment_is_private`, by the task `t2(a1g)` of
  `every_task_names_one_execution_workspace`, which stands in the compartment of its own scope and answers the
  workspace `a1`, by a reading of `Kernel::model_call`, whose hold and settle stand on the spend row of the
  task's own scope, by a reading of `bind_event` in `crates/tod-kernel/src/router/mod.rs`, which returns the task
  an event already names before it reads any scope, and by a reading of `register` and `intake_root` in
  `crates/tod/src/serve/setup.rs`, which put and read the one root and the one intake cursor of the binary's
  intake.

## What stays open

Whether a task stores its execution workspace was weighed and settled: it is derived, single and typed, supplied
by the kernel and never by a run. A stored stamp would change a sealed record. The question comes back with the
first host act that must move a scope between roots, behind a ruling on the sealed field.
