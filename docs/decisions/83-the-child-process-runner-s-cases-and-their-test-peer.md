# The child-process runner's cases and their test peer
Area: Ports

The peer of every case of `tod-runner-child` is the crate's own test binary, started again through the adapter.
A case's launch is `/bin/sh` with `-c`, `exec "$0" "$@" 3>&1 1>&2`, the test binary's path, the case's full
name, `--exact`, `--nocapture` and `--test-threads=1`, and two pairs: the seed as `TOD_SEED` and the role as
`TOD_RUNNER_CHILD_ROLE`. `exec` keeps the shell's process id for the peer, gives it the host's pipe as
descriptor 3 and sends the harness's text to the null device. A case function first calls `peer::play` with
its file's map from a role's name and the seed to a part: a script behind the core's `ScriptedPeer` with a hook
behind each reply, the file's own function over the raw helpers, or a host role. A peer's report, its process
id, environment, arguments, descriptors, working directory and process group, travels in the bytes of a `ModelCall` as the `postcard` form of one
tuple, decoded to a value that uses every byte. A peer writes only to a descriptor 3 that is a pipe. A scripted
peer whose reply is missing or fails to decode writes a header of kind 0, so its run ends as `Broken` where the
script's own exit ends it as `Exited`, and a stalled peer returns once its parent changes or ten
hang guards of paced sleeps passed. The helper that ends
a peer with signal 9 ends the process that calls it. The support file names no item of `tod-kernel`.

Every port call of an acceptance case runs on a helper thread under a hang guard of 20 seconds, and a paced
wait polls at 1 ms up to 20,000 idle polls, the same span; the guard turns a call that a wrong adapter blocks
into a failed case and holds no time the case asserts: it stands two orders of magnitude above the cases' grace
of 200 ms and one above the 2 s of the three legs of `tests/child.rs` that read a peer's marker behind a refused
reply, the longest grace that a launch of these cases holds. No case makes a file or a directory; every child a case starts is reaped by the end sequence, in a `stop`,
the poll or `answer` that first observes an end, the `answer` that refuses a reply, or the drop of its adapter
value, and the conformance case and `tests/child.rs` read `/proc` for the children of the test
process; `tests/child.rs` also shows that the poll which observes a peer's exit reaps it with no `stop`. The
host role of `child_gets_the_allowlist_alone` exits with a status of its own, 7, once its last assertion has
passed, so a run of the test binary that matches no case fails the case. The acceptance cases draw every byte and length from `TOD_SEED` through SplitMix64: the requests'
bodies, where a cut falls, the wrong kinds' lengths, the undecodable first byte, the added byte, the lengths of
the two large replies and the canary.

Leg 2 of `peer_ignoring_stop_is_killed_and_reaped` is the case that a stop of a run at work leaves no process
of the runner: its peer has written three requests, reply 2 is blocked in the writer, `stop` returns with the
peer's process id gone from `/proc`, and the poll behind it returns `Ended(Stopped)`, so no request of that run
is handed over afterwards. The run's processes are the one child, since the shell's `exec` makes it the peer.

The change of the status read (`83-the-child-process-runner-reads-a-child-s-state-by-one-waitid.md`) added four
things to the cases' support: a receipt pipe of the test process, named to the conformance case's peer that asks
and hangs by a third pair, `TOD_RUNNER_CHILD_RECEIPT`, to which that peer writes the frame of each reply it
decoded; a fixed marker that a peer whose launch names the pipe for the rest of its input writes there once its
copy returned at the input's end, and one that the unit cases' relay role writes to its witness pipe the same
way; a bound of 200,000 status reads at 1 ms on each run that the silence check starts, behind which the check
kills and collects the run and fails; and the test binary of the status cases, `tests/status.rs`, which runs with
`harness = false` and starts each role as its own path under std's `Command`, with no adapter.
