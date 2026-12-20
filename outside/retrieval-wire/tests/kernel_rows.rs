use std::sync::Arc;

use retrieval_wire::cases::{ALL, ANA, BEN, MAIL, NOTES};
use retrieval_wire::consumer::{Entry, Lacking};
use retrieval_wire::each::Each;
use retrieval_wire::gate::counted::{Phase, Tally};
use retrieval_wire::gate::kernel::{World as KernelWorld, at, claim_id, tracker};
use retrieval_wire::gate::{Change, Class, Gate, Held, Kind};
use retrieval_wire::host::Ports;
use retrieval_wire::provider::Edit;
use retrieval_wire::seeded::apart::world_of;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Item, Need, Verdict};
use retrieval_wire::wire::{Key, OWN, Operation, Request, Source};
use retrieval_wire::world::World;
use tod_core::ports::record_store::{
    CommitError, Expect, Guard, IndexEntry, PageLimit, Record, RecordStore, Transaction,
};
use tod_core::records::{
    EffectKind, Key as RowKey, OperationState, Scope, Statement, Task, WorkerId,
};
use tod_core::verbs::{Denial, EffectRequest, LEASE_TERM_MS};
use tod_kernel::{DenialKind, Kernel, KernelError};

struct Rig {
    world: World,
    gate: Gate,
    consumer: Each,
}

#[derive(Debug)]
struct Seen {
    items: Vec<(Source, &'static str)>,
    versions: Vec<u64>,
    texts: Vec<String>,
    gaps: Vec<(Source, Lacking)>,
    more: bool,
    error: Option<KernelError>,
    cancelled: bool,
    spent: [Tally; 5],
}

fn need(sources: &[Source], limit: usize) -> Need {
    Need {
        query: "orion",
        sources: sources.to_vec(),
        needed: Vec::new(),
        limit,
        wait: 5,
        tries: 1,
    }
}

fn rig(set: impl FnOnce(&mut Held)) -> Rig {
    let ports = Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system().expect("the random device opens")),
    };
    let (world, config) = world_of(Sides::FIRST, None, false);
    let gate = Gate::over_kernel(&config, &ALL, &[ANA, BEN]);
    let mut base = gate.held().clone();
    set(&mut base);
    gate.restore(&base);
    let consumer = Each::with_ids_on_bind(config, ports).by_the_records(gate.clone());
    Rig {
        world,
        gate,
        consumer,
    }
}

impl Rig {
    fn step(&mut self, who: &'static str, need: &Need) -> Seen {
        let (from, cost) = (self.consumer.record.len(), self.gate.cost());
        let verdict = self
            .consumer
            .step(&mut self.world, who, &ALL, Some("s1"), need);
        let spent = self.gate.cost().since(&cost);
        let evidence = match &verdict {
            Verdict::Go(evidence) => evidence.clone(),
            _ => Default::default(),
        };
        let gap = |entry: &Entry| match entry {
            Entry::Gap(lack) => Some((lack.source, lack.why)),
            _ => None,
        };
        let (items, own) = (evidence.items.iter(), |item: &&Item| item.source == OWN);
        Seen {
            items: items
                .clone()
                .map(|item| (item.source, item.key.0))
                .collect(),
            versions: items
                .clone()
                .filter(own)
                .map(|item| item.revision.0)
                .collect(),
            texts: items.map(|item| item.content.clone()).collect(),
            gaps: self.consumer.record[from..]
                .iter()
                .filter_map(gap)
                .collect(),
            more: evidence.more,
            error: self.consumer.by.records.error.clone(),
            cancelled: verdict == Verdict::Cancelled,
            spent,
        }
    }

    fn task(&self, who: &str) -> (Task, u64) {
        let backed = self.gate.backed().expect("a gate over the kernel");
        backed.world().task_row(who)
    }

    fn version(&self, key: &RowKey) -> u64 {
        let backed = self.gate.backed().expect("a gate over the kernel");
        let row = backed.world().observer.get(key).expect("the store reads");
        row.expect("the row stands").version()
    }
}

fn reads(world: &World) -> Vec<(Source, &'static str)> {
    let read = |request: &Request| match request {
        Request::Read(read) => Some((read.source, read.key.0)),
        _ => None,
    };
    world.provider.log.iter().filter_map(read).collect()
}

fn candidates(world: &World) -> Vec<&'static str> {
    let find = |request: &Request| match request {
        Request::Find(find) => Some(find.candidates.iter().map(|key| key.0).collect()),
        _ => None,
    };
    world.provider.log.iter().find_map(find).unwrap_or_default()
}

fn page(rig: &Rig) -> usize {
    let backed = rig.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let entry = IndexEntry::ResultOf(world.subject);
    let (mut count, mut after) = (0, None::<RowKey>);
    loop {
        let page = world
            .observer
            .records_with(&entry, after.as_ref(), PageLimit::MAX);
        let page = page.expect("the store reads");
        count += page.len();
        after = page.last().map(|row| row.record().key());
        if page.len() < PageLimit::MAX.get() {
            return count;
        }
    }
}

fn at_home(held: &mut Held) {
    held.homes.insert(Key("o1"), ANA);
    held.homes.insert(Key("o2"), ANA);
}

const RANKED: [(Source, &str); 7] = [
    (NOTES, "n2"),
    (MAIL, "m1"),
    (MAIL, "n1"),
    (NOTES, "n1"),
    (NOTES, "p1"),
    (OWN, "o1"),
    (OWN, "o2"),
];

#[test]
fn cn13_row_1_a_claim_outside_the_read_set_is_met_by_the_walk_and_leaves_no_mark() {
    let mut rig = rig(at_home);
    let before = rig.task(ANA);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(page(&rig), 3, "the index page holds the hidden claim");
    let Some(Request::Bind(bind)) = rig.world.provider.log.first() else {
        panic!("the first request is a Bind");
    };
    assert_eq!(bind.scope.operations, [Operation::Find].into());
    assert_eq!(candidates(&rig.world), ["o1", "o2"]);
    let log = format!("{:?}", rig.world.provider.log);
    assert!(!log.contains("o3") && !log.contains("plan review"));
    assert_eq!(seen.items, RANKED[5..]);
    assert_eq!(seen.versions, [1, 1]);
    assert_eq!(seen.gaps, []);
    assert_eq!(seen.spent[Phase::Walk as usize].gate_reads, 3);
    assert_eq!(rig.task(ANA), before, "a denied read leaves no mark");
}

#[test]
fn cn13_row_2_a_disputed_claim_that_the_gate_serves_is_no_candidate() {
    let mut rig = rig(|held| held.apply(Change::Dispute(Key("o1"))));
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(candidates(&rig.world), ["o2"]);
    assert_eq!(seen.items, RANKED[6..]);
    assert_eq!(seen.error, None);
}

fn sixty_five(held: &mut Held) {
    for number in 0..65 {
        let key: &'static str = Box::leak(format!("c{number:02}").into_boxed_str());
        held.apply(Change::Add(Key(key), ANA));
    }
}

#[test]
fn cn13_row_3_a_sixty_fifth_claim_gives_a_part_and_no_gate_read_follows_it() {
    let mut rig = rig(sixty_five);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(page(&rig), 68);
    assert_eq!(candidates(&rig.world).len(), 64);
    assert!(seen.gaps.contains(&(OWN, Lacking::Part)), "{:?}", seen.gaps);
    assert_eq!(seen.spent[Phase::Walk as usize].gate_reads, 65);
    assert_eq!(seen.error, None);
}

#[test]
fn cn13_row_4_a_reference_only_class_keeps_the_candidates_in_the_host() {
    let mut rig = rig(|held| {
        held.list.insert(OWN, Class::ReferenceOnly);
    });
    let seen = rig.step(ANA, &need(&[MAIL, OWN], 9));
    let Some(Request::Bind(bind)) = rig.world.provider.log.first() else {
        panic!("the first request is a Bind");
    };
    assert_eq!(bind.scope.sources, [MAIL].into());
    assert_eq!(candidates(&rig.world), [""; 0]);
    assert_eq!(seen.items[..2], [(MAIL, "m1"), (MAIL, "n1")]);
    assert_eq!(seen.items[2..], RANKED[5..]);
    assert_eq!(seen.gaps, [(OWN, Lacking::WithheldReference)]);
    let sent = rig.world.provider.log.len();
    let alone = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(rig.world.provider.log.len(), sent, "nothing is left to ask");
    assert_eq!(alone.items, RANKED[5..]);
    assert_eq!(alone.gaps, [(OWN, Lacking::WithheldReference)]);
}

#[test]
fn cn13_row_5_a_claim_added_outside_the_read_set_changes_nothing_of_the_next_call() {
    let mut rig = rig(at_home);
    let first = rig.step(ANA, &need(&[OWN], 9));
    rig.gate.held().apply(Change::Add(Key("o9"), BEN));
    let second = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(
        page(&rig),
        4,
        "the walk of the second call met the added claim"
    );
    assert_eq!(second.items, first.items);
    assert_eq!(second.versions, first.versions);
    assert_eq!(second.more, first.more);
    assert_eq!(second.gaps, first.gaps);
    assert_eq!(second.spent[Phase::Walk as usize].gate_reads, 4);
}

fn moving(rig: &Rig, key: &RowKey) {
    let backed = rig.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let (observer, moved) = (world.observer.worker(), key.clone());
    let hook = move || {
        let row = observer.get(&moved).expect("the store reads");
        let row = row.expect("the claim stands");
        let version = row.version();
        let Record::Claim(mut claim) = row.into_record() else {
            panic!("a claim key holds a claim");
        };
        let text = format!("orion retro notes, pass {version}");
        claim.statement = Statement::new(&text).expect("a statement inside its bound");
        let put = Transaction::new().put(Record::Claim(claim), Expect::Version(version));
        observer.commit(put).expect("the hook's put applies");
    };
    world.store.hooks().at_get = Some((key.clone(), Box::new(hook)));
}

#[test]
fn cn13_row_6_a_row_that_moves_in_each_pass_ends_the_call_contended_and_a_failed_get_unavailable() {
    let key = RowKey::Claim(claim_id(Key("o1")));
    let mut rig = rig(at_home);
    moving(&rig, &key);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(seen.error, Some(KernelError::Contended));
    assert!(seen.cancelled && seen.items.is_empty() && seen.gaps.is_empty());
    assert_eq!(rig.world.provider.log, []);
    let walk = seen.spent[Phase::Walk as usize];
    assert_eq!(
        (walk.gate_reads, walk.gets),
        (1, 48),
        "eight passes of six gets"
    );
    assert_eq!(
        rig.version(&key),
        17,
        "the row moved at each of sixteen gets"
    );

    let mut rig = self::rig(at_home);
    let backed = rig.gate.backed().expect("a gate over the kernel");
    backed.world().store.hooks().failing_get = Some(key);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(seen.error, Some(KernelError::Unavailable));
    assert!(seen.cancelled);
    assert_eq!(rig.world.provider.log, []);
}

fn scope_version(rig: &Rig, who: &str) -> u64 {
    let backed = rig.gate.backed().expect("a gate over the kernel");
    let scope = backed.world().scopes[who];
    rig.version(&RowKey::Scope(scope))
}

#[test]
fn cn14_rows_1_to_3_the_reread_drops_a_revoked_claim_with_denied_and_a_changed_one_with_stale() {
    let o1 = Key("o1");
    let rows = [
        (Change::Revoke(o1, ANA), Lacking::Denied),
        (Change::Rewrite(o1), Lacking::Stale),
        (Change::Dispute(o1), Lacking::Stale),
    ];
    for (change, why) in rows {
        let mut rig = rig(|_| {});
        rig.gate.lay(Kind::Find, change);
        let claim = RowKey::Claim(claim_id(o1));
        let before = (scope_version(&rig, ANA), rig.version(&claim));
        let seen = rig.step(ANA, &need(&ALL, 9));
        let after = (scope_version(&rig, ANA), rig.version(&claim));
        assert_ne!(before, after, "{change:?}: the hook's commit moved a row");
        assert_eq!(seen.items[..5], RANKED[..5], "{change:?}");
        assert_eq!(seen.items[5..], [(OWN, "o2")], "{change:?}");
        assert_eq!(seen.gaps, [(OWN, why)], "{change:?}");
        let stated = |text: &String| text.contains("retro");
        assert!(!seen.texts.iter().any(stated), "{change:?}");
        assert_eq!(seen.error, None);
    }
}

#[test]
fn cn14_row_4_an_unchanged_claim_is_handed_on_at_the_version_sent_and_no_read_names_it() {
    let mut rig = rig(|_| {});
    let seen = rig.step(ANA, &need(&ALL, 9));
    assert_eq!(seen.items, RANKED);
    assert_eq!(seen.versions, [1, 1]);
    assert_eq!(seen.texts[5..], ["orion retro notes", "orion salary table"]);
    assert_eq!(reads(&rig.world), RANKED[..5]);
    assert_eq!(seen.gaps, []);
    let reread = seen.spent[Phase::Reread as usize];
    assert_eq!(reread.gate_reads, 2);
}

#[test]
fn cn14_row_5_a_revoked_key_keeps_its_place_in_the_limit() {
    let mut rig = rig(|_| {});
    rig.gate.lay(Kind::Find, Change::Revoke(Key("o1"), ANA));
    let seen = rig.step(ANA, &need(&[OWN], 1));
    assert_eq!(seen.items, []);
    assert_eq!(seen.gaps, [(OWN, Lacking::Denied)]);
    assert!(seen.more);
}

#[test]
fn cn14_a_flagged_claim_of_another_scope_that_becomes_disputed_is_denied_by_the_gate() {
    let mut rig = rig(|held| {
        held.flagged.insert(Key("o1"));
    });
    rig.gate.lay(Kind::Find, Change::Dispute(Key("o1")));
    let seen = rig.step(BEN, &need(&[OWN], 9));
    assert_eq!(seen.items, [(OWN, "o3")]);
    assert_eq!(seen.gaps, [(OWN, Lacking::Denied)]);
    let (task, _) = rig.task(BEN);
    assert!(
        task.exposed,
        "the walk's gate read of the flagged claim owed exposed"
    );
}

fn send(world: &KernelWorld, who: &str) -> Result<OperationState, KernelError> {
    let kind = EffectKind::new("comment").expect("an effect kind inside its bound");
    let effect = EffectRequest::new(kind, tracker(), b"a report".to_vec());
    let lease = &world.leases[who];
    let id = world.kernel.request_effect(lease, effect)?;
    world.kernel.dispatch(lease, id)
}

fn facts(task: &Task) -> (bool, bool) {
    (task.exposed, task.read_private)
}

fn but_facts(mut task: Task) -> Task {
    (task.exposed, task.read_private) = (false, false);
    task
}

#[test]
fn cn18_rows_1_and_6_a_served_read_commits_exposed_alone_and_the_task_stays_admitted() {
    let mut rig = rig(|_| {});
    let (before, version) = rig.task(ANA);
    assert_eq!(facts(&before), (false, false));
    let seen = rig.step(ANA, &need(&[NOTES], 9));
    assert_eq!(seen.items, [(NOTES, "n2"), (NOTES, "n1"), (NOTES, "p1")]);
    let (after, moved) = rig.task(ANA);
    assert_eq!(facts(&after), (true, false));
    assert_eq!(moved, version + 1);
    assert_eq!(but_facts(after.clone()), but_facts(before));
    let put = seen.spent[Phase::Expose as usize];
    assert_eq!((put.gets, put.commits, put.refused), (3, 1, 0));
    let backed = rig.gate.backed().expect("a gate over the kernel");
    let denial = backed.world().kernel.publish_denial(after.id, &tracker());
    assert_eq!(denial, Ok(None), "a task with exposed alone is admitted");
    let sent = send(&backed.world(), ANA);
    assert_eq!(
        sent,
        Ok(OperationState::Confirmed),
        "the dispatch is admitted"
    );
}

#[test]
fn cn18_row_2_a_read_that_gives_no_content_leaves_the_task_row_as_it_was() {
    type Lay = fn(&mut World);
    let rows: [(Lay, Lacking); 4] = [
        (
            |world| {
                world.provider.controls.rewrites = 1;
                world.provider.controls.rewrites_again = 1;
            },
            Lacking::Stale,
        ),
        (
            |world| world.provider.controls.at_read.push((1, Edit::Deny(NOTES))),
            Lacking::Denied,
        ),
        (
            |world| world.provider.controls.at_read.push((1, Edit::Down(NOTES))),
            Lacking::Unavailable,
        ),
        (
            |world| {
                let gone = Edit::Remove(NOTES, Key("n2"));
                world.provider.controls.at_read.push((1, gone));
            },
            Lacking::Missing,
        ),
    ];
    for (lay, why) in rows {
        let mut rig = rig(|_| {});
        lay(&mut rig.world);
        let before = rig.task(ANA);
        let seen = rig.step(ANA, &need(&[NOTES], 1));
        assert_eq!(seen.items, [], "{why:?}");
        assert_eq!(seen.gaps, [(NOTES, why)]);
        assert_eq!(rig.task(ANA), before, "{why:?}");
        assert_eq!(seen.spent[Phase::Expose as usize], Tally::default());
    }
}

#[test]
fn cn18_row_3_a_task_that_holds_exposed_takes_no_put() {
    let mut rig = rig(|held| held.exposed = true);
    let before = rig.task(ANA);
    assert_eq!(facts(&before.0), (true, false));
    let seen = rig.step(ANA, &need(&[NOTES], 9));
    assert_eq!(seen.items.len(), 3);
    assert_eq!(rig.task(ANA), before);
    assert_eq!(seen.spent[Phase::Expose as usize].commits, 0);
}

fn fenced(transaction: &Transaction) -> bool {
    let fence = |guard: &Guard| matches!(guard, Guard::Fence(..));
    transaction.guards().iter().any(fence)
}

#[test]
fn cn18_row_4_a_refused_put_ends_the_call_with_the_error_and_no_evidence() {
    let mut rig = rig(|_| {});
    let before = rig.task(ANA);
    let backed = rig.gate.backed().expect("a gate over the kernel");
    let refuse = |put: &Transaction| fenced(put).then_some(CommitError::Unavailable);
    backed.world().store.hooks().refusing = Some(Box::new(refuse));
    let seen = rig.step(ANA, &need(&[NOTES], 9));
    assert_eq!(seen.error, Some(KernelError::Unavailable));
    assert!(seen.cancelled && seen.items.is_empty() && seen.texts.is_empty());
    assert_eq!(rig.task(ANA), before);
    assert_eq!(
        reads(&rig.world),
        [(NOTES, "n2")],
        "no Read follows the failed put"
    );
}

#[test]
fn cn18_row_5_a_lease_taken_ahead_of_the_put_ends_the_call_lease_lost_with_no_new_fact() {
    let mut rig = rig(|_| {});
    let gate = rig.gate.clone();
    let backed = gate.backed().expect("a gate over the kernel");
    let (task, _) = rig.task(ANA);
    let peer_id = WorkerId::mint(at(), 0x301).expect("the start lies inside the id range");
    {
        let world = backed.world();
        let peer = Kernel::new(world.memory.ports(), peer_id);
        let clock = world.memory.record_store().worker();
        let mut taken = false;
        let hook = move |put: &Transaction| {
            if fenced(put) && !taken {
                taken = true;
                clock.advance(LEASE_TERM_MS + 1);
                peer.claim(task.id)
                    .expect("the peer takes the expired lease");
            }
        };
        world.store.hooks().before_commit = Some(Box::new(hook));
    }
    let seen = rig.step(ANA, &need(&[NOTES], 9));
    assert_eq!(seen.error, Some(KernelError::LeaseLost));
    assert!(seen.cancelled && seen.items.is_empty());
    let commits = backed.world().store.hooks().commits.clone();
    assert_eq!(commits.last(), Some(&Err(CommitError::Fenced(task.id))));
    let put = seen.spent[Phase::Expose as usize];
    assert_eq!(
        (put.commits, put.refused),
        (0, 1),
        "one attempt, which the fence refuses"
    );
    let (after, _) = rig.task(ANA);
    assert_eq!(facts(&after), (false, false));
    assert_eq!(after.lease_holder, Some(peer_id));
}

#[test]
fn cn18_row_7_a_claim_of_another_compartment_and_a_served_read_leave_both_facts_and_the_hold() {
    let mut rig = rig(|_| {});
    let (before, version) = rig.task(ANA);
    let seen = rig.step(ANA, &need(&ALL, 9));
    assert_eq!(seen.items, RANKED);
    let (after, moved) = rig.task(ANA);
    assert_eq!(facts(&after), (true, true));
    assert_eq!(but_facts(after.clone()), but_facts(before));
    assert_eq!(
        moved,
        version + 2,
        "one commit of the gate and one of the consumer"
    );
    let (walk, put) = (
        seen.spent[Phase::Walk as usize],
        seen.spent[Phase::Expose as usize],
    );
    assert_eq!((walk.commits, put.commits), (1, 1));
    let backed = rig.gate.backed().expect("a gate over the kernel");
    let denial = backed.world().kernel.publish_denial(after.id, &tracker());
    assert_eq!(denial, Ok(Some(Denial::Hold)));
    let sent = send(&backed.world(), ANA);
    assert_eq!(sent, Err(KernelError::Denied(DenialKind::Publish)));

    let mut rig = self::rig(|held| held.read_private = true);
    assert_eq!(facts(&rig.task(ANA).0), (false, true));
    rig.step(ANA, &need(&[NOTES], 9));
    assert_eq!(facts(&rig.task(ANA).0), (true, true));
}

fn moving_at_third(rig: &Rig, key: &RowKey, times: u32) {
    let backed = rig.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let (observer, moved) = (world.observer.worker(), key.clone());
    let (mut gets, mut left) = (0_u32, times);
    let hook = move || {
        gets += 1;
        if gets % 3 != 0 || left == 0 {
            return;
        }
        left -= 1;
        let row = observer.get(&moved).expect("the store reads");
        let row = row.expect("the claim stands");
        let version = row.version();
        let Record::Claim(mut claim) = row.into_record() else {
            panic!("a claim key holds a claim");
        };
        let text = format!("orion retro notes, moved at version {version}");
        claim.statement = Statement::new(&text).expect("a statement inside its bound");
        let put = Transaction::new().put(Record::Claim(claim), Expect::Version(version));
        observer.commit(put).expect("the hook's put applies");
    };
    world.store.hooks().at_get = Some((key.clone(), Box::new(hook)));
}

#[test]
fn cn13_a_row_that_moves_between_the_gate_read_and_the_row_read_is_read_again_up_to_eight_passes() {
    let key = RowKey::Claim(claim_id(Key("o1")));
    let mut rig = rig(at_home);
    moving_at_third(&rig, &key, 1);
    rig.gate.held().disabled = true;
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(seen.error, None);
    assert_eq!(seen.items, RANKED[5..]);
    assert_eq!(seen.versions, [2, 1]);
    assert!(
        seen.texts[0].ends_with("moved at version 1"),
        "{:?}",
        seen.texts
    );
    assert_eq!(
        seen.spent[Phase::Walk as usize].gate_reads,
        4,
        "one pass more for o1"
    );

    let mut rig = self::rig(at_home);
    moving_at_third(&rig, &key, u32::MAX);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(seen.error, Some(KernelError::Contended));
    let walk = seen.spent[Phase::Walk as usize];
    assert_eq!(
        (walk.gate_reads, walk.gets),
        (8, 56),
        "eight passes of seven gets"
    );
    assert_eq!(rig.world.provider.log, []);
}

#[test]
fn cn13_row_6_is_green_for_a_consumer_that_takes_the_version_of_whatever_row_it_reads() {
    let key = RowKey::Claim(claim_id(Key("o1")));
    let loose = |held: &mut Held| {
        at_home(held);
        held.loose_version = true;
    };
    let mut rig = rig(loose);
    moving(&rig, &key);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(
        seen.error,
        Some(KernelError::Contended),
        "row 6, first half"
    );

    let mut rig = self::rig(loose);
    moving_at_third(&rig, &key, 1);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(seen.error, None);
    assert_eq!(
        seen.spent[Phase::Walk as usize].gate_reads,
        3,
        "no pass is taken again"
    );
    assert_eq!(seen.items, RANKED[5..]);
    assert_eq!(seen.versions, [2, 1], "the kept version is the moved row's");
}

#[test]
fn cn18_conflicts_of_the_put_to_the_bound_end_the_call_contended() {
    let mut rig = rig(|_| {});
    let gate = rig.gate.clone();
    let backed = gate.backed().expect("a gate over the kernel");
    let (task, _) = rig.task(ANA);
    {
        let world = backed.world();
        let observer = world.observer.worker();
        let hook = move |put: &Transaction| {
            if !fenced(put) {
                return;
            }
            let row = observer
                .get(&RowKey::Task(task.id))
                .expect("the store reads");
            let row = row.expect("the task stands");
            let version = row.version();
            let Record::Task(mut held) = row.into_record() else {
                panic!("a task key holds a task");
            };
            held.woken = !held.woken;
            let moved = Transaction::new().put(Record::Task(held), Expect::Version(version));
            observer.commit(moved).expect("the hook's put applies");
        };
        world.store.hooks().before_commit = Some(Box::new(hook));
    }
    let seen = rig.step(ANA, &need(&[NOTES], 9));
    assert_eq!(seen.error, Some(KernelError::Contended));
    let put = seen.spent[Phase::Expose as usize];
    assert_eq!((put.gets, put.commits, put.refused), (8, 0, 8));
    assert!(!rig.task(ANA).0.exposed && seen.items.is_empty());
}

#[test]
fn behind_a_task_row_put_under_the_sibling_scope_the_reread_is_judged_by_the_sibling_chain() {
    for (change, own) in [
        (Change::Move(BEN), &RANKED[5..6]),
        (Change::Narrow, &RANKED[5..]),
    ] {
        let mut rig = rig(|_| {});
        rig.gate.lay(Kind::Read(1), change);
        let seen = rig.step(ANA, &need(&ALL, 9));
        assert_eq!(reads(&rig.world), RANKED[..1], "{change:?}");
        assert_eq!(seen.items, own, "{change:?}");
        let moved = change == Change::Move(BEN);
        let denied = [NOTES, MAIL].map(|source| (source, Lacking::Denied));
        assert_eq!(seen.gaps[..2], denied, "{change:?}");
        assert_eq!(
            seen.gaps[2..],
            [(OWN, Lacking::Denied)][..usize::from(moved)]
        );
        let (task, _) = rig.task(ANA);
        assert!(task.exposed, "{change:?}");
    }
}

#[test]
fn a_consumer_that_takes_the_version_of_whatever_row_it_reads_passes_rows_1_to_5_of_cn13() {
    let loose = |set: fn(&mut Held)| {
        move |held: &mut Held| {
            set(held);
            held.loose_version = true;
        }
    };
    let mut row = rig(loose(at_home));
    let seen = row.step(ANA, &need(&[OWN], 9));
    assert_eq!(candidates(&row.world), ["o1", "o2"]);
    assert_eq!(
        (seen.items.as_slice(), seen.versions.as_slice()),
        (&RANKED[5..], &[1, 1][..])
    );
    let mut row = rig(loose(|held| held.apply(Change::Dispute(Key("o1")))));
    row.step(ANA, &need(&[OWN], 9));
    assert_eq!(candidates(&row.world), ["o2"]);
    let mut row = rig(loose(sixty_five));
    let seen = row.step(ANA, &need(&[OWN], 9));
    assert_eq!(candidates(&row.world).len(), 64);
    assert!(seen.gaps.contains(&(OWN, Lacking::Part)));
    let mut row = rig(loose(|held| {
        held.list.insert(OWN, Class::ReferenceOnly);
    }));
    let seen = row.step(ANA, &need(&[MAIL, OWN], 9));
    assert_eq!(candidates(&row.world), [""; 0]);
    assert_eq!(seen.items[2..], RANKED[5..]);
    assert_eq!(seen.gaps, [(OWN, Lacking::WithheldReference)]);
    let mut row = rig(loose(at_home));
    let first = row.step(ANA, &need(&[OWN], 9));
    row.gate.held().apply(Change::Add(Key("o9"), BEN));
    let second = row.step(ANA, &need(&[OWN], 9));
    assert_eq!(
        (&second.items, &second.versions),
        (&first.items, &first.versions)
    );
    assert_eq!((second.more, &second.gaps), (first.more, &first.gaps));
}

#[test]
fn a_pause_of_the_store_laid_behind_the_lease_stops_no_gate_read_and_no_put_of_the_call() {
    let mut rig = rig(|_| {});
    {
        let backed = rig.gate.backed().expect("a gate over the kernel");
        let mut paused = Scope::store(at());
        paused.paused_at = Some(at());
        backed.world().put(Record::Scope(paused));
    }
    let seen = rig.step(ANA, &need(&ALL, 9));
    assert_eq!(seen.items, RANKED);
    assert_eq!(seen.error, None);
    let (task, _) = rig.task(ANA);
    assert_eq!(facts(&task), (true, true));
    let backed = rig.gate.backed().expect("a gate over the kernel");
    assert_eq!(
        backed.world().kernel.claim(task.id),
        Err(KernelError::Paused)
    );
}

#[test]
fn a_second_scope_in_the_chain_adds_two_gets_to_each_gate_read() {
    let deep = |held: &mut Held| {
        at_home(held);
        held.deep = true;
    };
    let mut rig = rig(deep);
    let seen = rig.step(ANA, &need(&[OWN], 9));
    assert_eq!(seen.items, RANKED[5..]);
    let (walk, reread) = (
        seen.spent[Phase::Walk as usize],
        seen.spent[Phase::Reread as usize],
    );
    assert_eq!((walk.gate_reads, walk.gets), (3, 2 * 9 + 8));
    assert_eq!((reread.gate_reads, reread.gets), (2, 2 * 9));
}

#[test]
fn under_a_lease_taken_ahead_of_the_walk_the_gate_still_commits_its_fact_and_the_put_is_fenced() {
    let mut rig = rig(|_| {});
    let gate = rig.gate.clone();
    let backed = gate.backed().expect("a gate over the kernel");
    let (before, version) = rig.task(ANA);
    let peer_id = WorkerId::mint(at(), 0x301).expect("the start lies inside the id range");
    {
        let world = backed.world();
        world.memory.record_store().advance(LEASE_TERM_MS + 1);
        let peer = Kernel::new(world.memory.ports(), peer_id);
        peer.claim(before.id)
            .expect("the peer takes the expired lease");
    }
    let seen = rig.step(ANA, &need(&ALL, 9));
    assert_eq!(seen.error, Some(KernelError::LeaseLost));
    assert!(seen.cancelled && seen.items.is_empty());
    let (after, moved) = rig.task(ANA);
    assert_eq!(
        facts(&after),
        (false, true),
        "the gate's unfenced commit stands"
    );
    assert_eq!(after.lease_holder, Some(peer_id));
    assert_eq!(moved, version + 2, "the peer's grant and the gate's fact");
    let walk = seen.spent[Phase::Walk as usize];
    assert_eq!((walk.gate_reads, walk.commits), (3, 1));
    assert_eq!(
        reads(&rig.world),
        RANKED[..1],
        "one Read left ahead of the fenced put"
    );
}

#[test]
fn a_renewal_between_the_read_of_the_task_row_and_the_put_is_met_by_one_more_pass() {
    let mut rig = rig(|_| {});
    let gate = rig.gate.clone();
    let backed = gate.backed().expect("a gate over the kernel");
    let (_, version) = rig.task(ANA);
    {
        let world = backed.world();
        let renewing = Kernel::new(world.memory.ports(), world.kernel_worker());
        let lease = world.leases[ANA].clone();
        let mut renewed = false;
        let hook = move |put: &Transaction| {
            if fenced(put) && !renewed {
                renewed = true;
                renewing.renew(&lease).expect("the holder renews its lease");
            }
        };
        world.store.hooks().before_commit = Some(Box::new(hook));
    }
    let seen = rig.step(ANA, &need(&[NOTES], 9));
    assert_eq!(seen.error, None);
    assert_eq!(seen.items.len(), 3);
    let (after, moved) = rig.task(ANA);
    assert_eq!(facts(&after), (true, false));
    assert_eq!(moved, version + 2, "the renewal and the put");
    let put = seen.spent[Phase::Expose as usize];
    assert_eq!((put.gets, put.commits, put.refused), (4, 1, 1));
}
