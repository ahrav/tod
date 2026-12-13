use std::path::Path;
use std::time::Duration;

use rusqlite::params;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::Intake;
use tod_core::records::{SourceId, Timestamp};

use super::{BASE, NOW, arrival, at, case, other, source, spool, stored_rows};
use crate::{EXHAUSTED, IntakeSpool, OpenError};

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

#[test]
fn a_replacement_less_than_two_milliseconds_later_is_refused_and_makes_no_path() {
    let mut case = case("replacement-floor");
    let (dir, old) = spool(&mut case);
    let name = source("producer");
    old.append(&name, &arrival("a")).expect("append");
    let before = stored_rows(&dir);
    let free = case.path().join("free");
    let not_later = OpenError::NowNotLater {
        earlier: Timestamp::from_millis(NOW),
    };
    let refusals = [
        (0, OpenError::NowOutOfRange),
        (1 << 43, OpenError::NowOutOfRange),
        (NOW - 1, not_later.clone()),
        (NOW, not_later.clone()),
        (NOW + 1, not_later),
    ];
    for (millis, refusal) in refusals {
        for path in [&free, &dir] {
            let answer = old.replacement(path, Timestamp::from_millis(millis));
            assert_eq!(answer.expect_err("refused"), refusal, "at {millis} ms");
            assert!(
                std::fs::symlink_metadata(&free).is_err(),
                "no entry at the free path"
            );
        }
    }
    let next = old
        .replacement(&case.spool("next"), Timestamp::from_millis(NOW + 2))
        .expect("two milliseconds later passes");
    let first = next.append(&name, &arrival("b")).expect("append");
    assert_eq!(first, at(((NOW + 2) << 20) + 1));
    assert!(first > at(CEILING), "above the old spool's ceiling");
    assert_eq!(stored_rows(&dir), before, "the old spool's rows stand");
    drop((old, next));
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
    let next = old
        .replacement(&case.spool("next"), Timestamp::from_millis(NOW + 2))
        .expect("the first time the call admits");
    let first = next.append(&name, &kept).expect("append the kept arrival");
    let mut cursor = old.acked(&name).expect("acked");
    for chunk in [2, 1] {
        let batch = old.read(&name, cursor, chunk).expect("read the old spool");
        assert_eq!(batch.arrivals().len(), chunk, "a chunk of the drain");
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
    let batch = next.read(&name, cursor, 4).expect("read the replacement");
    assert_eq!(batch.arrivals(), [kept], "the kept arrival alone");
    assert_eq!(batch.position(), first);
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
    handle.ack(&full, through).expect("ack");
    assert_eq!(handle.left(&full), Ok(0), "after an acknowledgement");
    let late = IntakeSpool::create(&case.spool("late"), Timestamp::from_millis((1 << 43) - 1))
        .expect("create in the last millisecond");
    assert_eq!(late.left(&fresh), Ok((1 << 20) - 1), "the last millisecond");
    drop((handle, late));
    case.remove();
}
