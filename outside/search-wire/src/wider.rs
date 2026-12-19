use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::search::Search;
use tod_core::records::{CompartmentId, Key};

use crate::ids::{doc, key, space};
use crate::provider::{Exchange, Provider};
use crate::wire::{Reply, Request};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    Whole,
    Part { answered: u8, of: u8, cut: bool },
}

/// `more` is set when further keys match beyond `keys`. `view` numbers the last write the answer reflects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub keys: Vec<Key>,
    pub cover: Cover,
    pub more: bool,
    pub view: u64,
}

/// A query reflects the write once `view` reaches `write`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    pub write: u64,
    pub view: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missed {
    Denied,
    Rejected,
    Unavailable,
    NoAnswer,
    Behind { view: u64 },
}

pub trait Retrieve: Send + Sync {
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<Held, Missed>;

    /// `after` names the least write the answer's view must hold.
    fn query(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
        after: u64,
    ) -> Result<Found, Missed>;
}

pub struct WideSearch {
    provider: Arc<Provider>,
}

impl WideSearch {
    #[must_use]
    pub const fn new(provider: Arc<Provider>) -> Self {
        Self { provider }
    }

    fn send(&self, request: &Request) -> Result<Reply, Missed> {
        let reply = match self.provider.exchange(&request.encode()) {
            Exchange::NotReached => return Err(Missed::Unavailable),
            Exchange::NoReply => return Err(Missed::NoAnswer),
            Exchange::Reply(bytes) => Reply::decode(&bytes).ok_or(Missed::NoAnswer)?,
        };
        match reply.status {
            200 | 404 => Ok(reply),
            401 | 403 => Err(Missed::Denied),
            400 | 413 => Err(Missed::Rejected),
            429 | 503 => Err(Missed::Unavailable),
            _ => Err(Missed::NoAnswer),
        }
    }
}

impl Retrieve for WideSearch {
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<Held, Missed> {
        let request = Request::Put {
            space: space(compartment),
            doc: doc(&key),
            wait: true,
            text: text.to_owned(),
        };
        let reply = self.send(&request)?;
        Ok(Held {
            write: reply.seq,
            view: reply.seen,
        })
    }

    fn query(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
        after: u64,
    ) -> Result<Found, Missed> {
        let mut found = Found {
            keys: Vec::new(),
            cover: Cover::Whole,
            more: false,
            view: 0,
        };
        let mut from = 0;
        loop {
            let request = Request::Find {
                space: space(compartment),
                limit: u64::try_from(limit - found.keys.len()).unwrap_or(u64::MAX),
                from,
                text: text.to_owned(),
            };
            let reply = self.send(&request)?;
            if reply.seen < after {
                return Err(Missed::Behind { view: reply.seen });
            }
            if from > 0 && reply.seen != found.view {
                return Err(Missed::Unavailable);
            }
            found.view = reply.seen;
            for doc in &reply.docs {
                let key = key(doc).ok_or(Missed::NoAnswer)?;
                if !found.keys.contains(&key) {
                    found.keys.push(key);
                }
            }
            from += reply.docs.len() as u64;
            if reply.shards_ok < reply.shards || reply.cut {
                found.cover = Cover::Part {
                    answered: reply.shards_ok,
                    of: reply.shards,
                    cut: reply.cut,
                };
            }
            found.more = reply.more;
            if found.keys.len() >= limit || !reply.more || reply.docs.is_empty() {
                break;
            }
        }
        found.keys.truncate(limit);
        Ok(found)
    }
}

pub struct Narrow<R> {
    wide: R,
    floor: AtomicU64,
}

impl<R> Narrow<R> {
    pub const fn new(wide: R) -> Self {
        Self {
            wide,
            floor: AtomicU64::new(0),
        }
    }
}

fn narrow(missed: Missed) -> PortError {
    let (kind, detail) = match missed {
        Missed::Denied => (PortErrorKind::Refused, "denied".to_owned()),
        Missed::Rejected => (PortErrorKind::Refused, "rejected".to_owned()),
        Missed::Unavailable => (PortErrorKind::Unavailable, "unavailable".to_owned()),
        Missed::NoAnswer => (
            PortErrorKind::OutcomeUnknown,
            "unavailable: no valid answer".to_owned(),
        ),
        Missed::Behind { view } => (PortErrorKind::Unavailable, format!("stale: view {view}")),
    };
    PortError::new(kind, &detail)
}

impl<R: Retrieve> Search for Narrow<R> {
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<(), PortError> {
        let held = self.wide.index(compartment, key, text).map_err(narrow)?;
        if held.view < held.write {
            let (write, view) = (held.write, held.view);
            let detail =
                format!("stale: indexed as write {write}; the searchable view holds write {view}");
            return Err(PortError::new(PortErrorKind::OutcomeUnknown, &detail));
        }
        self.floor.fetch_max(held.write, Ordering::SeqCst);
        Ok(())
    }

    fn query(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
    ) -> Result<Vec<Key>, PortError> {
        let after = self.floor.load(Ordering::SeqCst);
        let found = self
            .wide
            .query(compartment, text, limit, after)
            .map_err(narrow)?;
        if let Cover::Part { answered, of, cut } = found.cover
            && found.keys.len() < limit
        {
            let detail = format!("partial: {answered} of {of} shards answered, cut {cut}");
            return Err(PortError::new(PortErrorKind::Unavailable, &detail));
        }
        self.floor.fetch_max(found.view, Ordering::SeqCst);
        Ok(found.keys)
    }
}
