# Two integrity files stand apart from the sealed one
Area: Invariant tests

This entry extends "One sealed file tests against the contract alone". Invariants 7 to 10 of the integrity
specification (#23) get two test files of the core crate, each a test binary of its own that the campaign seals
as a part of its own: `crates/tod-core/tests/integrity_i7_i8.rs`, with the cases under `integrity::i7::` and
`integrity::i8::`, and `integrity_i9_i10.rs`, which the second integrity ticket adds. Each follows the sealed
file's rules, read as C2 of #23 reads them: each carries its own copy of the sealed file's helpers that its cases
call, and the sealed file stays as it is. The closed list of names gains the five items of decision 1 that the
first file calls (`Kernel::propose_change`, `ChangeRequest`, `DenialKind::Oversight`, `KernelError::Unproven`,
`CheckStage`), `Link::new`, and the supporting types of a link's and a claim's fields. The files build two kinds
of record that the sealed file does not: links, and tasks with no parent and no event.

A copied helper differs from the sealed one in two ways only: what the kill sweep alone reads or calls is left
out, and a value the sealed fixture fixes becomes a parameter, such as the source, the scope, an event's kind or
a payload. The first file copies the seed stream, the run and its assertion helper, the fixture's ports, the
worker and the observer reads, the helpers for arrivals, intake, the finding task, waits, events and the
takeover, and four helpers of the sealed file's second part: the completion's intake, the fixture commit, the
scope row and the owner's re-scope. Its own fixtures stand beside them: the fixture of decision 2 of #23 for the
`i7` cases
and a fixture with no source for the `i8` case, which holds the builder's project and a verifier scope under the
root. The builders of links, results and accounts take the scope, the compartment, the state and the cited copy,
so the second file copies them with the `i8` fixture. Every fixture commit is read back through the observer
before the next verb call, and the read-back of a scope asserts each grant its row depends on, held or absent.

A case asserts the read-backs of its fixture commits, what the copied helpers assert, and what decisions 2 and 7
of #23 name for it, and nothing more, because every assertion binds each later kernel once the file is sealed.
The copied helpers, the two fixtures and the builders of links, results and accounts landed with the file's first
push, ahead of its cases, and the cases' own helpers came with the cases; this entry follows
them in the commit that adds the cases.
