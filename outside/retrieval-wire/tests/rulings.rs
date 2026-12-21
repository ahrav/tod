use std::collections::VecDeque;
use std::sync::Arc;

use retrieval_wire::cases::{ANA, MAIL, NOTES};
use retrieval_wire::consumer::{Entry, Lack, Lacking};
use retrieval_wire::each::Each;
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::world_of;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Need, Verdict};
use retrieval_wire::wire::{
    BindReply, Binding, BindingId, Coverage, FindReply, Freshness, Hit, Key, Provenance,
    ReadOutcome, ReadReply, Reply, Request, Revision, SourceReport, Tick,
};
use retrieval_wire::world::{Event, Link};

/// `Scripted` answers a Bind with a binding, a Find with three hits of mail, and each Read by its key.
struct Scripted {
    now: Tick,
    replies: VecDeque<Reply>,
    reads: Vec<Key>,
    third: ReadOutcome,
}

fn content(text: &str) -> ReadOutcome {
    ReadOutcome::Content {
        content: text.to_owned(),
        revision: Revision(1),
        provenance: Provenance {
            origin: "mail",
            written: 1,
        },
    }
}

impl Link for Scripted {
    fn now(&self) -> Tick {
        self.now
    }

    fn send(&mut self, request: Request) {
        let reply = match request {
            Request::Bind(bind) => Reply::Bind(BindReply::Bound(Binding {
                id: BindingId(1),
                version: bind.version,
                scope: bind.scope,
                ends: None,
                request: bind.id,
            })),
            Request::Find(find) => {
                let hit = |key| Hit {
                    source: MAIL,
                    key: Key(key),
                    revision: Revision(1),
                };
                let whole = SourceReport {
                    coverage: Coverage::Whole,
                    freshness: Some(Freshness::Current),
                };
                Reply::Find(FindReply {
                    id: find.id,
                    binding: Some(find.binding),
                    hits: vec![hit("a"), hit("b"), hit("c"), hit("d")],
                    sources: find.sources.iter().map(|source| (*source, whole)).collect(),
                    gaps: Vec::new(),
                    cut: false,
                })
            }
            Request::Read(read) => {
                self.reads.push(read.key);
                let outcome = match read.key.0 {
                    "c" => self.third.clone(),
                    key => content(key),
                };
                Reply::Read(ReadReply {
                    id: read.id,
                    binding: Some(read.binding),
                    outcome,
                    stands: None,
                })
            }
        };
        self.replies.push_back(reply);
    }

    fn wait(&mut self, _: Tick) -> Event {
        self.now += 1;
        self.replies
            .pop_front()
            .map_or(Event::Deadline, Event::Reply)
    }
}

fn played(third: ReadOutcome, one_at_a_time: bool) -> (Verdict, Vec<Entry>, Vec<Key>) {
    let ports = Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system().expect("the random device opens")),
    };
    let mut config = world_of(Sides::FIRST, None, false).1;
    config.bind_wait = 5;
    let consumer = Each::with_ids_on_bind(config, ports);
    let mut consumer = match one_at_a_time {
        true => consumer.one_read_at_a_time(),
        false => consumer,
    };
    let mut link = Scripted {
        now: 0,
        replies: VecDeque::new(),
        reads: Vec::new(),
        third,
    };
    let need = Need {
        query: "orion",
        sources: vec![MAIL, NOTES],
        needed: Vec::new(),
        limit: 9,
        wait: 5,
        tries: 2,
    };
    let verdict = consumer.step(&mut link, ANA, &[MAIL, NOTES], Some("s1"), &need);
    (verdict, consumer.record, link.reads)
}

fn keys(verdict: &Verdict) -> Vec<&'static str> {
    match verdict {
        Verdict::Go(evidence) => evidence.items.iter().map(|item| item.key.0).collect(),
        _ => vec!["no evidence"],
    }
}

fn gap(source: retrieval_wire::wire::Source, why: Lacking) -> Entry {
    Entry::Gap(Lack {
        source,
        key: None,
        why,
    })
}

#[test]
fn evidence_read_before_an_ended_binding_stays_and_no_request_follows_the_end() {
    for one_at_a_time in [true, false] {
        let (verdict, record, reads) = played(ReadOutcome::Ended, one_at_a_time);
        assert_eq!(keys(&verdict), ["a", "b"]);
        let ended = [gap(MAIL, Lacking::Ended), gap(NOTES, Lacking::Ended)];
        assert_eq!(record, ended);
        let sent: Vec<&str> = reads.iter().map(|key| key.0).collect();
        let expected: &[&str] = match one_at_a_time {
            true => &["a", "b", "c"],
            false => &["a", "b", "c", "d"],
        };
        assert_eq!(sent, expected);
    }
}

#[test]
fn a_denied_read_drops_the_items_of_its_source_and_no_further_read_names_it() {
    let (verdict, record, reads) = played(ReadOutcome::Denied, true);
    assert_eq!(keys(&verdict), Vec::<&str>::new());
    assert_eq!(record, [gap(MAIL, Lacking::Denied)]);
    let sent: Vec<&str> = reads.iter().map(|key| key.0).collect();
    assert_eq!(sent, ["a", "b", "c"]);
    let (verdict, record, _) = played(ReadOutcome::Denied, false);
    assert_eq!(keys(&verdict), Vec::<&str>::new());
    assert_eq!(record, [gap(MAIL, Lacking::Denied)]);
}
