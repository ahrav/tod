# Create syncs a handle on the parent that it opened before the directory
Area: Intake spool

This extends "Sync the log's name before the layout commits", whose second paragraph gives the spool directory's
own handle to the first barrier, to the directory's parent. `create` opens a handle on the parent after it checks
`now` and resolves the path, before it makes the directory, and `lay` syncs that handle after the parent's sync by
path and before the layout commits, with `Failed` at the parent's step on its error. The directory's making adds
its entry to the parent, and a handle opened afterwards by path can miss a writeback error of that entry that
another handle's sync already consumed; the handle opened before reports each one recorded since its open. It
reports no error recorded before its open, and its passed sync is no evidence that the entry survives a power
loss on storage that does not honor a sync.

The handle takes no advisory lock. `create` opens it only where the parent is a directory, so a FIFO at the
parent's path cannot block the open, and it answers an error of the open after the directory's making, so a path
that exists still answers `PathExists` first. The case `create_syncs_the_parent_handle_it_opened_before_the_directory_existed`
runs `create`'s own steps through the private `make`, which takes the function that opens the parent's handle:
the function records that the directory is absent when it runs and returns a socket, whose sync answers EINVAL
while every sync by path passes, and `create` stops at the parent's sync with no layout, which `open` refuses as
`ApplicationId { found: 0 }`. With the open moved after the directory's making, the case failed at its first
assertion.
