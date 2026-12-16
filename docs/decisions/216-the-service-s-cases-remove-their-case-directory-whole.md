# The service's cases remove their case directory whole
Area: Workspace

`40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md` reads that each on-disk case of the package
`tod` that keeps stores makes its scratch directory with `stores::Scratch::new(root, name)`, and "After the run,
the run removes what it made, by name". For the cases of `crates/tod/tests/serve.rs`,
`crates/tod/tests/serve_kill.rs` and `crates/tod/tests/shadow.rs`, which share the fixture
`crates/tod/tests/service/support.rs`, the second sentence ends here, and their removal takes this form.

A case of the service starts the service's entry over its directory, and the entry makes names that the case does
not choose: a staging directory for each set-up, named from the host's entropy; the engines' log names of the two
stores and of the spool; a compartment's file named from a scope id that the set-up mints. The cases also plant
leftovers, move a store's part out of `data` and kill a child at each stop point of the set-up, so the names
under a case's directory differ from case to case and from kill to kill. A list of those names would be read back
from a listing of the directory at its end, which removes by name no more safely than one walk.

`support::Case::new` resolves `CARGO_TARGET_TMPDIR` and makes the case's directory there with
`stores::Scratch::new`, as decision 40 asks: a new name that holds the case, the process id, the time and a count,
mode 0700 whatever the umask, the run's user as its owner, and the chain of directories above it read by that
decision's rule. It records the directory's device and inode. `Case::finish` reads the name with no link followed
and requires a directory with the same device and inode, then removes it with `fs::remove_dir_all`, which removes
a link at a name and follows none. `Case` holds no constructor over a directory it did not make, so `finish` runs
only over a directory that `Case::new` made; the kill child builds its layout from the parent's directory with
`Layout::new`. A case that fails leaves its directory, which the build's own clean removes.

What is left: the identity read and the walk resolve the name apart, so a process of the run's user that replaces
the directory between the two can turn the walk to the replacement, and the walk descends into a filesystem
mounted beneath the case's directory. The cases mount nothing and run as the run's user beneath a scratch root
that only that user can change.
