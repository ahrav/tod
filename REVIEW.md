# Review policy

Review the diff for correctness first, then security, tests and simplicity. Stay
read-only. Read the changed code in full with its callers, its peers and its tests.

## What to report

Report every defect the change introduces, newly reaches, or leaves open in a
sibling of what it fixes, including one you rate low or cannot settle. Each gives:

- the file and line at the head;
- the trigger: a concrete input, fault or order of events, and what goes wrong;
- `blocker` for wrong results, lost data, a bypassed check or a crash that ordinary
  use, a tolerated fault or hostile input reaches, and `suggestion` for the rest;
- `confirmed` by lines you read or a command you ran, or `unsettled` with the
  evidence that would settle it;
- the smallest fix, after you read the callers of what it changes.

## How to look

- For each value read and acted on later, name what can change between the two.
- For each failed read, wait, sync or write, follow the error to what the caller
  then believes.
- For each changed guard, bound, name or limit, search the tree for its other
  copies and callers, and report one defect once with every place.
- Compare each claim of the docs, comments and commit messages with the code.
- A claim about code outside the diff cites the `path:line` you read.

Leave out taste, formatter and linter findings, and generated files. No findings
is a valid result: say what you checked.
