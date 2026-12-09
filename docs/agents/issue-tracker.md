# Issue tracker

The work of a run lives in this repository's GitHub issues and pull requests.

## Labels

- `ticket`: a unit of planned work, filed from the run's plan.
- `follow-up`: work a unit found and left for a later issue.
- `defect`: a bug in code that has landed. The issue names the failing behavior and how to reproduce it.
- `run:<run_id>`: the run that filed the issue. Every issue a run files carries its run label.

## An issue's sections

An issue body holds three sections, each a level-two heading, in this order.

- `## Goal`: what the unit changes and why, in a few sentences.
- `## Acceptance`: the checks that show the unit done. Each one is a test or a command a reader can run. The
  unit is done when every file it adds stands in Rust or in a language that `languages.toml` names.
- `## Dependencies`: the issues this one waits for, one a line. `uses #N` means the unit builds on the code
  of issue N. `lands after #N` means the unit merges after the pull request of issue N. Both forms block: the
  issue waits until issue N is closed by its merged pull request. Any other mention of an issue, in this
  section or elsewhere, is a reference for the reader and blocks nothing.

## Pull requests

A pull request is one unit. It carries the change of one issue, and its description holds `Closes #N` for
that issue, so the merge closes the issue.
