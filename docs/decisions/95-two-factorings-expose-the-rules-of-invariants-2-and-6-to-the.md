# Two factorings expose the rules of invariants 2 and 6 to the proofs
Area: Formal evidence

`OperationId::derive` keeps its signature and its digest. Its encoding moves into `OperationId::encode`, a
`pub(crate)` function that takes the compartment, the task's id, the `serves` value and the kind and destination
as byte slices, and feeds a sink the version byte, then each of the four encoded fields as its length in 8
little-endian bytes and its bytes. `derive` hashes exactly what `encode` feeds, so a proof over the stream
speaks about the digest's input without calling the hash. The unit test `digest_follows_the_recorded_encoding`
pins version 1's bytes at a goal input and a finding input, unchanged.

The fence comparison becomes `FencingToken::passes(self, stored: Option<Self>) -> bool`, in an `impl` block of
its own after the counter macro's invocation: a presented token passes exactly where the task's row stands and
its token equals the presented one, and an absent task fails. The in-memory record store's commit check calls it
with the token of the task's row as it stood before the commit, and with `None` where no task row stands, which
includes a task the same commit inserts. The kernel's own read-side test of the token stays, since it chooses the
error a verb returns; the store's fence is the rule.

Both factorings keep behavior: every test that the gate's default run executes passes unchanged, the record
store's conformance suite among them, and no test file changed. The default filter skips the whole
`integrity_i7_i8` binary, so its four cases, which fail on the base for the reason the reference kernel's entry
above gives, did not run. The findings policy accepts these two factorings ahead of the proofs; any other change of production
code for a proof's sake is a request to the campaign's lead.
