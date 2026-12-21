use retrieval_socket::relay::{
    CUT_DOWN, CUT_UP, DEAF, DELAY_DOWN, DELAY_UP, LOSE_DOWN, LOSE_UP, SPLIT_DOWN, SWAP_DOWN,
    TRICKLE_DOWN, TWICE_DOWN, TWICE_UP,
};
use retrieval_socket::served::{
    DIE_AHEAD, DIE_INSIDE, EARLIER_AHEAD, EARLIER_BEHIND, GARBLED, HOLD, HUGE, LONG, SHORT, SILENT,
    STALL,
};

#[derive(Clone, Copy)]
pub enum Staged {
    Again(&'static str),
    Delete(&'static str),
    Hide(&'static str),
    Take,
    Down,
    SourceDown,
    Lag,
    Restart,
}

#[derive(Clone)]
pub enum Lay {
    Hooks(Vec<(usize, Vec<Staged>)>),
    Provider(u8, u64),
    Each(u8, u64),
    Relay(u8, u64),
}

#[derive(Clone)]
pub struct Cell {
    pub name: String,
    pub read: usize,
    pub lay: Lay,
}

fn hooked(name: &str, hooks: &[(usize, &[Staged])]) -> Cell {
    let hooks = hooks.iter().map(|(read, staged)| (*read, staged.to_vec()));
    Cell {
        name: name.to_owned(),
        read: 0,
        lay: Lay::Hooks(hooks.collect()),
    }
}

fn faulted(name: &str, read: usize, lay: Lay) -> Cell {
    let place = ["first", "second"][read];
    Cell {
        name: format!("{name}, the {place} Read"),
        read,
        lay,
    }
}

pub fn outcomes() -> Vec<Cell> {
    use Staged::{Again, Delete, Down, Hide, Lag, Restart, SourceDown, Take};
    vec![
        hooked("no change", &[]),
        hooked("k1 written ahead of its Read", &[(0, &[Again("k1")])]),
        hooked(
            "k1 written ahead of its Read and ahead of its refresh",
            &[(0, &[Again("k1")]), (1, &[Again("k1")])],
        ),
        hooked("k1 deleted ahead of its Read", &[(0, &[Delete("k1")])]),
        hooked("k2 deleted ahead of its Read", &[(1, &[Delete("k2")])]),
        hooked("k1 hidden ahead of its Read", &[(0, &[Hide("k1")])]),
        hooked("the source taken ahead of the first Read", &[(0, &[Take])]),
        hooked("the source taken ahead of the second Read", &[(1, &[Take])]),
        hooked("the provider down ahead of the first Read", &[(0, &[Down])]),
        hooked(
            "the provider down ahead of the second Read",
            &[(1, &[Down])],
        ),
        hooked(
            "the source down ahead of the second Read",
            &[(1, &[SourceDown])],
        ),
        hooked(
            "the provider restarts ahead of the first Read",
            &[(0, &[Restart])],
        ),
        hooked(
            "the provider restarts ahead of the second Read",
            &[(1, &[Restart])],
        ),
        hooked(
            "k1 written and a lag stated ahead of its Read",
            &[(0, &[Again("k1"), Lag])],
        ),
        hooked("a lag stated ahead of the first Read", &[(0, &[Lag])]),
    ]
}

pub fn provider(deadline: u64) -> Vec<Cell> {
    let kinds = [
        ("no reply", SILENT, 0),
        ("the reply 100 ms late", HOLD, deadline + 100),
        ("the reply at half the deadline", HOLD, deadline / 2),
        ("the reply cut short", SHORT, 3),
        ("bytes behind the reply", LONG, 0),
        ("the reply garbled", GARBLED, 0),
        ("an earlier reply ahead", EARLIER_AHEAD, 0),
        ("an earlier reply behind", EARLIER_BEHIND, 0),
        ("the provider dies ahead", DIE_AHEAD, 0),
        ("the provider dies inside the reply", DIE_INSIDE, 5),
        ("the reply stalls", STALL, 5),
        ("a count past the bound ahead of the reply", HUGE, 0),
    ];
    let cell = |read| move |(name, kind, value)| faulted(name, read, Lay::Provider(kind, value));
    let each = Cell {
        name: "each reply at half the deadline, both Reads".to_owned(),
        read: 0,
        lay: Lay::Each(HOLD, deadline / 2),
    };
    let first = kinds.into_iter().take(2).map(cell(0));
    let second = kinds.into_iter().map(cell(1));
    first.chain(second).chain([each]).collect()
}

pub fn relay(deadline: u64) -> Vec<Cell> {
    let late = deadline + 100;
    let kinds = [
        ("no fault of the relay", 0, 0),
        ("the reply held 100 ms past the deadline", DELAY_DOWN, late),
        (
            "the reply held to half the deadline",
            DELAY_DOWN,
            deadline / 2,
        ),
        ("the request held 100 ms past the deadline", DELAY_UP, late),
        (
            "the reply in two writes 20 ms apart",
            SPLIT_DOWN,
            5 | 20 << 16,
        ),
        (
            "the reply's rest 100 ms past the deadline",
            SPLIT_DOWN,
            5 | late << 16,
        ),
        ("the reply a byte each 200 microseconds", TRICKLE_DOWN, 200),
        (
            "the request cut at 10 bytes and the connection closed",
            CUT_UP,
            10,
        ),
        (
            "the reply cut at 10 bytes and the connection closed",
            CUT_DOWN,
            10,
        ),
        ("the connection closed ahead of the request", LOSE_UP, 0),
        ("the connection closed ahead of the reply", LOSE_DOWN, 0),
        ("the request passed on twice", TWICE_UP, 0),
        ("the reply passed on twice", TWICE_DOWN, 0),
        ("the reply held behind the next reply", SWAP_DOWN, 0),
        ("the relay stops reading", DEAF, 0),
    ];
    let cell = |(name, kind, value)| faulted(name, 1, Lay::Relay(kind, value));
    let first = faulted("the relay stops reading", 0, Lay::Relay(DEAF, 0));
    kinds.into_iter().map(cell).chain([first]).collect()
}
