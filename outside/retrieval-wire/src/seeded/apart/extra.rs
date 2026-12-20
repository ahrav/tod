use super::super::Rng;
use crate::cases::{MAIL, NOTES};
use crate::each::records::Records;
use crate::gate::counted::{Phase, Tally};
use crate::gate::{Change, Class, Gate, Kind, State};
use crate::handed::Asker;
use crate::provider::{Edit, Provider};
use crate::step::{Item, Need, Verdict};
use crate::wire::{Key, OWN};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Extra {
    pub met: [u64; 17],
    pub by_change: u64,
    pub by_fallback: u64,
    pub otherwise: u64,
    pub gate_denies: u64,
    pub gate_differs: u64,
    pub restricted: u64,
    pub behind_check: u64,
    pub behind_move: u64,
    pub tie: u8,
    pub spent: [Tally; 6],
    pub failed: u64,
    pub unlike: u64,
    pub moved: u64,
    pub lost: u64,
    pub lost_at: Option<Kind>,
    pub renewed: u64,
    pub answered: u64,
    pub requests: u64,
    pub content: u64,
}

pub fn lay_gate(gate: &Gate, seed: u64, who: &'static str, other: &'static str) {
    let mut rng = Rng::new(seed ^ 0x9e37_79b9_0000_0002);
    match rng.below(16) {
        0 => gate.list(MAIL, Some(Class::ReferenceOnly)),
        1 => gate.list(MAIL, Some(Class::Transient)),
        2 => gate.list(OWN, Some(Class::ReferenceOnly)),
        3 => gate.list(OWN, Some(Class::Transient)),
        4 => gate.list(OWN, None),
        5 => gate.list(NOTES, None),
        _ => {}
    }
    if rng.one_in(6) {
        let key = Key("o1");
        let changes = [
            Change::Revoke(key, who),
            Change::Rewrite(key),
            Change::Dispute(key),
        ];
        gate.lay(Kind::Find, rng.pick(&changes));
    }
    if rng.one_in(12) {
        let at = 1 + rng.below(3) as u32;
        let change = rng.pick(&[Change::Move(other), Change::Narrow]);
        gate.lay(Kind::Read(at), change);
    }
}

pub const LEASE_PLACES: [Kind; 7] = [
    Kind::Walk,
    Kind::Bind,
    Kind::Find,
    Kind::Read(1),
    Kind::Read(2),
    Kind::Read(3),
    Kind::Close,
];

pub fn lay_lease(gate: &Gate, seed: u64) {
    let mut rng = Rng::new(seed ^ 0x9e37_79b9_0000_0003);
    for _ in 0..2 {
        if rng.one_in(3) {
            gate.lay(rng.pick(&LEASE_PLACES), Change::Renew);
        }
    }
    if rng.one_in(8) {
        let change = rng.pick(&[Change::Take, Change::Take, Change::Cancel]);
        gate.lay(rng.pick(&LEASE_PLACES), change);
    }
}

pub fn weigh(
    gate: Option<&Gate>,
    asker: &Asker,
    provider: &Provider,
    need: &Need,
    verdict: &Verdict,
    (records, before): (&Records, [u64; 17]),
) -> Extra {
    let mut extra = Extra {
        met: std::array::from_fn(|at| records.met[at] - before[at]),
        ..Extra::default()
    };
    let items: &[Item] = match verdict {
        Verdict::Go(evidence) => &evidence.items,
        _ => &[],
    };
    let answer = asker.answer(provider, need);
    for item in items {
        let slot = (item.source, item.key);
        if answer.contains_key(&slot) || !asker.may_see(provider, item.source, item.key) {
            continue;
        }
        let fell_back = item.source == OWN && records.fell_back.contains(&item.key);
        let found = provider.at_find.get(&slot);
        let changed = found.is_some_and(|doc| doc.revision != item.revision);
        match (fell_back, changed && item.source != OWN) {
            (true, _) => extra.by_fallback += 1,
            (false, true) => extra.by_change += 1,
            (false, false) => extra.otherwise += 1,
        }
    }
    let Some(gate) = gate else {
        return extra;
    };
    gate.enter(Phase::Judge);
    extra.unlike = gate.unlike();
    for item in items.iter().filter(|item| item.source == OWN) {
        match gate.read(asker.principal, item.key) {
            None => extra.gate_denies += 1,
            Some(served) => {
                let same = served.version == item.revision.0
                    && served.state == State::Verified
                    && served.statement == item.content;
                extra.gate_differs += u64::from(!same);
            }
        }
    }
    let memory = items.iter().filter(|item| item.source != OWN);
    let durable = |item: &&Item| gate.class(item.source) == Some(Class::Durable);
    extra.restricted = memory.clone().filter(|item| !durable(item)).count() as u64;
    let handed = memory.count() > 0;
    let held = gate.held();
    let moved = held.moved.is_some() || held.narrowed;
    extra.moved = u64::from(moved);
    extra.lost = u64::from(held.taken || held.cancelled);
    extra.lost_at = held.lost_at;
    extra.renewed = u64::from(held.renewed > 0);
    extra.content = u64::from(held.exposed);
    extra.behind_check = u64::from(handed && extra.met[10] > 0);
    extra.behind_move = u64::from(handed && moved && extra.met[10] == 0);
    let controls = &provider.controls;
    let denies = |edit: Edit| matches!(edit, Edit::Deny(_) | Edit::DenyRead);
    let left = |laid: &(u32, Edit)| denies(laid.1) && laid.0 <= controls.reads_seen;
    extra.tie = match (extra.met[15] > 0, extra.met[9] > 0) {
        (true, _) => 2,
        (false, true) if controls.at_read.iter().any(left) => 1,
        _ => 0,
    };
    extra
}
