# An acceptance child refuses a case directory outside the scratch root
Area: SQLite record store

By the lead's step after the decision panel's rulings on the declines, this entry replaces the item on C36 of "The
closing round's declines on the record store", which kept the child's trust in the directory its command names.
A kill case's child resolves that directory and the build's `CARGO_TARGET_TMPDIR`, and refuses a directory that
does not resolve strictly beneath that root, the root itself among them, before it opens or creates any store:
it reports the refusal on its pipe and panics. The reason: a child run with inherited variables, or with a path
that a link sends elsewhere, would otherwise commit into a store no parent made (findings C36 and C12 of two
review rounds). The case `acceptance::children::refuse_a_case_directory_outside_the_scratch_root` starts the step
child and the commit child with a directory beside the root, a link beneath the root to it, and the root, and
requires the refusal, the test harness's failure status and an empty directory beside the root.

The step child also checks its pass entry and its store's files before it opens the store (finding C8 of the
closing round, taken by the lead after the decision panel's ruling on its decline, and findings C5, C2, C1 and C3
of the delta round over the merge of the base, taken by the lead's answer to request `37-delta6-open-findings`).
It reads the pass entry `site-N` with `symlink_metadata`: it creates the store where the entry is absent, by
`SqliteStore::create`, whose directory and file creates fail where the name exists, accepts a real directory, and
refuses any other kind. It then reads `store.db`, and the log `store.db-wal` and the index `store.db-shm` where
they exist, the same way, and accepts a regular file with one link alone: a symbolic link of any target, one that
names itself or names a missing file among them, a file with a second hard link and any other kind are refused.
The commit child makes the same check of its store's three names, behind `child_dir` and ahead of
`SqliteStore::open` (finding C1 of the delta round over the commit `31afa47`, taken by the lead's answer to request
`37-delta7-commit-child-links`); both children call one test function, `harness::plain_store_files`, and the
production `SqliteStore::open` keeps its own checks as they stand. The commit child runs while the parent holds
the store open, so it accepts a log and an index that exist as regular files with one link. The step child opens
`store.db` read-write with the no-mutex and no-follow flags and without the create flag, and refuses a file the
engine finds to be a link. A refusal reports the same line and panics. The reason: a symbolic link or a hard link
planted beneath an ordinary case directory would otherwise send either child's writes to a store outside it, and a
link the engine cannot resolve would end the child without the refusal line. The limit that stays, for both
children: the checks and the open are separate calls by name, so they hold for a tree that no other writer changes
while a child runs. The cases `acceptance::children::refuse_a_link_at_the_pass_entry` and
`acceptance::children::refuse_a_link_at_the_store_file` plant a symbolic link at `site-1` to a closed, valid
store outside the case directory and at `site-1/store.db` to that store's file,
`acceptance::children::refuse_a_hard_link_at_the_store_file` plants a hard link at `site-1/store.db` to such a
file, and `acceptance::children::refuse_a_store_file_that_links_to_itself` plants a
`store.db` that links to itself. `acceptance::children::refuse_a_dangling_link_at_the_store_file` plants a
`site-1/store.db` that links to a missing name outside the case directory and requires that name absent and its
directory empty after the child ends, and `acceptance::children::refuse_a_hard_link_at_the_commit_child_store_file`
starts the commit child with the role `commit hook 0` and `hook/store.db` hard-linked to the file of a closed store
outside the case directory, and removes the link by name before teardown. Each requires the refusal and the failure
status, and the link cases with a closed outside store require its file names and bytes unchanged.
