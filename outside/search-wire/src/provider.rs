//! The scripted search provider controls index visibility, shard availability, space permissions, and
//! transport faults.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::wire::{MAX_TEXT, PAGE, Reply, Request, SHARDS};

/// One fault of the next exchange. `Dropped` loses the request before the provider receives it, and `Lost`
/// loses the reply after the provider applies the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    NotReached,
    Status(u16),
    Dropped,
    Lost,
    Garbled,
    ShortList,
    OddDoc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exchange {
    NotReached,
    NoReply,
    Reply(Vec<u8>),
}

#[derive(Default)]
struct State {
    log: Vec<(Vec<u8>, Vec<u8>, String)>,
    seen: usize,
    lag: bool,
    stall: bool,
    down: BTreeSet<u8>,
    cut_after: Option<usize>,
    denied: BTreeSet<Vec<u8>>,
    faults: VecDeque<Fault>,
    requests: Vec<Request>,
}

#[derive(Default)]
pub struct Provider {
    state: Mutex<State>,
}

#[must_use]
pub fn shard(doc: &[u8]) -> u8 {
    let sum: u32 = doc.iter().map(|&byte| u32::from(byte)).sum();
    (sum % u32::from(SHARDS)) as u8
}

impl State {
    fn reply(&self, status: u16) -> Reply {
        Reply {
            status,
            seq: self.log.len() as u64,
            seen: self.seen as u64,
            shards_ok: SHARDS,
            shards: SHARDS,
            ..Reply::default()
        }
    }

    fn put(&mut self, space: Vec<u8>, doc: Vec<u8>, wait: bool, text: String) -> Reply {
        if self.denied.contains(&space) {
            return Reply::status(403);
        }
        if text.len() > MAX_TEXT {
            return Reply::status(413);
        }
        self.log.push((space, doc, text));
        if !self.stall && (wait || !self.lag) {
            self.seen = self.log.len();
        }
        self.reply(200)
    }

    fn find(&self, space: &[u8], limit: u64, from: u64, text: &str) -> Reply {
        if self.denied.contains(space) {
            return Reply::status(403);
        }
        if text.is_empty() {
            return Reply::status(400);
        }
        if !self.log.iter().any(|(held, ..)| held == space) {
            return Reply::status(404);
        }
        let mut view = BTreeMap::new();
        for (held, doc, indexed) in &self.log[..self.seen] {
            if held == space {
                view.insert(doc.as_slice(), indexed.as_str());
            }
        }
        let up = |doc: &[u8]| !self.down.contains(&shard(doc));
        let hit = |(doc, indexed): &(&[u8], &str)| indexed.contains(text) && up(doc);
        let mut hits: Vec<&[u8]> = view.into_iter().filter(hit).map(|(doc, _)| doc).collect();
        let mut reply = self.reply(200);
        reply.shards_ok = SHARDS - self.down.len() as u8;
        if let Some(cut) = self.cut_after.filter(|&cut| hits.len() > cut) {
            hits.truncate(cut);
            reply.cut = true;
        }
        let from = usize::try_from(from).unwrap_or(usize::MAX).min(hits.len());
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let take = limit.min(PAGE).min(hits.len() - from);
        reply.more = from + take < hits.len();
        reply.docs = hits[from..from + take]
            .iter()
            .map(|doc| doc.to_vec())
            .collect();
        reply
    }
}

impl Provider {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn exchange(&self, bytes: &[u8]) -> Exchange {
        let mut state = self.state();
        let fault = state.faults.pop_front();
        if fault == Some(Fault::NotReached) {
            return Exchange::NotReached;
        }
        let Some(request) = Request::decode(bytes) else {
            return Exchange::Reply(Reply::status(400).encode());
        };
        state.requests.push(request.clone());
        match fault {
            Some(Fault::Status(status)) => return Exchange::Reply(Reply::status(status).encode()),
            Some(Fault::Dropped) => return Exchange::NoReply,
            _ => {}
        }
        let mut reply = match request {
            Request::Put {
                space,
                doc,
                wait,
                text,
            } => state.put(space, doc, wait, text),
            Request::Find {
                space,
                limit,
                from,
                text,
            } => state.find(&space, limit, from, &text),
        };
        match fault {
            Some(Fault::Lost) => Exchange::NoReply,
            Some(Fault::Garbled) => Exchange::Reply(b"<html>502 Bad Gateway</html>\n".to_vec()),
            Some(Fault::ShortList) => {
                let mut bytes = reply.encode();
                bytes.pop();
                let kept = bytes.iter().rposition(|&byte| byte == b'\n');
                bytes.truncate(kept.map_or(bytes.len(), |at| at + 1));
                Exchange::Reply(bytes)
            }
            Some(Fault::OddDoc) => {
                reply.docs.truncate(reply.docs.len().saturating_sub(1));
                reply.docs.insert(0, vec![0xff, 0x01]);
                Exchange::Reply(reply.encode())
            }
            _ => Exchange::Reply(reply.encode()),
        }
    }

    pub fn arm(&self, fault: Fault) {
        self.state().faults.push_back(fault);
    }

    pub fn deny(&self, space: &[u8], denied: bool) {
        let mut state = self.state();
        if denied {
            state.denied.insert(space.to_vec());
        } else {
            state.denied.remove(space);
        }
    }

    pub fn down(&self, shard: u8, down: bool) {
        let mut state = self.state();
        if down {
            state.down.insert(shard);
        } else {
            state.down.remove(&shard);
        }
    }

    pub fn cut_after(&self, hits: Option<usize>) {
        self.state().cut_after = hits;
    }

    pub fn lag(&self, on: bool) {
        self.state().lag = on;
    }

    pub fn stall(&self, on: bool) {
        self.state().stall = on;
    }

    pub fn rewind(&self, writes: usize) {
        let mut state = self.state();
        state.seen = state.seen.saturating_sub(writes);
        state.stall = true;
    }

    pub fn refresh(&self) {
        let mut state = self.state();
        state.seen = state.log.len();
    }

    pub fn settle(&self) {
        let mut state = self.state();
        (state.lag, state.stall, state.cut_after) = (false, false, None);
        state.down.clear();
        state.denied.clear();
        state.faults.clear();
        state.seen = state.log.len();
    }

    #[must_use]
    pub fn writes(&self) -> usize {
        self.state().log.len()
    }

    #[must_use]
    pub fn behind(&self) -> bool {
        let state = self.state();
        state.seen < state.log.len()
    }

    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        self.state().requests.clone()
    }
}
