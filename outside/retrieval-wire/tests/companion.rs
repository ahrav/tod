use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use retrieval_wire::apart::loose::{Lacks, Loose};
use retrieval_wire::cases::{ANA, MAIL, NOTES};
use retrieval_wire::consumer::{Entry, Lack, Lacking, Why};
use retrieval_wire::each::Each;
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::world_of;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Need, Verdict};
use retrieval_wire::wire::{
    BindReply, Binding, BindingId, Coverage, FindReply, Freshness, Hit, Key, Provenance,
    ReadOutcome, ReadReply, Reply, Request, RequestId, Revision, Source, SourceReport, Tick,
};
use retrieval_wire::world::{Event, Link};

type Answer = (ReadOutcome, Option<Revision>);

/// `Scripted` grants only requested sources listed in `granted`. Each Read consumes the key's next queued answer or returns `(content(key, 1), None)` when none remains.
struct Scripted {
    now: Tick,
    events: VecDeque<Event>,
    off_at: Option<(&'static str, bool)>,
    stale_bind: bool,
    late_find: bool,
    granted: Vec<Source>,
    hits: Vec<(Source, &'static str)>,
    covers: BTreeMap<Source, SourceReport>,
    answers: BTreeMap<&'static str, VecDeque<Answer>>,
    finds: Vec<BTreeSet<Source>>,
    reads: Vec<(&'static str, u64)>,
}

const WHOLE: SourceReport = SourceReport {
    coverage: Coverage::Whole,
    freshness: Some(Freshness::Current),
};

fn content(text: &str, revision: u64) -> ReadOutcome {
    ReadOutcome::Content {
        content: text.to_owned(),
        revision: Revision(revision),
        provenance: Provenance {
            origin: "mail",
            written: 1,
        },
    }
}

impl Scripted {
    fn new(hits: &[(Source, &'static str)]) -> Self {
        Scripted {
            now: 0,
            events: VecDeque::new(),
            off_at: None,
            stale_bind: false,
            late_find: false,
            granted: vec![MAIL, NOTES],
            hits: hits.to_vec(),
            covers: [(MAIL, WHOLE), (NOTES, WHOLE)].into(),
            answers: BTreeMap::new(),
            finds: Vec::new(),
            reads: Vec::new(),
        }
    }

    fn answer(mut self, key: &'static str, answers: &[Answer]) -> Self {
        self.answers.insert(key, answers.iter().cloned().collect());
        self
    }

    fn read(&mut self, key: &'static str) -> Answer {
        let scripted = self.answers.get_mut(key).and_then(VecDeque::pop_front);
        scripted.unwrap_or((content(key, 1), None))
    }
}

impl Link for Scripted {
    fn now(&self) -> Tick {
        self.now
    }

    fn send(&mut self, request: Request) {
        let cancel = match (&request, self.off_at) {
            (Request::Read(read), Some((key, ahead))) if read.key.0 == key => Some(ahead),
            _ => None,
        };
        let reply = match request {
            Request::Bind(bind) => {
                let mut scope = bind.scope;
                scope.sources.retain(|source| self.granted.contains(source));
                if std::mem::take(&mut self.stale_bind) {
                    let stale = Binding {
                        id: BindingId(9),
                        version: bind.version,
                        scope: scope.clone(),
                        ends: Some(0),
                        request: Some(RequestId(1)),
                    };
                    let stale = Reply::Bind(BindReply::Bound(stale));
                    self.events.push_back(Event::Reply(stale));
                }
                Reply::Bind(BindReply::Bound(Binding {
                    id: BindingId(1),
                    version: bind.version,
                    scope,
                    ends: None,
                    request: bind.id,
                }))
            }
            Request::Find(find) => {
                self.finds.push(find.sources.clone());
                if self.late_find {
                    self.events.push_back(Event::Deadline);
                }
                let hit = |(source, key): &(Source, &'static str)| Hit {
                    source: *source,
                    key: Key(key),
                    revision: Revision(1),
                };
                let asked = |(source, _): &(&Source, &SourceReport)| find.sources.contains(*source);
                let sources = self.covers.iter().filter(asked);
                Reply::Find(FindReply {
                    id: find.id,
                    binding: Some(find.binding),
                    hits: self.hits.iter().map(hit).collect(),
                    sources: sources.map(|(source, cover)| (*source, *cover)).collect(),
                    gaps: Vec::new(),
                    cut: false,
                })
            }
            Request::Read(read) => {
                self.reads.push((read.key.0, read.expected.0));
                let (outcome, stands) = self.read(read.key.0);
                Reply::Read(ReadReply {
                    id: read.id,
                    binding: Some(read.binding),
                    outcome,
                    stands,
                })
            }
        };
        if cancel == Some(true) {
            self.events.push_back(Event::Cancel);
        }
        self.events.push_back(Event::Reply(reply));
        if cancel == Some(false) {
            self.events.push_back(Event::Cancel);
        }
    }

    fn wait(&mut self, _: Tick) -> Event {
        self.now += 1;
        self.events.pop_front().unwrap_or(Event::Deadline)
    }
}

struct Played {
    keys: Vec<(&'static str, u64)>,
    gaps: Vec<Entry>,
    link: Scripted,
}

fn played(link: Scripted, keeps: bool) -> Played {
    played_with(link, keeps, false)
}

fn played_with(link: Scripted, keeps_at_denied: bool, keeps_at_off: bool) -> Played {
    let ports = Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system().expect("the random device opens")),
    };
    let mut config = world_of(Sides::FIRST, None, false).1;
    config.bind_wait = 5;
    let consumer = Each::with_ids_on_bind(config, ports).by_the_companion();
    let consumer = match keeps_at_denied {
        true => consumer.keeping_at_denied(),
        false => consumer,
    };
    let mut consumer = match keeps_at_off {
        true => consumer.keeping_at_off(),
        false => consumer,
    };
    let mut link = link;
    let need = Need {
        query: "orion",
        sources: vec![MAIL, NOTES],
        needed: Vec::new(),
        limit: 9,
        wait: 5,
        tries: 2,
    };
    let verdict = consumer.step(&mut link, ANA, &[MAIL, NOTES], Some("s1"), &need);
    let keys = match verdict {
        Verdict::Go(evidence) => evidence.items,
        _ => panic!("a step that needs no source goes on"),
    };
    Played {
        keys: keys
            .iter()
            .map(|item| (item.key.0, item.revision.0))
            .collect(),
        gaps: consumer.record,
        link,
    }
}

fn gap(source: Source, why: Lacking) -> Entry {
    Entry::Gap(Lack {
        source,
        key: None,
        why,
    })
}

const FOUR: [(Source, &str); 4] = [(MAIL, "a"), (MAIL, "b"), (MAIL, "c"), (NOTES, "n")];

#[test]
fn the_find_names_the_granted_sources_and_a_source_that_was_not_granted_holds_denied() {
    let mut link = Scripted::new(&[(MAIL, "a")]);
    link.granted = vec![MAIL];
    let played = played(link, false);
    assert_eq!(played.link.finds, [BTreeSet::from([MAIL])]);
    assert_eq!(played.keys, [("a", 1)]);
    assert_eq!(played.gaps, [gap(NOTES, Lacking::Denied)]);
}

#[test]
fn no_key_of_a_cover_that_is_behind_is_read_and_a_part_is_read() {
    let mut link = Scripted::new(&FOUR);
    let behind = SourceReport {
        coverage: Coverage::Whole,
        freshness: Some(Freshness::Behind),
    };
    link.covers.insert(NOTES, behind);
    let part = SourceReport {
        coverage: Coverage::Part,
        freshness: Some(Freshness::Current),
    };
    link.covers.insert(MAIL, part);
    let played = played(link, false);
    assert_eq!(played.link.reads, [("a", 1), ("b", 1), ("c", 1)]);
    assert_eq!(played.keys, [("a", 1), ("b", 1), ("c", 1)]);
    let gaps = [gap(MAIL, Lacking::Part), gap(NOTES, Lacking::Stale)];
    assert_eq!(played.gaps, gaps);
}

#[test]
fn changed_takes_one_refresh_whose_content_is_an_item_with_no_gap() {
    let changed = (ReadOutcome::Changed, Some(Revision(2)));
    let link = Scripted::new(&FOUR).answer("b", &[changed, (content("b", 2), None)]);
    let played = played(link, false);
    assert_eq!(
        played.link.reads,
        [("a", 1), ("b", 1), ("b", 2), ("c", 1), ("n", 1)]
    );
    assert_eq!(played.keys, [("a", 1), ("b", 2), ("c", 1), ("n", 1)]);
    assert_eq!(played.gaps, []);
    assert_eq!(played.link.finds.len(), 1);
}

#[test]
fn a_refresh_that_answers_changed_again_is_stale_and_no_third_read_follows() {
    let changed = |revision| (ReadOutcome::Changed, Some(Revision(revision)));
    let link = Scripted::new(&FOUR).answer("b", &[changed(2), changed(3)]);
    let played = played(link, false);
    assert_eq!(
        played.link.reads,
        [("a", 1), ("b", 1), ("b", 2), ("c", 1), ("n", 1)]
    );
    assert_eq!(played.keys, [("a", 1), ("c", 1), ("n", 1)]);
    assert_eq!(played.gaps, [gap(MAIL, Lacking::Stale)]);
    assert_eq!(played.link.finds.len(), 1);
}

#[test]
fn a_key_that_reads_missing_is_a_gap_and_the_other_items_of_its_source_stay() {
    let link = Scripted::new(&FOUR).answer("b", &[(ReadOutcome::Missing, None)]);
    let played = played(link, false);
    assert_eq!(played.keys, [("a", 1), ("c", 1), ("n", 1)]);
    assert_eq!(played.gaps, [gap(MAIL, Lacking::Missing)]);
}

#[test]
fn a_denied_read_ends_the_reads_of_its_source_and_its_earlier_item_goes_or_stays_by_the_switch() {
    let denied = [(ReadOutcome::Denied, None)];
    let dropped = played(Scripted::new(&FOUR).answer("b", &denied), false);
    assert_eq!(dropped.link.reads, [("a", 1), ("b", 1), ("n", 1)]);
    assert_eq!(dropped.keys, [("n", 1)]);
    assert_eq!(dropped.gaps, [gap(MAIL, Lacking::Denied)]);
    let kept = played(Scripted::new(&FOUR).answer("b", &denied), true);
    assert_eq!(kept.link.reads, [("a", 1), ("b", 1), ("n", 1)]);
    assert_eq!(kept.keys, [("a", 1), ("n", 1)]);
    assert_eq!(kept.gaps, [gap(MAIL, Lacking::Denied)]);
}

#[test]
fn evidence_built_before_an_ended_binding_stays_and_no_request_follows_the_end() {
    let link = Scripted::new(&FOUR).answer("b", &[(ReadOutcome::Ended, None)]);
    let played = played(link, false);
    assert_eq!(played.link.reads, [("a", 1), ("b", 1)]);
    assert_eq!(played.keys, [("a", 1)]);
    let gaps = [gap(MAIL, Lacking::Ended), gap(NOTES, Lacking::Ended)];
    assert_eq!(played.gaps, gaps);
}

fn off(source: Source) -> Entry {
    gap(source, Lacking::SwitchedOff)
}

#[test]
fn a_source_whose_keys_were_all_read_before_a_cancel_holds_the_gap_where_its_items_are_dropped() {
    let cancelled = || {
        let mut link = Scripted::new(&[(NOTES, "n"), (MAIL, "a"), (MAIL, "b")]);
        link.off_at = Some(("b", true));
        link
    };
    let dropped = played_with(cancelled(), false, false);
    assert_eq!(dropped.link.reads, [("n", 1), ("a", 1), ("b", 1)]);
    assert_eq!(dropped.keys, []);
    assert_eq!(dropped.gaps, [off(MAIL), off(NOTES)]);
    let kept = played_with(cancelled(), false, true);
    assert_eq!(kept.keys, [("n", 1), ("a", 1)]);
    assert_eq!(kept.gaps, [off(MAIL)]);
}

#[test]
fn a_cancel_while_a_read_is_out_ends_the_reads_and_the_items_read_before_it_go_or_stay() {
    let cancelled = || {
        let mut link = Scripted::new(&FOUR);
        link.off_at = Some(("b", true));
        link
    };
    let dropped = played_with(cancelled(), false, false);
    assert_eq!(dropped.link.reads, [("a", 1), ("b", 1)]);
    assert_eq!(dropped.keys, []);
    assert_eq!(dropped.gaps, [off(MAIL), off(NOTES)]);
    let kept = played_with(cancelled(), false, true);
    assert_eq!(kept.link.reads, [("a", 1), ("b", 1)]);
    assert_eq!(kept.keys, [("a", 1)]);
    assert_eq!(kept.gaps, [off(MAIL), off(NOTES)]);
}

/// The second Read of `MAIL` answers `Denied`, and a cancel arrives in the same call, ahead of that reply or behind it.
fn tie(ahead: bool, keeps_at_off: bool) -> Played {
    let mut link = Scripted::new(&FOUR).answer("b", &[(ReadOutcome::Denied, None)]);
    link.off_at = Some(("b", ahead));
    played_with(link, false, keeps_at_off)
}

#[test]
fn a_cancel_ahead_of_a_denied_reply_hides_the_denial() {
    for keeps_at_off in [false, true] {
        let played = tie(true, keeps_at_off);
        assert_eq!(played.link.reads, [("a", 1), ("b", 1)]);
        assert_eq!(played.gaps, [off(MAIL), off(NOTES)]);
    }
}

#[test]
fn a_cancel_behind_a_denied_reply_keeps_the_denial_and_ends_the_next_read() {
    for keeps_at_off in [false, true] {
        let played = tie(false, keeps_at_off);
        assert_eq!(played.link.reads, [("a", 1), ("b", 1), ("n", 1)]);
        let mut gaps = vec![gap(MAIL, Lacking::Denied), off(NOTES)];
        if !keeps_at_off {
            gaps.push(off(MAIL));
        }
        assert_eq!(played.gaps, gaps);
        assert_eq!(played.keys, []);
    }
}

#[test]
fn with_earlier_items_dropped_at_a_cancel_both_orders_of_the_tie_hand_on_the_same() {
    assert_eq!(tie(true, false).keys, []);
    assert_eq!(tie(false, false).keys, []);
}

#[test]
fn with_earlier_items_kept_at_a_cancel_the_order_of_the_tie_decides_the_lost_sources_item() {
    assert_eq!(tie(true, true).keys, [("a", 1)]);
    assert_eq!(tie(false, true).keys, []);
}

type Stepped = (Vec<&'static str>, Vec<Entry>);

fn steps(link: &mut dyn Link, count: usize) -> Vec<Stepped> {
    let ports = Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system().expect("the random device opens")),
    };
    let mut config = world_of(Sides::FIRST, None, false).1;
    config.bind_wait = 5;
    let mut consumer = Each::with_ids_on_bind(config, ports).by_the_companion();
    let need = Need {
        query: "orion",
        sources: vec![MAIL, NOTES],
        needed: Vec::new(),
        limit: 9,
        wait: 5,
        tries: 1,
    };
    let mut outs = Vec::new();
    for _ in 0..count {
        let from = consumer.record.len();
        let keys = match consumer.step(link, ANA, &[MAIL, NOTES], Some("s1"), &need) {
            Verdict::Go(evidence) => evidence.items.iter().map(|item| item.key.0).collect(),
            _ => panic!("a step that needs no source goes on"),
        };
        outs.push((keys, consumer.record[from..].to_vec()));
    }
    outs
}

fn no_reply() -> [Entry; 2] {
    [gap(MAIL, Lacking::NoReply), gap(NOTES, Lacking::NoReply)]
}

#[test]
fn a_find_reply_that_is_late_and_over_the_limit_is_judged_late_and_its_hits_are_not_counted() {
    let keys = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    let ten: Vec<(Source, &str)> = keys.iter().map(|key| (MAIL, *key)).collect();
    let mut late = Scripted::new(&ten);
    late.late_find = true;
    let outs = steps(&mut late, 1);
    assert!(outs[0].0.is_empty());
    assert_eq!(outs[0].1, no_reply());
    assert!(late.reads.is_empty());
    let mut in_time = Scripted::new(&ten);
    let outs = steps(&mut in_time, 1);
    assert!(outs[0].0.is_empty());
    let rejected = [
        Entry::Rejected(Why::OverLimit),
        gap(MAIL, Lacking::Rejected),
        gap(NOTES, Lacking::Rejected),
    ];
    assert_eq!(outs[0].1, rejected);
    assert!(in_time.reads.is_empty());
}

#[test]
fn a_binding_with_a_past_end_that_names_another_request_is_passed_over_for_the_steps_own() {
    let mut link = Scripted::new(&FOUR);
    link.stale_bind = true;
    let outs = steps(&mut link, 3);
    assert_eq!(outs[0].1, [Entry::Ignored(Some(RequestId(1)))]);
    for (keys, record) in &outs[1..] {
        assert_eq!(keys, &["a", "b", "c", "n"]);
        assert!(record.is_empty());
    }
    assert_eq!(outs[0].0, ["a", "b", "c", "n"]);
    assert_eq!(link.finds.len(), 3);
}

#[test]
fn where_a_call_ends_at_the_first_frame_one_stale_binding_costs_that_step_and_each_later_one() {
    let mut inner = Scripted::new(&FOUR);
    inner.stale_bind = true;
    let mut link = Loose::new(inner, Lacks::ReturnsFirstFrame);
    let outs = steps(&mut link, 3);
    for (keys, record) in &outs {
        assert!(keys.is_empty());
        assert_eq!(record, &no_reply());
    }
    assert!(link.inner.finds.is_empty());
}

#[test]
fn a_find_reply_that_holds_one_hit_twice_is_dropped_whole_and_no_read_is_sent() {
    let mut link = Scripted::new(&[(MAIL, "a"), (NOTES, "n"), (MAIL, "a")]);
    let outs = steps(&mut link, 1);
    assert!(outs[0].0.is_empty());
    let rejected = [
        Entry::Rejected(Why::Twice),
        gap(MAIL, Lacking::Rejected),
        gap(NOTES, Lacking::Rejected),
    ];
    assert_eq!(outs[0].1, rejected);
    assert!(link.reads.is_empty());
}
