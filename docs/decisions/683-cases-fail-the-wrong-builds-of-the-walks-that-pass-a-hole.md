# Cases fail the wrong builds of the walks that pass a hole
Area: Invariant tests

Five unit cases and one case under `crates/tod-intake-spool/tests/` fail the wrong builds of the walks that pass a hole
of a store's log and that stayed green behind issue 657. A wrong build is one planted change of one function. The walks
and their rule stand in `657-an-open-of-each-store-passes-a-hole-of-its-log-by-the-file-s.md`. Issue 683 holds the rule
under package 1, "Records and store" (#19). No production line changes.

## The kinds that the cases fail

- **The range's end.** Data one byte below the range's end is taken as past it, so the walk passes over that byte.
- **An answer below the asked offset.** The walk goes back to it, and reads what it has read. The right walk takes such an
  answer as the asked offset, and reads the next piece where one remains. The rule of entry 657 speaks of an offset at or
  behind the asked one. The cases lay the answer 0 alone, which stands ahead of the range.
- **A failure of the seek.** `EIO` is taken as "no data", as `ENXIO` is. The cases lay nine failures, and behind each one
  the walk reads the next piece.
- **One seek alone.** `later_commit` asks behind its first piece of zeros and behind no later one.
- **State kept over a hole.** `later_commit` keeps the three sums or the mark from the frame ahead of the hole, or it
  keeps a seed alone: the second, the third or both as they stood, that frame's stored sum as the third, or the stored sum
  continued over one frame of zeros as the second or the third.
- **The seek of the spool's build that ships.** The unit cases bring their own form of the seek to `past_zeros` and
  `walk`. A seek that fails in the build that ships makes an open read the whole hole. A seek that answers "no data"
  there makes it pass over the frames behind the hole.

`each_walk_judges_an_answer_at_its_ranges_end_below_the_asked_offset_or_failed` holds the first four in the record store
and in the blob store, over a log type that tells a set answer.
`past_zeros_judges_an_answer_at_its_ranges_end_below_the_asked_offset_or_failed` holds the first three in the spool's
`past_zeros`, over a real file, a set failure and `/dev/zero`, whose seek answers 0 to each request on Linux.
`behind_a_hole_later_commit_holds_no_sum_and_no_mark_of_a_frame_ahead_of_it` holds the fifth in the two stores.
`an_open_passes_a_hole_of_4_gib_and_refuses_the_frames_behind_it` holds the last.

## A hole's cost is read by bytes and by no clock

The case of the build that ships lays a log of 4 GiB by its length alone and reads `rchar` of the calling thread around
the open. The open reads at least 2,000,000 bytes, which shows that both walks read their first piece, and less than
64 MiB. A walk that reads the hole reads 4 GiB. A slow host moves neither bound, and it moves a time.

The bound holds where the file system reports the log as a hole, as XFS does. Elsewhere a right open reads the whole log.
So the case asks the file system itself ahead of the open, and fails there with a message that names the file system.

## The default answer of the stores' log type

`Log::next_data` answers `ENOSYS` where a log type has no form of its own. A default that answers the asked offset changes
no walk, in either store: `next_piece` then gives the next piece, as it does behind a failure. So the cases above pass
under that build by right. One landed case in each store reads the default's answer itself and fails under it:
`the_walk_reads_whole_frames_in_pieces_of_at_most_1_mib` in the record store and
`a_read_that_hands_back_a_part_of_the_12_bytes_is_read_on` in the blob store.

## What stays

- The spool's unit case ends a walk that goes back to offset 0 by a failed read there. A walk that goes back by whole
  pieces, with a signed division that rounds toward zero, comes to its first piece again and again. The case then runs
  on until a limit of the run's time or of the host's memory ends it, and no assertion tells that build.
- Two builds of the spool's `walk` pass every case of the crate: one that asks the seek once alone, and one that goes back
  to an answer below the asked offset. The first costs reads and changes no answer. For the second, `/dev/zero` reaches
  `past_zeros` alone.
