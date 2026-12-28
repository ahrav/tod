use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{FORM_LEVEL, Position, SourceId};
use tod_intake_spool::IntakeSpool;

use super::health::Failure;
use super::run::POSITIONS;
use super::setup::source;
use crate::operator::{Projects, Spooled};

pub const LOW: u64 = POSITIONS / 2;

/// `left`, `last`, and `acked` can reflect different spool states. Each read error yields `None` for the
/// corresponding field.
///
/// `read` sets `form_level` to this binary's `FORM_LEVEL`. A caller whose record store stands at another level
/// sets the field from `SqliteStore::form_level`.
#[must_use]
pub fn read(spool: &IntakeSpool, failed: Option<PortErrorKind>, since: Option<u64>) -> Spooled {
    read_of(spool, &source(), (failed, since))
}

pub(super) fn read_of(spool: &IntakeSpool, source: &SourceId, (failed, since): Failure) -> Spooled {
    let (left, last) = extent(|| spool.left(source).ok(), || spool.last(source).ok());
    let acked = spool.acked(source).ok().map(Position::get);
    Spooled {
        source: source.as_str().to_owned(),
        layout: tod_intake_spool::LAYOUT,
        left,
        range: ranged(last, acked, left),
        last,
        acked,
        failed,
        failing_since_ms: since,
        form_level: FORM_LEVEL.get(),
        records_layout: tod_store_sqlite::LAYOUT,
    }
}

pub fn projects(
    records: &dyn RecordStore,
    spool: &IntakeSpool,
    failure: impl Fn(&SourceId) -> Failure,
) -> Projects {
    let read = |(name, source): (String, SourceId)| {
        let spooled = read_of(spool, &source, failure(&source));
        (name, spooled)
    };
    Some(
        super::projects::stored(records)?
            .into_iter()
            .map(read)
            .collect(),
    )
}

/// `extent` reads `left` before `last`: once `left` reaches zero, appends cannot advance `last`.
fn extent(
    left: impl FnOnce() -> Option<u64>,
    last: impl FnOnce() -> Option<Position>,
) -> (Option<u64>, Option<u64>) {
    let left = left();
    (left, last().map(Position::get))
}

/// `ranged` returns the range label for `left` when `last`, `acked`, and `left` are all `Some`; otherwise it
/// returns `None`.
#[must_use]
pub fn ranged(last: Option<u64>, acked: Option<u64>, left: Option<u64>) -> Option<&'static str> {
    last.and(acked).and(left).map(range)
}

#[must_use]
pub const fn range(left: u64) -> &'static str {
    if left == 0 {
        "ended"
    } else if left < LOW {
        "low"
    } else {
        "open"
    }
}

#[cfg(test)]
mod tests {
    use super::{range, ranged};

    #[test]
    fn the_range_reads_ended_low_or_open_by_what_is_left() {
        let rows = [
            (0, "ended"),
            (1, "low"),
            (524_287, "low"),
            (524_288, "open"),
        ];
        for (left, word) in rows {
            assert_eq!(range(left), word, "left={left}");
        }
    }

    #[test]
    fn a_failed_read_of_any_of_the_three_figures_leaves_the_range_unread() {
        let (last, acked, left) = (Some(10), Some(7), Some(524_288));
        assert_eq!(ranged(last, acked, left), Some("open"));
        assert_eq!(ranged(None, acked, left), None, "the last position");
        assert_eq!(ranged(last, None, left), None, "the acknowledged position");
        assert_eq!(ranged(last, acked, None), None, "what is left");
        assert_eq!(ranged(last, acked, Some(0)), Some("ended"));
    }

    #[test]
    fn an_append_between_the_two_extent_reads_leaves_one_position_left_over_its_unread_delivery() {
        use super::{POSITIONS, Position, extent};
        use std::cell::Cell;
        let read = 5 * POSITIONS + POSITIONS - 1;
        let appended = Cell::new(0);
        let (left, last) = extent(
            || Some(1 - appended.replace(1)),
            || Position::new(read + appended.replace(1)),
        );
        let unread = crate::render::unread(last, Some(read), Some(read));
        let range = ranged(last, Some(read), left);
        assert_eq!((left, unread, range), (Some(1), Some(1), Some("low")));
    }
}
