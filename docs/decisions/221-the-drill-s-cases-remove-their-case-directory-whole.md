# The drill's cases remove their case directory whole
Area: Drills and loads

`40-each-run-of-a-bench-or-an-on-disk-case-makes-a-scratch-direc.md` reads that each on-disk case of the package
`tod` that keeps stores makes its scratch directory with `stores::Scratch::new(root, name)`, and "After the run,
the run removes what it made, by name". `216-the-service-s-cases-remove-their-case-directory-whole.md` ends that
second sentence for the cases of `crates/tod/tests/serve.rs`, `crates/tod/tests/serve_kill.rs` and
`crates/tod/tests/shadow.rs`. For the cases of `crates/tod/tests/drill.rs`, which share the same fixture,
`crates/tod/tests/service/case.rs`, the sentence ends here too, and their removal takes the form of decision
216: `support::Case::new` makes the case's directory under `CARGO_TARGET_TMPDIR` with `stores::Scratch::new` and
records its device and inode, and `Case::finish` reads the name with no link followed, requires the same
directory, and removes it with `fs::remove_dir_all`.

A drill's case runs the service's set-up through the drill's world, and the set-up makes names that the case does
not choose: a staging directory for each set-up, named from the drill's entropy; the engines' log names of the two
stores and of the spool; a compartment's file named from a scope id that the set-up mints. The cases also keep the
worlds of failed controls and of a failed drill, the emptied drill directory of a pass whose line was not written,
in process and from the built binary, and one case builds a service's root. On a build with the listener's
feature the service's wiring wires that root whole. On a build of the drill target's three declared features the
case writes the health file and the set-up makes the stores. A list of those names would be read back from a
listing of the directory at its end, which removes by name
no more safely than one walk. Each case reads what it asserts of a kept world, its listing, its mode and its
files, before `finish` runs.

The removal of a drill's own world stays by name: `World::remove` and `drill::world::judged` call
`load::removed`, and the unit cases of `crates/tod/src/drill/world.rs` remove their `Scratch` by name. What is
left is decision 216's: the identity read and the walk resolve the name apart, so a process of the run's user that
replaces the directory between the two can turn the walk to the replacement, and the walk descends into a
filesystem mounted beneath the case's directory. The cases mount nothing and run as the run's user beneath a
scratch root that only that user can change.
