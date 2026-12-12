# The third closing round's declines
Area: SQLite record store

By the campaign lead's ruling of 2026-12-10 on the third closing round of pull request 45, these findings stay
declined, each for the reason given:

- C2, a whole-page rule that refuses a cut the committed log covers: the lead's ruling stands, and "A refused
  store keeps its files as they were" states the rule and the refusal it gives such a store, which the engine's
  tools repair.
- C4, a page-aligned cut beside a log that holds an unrelated commit: the lead's ruling stands under this
  increment's fault model, a killed process, and "Four rules from the second delta round on the store file" now
  says that under that model the log holds the pages past the end.
- C16, an authorizer that ignores the reset of the repair setting: the caller hands over a connection with no
  authorizer of its own, as `from_connection`'s rustdoc states.
- C11, the leaked-backup fixture reading the main file while connections hold locks: the fixture change for C10
  takes its cause out, so both reads run while no connection in the process holds a lock on the main file.
- C9, the active-statement test's second case reading a setting the first case left: the change for C10 turns the
  setting back on before each case.
- C12, no test of the log's metadata error in the close policy: `hold_log` is gone, and the refusal's read of the
  log in its place keeps the close checkpoint off on such an error, the side that folds nothing.
- C7, a test that a process able to write a mode 0400 file fails: the checks run as an unprivileged user, for whom
  mode 0400 refuses the write.
- C14, a snapshot that reads an absent store file as an empty one: the one case without a store file is refused as
  `NotRegularFile` before any connection opens.
- C3, no fixture with a log that covers the cut page: the whole-page rule refuses such a store whatever the log
  covers (C2), as the fixtures with a junk log and with a committed log show.
- C13, no test of the whole-page rule through the recheck under the write lock: the recheck calls the same length
  check on the same path, which the tests drive on both constructors, and this unit's layout has one step.
- C6, the moved-name test's baseline taken after the open and the rename: the connection has read nothing when the
  baseline is taken, and the change for C5 asserts that the baseline holds the log and that the moved file stays
  empty after the refusal.
- C15, test authorizers that match the `Debug` text of an action: the adapter runs those statements as constants,
  and the lead kept the pattern under the earlier ruling.
