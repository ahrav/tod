use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::params;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::Intake;
use tod_core::records::{SourceId, Timestamp};

use super::{BASE, NOW, Scratch, arrival, at, case, other, source, spool, stored_rows};
use crate::{EXHAUSTED, FILE_NAME, IntakeSpool, OpenError, absent, sidecar};

const CEILING: u64 = BASE + (1 << 20);

/// `seed` stores `name`'s row in the spool at `dir`, fully acknowledged, `under` positions below the ceiling
/// of a spool created at `NOW`.
fn seed(dir: &Path, name: &SourceId, under: u64) {
    let last = i64::try_from(CEILING - under).expect("fits");
    other(dir, Duration::ZERO)
        .execute(
            "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
            params![name.as_str().as_bytes(), last],
        )
        .expect("seed the source under its ceiling");
}

fn stored_base(dir: &Path) -> Vec<(i64, i64)> {
    let connection = other(dir, Duration::ZERO);
    let mut statement = connection
        .prepare("SELECT id, position FROM base ORDER BY id")
        .expect("prepare");
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query");
    rows.collect::<Result<_, _>>().expect("read the base")
}

/// The bytes of the spool's main file and of its log.
fn stored_bytes(dir: &Path) -> [Vec<u8>; 2] {
    let file = dir.join(FILE_NAME);
    ["", "-wal"].map(|suffix| std::fs::read(sidecar(&file, suffix)).expect("read the spool's file"))
}

/// `reopened` expects `live` to be the only handle on the spool at `dir`. `open` reads the stored base. For a
/// source with no appends, `acked` returns the spool's base.
fn reopened(dir: &Path, live: IntakeSpool, millis: u64) -> IntakeSpool {
    let (unfed, base) = (source("unfed"), Ok(at(millis << 20)));
    assert_eq!(live.acked(&unfed), base, "the live handle's base");
    drop(live);
    let again = IntakeSpool::open(dir).expect("the spool opens again");
    assert_eq!(again.acked(&unfed), base, "the base the spool stored");
    again
}

/// `last_failure` reads the calling thread's `errno`, an OS error code. A system call that fails stores its
/// code there. A successful call can leave an earlier error code in `errno`.
fn last_failure() -> Option<i32> {
    std::io::Error::last_os_error().raw_os_error()
}

/// `Times` holds an entry's modification time and change time, each as seconds and nanoseconds. Creating or
/// removing an entry in a directory updates both times of that directory.
type Times = [i64; 4];

fn times(path: &Path) -> Times {
    let found = std::fs::metadata(path).expect("read the entry's times");
    let (modified, changed) = (found.mtime(), found.ctime());
    [modified, found.mtime_nsec(), changed, found.ctime_nsec()]
}

/// A `Watch` preserves one directory timestamp baseline across calls that should refuse a path before lookup.
struct Watch {
    dirs: Vec<PathBuf>,
    stood: Vec<Times>,
}

impl Watch {
    /// `over` waits until `tick`'s mtime exceeds every watched directory's baseline mtime and ctime. A later
    /// creation in a watched directory then changes that directory's times.
    fn over(case: &mut Scratch, dirs: &[&Path]) -> Self {
        let tick = case.file(case.path().join("tick"));
        File::create_new(&tick).expect("make the tick file");
        let mut watched = vec![case.path().to_owned()];
        watched.extend(dirs.iter().map(|dir| dir.to_path_buf()));
        let stood: Vec<Times> = watched.iter().map(|dir| times(dir)).collect();
        loop {
            std::fs::write(&tick, [0]).expect("write the tick file");
            let [seconds, nanos, ..] = times(&tick);
            let later = |&[modified, modified_nanos, changed, changed_nanos]: &Times| {
                (modified, modified_nanos) < (seconds, nanos)
                    && (changed, changed_nanos) < (seconds, nanos)
            };
            if stood.iter().all(later) {
                return Self {
                    dirs: watched,
                    stood,
                };
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// `failure` seeds `errno` with the directory-open error for comparison after `replacement`.
    fn failure(&self) -> Option<i32> {
        let own = File::create(&self.dirs[0]).expect_err("a directory opens for no write");
        assert_eq!(
            last_failure(),
            own.raw_os_error(),
            "errno holds the watch's own failure"
        );
        own.raw_os_error()
    }

    fn times(&self) -> Vec<Times> {
        self.dirs.iter().map(|dir| times(dir)).collect()
    }

    /// A lookup, creation or open under an absent parent fails and changes `errno`. An entry created in a
    /// watched directory changes that directory's times even when the call removes the entry before returning.
    fn refused(
        &self,
        handle: &IntakeSpool,
        path: &Path,
        millis: u64,
    ) -> Result<IntakeSpool, OpenError> {
        let own = self.failure();
        let answer = handle.replacement(path, Timestamp::from_millis(millis));
        let last = last_failure();
        assert_eq!(last, own, "the call at {millis} ms fails no system call");
        assert_eq!(
            self.times(),
            self.stood,
            "the call at {millis} ms makes no entry in a watched directory"
        );
        answer
    }
}

#[test]
fn a_replacement_less_than_two_milliseconds_later_is_refused_and_makes_no_path() {
    let mut case = case("replacement-floor");
    let (dir, old) = spool(&mut case);
    let name = source("producer");
    old.append(&name, &arrival("a")).expect("append");
    let before = (stored_rows(&dir), stored_base(&dir));
    let bytes = stored_bytes(&dir);
    let free = case.path().join("free");
    let lost = case.path().join("absent");
    let orphan = lost.join("spool");
    let not_later = OpenError::NowNotLater {
        earlier: Timestamp::from_millis(NOW),
    };
    let refusals = [
        (0, OpenError::NowOutOfRange),
        (1 << 43, OpenError::NowOutOfRange),
        (NOW - 2, not_later.clone()),
        (NOW - 1, not_later.clone()),
        (NOW, not_later.clone()),
        (NOW + 1, not_later.clone()),
    ];
    let watch = Watch::over(&mut case, &[&dir]);
    for (millis, refusal) in refusals {
        for path in [&free, &dir, &orphan] {
            let answer = watch.refused(&old, path, millis);
            assert_eq!(answer.expect_err("refused"), refusal, "at {millis} ms");
            assert!(absent(&free), "no entry at the free path");
            assert!(absent(&lost), "no entry for the absent parent");
        }
    }
    let own = watch.failure();
    assert!(absent(&orphan), "the control's lookup fails");
    assert_ne!(
        last_failure(),
        own,
        "a failed lookup under the absent parent changes errno"
    );
    std::fs::create_dir(&free).expect("make the control's entry");
    std::fs::remove_dir(&free).expect("remove the control's entry");
    assert_ne!(
        watch.times()[0],
        watch.stood[0],
        "an entry made and removed changes its directory's times"
    );
    let next_dir = case.spool("next");
    let next = old
        .replacement(&next_dir, Timestamp::from_millis(NOW + 2))
        .expect("two milliseconds later passes");
    let first = next.append(&name, &arrival("b")).expect("append");
    assert_eq!(
        first,
        at(((NOW + 2) << 20) + 1),
        "above the old spool's ceiling"
    );
    let next = reopened(&next_dir, next, NOW + 2);
    assert_eq!(next.last(&name), Ok(first), "the position after a reopen");
    let caller = (stored_rows(&next_dir), stored_base(&next_dir));
    let caller_bytes = stored_bytes(&next_dir);
    let taken = next.replacement(&dir, Timestamp::from_millis(NOW + 4));
    assert_eq!(
        taken.err(),
        Some(OpenError::PathExists),
        "past both checks, create answers"
    );
    let after = (stored_rows(&dir), stored_base(&dir));
    assert_eq!(after, before, "the old spool's rows and base stand");
    assert!(
        stored_bytes(&dir) == bytes,
        "the old spool's file and log keep their bytes"
    );
    let called = (stored_rows(&next_dir), stored_base(&next_dir));
    assert_eq!(called, caller, "the calling spool's rows and base stand");
    assert!(
        stored_bytes(&next_dir) == caller_bytes,
        "the calling spool's file and log keep their bytes"
    );
    let kept = old.read(&name, at(BASE), 4).expect("read the old spool");
    assert_eq!(kept.arrivals(), [arrival("a")], "the old delivery stands");
    let later_dir = case.spool("later");
    let later = next
        .replacement(&later_dir, Timestamp::from_millis(NOW + 6))
        .expect("a time above the floor passes");
    let third = later.append(&name, &arrival("c")).expect("append");
    assert_eq!(third, at(((NOW + 6) << 20) + 1), "the requested time");
    let later = reopened(&later_dir, later, NOW + 6);
    assert_eq!(later.last(&name), Ok(third), "the position after a reopen");
    other(&dir, Duration::ZERO)
        .execute("UPDATE base SET position = position + (4 << 20)", [])
        .expect("move the stored base four milliseconds later");
    let answer = old.replacement(&free, Timestamp::from_millis(NOW + 1));
    assert_eq!(
        answer.err(),
        Some(not_later),
        "the floor is the base the handle holds"
    );
    assert!(absent(&free), "no entry at the free path");
    let held_dir = case.spool("held");
    let held = old
        .replacement(&held_dir, Timestamp::from_millis(NOW + 2))
        .expect("two milliseconds after the handle's base passes");
    let held = reopened(&held_dir, held, NOW + 2);
    drop((old, next, later, held));
    case.remove();
}

#[test]
fn a_source_at_its_last_position_is_served_by_the_replacement() {
    let mut case = case("replacement-serves");
    let (dir, old) = spool(&mut case);
    let name = source("producer");
    seed(&dir, &name, 3);
    for (under, key) in [(2, "a"), (1, "b"), (0, "c")] {
        assert_eq!(old.append(&name, &arrival(key)), Ok(at(CEILING - under)));
    }
    let kept = arrival("kept");
    let full = old.append(&name, &kept).expect_err("exhausted");
    assert_eq!(
        (full.kind(), full.detail()),
        (PortErrorKind::Refused, EXHAUSTED),
        "the fourth append meets the ceiling"
    );
    assert_eq!(
        old.acked(&name),
        Ok(at(CEILING - 3)),
        "the three deliveries are unacknowledged"
    );
    let next_dir = case.spool("next");
    let next = old
        .replacement(&next_dir, Timestamp::from_millis(NOW + 2))
        .expect("the first time the call admits");
    let poll = next
        .read(&name, at(CEILING - 3), 4)
        .expect("poll the empty replacement");
    assert!(
        poll.arrivals().is_empty(),
        "the replacement holds no delivery"
    );
    assert_eq!(
        poll.position(),
        at((NOW + 2) << 20),
        "the replacement's base"
    );
    let back = old
        .read(&name, poll.position(), 4)
        .expect_err("a read after a position of the new spool");
    assert_eq!(
        back.kind(),
        PortErrorKind::Refused,
        "the old spool refuses it"
    );
    assert_eq!(
        old.acked(&name),
        Ok(at(CEILING - 3)),
        "the refusal moves nothing"
    );
    let first = next.append(&name, &kept).expect("append the kept arrival");
    let mut cursor = old.acked(&name).expect("acked");
    let drained = [arrival("a"), arrival("b"), arrival("c")];
    for chunk in drained.chunks(2) {
        let batch = old
            .read(&name, cursor, chunk.len())
            .expect("read the old spool");
        assert_eq!(batch.arrivals(), chunk, "a chunk of the drain in order");
        cursor = batch.position();
        old.ack(&name, cursor).expect("ack");
    }
    assert_eq!(cursor, at(CEILING), "the drain reaches the ceiling");
    assert_eq!(
        old.acked(&name),
        Ok(at(CEILING)),
        "acked reaches the ceiling"
    );
    assert_eq!(old.last(&name), Ok(at(CEILING)), "acked equals last");
    assert_eq!(old.left(&name), Ok(0), "the source is exhausted");
    let tip = old.read(&name, cursor, 4).expect("poll the drained spool");
    assert!(
        tip.arrivals().is_empty(),
        "the drained spool holds no delivery"
    );
    assert_eq!(tip.position(), cursor, "the poll stays at the ceiling");
    let peer = source("peer");
    let peer_cursor = old.acked(&peer).expect("peer cursor");
    assert_eq!(old.last(&peer), Ok(peer_cursor), "peer initially drained");
    let late = arrival("late");
    let late_position = old.append(&peer, &late).expect("old append returns");
    assert_eq!(old.last(&peer), Ok(late_position));
    let pending = old.read(&peer, peer_cursor, 4).expect("resume the drain");
    assert_eq!(pending.arrivals(), [late]);
    old.ack(&peer, pending.position())
        .expect("ack the late arrival");
    assert_eq!(
        old.acked(&peer),
        Ok(late_position),
        "peer drained before cutover"
    );
    let batch = next.read(&name, cursor, 4).expect("read the replacement");
    assert_eq!(batch.arrivals(), [kept], "the kept arrival alone");
    assert_eq!(batch.position(), first);
    let next = reopened(&next_dir, next, NOW + 2);
    let again = next
        .read(&name, cursor, 4)
        .expect("read the reopened replacement");
    assert_eq!(again, batch, "the same batch after a reopen");
    drop((old, next));
    case.remove();
}

#[test]
fn the_reading_gives_a_sources_distance_at_the_start_near_the_end_and_at_the_end() {
    let mut case = case("replacement-left");
    let (dir, handle) = spool(&mut case);
    let (fresh, near, full) = (source("fresh"), source("near"), source("full"));
    assert_eq!(handle.left(&fresh), Ok(1 << 20), "the whole range");
    handle.append(&fresh, &arrival("a")).expect("append");
    assert_eq!(handle.left(&fresh), Ok((1 << 20) - 1), "one less");
    seed(&dir, &near, 2);
    assert_eq!(handle.left(&near), Ok(2), "two under the ceiling");
    seed(&dir, &full, 1);
    let through = handle
        .append(&full, &arrival("b"))
        .expect("the last position");
    assert_eq!(through, at(CEILING));
    assert_eq!(handle.left(&full), Ok(0), "at the ceiling");
    let refused = handle.append(&full, &arrival("c")).expect_err("exhausted");
    assert_eq!(
        (refused.kind(), refused.detail()),
        (PortErrorKind::Refused, EXHAUSTED)
    );
    assert_eq!(handle.left(&full), Ok(0), "after a refused append");
    let unseen = source("unseen");
    assert_eq!(
        handle.left(&fresh),
        Ok((1 << 20) - 1),
        "fresh keeps its own count"
    );
    assert_eq!(handle.left(&near), Ok(2), "near keeps its own count");
    assert_eq!(handle.left(&unseen), Ok(1 << 20), "a name with no row");
    let peer = IntakeSpool::open(&dir).expect("open a second handle");
    assert_eq!(peer.append(&unseen, &arrival("d")), Ok(at(BASE + 1)));
    assert_eq!(
        handle.left(&unseen),
        Ok((1 << 20) - 1),
        "the watcher sees the peer's append"
    );
    assert_eq!(
        handle.acked(&full),
        Ok(at(CEILING - 1)),
        "the last delivery pends"
    );
    let pending = handle
        .read(&full, at(CEILING - 1), 4)
        .expect("read the last delivery");
    assert_eq!(pending.arrivals(), [arrival("b")], "the last delivery");
    handle.ack(&full, through).expect("ack");
    assert_eq!(handle.acked(&full), Ok(through), "the ack moves the cursor");
    assert_eq!(handle.left(&full), Ok(0), "after an acknowledgement");
    let late = IntakeSpool::create(&case.spool("late"), Timestamp::from_millis((1 << 43) - 1))
        .expect("create in the last millisecond");
    assert_eq!(late.left(&fresh), Ok((1 << 20) - 1), "the last millisecond");
    late.append(&fresh, &arrival("f"))
        .expect("append in the last millisecond");
    assert_eq!(
        late.left(&fresh),
        Ok((1 << 20) - 2),
        "one less in the last millisecond"
    );
    let free = case.path().join("late-free");
    let refusals = [
        (
            NOW,
            OpenError::NowNotLater {
                earlier: Timestamp::from_millis((1 << 43) - 1),
            },
        ),
        (
            (1 << 43) - 1,
            OpenError::NowNotLater {
                earlier: Timestamp::from_millis((1 << 43) - 1),
            },
        ),
        (1 << 43, OpenError::NowOutOfRange),
    ];
    for (millis, refusal) in refusals {
        let answer = late.replacement(&free, Timestamp::from_millis(millis));
        assert_eq!(answer.err(), Some(refusal), "the last spool at {millis} ms");
        assert!(absent(&free), "no entry at the free path");
    }
    let second = IntakeSpool::create(&case.spool("second"), Timestamp::from_millis((1 << 43) - 2))
        .expect("create in the second-last millisecond");
    let answer = second.replacement(&free, Timestamp::from_millis((1 << 43) - 1));
    let floor = OpenError::NowNotLater {
        earlier: Timestamp::from_millis((1 << 43) - 2),
    };
    assert_eq!(answer.err(), Some(floor), "the second-last spool");
    assert!(absent(&free), "no entry at the free path");
    let third = IntakeSpool::create(&case.spool("third"), Timestamp::from_millis((1 << 43) - 3))
        .expect("create in the third-last millisecond");
    let last_dir = case.spool("last");
    let last = third
        .replacement(&last_dir, Timestamp::from_millis((1 << 43) - 1))
        .expect("the last spool that has a replacement");
    let first = last.append(&fresh, &arrival("e")).expect("append");
    assert_eq!(
        first,
        at((((1 << 43) - 1) << 20) + 1),
        "the last millisecond's base"
    );
    let last = reopened(&last_dir, last, (1 << 43) - 1);
    assert_eq!(last.last(&fresh), Ok(first), "the position after a reopen");
    drop((handle, peer, late, second, third, last));
    case.remove();
}

#[test]
fn a_failed_handle_answers_the_reading_as_last_does_and_makes_the_replacement() {
    let mut case = case("replacement-failed");
    let (dir, old) = spool(&mut case);
    let (name, fresh) = (source("producer"), source("fresh"));
    seed(&dir, &name, 0);
    assert_eq!(old.left(&name), Ok(0), "the row at the ceiling reads");
    other(&dir, Duration::ZERO)
        .execute("UPDATE source SET last = last + 1, acked = acked + 1", [])
        .expect("store the row one past the ceiling");
    let peer = IntakeSpool::open(&dir).expect("open a second handle");
    let damage = peer.last(&name).expect_err("last answers damage");
    assert_eq!(damage.kind(), PortErrorKind::Unavailable);
    assert_eq!(
        damage.detail(),
        "the source's stored deliveries are damaged"
    );
    assert_eq!(old.left(&name), Err(damage), "left answers as last does");
    assert!(old.lock().is_none(), "the damage closes the handle");
    let closed = old.last(&fresh).expect_err("last on the failed handle");
    assert_eq!(closed.kind(), PortErrorKind::Unavailable);
    assert_eq!(old.left(&fresh), Err(closed), "left on the failed handle");
    let free = case.path().join("free");
    let lost = case.path().join("absent");
    let orphan = lost.join("spool");
    let refusals = [
        (0, OpenError::NowOutOfRange),
        (
            NOW + 1,
            OpenError::NowNotLater {
                earlier: Timestamp::from_millis(NOW),
            },
        ),
    ];
    let watch = Watch::over(&mut case, &[&dir]);
    for path in [&free, &orphan] {
        for (millis, refusal) in refusals.clone() {
            let answer = watch.refused(&old, path, millis);
            assert_eq!(
                answer.err(),
                Some(refusal),
                "the failed handle at {millis} ms"
            );
            assert!(absent(&free), "no entry at the free path");
            assert!(absent(&lost), "no entry for the absent parent");
        }
    }
    let next_dir = case.spool("next");
    let next = old
        .replacement(&next_dir, Timestamp::from_millis(NOW + 2))
        .expect("the failed handle makes the replacement");
    let first = next.append(&fresh, &arrival("a")).expect("append");
    assert_eq!(first, at(((NOW + 2) << 20) + 1), "above the old ceiling");
    let next = reopened(&next_dir, next, NOW + 2);
    assert_eq!(next.last(&fresh), Ok(first), "the position after a reopen");
    drop((old, peer, next));
    case.remove();
}
