use tod_core::ports::record_store::{Expect, Record, Transaction, Versioned};
use tod_core::predicates::Snapshot;
use tod_core::records::{
    Claim, ClaimId, ClaimState, ContentHash, EvidenceRef, Key, Link, LinkId, ScopeId, TaskState,
};

use crate::report::Failure;
use crate::roles::operator::open_work;
use crate::roles::{Did, Role, attempt};
use crate::slot::{Attempt, Phase, SlotContext};
use crate::world::Judged;

pub const KIND_REVIEW: u16 = 0x0601;

pub const TRIPS: u32 = 9;

pub mod witness {
    pub const DISPUTED: &str = "review.disputed";
    pub const VERIFIED: &str = "review.verified";
    pub const NARROWED: [&str; 2] = ["review.narrowed_source", "review.narrowed_root"];
    pub const WIDENED: [&str; 2] = ["review.widened_source", "review.widened_root"];
    pub const TURNED: &str = "review.turned";
    pub const STRIPPED: &str = "review.stripped";
    pub const DOUBLED: &str = "review.doubled";
    pub const ATTACHED: &str = "review.attached";
    pub const UNSETTLED: &str = "review.unsettled";
    pub const CONTESTED: &str = "review.contested";
    pub const WITHDRAWN: &str = "review.withdrawn";
    pub const DRAWN: &str = "review.drawn";
    pub const SETTLED: &str = "review.settled";
    pub const SWUNG: &str = "review.swung";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blobs {
    None,
    One,
    Two,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Dispute,
    Verify,
    Narrow(usize),
    Widen(usize),
    Turn,
    Strip,
    Double,
    Attach,
    Unsettle,
    Contest,
    Withdraw,
    Draw,
    Settle,
    Swing,
}

impl Move {
    const FIRST: [Self; 3] = [Self::Dispute, Self::Narrow(1), Self::Turn];

    /// `Strip` removes the blob of each finding's last link and `Double` adds a second blob to it.
    /// `Unsettle` returns the result of each finding's last link to `ClaimState::Claimed`.
    /// `Contest` stores a second result on the blob of each finding's last link as `Disputed`.
    const LINKS: [Self; 4] = [Self::Strip, Self::Double, Self::Unsettle, Self::Contest];

    const fn ordinal(self) -> usize {
        match self {
            Self::Dispute => 0,
            Self::Narrow(row) => 1 + row,
            Self::Widen(row) => 3 + row,
            Self::Verify => 5,
            Self::Turn => 6,
            Self::Strip => 7,
            Self::Double => 8,
            Self::Attach => 9,
            Self::Unsettle => 10,
            Self::Contest => 11,
            Self::Withdraw => 12,
            Self::Draw => 13,
            Self::Settle => 14,
            Self::Swing => 15,
        }
    }

    const fn counter(self) -> &'static str {
        match self {
            Self::Dispute => witness::DISPUTED,
            Self::Verify => witness::VERIFIED,
            Self::Narrow(row) => witness::NARROWED[row],
            Self::Widen(row) => witness::WIDENED[row],
            Self::Turn => witness::TURNED,
            Self::Strip => witness::STRIPPED,
            Self::Double => witness::DOUBLED,
            Self::Attach => witness::ATTACHED,
            Self::Unsettle => witness::UNSETTLED,
            Self::Contest => witness::CONTESTED,
            Self::Withdraw => witness::WITHDRAWN,
            Self::Draw => witness::DRAWN,
            Self::Settle => witness::SETTLED,
            Self::Swing => witness::SWUNG,
        }
    }

    const fn grant(self) -> Option<(usize, bool)> {
        match self {
            Self::Narrow(row) => Some((row, true)),
            Self::Widen(row) => Some((row, false)),
            Self::Turn => Some((0, true)),
            _ => None,
        }
    }

    const fn state(self) -> Option<ClaimState> {
        match self {
            Self::Dispute | Self::Turn => Some(ClaimState::Disputed),
            Self::Verify => Some(ClaimState::Verified),
            Self::Unsettle => Some(ClaimState::Claimed),
            _ => None,
        }
    }

    const fn blobs(self) -> Option<Blobs> {
        match self {
            Self::Strip => Some(Blobs::None),
            Self::Double => Some(Blobs::Two),
            Self::Attach => Some(Blobs::One),
            _ => None,
        }
    }

    const fn second(self) -> Option<ClaimState> {
        match self {
            Self::Contest => Some(ClaimState::Disputed),
            Self::Withdraw => Some(ClaimState::Claimed),
            _ => None,
        }
    }
}

pub struct Reviewer {
    left: u32,
    links: bool,
    sway: u32,
    swings: u32,
}

impl Default for Reviewer {
    fn default() -> Self {
        Self {
            left: TRIPS,
            links: false,
            sway: 0,
            swings: 0,
        }
    }
}

impl Reviewer {
    /// Each trip starts with a move from `Move::FIRST` or `Move::LINKS`.
    #[must_use]
    pub fn on_links() -> Self {
        Self {
            links: true,
            ..Self::default()
        }
    }

    /// When `sway > 0`, each trip starts with `Move::Contest`, followed by up to `sway` fault-phase
    /// `Move::Swing` commits and then `Move::Withdraw`. A swing is one commit that returns the `Disputed`
    /// second result of each finding's last link to `Claimed` and puts that link's other second result at
    /// `Disputed`. One second result sorts ahead of the finding's results and the other behind them.
    #[must_use]
    pub fn swinging(sway: u32) -> Self {
        Self {
            links: true,
            sway,
            ..Self::default()
        }
    }
}

fn scopes(ctx: &SlotContext, snapshot: &Snapshot) -> Option<[ScopeId; 2]> {
    let first = ctx.world().fixture().sources.first()?.source.clone();
    let first = snapshot.cursor(first)?.scope;
    let mut scopes = snapshot
        .records()
        .values()
        .filter_map(|held| match held.record() {
            Record::Scope(scope) => Some(scope),
            _ => None,
        });
    let root = scopes.find(|scope| scope.parent.is_none() && scope.id != ScopeId::STORE)?;
    Some([first, root.id])
}

fn narrow(snapshot: &Snapshot, judged: &Judged, id: ScopeId) -> bool {
    match snapshot
        .records()
        .get(&Key::Scope(id))
        .map(Versioned::record)
    {
        Some(Record::Scope(scope)) => !scope.authority.can_read(judged.compartment),
        _ => false,
    }
}

fn unverified(snapshot: &Snapshot, judged: &Judged) -> bool {
    let state = |id| match snapshot
        .records()
        .get(&Key::Claim(id))
        .map(Versioned::record)
    {
        Some(Record::Claim(claim)) => Some(claim.state),
        _ => None,
    };
    let mut states = judged.last.iter().copied().filter_map(state);
    states.any(|state| state != ClaimState::Verified)
}

/// For each finding, `copies` pairs the last link in key order with the first evidence entry of that link's
/// result.
fn copies(snapshot: &Snapshot, judged: &Judged) -> Vec<(LinkId, EvidenceRef)> {
    let mut copies = Vec::new();
    for &result in &judged.last {
        let held = snapshot.records().get(&Key::Claim(result));
        let Some(Record::Claim(claim)) = held.map(Versioned::record) else {
            continue;
        };
        let links = snapshot
            .records()
            .values()
            .filter_map(|held| match held.record() {
                Record::Link(link) if link.to == claim.subject => Some(link.id),
                _ => None,
            });
        if let (Some(link), Some(copy)) = (links.max(), claim.evidence.first()) {
            copies.push((link, *copy));
        }
    }
    copies
}

fn blobs(snapshot: &Snapshot, link: LinkId) -> usize {
    match snapshot
        .records()
        .get(&Key::Link(link))
        .map(Versioned::record)
    {
        Some(Record::Link(link)) => {
            let blob = |piece: &&EvidenceRef| matches!(piece, EvidenceRef::Blob(_));
            link.evidence.iter().filter(blob).count()
        }
        _ => 1,
    }
}

fn evidence(copy: EvidenceRef, blobs: Blobs) -> Vec<EvidenceRef> {
    let second = EvidenceRef::Blob(ContentHash::of(b"a second copy"));
    match blobs {
        Blobs::None => Vec::new(),
        Blobs::One => vec![copy],
        Blobs::Two => vec![copy, second],
    }
}

const fn next(disputed: bool, source: bool, root: bool) -> Option<Move> {
    match (disputed, source, root) {
        (false, false, false) => None,
        (true, false, false) => Some(Move::Verify),
        (false, false, true) => Some(Move::Dispute),
        (true, false, true) => Some(Move::Narrow(0)),
        (_, true, true) => Some(Move::Widen(1)),
        (_, true, false) => Some(Move::Widen(0)),
    }
}

fn put(ctx: &mut SlotContext, keys: &[Key], change: impl Fn(Record) -> Option<Record>) -> bool {
    let mut transaction = Transaction::new();
    let mut wrote = Vec::new();
    for key in keys {
        let Ok(Some(read)) = ctx.store().get(key) else {
            return false;
        };
        let expect = Expect::Version(read.version());
        let Some(record) = change(read.into_record()) else {
            return false;
        };
        wrote.push((key.clone(), record.clone()));
        transaction = transaction.put(record, expect);
    }
    let _ = ctx.store().commit(transaction);
    let mut stored = wrote.into_iter();
    stored.all(|(key, record)| ctx.world().read(&key) == Some(record))
}

/// Finding `n` (zero-based) uses draw `SECOND + n` for its second result's id.
const SECOND: u128 = 0x5ec0;

/// Finding `n` (zero-based) uses draw `FAR - n` for the id of its second result behind the others.
const FAR: u128 = (1 << 80) - 1;

fn seconds(snapshot: &Snapshot, judged: &Judged, draw: impl Fn(u128) -> u128) -> Vec<Claim> {
    let mut seconds = Vec::new();
    for (at, &result) in (0_u128..).zip(&judged.last) {
        let held = snapshot.records().get(&Key::Claim(result));
        let Some(Record::Claim(first)) = held.map(Versioned::record) else {
            continue;
        };
        if let Some(id) = ClaimId::mint(first.created_at, draw(at)) {
            seconds.push(Claim {
                id,
                ..first.clone()
            });
        }
    }
    seconds
}

fn contested(snapshot: &Snapshot, seconds: &[Claim]) -> bool {
    seconds.iter().any(|second| {
        let held = snapshot.records().get(&Key::Claim(second.id));
        matches!(held.map(Versioned::record),
            Some(Record::Claim(claim)) if claim.state == ClaimState::Disputed)
    })
}

fn store(ctx: &mut SlotContext, records: Vec<Record>) -> bool {
    let mut transaction = Transaction::new();
    for record in &records {
        let expect = match ctx.store().get(&record.key()) {
            Ok(Some(read)) => Expect::Version(read.version()),
            Ok(None) => Expect::Absent,
            Err(_) => return false,
        };
        transaction = transaction.put(record.clone(), expect);
    }
    let _ = ctx.store().commit(transaction);
    let mut stored = records.into_iter();
    stored.all(|record| ctx.world().read(&record.key()) == Some(record))
}

fn contest(ctx: &mut SlotContext, seconds: &[Claim], state: ClaimState) -> bool {
    store(ctx, in_state(seconds, state).collect())
}

fn in_state(seconds: &[Claim], state: ClaimState) -> impl Iterator<Item = Record> {
    seconds.iter().map(move |second| {
        Record::Claim(Claim {
            state,
            ..second.clone()
        })
    })
}

/// Finding `n` (zero-based) uses draw `DRAWN + n` for the ids of its drawn link and that link's result.
const DRAWN: u128 = 0xd0a0;

fn drawn(
    snapshot: &Snapshot,
    judged: &Judged,
    copies: &[(LinkId, EvidenceRef)],
) -> Vec<(Link, Claim)> {
    let mut drawn = Vec::new();
    for (at, (&result, &(last, _))) in (0_u128..).zip(judged.last.iter().zip(copies)) {
        let held = |key| snapshot.records().get(&key).map(Versioned::record);
        let (Some(Record::Link(link)), Some(Record::Claim(claim))) =
            (held(Key::Link(last)), held(Key::Claim(result)))
        else {
            continue;
        };
        let ids = (
            LinkId::mint(link.created_at, DRAWN + at),
            ClaimId::mint(claim.created_at, DRAWN + at),
        );
        let (Some(link_id), Some(claim_id)) = ids else {
            continue;
        };
        let copy = ContentHash::of(format!("drawn/{at}").as_bytes());
        let evidence = vec![EvidenceRef::Blob(copy)];
        let link = Link {
            id: link_id,
            evidence: evidence.clone(),
            ..link.clone()
        };
        let claim = Claim {
            id: claim_id,
            evidence,
            state: ClaimState::Verified,
            ..claim.clone()
        };
        drawn.push((link, claim));
    }
    drawn
}

fn apply(
    ctx: &mut SlotContext,
    judged: &Judged,
    rows: [ScopeId; 2],
    copies: &[(LinkId, EvidenceRef)],
    chosen: Move,
) -> bool {
    let (grant, state, blobs) = (chosen.grant(), chosen.state(), chosen.blobs());
    let scope = grant.map(|(row, _)| Key::Scope(rows[row]));
    let claims = judged.last.iter().copied().map(Key::Claim);
    let claims = claims.filter(|_| state.is_some());
    let links = copies.iter().map(|&(link, _)| Key::Link(link));
    let links = links.filter(|_| blobs.is_some());
    let keys: Vec<Key> = scope.into_iter().chain(claims).chain(links).collect();
    put(ctx, &keys, |record| match (record, grant, state, blobs) {
        (Record::Scope(mut scope), Some((_, narrows)), ..) => {
            let authority = if narrows {
                &judged.narrowed
            } else {
                &judged.grant
            };
            scope.authority = authority.clone();
            Some(Record::Scope(scope))
        }
        (Record::Claim(mut claim), _, Some(state), _) => {
            claim.state = state;
            Some(Record::Claim(claim))
        }
        (Record::Link(mut link), _, _, Some(blobs)) => {
            let copy = copies.iter().find(|(id, _)| *id == link.id)?.1;
            link.evidence = evidence(copy, blobs);
            Some(Record::Link(link))
        }
        _ => None,
    })
}

impl Role for Reviewer {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let Some(judged) = ctx.world().judged().cloned() else {
            return Ok(Did::Idle);
        };
        let snapshot = ctx.world().snapshot();
        let Some(rows) = scopes(ctx, &snapshot) else {
            return Ok(Did::Idle);
        };
        let [source, root] = rows.map(|id| narrow(&snapshot, &judged, id));
        let running = snapshot
            .tasks()
            .any(|task| task.state == TaskState::Running);
        let mut candidates = Vec::new();
        let copies = if self.links {
            copies(&snapshot, &judged)
        } else {
            Vec::new()
        };
        let malformed = copies.iter().any(|&(link, _)| blobs(&snapshot, link) != 1);
        let far = if self.sway > 0 {
            seconds(&snapshot, &judged, |at| FAR - at)
        } else {
            Vec::new()
        };
        let seconds = if self.links {
            seconds(&snapshot, &judged, |at| SECOND + at)
        } else {
            Vec::new()
        };
        let near_stands = contested(&snapshot, &seconds);
        let (standing, other) = if near_stands {
            (&seconds, &far)
        } else {
            (&far, &seconds)
        };
        let swings = self.swings > 0 && ctx.phase() == Phase::Fault;
        let drawn = drawn(&snapshot, &judged, &copies);
        let held = |key: Key| snapshot.records().contains_key(&key);
        let unsettled = drawn
            .iter()
            .any(|(link, claim)| held(Key::Link(link.id)) && !held(Key::Claim(claim.id)));
        let undrawn = drawn.iter().any(|(link, _)| !held(Key::Link(link.id)));
        let back = if malformed {
            Some(Move::Attach)
        } else if near_stands || contested(&snapshot, &far) {
            Some(if swings { Move::Swing } else { Move::Withdraw })
        } else if unsettled {
            Some(Move::Settle)
        } else {
            next(unverified(&snapshot, &judged), source, root)
        };
        if let Some(chosen) = back {
            candidates.push((chosen.ordinal(), chosen));
        } else if ctx.phase() == Phase::Fault && self.left > 0 && (running || open_work(&snapshot))
        {
            let links = self.links.then_some(Move::LINKS);
            let links = links.into_iter().flatten();
            let draw = undrawn.then_some(Move::Draw);
            let all = Move::FIRST.into_iter().chain(links).chain(draw);
            for first in all.filter(|first| self.sway == 0 || *first == Move::Contest) {
                candidates.push((first.ordinal(), first));
            }
        }
        let starts = candidates.len() > 1;
        candidates.retain(|(at, _)| !ctx.tried(Attempt("review", *at, 0)));
        let Some(chosen) = ctx.pick(KIND_REVIEW, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, Attempt("review", chosen.ordinal(), 0), |ctx| {
            let link = |(link, _): &(Link, Claim)| Record::Link(link.clone());
            let result = |(_, claim): &(Link, Claim)| Record::Claim(claim.clone());
            let applied = match (chosen, chosen.second()) {
                (Move::Swing, _) => {
                    let out = in_state(standing, ClaimState::Claimed);
                    store(
                        ctx,
                        out.chain(in_state(other, ClaimState::Disputed)).collect(),
                    )
                }
                (Move::Withdraw, Some(state)) => contest(ctx, standing, state),
                (_, Some(state)) => contest(ctx, &seconds, state),
                (Move::Draw, _) => store(ctx, drawn.iter().map(link).collect()),
                (Move::Settle, _) => store(ctx, drawn.iter().map(result).collect()),
                _ => apply(ctx, &judged, rows, &copies, chosen),
            };
            if applied {
                ctx.count(chosen.counter());
                match chosen {
                    Move::Contest => self.swings = self.sway,
                    Move::Swing => self.swings = self.swings.saturating_sub(1),
                    _ => {}
                }
                if starts {
                    self.left = self.left.saturating_sub(1);
                }
            }
            Ok(None)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Move, next};

    fn after(state: (bool, bool, bool), chosen: Move) -> (bool, bool, bool) {
        let (mut disputed, mut source, mut root) = state;
        if let Some((row, narrows)) = chosen.grant() {
            *[&mut source, &mut root][row] = narrows;
        }
        if let Some(to) = chosen.state() {
            disputed = to == tod_core::records::ClaimState::Disputed;
        }
        (disputed, source, root)
    }

    #[test]
    fn each_first_move_leads_back_to_the_fixture_s_rows() {
        let trips = [(Move::Dispute, 1), (Move::Narrow(1), 5), (Move::Turn, 2)];
        for (first, steps) in trips {
            let mut state = after((false, false, false), first);
            let mut taken = 0;
            while let Some(chosen) = next(state.0, state.1, state.2) {
                state = after(state, chosen);
                taken += 1;
                assert!(taken <= 5, "{first:?} keeps moving");
            }
            assert_eq!((state, taken), ((false, false, false), steps), "{first:?}");
        }
    }

    #[test]
    fn each_state_leads_back_to_the_fixture_s_rows() {
        for bits in 0..8_u8 {
            let mut state = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let mut taken = 0;
            while let Some(chosen) = next(state.0, state.1, state.2) {
                state = after(state, chosen);
                taken += 1;
                assert!(taken <= 5, "state {bits} keeps moving");
            }
            assert_eq!(state, (false, false, false), "state {bits}");
        }
    }
}
