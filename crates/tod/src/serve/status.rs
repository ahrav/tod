use tod_core::port_error::PortErrorKind;
use tod_core::records::{FORM_LEVEL, Position};
use tod_intake_spool::IntakeSpool;

use super::setup::{SOURCE, source};
use crate::operator::Spooled;

pub const LOW: u64 = 1 << 19;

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
        range: left.map(range),
        last,
        acked,
        failed,
        failing_since_ms: since,
        form_level: FORM_LEVEL.get(),
        records_layout: tod_store_sqlite::LAYOUT,
    }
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
    use super::range;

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
}
