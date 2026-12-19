use super::Rule;
use crate::consumer::{Consumer, Entry};
use crate::step::{Need, Verdict};
use crate::wire::{
    Cause, Find, FindReply, Hit, Key, Read, ReadOutcome, Reply, Request, RequestId, Tick,
};
use crate::world::World;

mod go;

use go::go;

pub(super) struct Marks {
    log: usize,
    record: usize,
    cancel: bool,
}

impl Marks {
    pub(super) fn of(world: &World, consumer: &Consumer) -> Self {
        Marks {
            log: world.provider.log.len(),
            record: consumer.record.len(),
            cancel: world.cancel_at.is_some(),
        }
    }
}

struct Step<'a> {
    world: &'a World,
    need: &'a Need,
    finds: Vec<&'a Find>,
    reads: Vec<&'a Read>,
    gap: bool,
}

impl<'a> Step<'a> {
    fn in_time(&self, id: RequestId, deadline: Tick) -> Option<&'a Reply> {
        let ours = |(tick, reply): &&(Tick, Reply)| reply.id() == Some(id) && *tick <= deadline;
        self.world.sent.iter().find(ours).map(|(_, reply)| reply)
    }

    fn found(&self, find: &Find) -> Option<&'a FindReply> {
        match self.in_time(find.id, find.deadline) {
            Some(Reply::Find(reply)) => Some(reply),
            _ => None,
        }
    }

    fn outcome(&self, hit: (crate::wire::Source, Key)) -> Option<&'a ReadOutcome> {
        let of_hit = |read: &&&Read| (read.source, read.key) == hit;
        let read = self.reads.iter().rev().find(of_hit)?;
        match self.in_time(read.id, read.deadline) {
            Some(Reply::Read(reply)) => Some(&reply.outcome),
            _ => None,
        }
    }

    fn unusable(&self, reply: &FindReply) -> bool {
        let unasked = |hit: &Hit| !self.need.sources.contains(&hit.source);
        reply.hits.len() > self.need.limit || reply.hits.iter().any(unasked)
    }
}

fn as_find(request: &Request) -> Option<&Find> {
    match request {
        Request::Find(find) => Some(find),
        _ => None,
    }
}

fn as_read(request: &Request) -> Option<&Read> {
    match request {
        Request::Read(read) => Some(read),
        _ => None,
    }
}

pub(super) fn check(
    world: &World,
    consumer: &Consumer,
    need: &Need,
    verdict: &Verdict,
    marks: Marks,
) -> Vec<Rule> {
    let requests = &world.provider.log[marks.log..];
    let record = &consumer.record[marks.record..];
    let step = Step {
        world,
        need,
        finds: requests.iter().filter_map(as_find).collect(),
        reads: requests.iter().filter_map(as_read).collect(),
        gap: record.iter().any(|entry| matches!(entry, Entry::Gap(_))),
    };
    let mut broken = Vec::new();
    let mut rule = |holds: bool, rule: Rule| {
        if !holds {
            broken.push(rule);
        }
    };
    let offered = |find: &&Find| find.candidates.contains(&Key("o2"));
    rule(!step.finds.iter().any(offered), Rule::Own);
    let id = |request: &Request| match request {
        Request::Bind(_) => None,
        Request::Find(find) => Some(find.id),
        Request::Read(read) => Some(read.id),
    };
    let mut ids: Vec<RequestId> = world.provider.log.iter().filter_map(id).collect();
    let sent = ids.len();
    ids.sort_unstable();
    ids.dedup();
    rule(ids.len() == sent, Rule::Ids);
    let cancelled = marks.cancel && world.cancel_at.is_none();
    rule(cancelled == (*verdict == Verdict::Cancelled), Rule::Cancel);
    let first = step.finds.first().and_then(|find| step.found(find));
    let denied = |reply: &FindReply| {
        let needed = |gap: &crate::wire::Gap| {
            gap.cause == Cause::Denied && need.needed.contains(&gap.source)
        };
        !step.unusable(reply) && reply.gaps.iter().any(needed)
    };
    rule(
        !(first.is_some_and(denied) && step.finds.len() > 1),
        Rule::Denial,
    );
    match verdict {
        Verdict::Cancelled => {}
        Verdict::Stop(lacks) => {
            let recorded = |lack| record.contains(&Entry::Gap(lack));
            rule(lacks.iter().copied().all(recorded), Rule::Record);
        }
        Verdict::Go(evidence) => go(&step, evidence, &mut rule),
    }
    broken
}
