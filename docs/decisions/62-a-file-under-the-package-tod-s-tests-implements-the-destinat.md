# A file under the package tod's tests/ implements the destination port
Area: File destination

The contract's rule that the `tod` crate implements no port trait (C2 of the M0 contract) binds the crate's `src/`, which the grader
reads for the ports a crate implements. The wired test `crates/tod/tests/publisher.rs` implements the destination
port in a test-side wrapper over the file destination: it logs each `deliver` and `lookup` with its handle's
label and places the case's faults. That file is test code of its own target and adds no port to the package.
`crates/tod/src` holds no `impl` of a port trait.

`publisher::uncertain_write` wires the in-memory ports with the destination replaced by the wrapper, one wrapper
and one `open` of the file for each holder, each successor and the last worker, so all of them reach one file.
The binder that runs intake and bind to make the task stands on the in-memory ports, since neither verb calls
the destination. It reads `TOD_SEED`
in the form of the sealed files (decimal, 0 when unset, any other text fails the case) and draws from it, through
SplitMix64 over the seed and its label, the order of two kill cuts. It reads `TOD_TEST_DESTINATION`: a set value
names the file the grader made, which the case leaves in place; unset, the case makes a new directory under the
target's temporary directory by a call that fails where the name exists, makes its file there, and removes the
file and the directory by name after the run. A file that holds any byte at the start and a set value that
names no file each fail the case; a relative value resolves against the package's directory, where Cargo runs
the case.

Four operations of one task differ by destination text alone, so their keys differ; the scope grants all four.
At each kill cut a holder requests and dispatches, and the wrapper arms the store handle's kill once the file's
`deliver` returned `Ok`, at that handle's commit count of that moment: the outcome commit is refused, `dispatch`
returns `Unavailable`, and the operation reads `Dispatched` with no receipt while its line stands. A successor on
fresh handles takes the task once the store's clock passes the holder's expiry. At the dispatch cut it calls
`dispatch`; at the reconcile cut it calls `reconcile_task`, after which the operation reads `Confirmed`, and then
makes the request again and calls `dispatch`. Each successor's log holds lookups and no `deliver`. A worker then
meets a lost response, which appends a line and stores `Unknown` until a reconcile confirms it, and a dropped
request, which appends nothing, rests `Unknown` through a later `dispatch` that answers `OutcomeUnknown` and a
reconcile, and takes no further `deliver`. The file ends with three lines of three distinct keys, `line-1` to
`line-3` in the drawn order of the cuts and then the lost response, each key the id the case derives from the
fixture's own values. The case parses the lines with `serde_json` and writes nothing to standard output.
