# An open of each store passes a hole of its log by the file system's answer
Area: SQLite record store

An open of the record store, an open of the spool and a compartment's first use pass a hole of the log, in the
first-block test and in the walk for a later commit. They read the piece of zeros that leads to the hole and no piece
that lies inside it behind that one. The answer of each stays where the log keeps its length under the step and the file
system reports a hole only over bytes that a read gives as zeros. "Where an answer differs" names the two states outside
that condition. This entry completes the entries of issues 587, 588 and 598 and ends a sentence or a clause of entries 36,
38 and 40. "The landed sentences" names each file and quotes what this entry ends. Issue 657 holds the rule under
package 1, "Records and store" (#19).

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
On targets where `rustix` exposes `SeekFrom::Data`, `File` uses the bare seek. On other targets it uses the default,
which answers `ENOSYS`. Both an unsupported target and a log type with no descriptor read every piece.

## Why an answer stands

Over a log that keeps its length, and over holes that a read gives as zeros, each piece that a walk passes is a piece of
zeros.

- `past_zeros` returns the first byte above 0, or the range's end. No piece of zeros holds such a byte.
- `later_commit` judges the piece of zeros that leads to the hole. A full piece holds at least 15 frames, at the largest
  page of 65,536 bytes, and only a range's last piece is shorter, with none behind it. A frame of zeros has page number 0
  and no mark, so it fails. Behind three of them the three running checksums are each 0 and 0, and the state of the last
  mark is that of a failing frame's own commit. Each further frame of zeros leaves both as they are. So the state behind
  one piece of zeros is the state behind any count of them. The code holds the condition of three frames: `later_commit`
  asks for data only where a full piece holds three frames or more, and reads the next piece otherwise.

## Where an answer differs

- A log that someone outside the engine cuts under the step's write lock, behind the read of its length. The seek answers
  `ENXIO` where the asked offset lies in a hole that reaches the new end, or at or past the new end. The walk ends there, and
  the walk that reads every piece answered a failed read. The rule on `ENXIO` gives this, as in the spool's `walk` since entry
  587. A new open of the cut log gives the same answer. No writer of the engine cuts the log under that lock. One case in
  each crate holds both answers over a cut log.
- A file system that answers "no data" over bytes that a read gives. The walks trust the answer, so an open can pass where
  the walk that reads every piece refuses. By its source, Linux's XFS can answer so behind a failed writeback: it drops the
  delayed allocation of the page that it could not map, and the page stays readable in the cache. The state is not laid. It
  is no ordinary write without a sync: the case of each crate writes its data with no sync and reads that the file system
  answers data for it. What bounds the state: a walk passes pieces behind the frames that the engine admits and no admitted
  frame. A service start built with the feature `host-os` advises the cached pages of a log away ahead of its open, where
  it holds the leases. That advice is no proof that a page left.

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
- A range that is allocated and not written, as `fallocate` leaves it, can cost by its length too. There the file system
  answers from the page cache, and pages that the walk's own reads bring in can count as data. No answer changes by it.
- A file system that gives no answer to the seek, or that calls the whole file data, has every piece read.
- A start of the service reads a log whole ahead of its open, a hole too. Where its step holds the leases of the stores'
  files, `digest` in `crates/tod/src/stores.rs` hashes each log that holds bytes, and once more where the read behind the
  advices answers `index`. The file `564-a-start-keeps-a-whole-store-and-tells-a-lost-pass.md` holds that cost under "The
  time of a start". This entry changes the walks of the three adapters alone.
- The first-block test reads 256 frames of zeros by their first 12 bytes ahead of its first piece, as entry 598 has it.
- Each walk's condition fails at the range's end. A walk whose condition holds there has no end: it reads no byte, takes
  the empty piece for zeros, and the seek sends it back to the end. The tool `cargo-mutants` builds six such walks:
  `past_zeros` in each of the three crates, `later_commit` in a compartment, and `later_commit` in the record store twice,
  by `<=` and by `==`. The spool's test build lists each read, so the host's memory ends the walk there.

## The landed sentences

Each sentence is quoted whole from its entry, with its lines at commit `92e8ff88e7e2`. Where another line of these
entries or of entry 577 has a walk read each frame or each piece behind the count, "The rule" holds for the pieces of a
hole.

### Entry 587, on the spool's open

- Lines 102 to 103: "The first-block test follows by a change of its own." Ended: this entry is that change.

The file is `587-the-spool-s-open-refuses-a-log-with-an-answered-append-behin.md`.

### Entry 598, on the first block

The file is `598-an-open-refuses-a-log-whose-first-block-does-not-stand-as-it.md`.

- Line 201: "What stays is a limit: a start over a log with such a hole takes the times below ahead of its refusal
  or its open." Ended for the walks of the three adapters: those times are now of the ranges that "What stays" names, which
  the walks read piece by piece. The digest of a service start still reads the hole.
- Lines 204 to 205: "In the pieces of rule 3 it takes seconds to about two minutes, by the frame's size." Ended in the same
  way: a hole that the file system reports costs one piece and one seek.
- Lines 210 to 212: "It is not built: the standard library has no safe call for it, the three adapters forbid `unsafe`, and
  issue 598 takes no new dependency." Ended: the skip is built, by the safe call of `rustix`.
- Lines 212 to 213: "In the record store and in a compartment `later_commit` reads the same range again where the salts are
  the index's, so a skip in `past_zeros` alone would leave that open as slow as its walk." Ended: both walks pass the hole.
- Line 236: "An open beside a sparse log at the frame bound is slow by "The cost"." Ended where the file system reports the
  hole.

### Entry 588, on a compartment's first use

The file is `588-a-compartment-s-first-use-refuses-a-log-with-a-later-put-beh.md`.

- Lines 94 to 96: "No frame of a finished commit holds such salts, so a walk there could refuse nothing, and over a log
  that is one hole up to the frame bound it would read 144 GB." Its last clause ends: a walk there would now read one piece
  of such a hole. It stands that the walk could refuse nothing there, and the block runs none.
- Line 98: "Behind the engine's own header the walk reads each frame, a hole's too." Ended: behind a piece of zeros the
  walk passes the pieces of a hole. The condition on the header's magic, which that paragraph gives, stands.

### Entries 36, 38 and 40, on the dependencies of the two stores' crates

Each ends for the direct dependencies of these two crates alone, and so does the clause of C1 of #19 that each "depends on
`tod-core` and `rusqlite` alone". Issue 657 asks for `rustix` in both. The declaration of `rusqlite` stands.

- `36-rusqlite-with-the-engine-compiled-in-five-crates.md`, lines 6 to 7: "It depends on `tod-core` and `rusqlite`
  alone." Ended: the record store's crate depends on `rustix` too.
- `38-tod-blob-fs-six-crates.md`, lines 6 to 7, a clause of the sentence: "It depends on `tod-core` and `rusqlite`
  alone". Ended: the blob store's crate depends on `rustix` too. The rest of the sentence stands.
- `40-the-package-tod-wires-the-two-stores-behind-two-features.md`, lines 13 to 14, a clause of the sentence: "so the two
  adapters together add the `rusqlite` graph and nothing beside it". Ended: on Linux they also add `rustix` and
  `linux-raw-sys`.
