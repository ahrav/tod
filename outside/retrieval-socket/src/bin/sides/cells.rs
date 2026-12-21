use retrieval_port::frames::{BIND, FIND};
use retrieval_socket::link::Mend;
use retrieval_socket::served::{
    DIE_AHEAD, DIE_INSIDE, EARLIER_AHEAD, EARLIER_BEHIND, GARBLED, HOLD, HUGE, LONG, SHORT, SILENT,
    STALL,
};

#[derive(Clone, Copy)]
pub enum Skew {
    Same,
    Ahead(u64),
    Behind(u64),
    Still,
}

#[derive(Clone, Copy)]
pub struct Cell {
    pub name: &'static str,
    pub kind: u8,
    pub on: u8,
    pub value: u64,
    pub skew: Skew,
    pub mend: Mend,
}

const fn cell(name: &'static str, kind: u8, on: u8, value: u64) -> Cell {
    Cell {
        name,
        kind,
        on,
        value,
        skew: Skew::Same,
        mend: Mend::Fresh,
    }
}

const fn skewed(name: &'static str, kind: u8, skew: Skew) -> Cell {
    Cell {
        skew,
        ..cell(name, kind, FIND, 0)
    }
}

pub fn cells(deadline: u64) -> Vec<Cell> {
    let half = deadline / 2;
    vec![
        cell("no fault", 0, 0, 0),
        cell("no reply to the bind", SILENT, BIND, 0),
        cell("no reply to the find", SILENT, FIND, 0),
        cell("the bind's reply 100 ms late", HOLD, BIND, deadline + 100),
        cell("the find's reply 100 ms late", HOLD, FIND, deadline + 100),
        cell("the find's reply at half the deadline", HOLD, FIND, half),
        cell("the bind's reply cut short", SHORT, BIND, 0),
        cell("the find's reply cut short", SHORT, FIND, 3),
        cell("bytes behind the bind's reply", LONG, BIND, 0),
        cell("bytes behind the find's reply", LONG, FIND, 0),
        cell("the bind's reply garbled", GARBLED, BIND, 0),
        cell("the find's reply garbled", GARBLED, FIND, 0),
        cell(
            "an earlier reply ahead of the bind's",
            EARLIER_AHEAD,
            BIND,
            0,
        ),
        cell(
            "an earlier reply ahead of the find's",
            EARLIER_AHEAD,
            FIND,
            0,
        ),
        cell(
            "an earlier reply behind the find's",
            EARLIER_BEHIND,
            FIND,
            0,
        ),
        cell("the provider dies ahead of the bind", DIE_AHEAD, BIND, 0),
        cell("the provider dies ahead of the find", DIE_AHEAD, FIND, 0),
        cell(
            "the provider dies inside the bind's reply",
            DIE_INSIDE,
            BIND,
            5,
        ),
        cell(
            "the provider dies inside the find's reply",
            DIE_INSIDE,
            FIND,
            5,
        ),
        cell("the find's reply stalls, a new connection", STALL, FIND, 5),
        Cell {
            mend: Mend::Keep,
            ..cell(
                "the find's reply stalls, the same connection",
                STALL,
                FIND,
                5,
            )
        },
        skewed(
            "clock ahead by half, no reply to the find",
            SILENT,
            Skew::Ahead(half),
        ),
        skewed(
            "clock behind by half, no reply to the find",
            SILENT,
            Skew::Behind(half),
        ),
        skewed(
            "clock ahead by twice, no fault",
            0,
            Skew::Ahead(2 * deadline),
        ),
        skewed("clock behind by half, no fault", 0, Skew::Behind(half)),
        Cell {
            skew: Skew::Ahead(half),
            ..cell(
                "clock ahead by half, the find's reply at two thirds",
                HOLD,
                FIND,
                2 * deadline / 3,
            )
        },
        cell("the bind's reply stalls, a new connection", STALL, BIND, 5),
        cell(
            "a count past the bound ahead of the find's reply",
            HUGE,
            FIND,
            0,
        ),
        skewed("clock still, no fault", 0, Skew::Still),
        skewed("clock still, no reply to the find", SILENT, Skew::Still),
    ]
}
