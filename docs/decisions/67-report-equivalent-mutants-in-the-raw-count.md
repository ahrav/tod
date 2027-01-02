# Report equivalent mutants in the raw count
Area: Invariant tests

This replaces the exclusion in "Mutation runs take the nextest profile". The workspace selects nextest only.
The four open flags have separate bits, so each of the three OR-to-XOR replacements gives SQLite the same
flags. The name cargo-mutants matches does not include the operands: an exclusion by function name could hide
a different expression whose flags overlap. Report equivalent survivors separately from caught mutants.
