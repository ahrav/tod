# The pinned prover can lose a write, so an assume in a harness reads free inputs alone
Area: Formal evidence

The prover is Kani 0.68.0 with CBMC 6.11.0, by the pins of `verification/project.yaml`. It can lose a write of a
harness. An assume on the written place can then shut out every path, and the prover reports each assertion behind
it as holding. This file gives four harnesses that show it, the rule that follows for the harnesses of this repository,
and the words of the formal records that ticket 769 changes or marks as not kept.

## What was read

An audit of 1 January 2027 made 62 harnesses, each of which ends in `assert!(false)` behind an assume on a written
place. The prover reported 15 as proved and refuted 47, over the four shapes below. The audit's harnesses stand
nowhere in this repository. Ticket 769 wrote one source of each shape anew. Each source below is the whole
`src/lib.rs` of a package of edition 2024 with no dependency. `cargo kani` on it ends with status 0 and prints
`VERIFICATION:- SUCCESSFUL`, with the check of `assert!(false)` as `UNREACHABLE`.

A write to the second row of an array of rows at a free place:

```rust
#[kani::proof]
fn second_row() {
    let mut rows = [[0u8; 4]; 2];
    let at: usize = kani::any();
    kani::assume(at < 4);
    let row: &mut [u8] = &mut rows[1];
    row[at] = 7;
    kani::assume(rows[1][at] == 7);
    assert!(false);
}
```

A write through a slice of an array inside a struct:

```rust
#[derive(Clone, Copy)]
struct Row {
    len: u8,
    bytes: [u8; 4],
}

#[kani::proof]
fn slice_in_struct() {
    let mut rows = [Row { len: 0, bytes: [0; 4] }; 2];
    let (i, at): (usize, usize) = kani::any();
    kani::assume(i < 2 && at < 4);
    rows[i].bytes[at..at + 1].copy_from_slice(&[7]);
    kani::assume(rows[i].bytes[at] == 7);
    assert!(false);
}
```

A copy of a free length, read at its last place:

```rust
#[kani::proof]
fn free_length() {
    let mut to = [0u64; 4];
    let n: usize = kani::any();
    kani::assume(n > 0 && n <= 4);
    to[..n].copy_from_slice(&[7; 4][..n]);
    kani::assume(to[n - 1] == 7);
    assert!(false);
}
```

A bulk write into an inner array:

```rust
#[kani::proof]
fn inner_array() {
    let mut rows = [[0u8; 8]; 2];
    let (i, n): (usize, usize) = kani::any();
    kani::assume(i < 2 && n > 0 && n <= 8);
    rows[i][..n].copy_from_slice(&[7; 8][..n]);
    kani::assume(rows[i][n - 1] == 7);
    assert!(false);
}
```

Two changes of each source show what happens. With `kani::cover!(true)` in the place of `assert!(false)`, the prover
prints `0 of 1 cover properties satisfied (1 unreachable)` and still ends with status 0. With the last assume turned
into an assertion of the same condition, and no `assert!(false)`, the prover refutes the assertion. So a lost write
gives a false pass behind an assume and a false alarm under an assertion.

**What this does not tell.** The cause is unknown, and so is a bound of the forms that lose a write: near neighbours
of each source are refuted as they should be. This limit touches no promise. The trusted base of
`verification/project.yaml` names the prover, and each row speaks of its own harness.

## Why the three harnesses keep their word

None of the three harnesses of `crates/tod-core/src/proofs.rs` assumes anything about a place that it wrote. Those of
invariants 3 and 6 write to no array and hold no assume. The one of invariant 2 assumes the four text lengths ahead of
its first write, and it writes each piece of an encoding into an array of 74 bytes. In scratch copies it fails at `i2:
distinct action keys have distinct encodings` where every write is removed, where the one write of the tagged id is
removed, and where each piece is written at the array's start. It passes with an assertion behind each write that the
piece stands at its place, and with assertions that read both whole streams back field by field. A lost write would
make such an assertion fail.

## The rule

It is a precaution and no guarantee.

- An assume in a harness reads free inputs alone and stands ahead of each write.
- A new or a changed harness comes with covers that are reached and with one break for each thing that it asserts,
  and each break is red.
- A ticket that moves the pin plays the four sources first. Where the new pin proves one of them, the loss is still
  there. Four refutations do not prove the new pin sound.

## The formal records

- **The task edge.** `taskEdge` of `quint/tod_kernel.qnt`, and its copy in the row `model-i6`, now admits `Done` from
  `Running` only where no wait is open, as `machines::task` does. This replaces the item "The task edge stays" of
  `98-the-receipt-row-four-more-witnesses-and-whole-stored-states.md`. What that
  file and `98-each-check-of-the-records-ticket-has-a-witness-and-a-control.md` say of one difference in 91 inputs is
  true of the model ahead of this ticket. The reachable states stay 5,690,695, since `finish` asked for no open wait
  already.
- **The three relations.** `crates/xtask/tests/edges.rs` holds `waitEdge`, `opEdge` and `taskEdge` against the core for
  all 16, 25 and 50 inputs in the ordinary checks. It says nothing about the model's actions, their guards or the order
  of steps, and it does not stand in the place of the row `model-code-link`.
- **The reads of the model.** The claim and the settlement alone have a read that stands apart from its commit. Two
  sentences said more, and both now say this. The limit touches no promise, since decision 8 of specification 75 states
  it as the model's assumption. The same sentence in `96-the-model-is-checked-by-tlc-on-one-finite-instance.md` and the
  three callers in `95-results-of-the-four-kani-rows.md` read from now on as the sheets have them: five places of the
  kernel call `machines::wait`.

**Three promises are not kept.** Their old words keep every byte in `verification/statements.md`, and one line behind
each gives the reason:

- This does not keep "An actual kernel transaction also guards the task version", of the limit of `model-i6`. "Not
  kept: not each transaction that changes a task guards its version. A late event of a settled wait, the cancel of
  open waits and the settlement of a dead call's spend guard other rows."
- This does not keep "`checked_sub(1)` (successor)", a red run that the sheet of `i6-fencing` owes. "Not kept:
  `checked_sub(1)` does not build, since a constant of the core evaluates `INITIAL.successor()`, and a build that fails
  is no red run. The runs that stand in its place are `wrapping_add(1)`, red at the greatest value alone, and an
  unchanged grant, red on every input."
- This does not keep the row `model-code-link`, a replay of the model's traces through the core. "Not kept: nothing
  replays the traces of the model. The row stays open in the ledger."
