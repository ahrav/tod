# Findings policy

Written on 2026-12-11 by the author of the enrollment's specification in the repository owner's place, from the
owner's standing rules for this repository, and approved by the campaign's lead. The owner has not confirmed it.
Findings and proposed fixes are written by AI models and can be wrong or incomplete.

- **What to report.** Every finding that breaks a row of `ledger.json`: a lane that fails on unchanged code, a
  statement that cannot be held as written, a witness that is not reached, a mutant that turns nothing red.
  Defects found while proving that break no row go into one grouped note in the pull request.
- **Findings without a fix.** Welcome. A finding comes with the lane's failing lines at a named commit, or with a
  test that fails on the current code.
- **Fixes.** A fix of production code travels as a ticket of its own and never inside a proof ticket.
- **Refactoring for proof.** Two factorings are accepted ahead: `OperationId::encode` and `FencingToken::passes`,
  each with the unchanged tests and suites as the evidence that behavior is unchanged. Any other change of
  production code for a proof's sake is a request to the lead.
- **Weakening.** No statement, bound, witness, cover or pin is weakened, removed or stubbed to make a run green.
  A proof that does not close within its ticket's budget is a request to the lead with what was tried.
- **New statements.** A statement proposed during the work queues for the lead and enters the ledger at a new
  freeze, with every row back to `open`. A property that traces to no sentence written before this enrollment
  stays a hypothesis under `excluded`.
- **Form.** One pull request a ticket. Each result is stated with its label, its bounds, its assumptions and its
  limits, and a sampled or bounded result is never called a proof.
