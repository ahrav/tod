use crate::consumer::Consumer;
use crate::flaw::Flaw;
use crate::host::{ClockKind, DrawKind, under};
use crate::plays::Plays;
use crate::restart::{At, learned, play_of, twice_of};
use crate::scenes::Player;
use crate::sides::{Picks, Sides};
use crate::step::Verdict;

pub const PORTED: Player = Player {
    name: "ruled, on the ports",
    flaw: Flaw::None,
    picks: Picks::PORTED,
};

pub const BY_ID_ALONE: Player = Player {
    name: "pairs by the request id alone",
    flaw: Flaw::None,
    picks: Picks::BY_ID_ALONE,
};

pub const FORMS: [At; 3] = [At::StepDone, At::FindInFlight, At::BindInFlight];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub learned: String,
    pub items: usize,
    pub twice: usize,
}

impl Cell {
    pub fn green(&self) -> bool {
        self.learned == "nothing" && self.items == 5
    }
}

pub fn cell(clock: ClockKind, draws: DrawKind, sides: Sides, player: Player, at: At) -> Cell {
    cell_of::<Consumer>((clock, draws), sides, player, at)
}

pub fn cell_of<C: Plays>(
    ports: (ClockKind, DrawKind),
    sides: Sides,
    player: Player,
    at: At,
) -> Cell {
    under(ports.0, ports.1, || {
        let with = play_of::<C>(sides, player, true, at);
        let without = play_of::<C>(sides, player, false, at);
        let items = match &with.verdict {
            Verdict::Go(evidence) => evidence.items.len(),
            _ => 0,
        };
        Cell {
            learned: learned(&with, &without),
            items,
            twice: twice_of::<C>(sides, player, at),
        }
    })
}

pub fn greens(clock: ClockKind, draws: DrawKind, sides: Sides, player: Player) -> usize {
    let green = |at: &At| cell(clock, draws, sides, player, *at).green();
    FORMS.iter().filter(|at| green(at)).count()
}

mod ends;
mod inside;

pub use ends::{Ending, Laid, ending, ending_of, seeded, seeded_by_rule, twinned, verdict_items};
pub use inside::{Inside, cancelled, inside, per_call};

pub const COUNTER_BOUND: Player = Player {
    name: "ids from a counter, paired by the id and the binding",
    flaw: Flaw::CounterAlone,
    picks: Picks::PORTED,
};

pub const COUNTER: Player = Player {
    name: "ids from a counter, paired by the id alone",
    flaw: Flaw::CounterAlone,
    picks: Picks::BY_ID_ALONE,
};

const fn picked(name: &'static str, picks: Picks) -> Player {
    Player {
        name,
        flaw: Flaw::None,
        picks,
    }
}

pub const PORTED_LOCAL: Player = picked(
    "ruled, on the ports, own records read from its own store",
    Picks {
        own_reads_local: true,
        ..Picks::PORTED
    },
);

pub const HEEDS: Player = picked(
    "ruled, on the ports, ends a binding by its own clock",
    Picks {
        ends_by_clock: true,
        ..Picks::PORTED
    },
);

pub const AHEAD: Player = picked(
    "ruled, on the ports, binds again ahead of a request past the stated end",
    Picks {
        rebinds_ahead: true,
        ..Picks::PORTED
    },
);

pub const UNNAMED: Player = picked(
    "ruled, on the ports, takes a reply that names no binding",
    Picks {
        takes_unnamed: true,
        ..Picks::PORTED
    },
);

pub const BET_18: Player = picked(
    "ruled, on the ports, a second end as in bet 18",
    Picks {
        ends_as_ruled: false,
        ..Picks::PORTED
    },
);

pub const FRESH: Player = picked(
    "ruled, on the ports, sends no id twice under one binding",
    Picks {
        new_id_in_binding: true,
        ..Picks::PORTED
    },
);

pub const PER_STEP: Player = picked(
    "on the ports, a binding for each step and no Bind behind an end",
    Picks {
        rebinds: false,
        binds_each_step: true,
        own_reads_local: true,
        ..Picks::PORTED
    },
);

pub const RESUMES: Player = Player {
    name: "resumes the binding, on the ports",
    flaw: Flaw::ResumesBinding,
    picks: Picks::PORTED,
};
