use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, BindingId, Call, FindAnswer, FindRequest, Offer, Operation,
    ReadAnswer, ReadRequest, Refusal, Reply, Retrieval, SourceName, VERSION,
};
use tod_core::records::Timestamp;

use crate::flaw::Flaw;
use crate::frames::{BIND, In, Out, REPLY};

pub trait Transport: Send + Sync {
    fn send(&self, frame: Vec<u8>) -> bool;

    /// The provided body ignores `until` and calls `send`; a transport whose write can block overrides it.
    fn send_by(&self, frame: Vec<u8>, until: Timestamp) -> bool {
        let _ = until;
        self.send(frame)
    }

    /// `receive` returns the next frame, or `None` once the clock reads past `until` with no frame.
    fn receive(&self, until: Timestamp) -> Option<Vec<u8>>;
}

pub struct Wired<T> {
    pub transport: T,
    pub flaw: Flaw,
    pub(crate) versions: Mutex<BTreeMap<BindingId, u32>>,
    pub(crate) kept: Mutex<BTreeMap<Vec<u8>, Vec<u8>>>,
}

impl<T: Transport> Wired<T> {
    pub fn new(transport: T, flaw: Flaw) -> Self {
        Self {
            transport,
            flaw,
            versions: Mutex::default(),
            kept: Mutex::default(),
        }
    }

    pub(crate) fn is(&self, flaw: Flaw) -> bool {
        cfg!(feature = "mutants") && self.flaw == flaw
    }

    pub(crate) fn kept(&self) -> MutexGuard<'_, BTreeMap<Vec<u8>, Vec<u8>>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn awaited(&self, call: &Call, tag: u8, frame: Vec<u8>) -> Option<Vec<u8>> {
        if !self.transport.send_by(frame, call.deadline) {
            return None;
        }
        loop {
            let frame = self.transport.receive(call.deadline)?;
            let mut read = In(&frame);
            let named = read.byte() == Some(tag | REPLY) && read.id() == Some(call.id.to_bytes());
            if named || self.is(Flaw::AnAdapterTakesTheFirstFrame) {
                return Some(read.0.to_vec());
            }
        }
    }

    pub(crate) fn head(call: &Call, tag: u8) -> Out {
        Out::tag(tag)
            .id(call.id.to_bytes())
            .long(call.deadline.as_millis())
    }

    pub(crate) fn spoken(&self, binding: &BindingId) -> u32 {
        let versions = self.versions.lock().unwrap_or_else(PoisonError::into_inner);
        versions.get(binding).copied().unwrap_or(VERSION)
    }

    fn bound(&self, request: &BindRequest, body: &mut In<'_>) -> Option<BindAnswer> {
        let refusal = match body.byte()? {
            0 => {
                let id = BindingId::new(&body.text()?).ok()?;
                let party = [body.id()?, body.id()?, body.id()?];
                let version = body.word()?;
                let named = |text: &String| SourceName::new(text).ok();
                let sources: BTreeSet<SourceName> =
                    body.texts()?.iter().map(named).collect::<Option<_>>()?;
                let words = body.texts()?;
                let operations = words.iter().filter_map(|word| match word.as_str() {
                    "find" => Some(Operation::Find),
                    "read" => Some(Operation::Read),
                    _ => None,
                });
                let operations: BTreeSet<Operation> = operations.collect();
                let own = self.is(Flaw::AnAdapterStatesItsOwnGrants);
                let (sources, operations) = if own {
                    (request.sources.clone(), request.operations.clone())
                } else {
                    (sources, operations)
                };
                let ends = Timestamp::from_millis(body.long()?);
                let identity = request.identity;
                let asked = [
                    request.call.id.to_bytes(),
                    identity.workspace().scope().to_bytes(),
                    identity.principal().scope().to_bytes(),
                ];
                let whole = self.is(Flaw::AnAdapterTakesABindingOfAnotherParty)
                    || self.is(Flaw::AnAdapterKeepsABindingForTheNextBind);
                let party_checked = !whole && !self.is(Flaw::AnAdapterStatesItsOwnParty);
                let checked = [
                    !whole && !self.is(Flaw::AnAdapterStatesItsOwnRequestId),
                    party_checked,
                    party_checked,
                ];
                let differs = (0..3).any(|at| checked[at] && party[at] != asked[at]);
                let rejected = Some(BindAnswer::Refused(Refusal::Rejected));
                if differs {
                    return rejected;
                }
                let made = Offer::new(request, id.clone(), version, &sources, &operations, ends);
                let Some(offer) = made else {
                    return rejected;
                };
                let mut versions = self.versions.lock().unwrap_or_else(PoisonError::into_inner);
                versions.insert(id, version);
                return Some(BindAnswer::Bound(offer));
            }
            1 => Refusal::Version(
                (0..body.word()?)
                    .map(|_| body.word())
                    .collect::<Option<_>>()?,
            ),
            2 => Refusal::Scope,
            3 => Refusal::Session,
            4 => Refusal::Unavailable,
            5 => Refusal::Rejected,
            _ => return None,
        };
        Some(BindAnswer::Refused(refusal))
    }
}

impl<T: Transport> Retrieval for Wired<T> {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        let identity = request.identity;
        let out = Self::head(&request.call, BIND)
            .id(identity.workspace().scope().to_bytes())
            .id(identity.principal().scope().to_bytes())
            .texts(request.sources.iter().map(SourceName::as_str))
            .texts(request.operations.iter().map(|operation| match operation {
                Operation::Find => "find",
                Operation::Read => "read",
            }));
        let out = match &request.session {
            Some(session) if !self.is(Flaw::AnAdapterDropsTheSessionName) => {
                out.byte(1).text(session.as_str())
            }
            Some(_) | None => out.byte(0),
        };
        let out = out.word(request.versions.len() as u32);
        let out = request
            .versions
            .iter()
            .fold(out, |out, version| out.word(*version));
        let mut asked = out.0.clone();
        asked.drain(1..25);
        let reuse = self.is(Flaw::AnAdapterKeepsABindingForTheNextBind);
        let found = self.kept().get(&asked).filter(|_| reuse).cloned();
        let body = match found {
            Some(body) => Some(body),
            None => self.awaited(&request.call, BIND, out.0),
        };
        let answer = match &body {
            None => BindAnswer::Refused(Refusal::Unavailable),
            Some(body) => {
                let answer = self.bound(request, &mut In(body));
                answer.unwrap_or(BindAnswer::Refused(Refusal::Unavailable))
            }
        };
        if let (Some(body), true) = (body, reuse) {
            self.kept().insert(asked, body);
        }
        Reply::bind(request.call.id, answer)
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        self.finds(request)
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        self.reads(request)
    }
}
