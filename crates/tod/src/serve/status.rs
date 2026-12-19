use tod_core::port_error::PortErrorKind;
use tod_core::records::{FORM_LEVEL, Position};
use tod_intake_spool::IntakeSpool;

use super::run::POSITIONS;
use super::setup::{SOURCE, source};
use crate::operator::Spooled;

pub const LOW: u64 = POSITIONS / 2;

/// `read` reads `last`, `acked`, and `left` independently. Each read error yields `None` for the
/// corresponding field.
#[must_use]
pub fn read(spool: &IntakeSpool, failed: Option<PortErrorKind>, since: Option<u64>) -> Spooled {
    let source = source();
    let last = spool.last(&source).ok().map(Position::get);
    let acked = spool.acked(&source).ok().map(Position::get);
    let left = spool.left(&source).ok();
    Spooled {
        source: SOURCE.to_owned(),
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
}
