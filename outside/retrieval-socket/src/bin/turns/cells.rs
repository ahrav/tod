use model_wire::wire::Outcome;
use retrieval_socket::served::{HOLD, REJECT};

#[derive(Clone, Copy, Debug)]
pub enum Act {
    Off,
    Cancel,
    Take,
    Move,
    Deny,
}

#[derive(Clone, Debug)]
pub enum Lay {
    Plain,
    Armed(u8, u64),
    Hook(Act),
    TurnAt(u64),
    Between(Act),
    Model(Outcome),
    Limit(u64),
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub name: String,
    pub read: usize,
    pub lay: Lay,
}

const PLACES: [&str; 2] = ["first", "second"];

fn cell(name: String, read: usize, lay: Lay) -> Cell {
    Cell { name, read, lay }
}

pub fn cells(deadline: u64) -> Vec<Cell> {
    let mut cells = vec![cell("no change".to_owned(), 0, Lay::Plain)];
    let held = |read: usize, less: i64| {
        let ms = deadline.saturating_add_signed(less);
        let name = format!("the {} Read's reply held {ms} ms", PLACES[read]);
        cell(name, read, Lay::Armed(HOLD, ms))
    };
    cells.extend([-100, -20, -5, -4, -3, -2, -1, 5].map(|less| held(0, less)));
    cells.extend([-20, -5, -1].map(|less| held(1, less)));
    let waits = [-50, -1, 1, 50].map(|less| {
        let ms = deadline.saturating_add_signed(less);
        cell(
            format!("the turn starts {ms} ms behind the call's start"),
            0,
            Lay::TurnAt(ms),
        )
    });
    cells.extend(waits);
    let acts = [
        ("the provider rejects", None),
        ("the source taken ahead of", Some(Act::Deny)),
        ("the switch off ahead of", Some(Act::Off)),
        ("a cancel ahead of", Some(Act::Cancel)),
        ("the lease taken ahead of", Some(Act::Take)),
        ("the identity moved ahead of", Some(Act::Move)),
    ];
    for (name, act) in acts {
        for (read, place) in PLACES.iter().enumerate() {
            let lay = act.map_or(Lay::Armed(REJECT, 0), Lay::Hook);
            cells.push(cell(format!("{name} the {place} Read"), read, lay));
        }
    }
    let between = [
        ("the source taken", Act::Deny),
        ("the switch off", Act::Off),
        ("a cancel", Act::Cancel),
        ("the lease taken", Act::Take),
        ("the identity moved", Act::Move),
    ];
    for (name, act) in between {
        let name = format!("{name} between the call's return and the turn");
        cells.push(cell(name, 0, Lay::Between(act)));
    }
    let models = [
        ("the model provider answers 529", Outcome::Status(529)),
        ("the model provider answers 500", Outcome::Status(500)),
        ("the model provider gives no reply", Outcome::Silent),
        ("the model provider replies 150 ms late", Outcome::Late(150)),
        ("the model provider fills the output limit", Outcome::Fill),
        (
            "the model provider overruns the output limit",
            Outcome::Overrun,
        ),
    ];
    for (name, outcome) in models {
        cells.push(cell(name.to_owned(), 0, Lay::Model(outcome)));
    }
    let name = "the caller's limit of 1 billionth";
    cells.push(cell(name.to_owned(), 0, Lay::Limit(1)));
    cells
}
