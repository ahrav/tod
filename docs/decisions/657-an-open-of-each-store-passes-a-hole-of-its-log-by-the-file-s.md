# An open of each store passes a hole of its log by the file system's answer
Area: SQLite record store

An open of the record store, an open of the spool and a compartment's first use pass a hole of the log, in the
first-block test and in the walk for a later commit. They read the piece of zeros that leads to the hole and no piece
that lies inside it behind that one. No answer changes. This entry completes three entries, and "The landed sentences"
quotes each sentence of them that it ends. Issue 657 holds the rule under package 1, "Records and store" (#19).

The code is five functions, called walks here. `past_zeros` stands in `crates/tod-store-sqlite/src/lib.rs`, in
`crates/tod-blob-fs/src/write.rs` and in `crates/tod-intake-spool/src/lib.rs`, and `later_commit` in the first two. The
spool's `walk` passes a hole since entry 587 and keeps its form: where the next data stands past its range and inside
the last piece, it reads that piece of zeros too.

## The rule

A piece is what a walk reads by one call, at most 1 MiB. Behind a piece whose bytes are all zero, the walk asks the file
system for the next offset at or behind the piece's end that holds data, by a seek of the kind `SEEK_DATA`.

1. An offset inside the walk's range: the walk goes on at the last piece boundary at or below it. The boundaries stay
   those of the walk that reads every piece. So a piece that holds data is read at the offset and with the length that it
   had, and a frame that straddles the hole's end is read whole.
2. No data to the file's end (`ENXIO`), or an offset at or past the range's end: the walk ends as it does behind a last
   piece of zeros.
3. Any other failure of the seek: the walk reads the next piece, and asks again behind the next piece of zeros. No failed
   seek fails an open.

In the record store and in a compartment the walks take a log through the trait `Log`, which adds the seek to `FileExt`.
Its form for `File` is the bare seek. Its default answers `ENOSYS`, so a log type with no descriptor has every piece read.

## Why no answer changes

A hole reads as zeros, so each piece that a walk passes is a piece of zeros.

- `past_zeros` returns the first byte above 0, or the range's end. No hole holds such a byte.
- `later_commit` judges the piece of zeros that leads to the hole. A full piece holds at least 15 frames, at the largest
  page of 65,536 bytes, and only a range's last piece is shorter, with none behind it. A frame of zeros has page number 0
  and no mark, so it fails. Behind three of them the three running checksums are each 0 and 0, and the state of the last
  mark is that of a failing frame's own commit. Each further frame of zeros leaves both as they are. So the state behind
  one piece of zeros is the state behind any count of them.

## The descriptor's position

The seek moves the position of the descriptor that the walk reads: the one that `first_byte` opens in the record store,
that `first_use` opens in a compartment and that `empty_log` opens in the spool. No later call reads that position. The
step's reads and writes of the log name their offsets, and its other calls on the descriptor are the length and the sync.
`log_length` of the record store, `log_length` of a compartment's share and the spool's `room` each seek from the file's
end, on the descriptor that `held_log` opens.

## The dependency

The crate `rustix`, version 1.1, joins the record store's crate and the blob store's with its default features off and the
features `fs` and `std`, as the spool's crate has it. Its reason: `rustix::fs::seek` asks for data by a safe call, so each
crate keeps `#![forbid(unsafe_code)]`. The lock file held it already. By `cargo tree` it adds two crates to each build on
Linux, `rustix` and `linux-raw-sys`, and `cargo deny check` passes.

## What stays

- A range of written zeros is read piece by piece, so it costs by its length.
- A file system that gives no answer to the seek, or that calls the whole file data, has every piece read.
- The walks trust the file system's answer. One that answers "no data" over written bytes makes an open pass where the
  walk that reads every piece refuses. A cache that still holds bytes over a range which the file system reports as a
  hole, as a failed writeback might leave, would be such a case: not laid. The case of each crate writes its data with no
  sync and reads that the file system answers data for it.
- A log that is cut under the step's write lock, behind the read of its length, ends the walk at a hole that reaches the
  new end. The walk that reads every piece answered a failed read there. No writer of the engine cuts the log under that
  lock.
- The first-block test reads 256 frames of zeros by their first 12 bytes ahead of its first piece, as entry 598 has it.

## The landed sentences

Each sentence is quoted whole from its entry, with its lines at commit `92e8ff88e7e2`. Where another line of these
entries or of entry 577 has a walk read each frame or each piece behind the count, "The rule" holds for the pieces of a
hole.

### Entry 587, on the spool's open

- Lines 102 to 103: "The first-block test follows by a change of its own." Ended: this entry is that change.

### Entry 598, on the first block

- Line 201: "What stays is a limit: a start over a log with such a hole takes the times below ahead of its refusal
  or its open." Ended: those times are now of a hole on a file system that gives no answer, and of written zeros.
- Lines 204 to 205: "In the pieces of rule 3 it takes seconds to about two minutes, by the frame's size." Ended in the same
  way: a hole that the file system reports costs one piece and one seek.
- Lines 210 to 212: "It is not built: the standard library has no safe call for it, the three adapters forbid `unsafe`, and
  issue 598 takes no new dependency." Ended: the skip is built, by the safe call of `rustix`.
- Lines 212 to 213: "In the record store and in a compartment `later_commit` reads the same range again where the salts are
  the index's, so a skip in `past_zeros` alone would leave that open as slow as its walk." Ended: both walks pass the hole.
- Line 236: "An open beside a sparse log at the frame bound is slow by "The cost"." Ended where the file system reports the
  hole.

### Entry 588, on a compartment's first use

- Lines 94 to 96: "No frame of a finished commit holds such salts, so a walk there could refuse nothing, and over a log
  that is one hole up to the frame bound it would read 144 GB." Its last clause ends: a walk there would now read one piece
  of such a hole. It stands that the walk could refuse nothing there, and the block runs none.
- Line 98: "Behind the engine's own header the walk reads each frame, a hole's too." Ended: behind a piece of zeros the
  walk passes the pieces of a hole. The condition on the header's magic, which that paragraph gives, stands.
