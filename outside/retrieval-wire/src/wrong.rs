use crate::flaw::{FLAWS, Flaw, ROWS_ALONE};
use crate::scenes::Player;
use crate::sides::Picks;

fn flawed(flaw: Flaw) -> Player {
    Player {
        name: Box::leak(format!("{flaw:?}").into_boxed_str()),
        flaw,
        picks: Picks::RULED,
    }
}

fn picked(name: &'static str, picks: Picks) -> Player {
    Player {
        name,
        flaw: Flaw::None,
        picks,
    }
}

pub const BET_16: usize = 29;

pub const BOTH: Player = Player {
    name: "ruled, ids from the store and the binding",
    flaw: Flaw::None,
    picks: Picks {
        ids_from_both: true,
        ..Picks::RULED
    },
};

pub const BY_BINDING: Player = Player {
    name: "ruled, ids by the binding",
    flaw: Flaw::None,
    picks: Picks {
        ids_from_store: false,
        ..Picks::RULED
    },
};

const LOCAL: Picks = Picks {
    own_reads_local: true,
    ..Picks::RULED
};

pub const OWN_LOCAL: Player = Player {
    name: "ruled, own records read from its own store",
    flaw: Flaw::None,
    picks: LOCAL,
};

pub const RESUMES_LOCAL: Player = Player {
    name: "resumes the revisions, own records read from its own store",
    flaw: Flaw::ResumesRevisions,
    picks: LOCAL,
};

pub const RESUMES_REVISIONS: Player = Player {
    name: "resumes the revisions",
    flaw: Flaw::ResumesRevisions,
    picks: Picks::RULED,
};

const MINTS: Picks = Picks {
    ids_from_store: false,
    ids_minted: true,
    ..Picks::RULED
};

const fn minted(name: &'static str, still: bool, repeats: bool, bound: bool) -> Player {
    Player {
        name,
        flaw: Flaw::None,
        picks: Picks {
            clock_stands_still: still,
            draw_repeats: repeats,
            ids_from_both: bound,
            ..MINTS
        },
    }
}

pub const MINTED: [Player; 4] = [
    minted("ids minted from the clock and a draw", false, false, false),
    minted("minted, the clock stands still", true, false, false),
    minted("minted, the draw repeats", false, true, false),
    minted(
        "minted, the clock stands still and the draw repeats",
        true,
        true,
        false,
    ),
];

pub const MINTED_BOUND: [Player; 2] = [
    minted(
        "ids minted from the clock, a draw and the binding's id",
        false,
        false,
        true,
    ),
    minted(
        "minted with the binding's id, the clock stands still and the draw repeats",
        true,
        true,
        true,
    ),
];

pub fn wrong() -> Vec<Player> {
    let ruled = Picks::RULED;
    let mut players: Vec<Player> = FLAWS.iter().map(|entry| flawed(entry.0)).collect();
    players.extend(ROWS_ALONE.map(flawed));
    players.extend([Flaw::ResumesBinding, Flaw::ResumesRevisions].map(flawed));
    players.extend([
        picked(
            "ids by the binding",
            Picks {
                ids_from_store: false,
                ..ruled
            },
        ),
        picked(
            "drops a gap listed for a whole source",
            Picks {
                every_gap_lacks: false,
                ..ruled
            },
        ),
        picked(
            "takes a binding that states no party",
            Picks {
                takes_bare_binding: true,
                ..ruled
            },
        ),
        picked(
            "reads a gap with no cause as a denial",
            Picks {
                bare_gap_is_denial: true,
                ..ruled
            },
        ),
        picked(
            "reads a source left out as whole",
            Picks {
                unreported_is_whole: true,
                ..ruled
            },
        ),
        picked(
            "reads denied at a Read as a key that is gone",
            Picks {
                denied_key_is_gone: true,
                ..ruled
            },
        ),
        picked(
            "finds again after a denied Read",
            Picks {
                finds_after_denied: true,
                ..ruled
            },
        ),
        picked(
            "confirms by a second Find",
            Picks {
                confirms_by_find: true,
                ..ruled
            },
        ),
    ]);
    players
}
