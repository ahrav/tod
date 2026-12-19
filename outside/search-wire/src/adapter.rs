use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::RecordKind;
use tod_core::ports::search::Search;
use tod_core::records::{CompartmentId, Key};

use crate::flaw::Flaw;
use crate::ids;
use crate::provider::{Exchange, Provider};
use crate::wire::{Reply, Request};

type Cache = HashMap<(Vec<u8>, String, usize), Vec<Key>>;

pub struct WireSearch {
    provider: Arc<Provider>,
    floor: AtomicU64,
    flaw: Option<Flaw>,
    strict: bool,
    puts: AtomicU64,
    cache: Mutex<Cache>,
}

enum Failed {
    NotReached,
    NoReply,
    Broken,
    Status(u16),
    Behind(String),
    Stale(String),
    Partial(String),
}

impl Failed {
    fn kind_and_detail(&self) -> (PortErrorKind, String) {
        use PortErrorKind::{OutcomeUnknown, Refused, Unavailable};
        let answered = |status: &u16| format!("the provider answered {status}");
        match self {
            Self::NotReached => (
                Unavailable,
                "unavailable: the provider was not reached".into(),
            ),
            Self::NoReply => (OutcomeUnknown, "unavailable: no reply came".into()),
            Self::Broken => (
                OutcomeUnknown,
                "unavailable: the reply is no valid answer".into(),
            ),
            Self::Status(status @ (401 | 403)) => {
                (Refused, format!("denied: {}", answered(status)))
            }
            Self::Status(status @ (400 | 404 | 413)) => {
                (Refused, format!("rejected: {}", answered(status)))
            }
            Self::Status(status @ (429 | 503)) => {
                (Unavailable, format!("unavailable: {}", answered(status)))
            }
            Self::Status(status) => (OutcomeUnknown, format!("unavailable: {}", answered(status))),
            Self::Behind(detail) => (OutcomeUnknown, format!("stale: {detail}")),
            Self::Stale(detail) => (Unavailable, format!("stale: {detail}")),
            Self::Partial(detail) => (Unavailable, format!("partial: {detail}")),
        }
    }
}

impl WireSearch {
    #[must_use]
    pub fn new(provider: Arc<Provider>) -> Self {
        Self::with(provider, None)
    }

    #[cfg(feature = "mutants")]
    #[must_use]
    pub fn flawed(provider: Arc<Provider>, flaw: Flaw) -> Self {
        Self::with(provider, Some(flaw))
    }

    /// A strict adapter answers a query only from a view that holds the provider's last write.
    #[must_use]
    pub fn strict(provider: Arc<Provider>) -> Self {
        Self {
            strict: true,
            ..Self::with(provider, None)
        }
    }

    fn with(provider: Arc<Provider>, flaw: Option<Flaw>) -> Self {
        Self {
            provider,
            floor: AtomicU64::new(0),
            flaw,
            strict: false,
            puts: AtomicU64::new(0),
            cache: Mutex::default(),
        }
    }

    fn is(&self, flaw: Flaw) -> bool {
        self.flaw == Some(flaw)
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn space(&self, compartment: CompartmentId) -> Vec<u8> {
        if self.is(Flaw::OneSpace) {
            return vec![0];
        }
        ids::space(compartment)
    }

    fn doc(&self, key: &Key) -> Vec<u8> {
        if self.is(Flaw::KeyBytesAlone) {
            return key.to_bytes();
        }
        let mut doc = ids::doc(key);
        if self.is(Flaw::KeepsOldText) {
            doc.extend(self.puts.fetch_add(1, Ordering::SeqCst).to_be_bytes());
        }
        doc
    }

    fn key(&self, doc: &[u8]) -> Option<Key> {
        if self.is(Flaw::KeyBytesAlone) {
            return Key::from_bytes(RecordKind::Subject, doc).ok();
        }
        let cut = if self.is(Flaw::KeepsOldText) { 8 } else { 0 };
        ids::key(doc.get(..doc.len().checked_sub(cut)?)?)
    }

    fn send(&self, request: &Request) -> Result<Reply, Failed> {
        match self.provider.exchange(&request.encode()) {
            Exchange::NotReached => Err(Failed::NotReached),
            Exchange::NoReply => Err(Failed::NoReply),
            Exchange::Reply(bytes) => Reply::decode(&bytes).ok_or(Failed::Broken),
        }
    }

    fn error(&self, failed: &Failed) -> PortError {
        let (mut kind, detail) = failed.kind_and_detail();
        if matches!(failed, Failed::Status(401 | 403)) && self.is(Flaw::DeniedAsUnavailable) {
            kind = PortErrorKind::Unavailable;
        }
        if matches!(failed, Failed::Status(429 | 503)) && self.is(Flaw::UnavailableAsRefused) {
            kind = PortErrorKind::Refused;
        }
        if self.is(Flaw::EveryFailureUnknown) {
            kind = PortErrorKind::OutcomeUnknown;
        }
        PortError::new(kind, &detail)
    }

    fn put(&self, compartment: CompartmentId, key: &Key, text: &str) -> Result<(), Failed> {
        let request = Request::Put {
            space: self.space(compartment),
            doc: self.doc(key),
            wait: !self.is(Flaw::IndexWithoutWait),
            text: text.to_owned(),
        };
        let reply = self.send(&request)?;
        if reply.status != 200 {
            return Err(Failed::Status(reply.status));
        }
        let passes = self.is(Flaw::IndexWithoutWait) || self.is(Flaw::IndexOkBehindView);
        if reply.seen < reply.seq && !passes {
            let (seq, seen) = (reply.seq, reply.seen);
            let detail = format!("indexed as write {seq}; the searchable view holds write {seen}");
            return Err(Failed::Behind(detail));
        }
        self.floor
            .fetch_max(reply.seq.min(reply.seen), Ordering::SeqCst);
        Ok(())
    }

    fn find(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
    ) -> Result<Vec<Key>, Failed> {
        let mut keys: Vec<Key> = Vec::new();
        let (mut view, mut from) = (None, 0);
        loop {
            let request = Request::Find {
                space: self.space(compartment),
                limit: u64::try_from(limit - keys.len()).unwrap_or(u64::MAX),
                from,
                text: text.to_owned(),
            };
            let reply = self.send(&request)?;
            match reply.status {
                200 => {}
                404 if !self.is(Flaw::UnknownSpaceRefused) => return Ok(keys),
                status => return Err(Failed::Status(status)),
            }
            let moved = *view.get_or_insert(reply.seen) != reply.seen;
            let floor = self.floor.load(Ordering::SeqCst);
            let behind = reply.seen < floor || (self.strict && reply.seen < reply.seq);
            if (behind || moved) && !self.is(Flaw::StaleAsFresh) {
                let detail = format!("the answer's view holds write {}", reply.seen);
                return Err(Failed::Stale(detail));
            }
            for doc in &reply.docs {
                match self.key(doc) {
                    Some(key) if !keys.contains(&key) => keys.push(key),
                    Some(_) => {}
                    None if self.is(Flaw::BadDocSkipped) => {}
                    None => return Err(Failed::Broken),
                }
            }
            from += reply.docs.len() as u64;
            if keys.len() >= limit {
                keys.truncate(limit);
                break;
            }
            let short = reply.shards_ok < reply.shards && !self.is(Flaw::PartialShardsAsWhole);
            if short || (reply.cut && !self.is(Flaw::CutAsWhole)) {
                let (ok, all, cut) = (reply.shards_ok, reply.shards, reply.cut);
                let detail = format!("{ok} of {all} shards answered, cut {cut}");
                return Err(Failed::Partial(detail));
            }
            if !reply.more || reply.docs.is_empty() || self.is(Flaw::FirstPageAlone) {
                break;
            }
        }
        if let Some(seen) = view {
            self.floor.fetch_max(seen, Ordering::SeqCst);
        }
        Ok(keys)
    }

    fn swallows(&self, failed: &Failed) -> bool {
        match failed {
            Failed::Status(401 | 403) => self.is(Flaw::DeniedIndexOk),
            Failed::NotReached | Failed::Status(429 | 503) => self.is(Flaw::FailedIndexOk),
            Failed::NoReply => self.is(Flaw::LostIndexOk),
            _ => false,
        }
    }

    fn empties(&self, failed: &Failed) -> bool {
        match failed {
            Failed::Status(401 | 403) => self.is(Flaw::DeniedAsEmpty),
            Failed::NotReached => self.is(Flaw::UnreachedAsEmpty),
            Failed::Status(429 | 503) => self.is(Flaw::DeclinedAsEmpty),
            Failed::NoReply => self.is(Flaw::NoReplyAsEmpty),
            Failed::Broken => self.is(Flaw::BrokenReplyAsEmpty),
            _ => false,
        }
    }
}

impl Search for WireSearch {
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<(), PortError> {
        let cut = if self.is(Flaw::TextCutAt64) {
            64
        } else {
            text.len()
        };
        let text = &text[..text.floor_char_boundary(cut)];
        if self.is(Flaw::IndexEmptyTextSkipped) && text.is_empty() {
            return Ok(());
        }
        self.cache().clear();
        match self.put(compartment, &key, text) {
            Err(failed) if !self.swallows(&failed) => Err(self.error(&failed)),
            _ => Ok(()),
        }
    }

    fn query(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
    ) -> Result<Vec<Key>, PortError> {
        let limit = match self.flaw {
            Some(Flaw::NoLimit) => usize::MAX,
            Some(Flaw::LimitPlusOne) => limit.saturating_add(1),
            Some(Flaw::LimitInU32) => limit as u32 as usize,
            _ => limit,
        };
        let asked = (self.space(compartment), text.to_owned(), limit);
        if let Some(keys) = self.cache().get(&asked) {
            return Ok(keys.clone());
        }
        match self.find(compartment, text, limit) {
            Ok(keys) if keys.is_empty() && self.is(Flaw::ZeroHitsRefused) => {
                Err(PortError::new(PortErrorKind::Refused, "nothing found"))
            }
            Ok(keys) => {
                if self.is(Flaw::CachesAnswers) {
                    self.cache().insert(asked, keys.clone());
                }
                Ok(keys)
            }
            Err(failed) if self.empties(&failed) => Ok(Vec::new()),
            Err(failed) => Err(self.error(&failed)),
        }
    }
}
