# The enrollment's statements come from its companion issues byte for byte
Area: Formal evidence

The enrollment's contract is five files: `verification/ledger.json` (one row for each agreed statement, with its
source, fixed text, bounds, assumptions, label, witness, mutant and oracle, every row `open`),
`verification/statements.md` (each row's sheet: its further fixed rules, witnesses, mutants and limits),
`verification/project.yaml` (scope, fault model, tool pins, trusted base and frozen paths),
`verification/findings-policy.md` and `verification/judges/formal.sh` (the rows' judge, a launcher that calls
the workspace's runner for one row). The launcher runs once the runner lands with a later ticket of the
enrollment. Until then each Kani row is run by the M1 gate's bare command `cargo kani --harness <name>` and read
against its sheet's lines, and every row stays open; the M1 gate keeps those bare commands after the runner
lands. The enrollment panel wrote the statements, and the enrollment specification's (#75) two
companion issues carry each file between marker lines with its sha256. The first commit of the enrollment's
first ticket adds the five files with exactly those bytes and nothing else, so the tree and the agreed text are
compared byte for byte. An implementer writes only what a sheet leaves open: the harness code around a fixed
block and its covers. A change of a contract file enters only by a ruling of the campaign's lead, in a commit of
its own that names the ruling.
