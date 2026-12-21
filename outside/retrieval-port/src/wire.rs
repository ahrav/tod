use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::retrieval::{Declined, Factory, Fault, Retrieval, Revision, Staging};
use tod_core::records::Timestamp;

use crate::adapter::{Transport, Wired};
use crate::flaw::Flaw;
use crate::frames::BIND;
use crate::provider::{DOWN, LAG, PART, Provider};

pub struct Wire {
    pub provider: Mutex<Provider>,
    pub clock: InMemoryClock,
    pub inbox: Mutex<VecDeque<Vec<u8>>>,
    pub ahead: Mutex<Vec<Vec<u8>>>,
    pub sent: Mutex<Vec<Vec<u8>>>,
    pub replies: Mutex<Vec<Vec<u8>>>,
    pub hold: AtomicBool,
    pub cut: AtomicBool,
    pub swap: Mutex<Option<Vec<u8>>>,
}

impl Wire {
    pub fn new(flaw: Flaw) -> Arc<Self> {
        Arc::new(Self {
            provider: Mutex::new(Provider::new(flaw)),
            clock: InMemoryClock::new(Timestamp::from_millis(1_000_000)),
            inbox: Mutex::default(),
            ahead: Mutex::default(),
            sent: Mutex::default(),
            replies: Mutex::default(),
            hold: AtomicBool::new(false),
            cut: AtomicBool::new(false),
            swap: Mutex::default(),
        })
    }

    pub fn provider(&self) -> MutexGuard<'_, Provider> {
        self.provider.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Transport for Arc<Wire> {
    fn send(&self, frame: Vec<u8>) -> bool {
        if self.cut.load(Ordering::SeqCst) {
            return false;
        }
        let now = self.clock.now().as_millis();
        let mut reply = self.provider().serve(&frame, now);
        let mut swap = self.swap.lock().unwrap_or_else(PoisonError::into_inner);
        if let (Some(BIND), Some(id), true) =
            (frame.first().copied(), frame.get(1..17), swap.is_some())
        {
            reply = swap.take();
            if let Some(head) = reply.as_mut().and_then(|reply| reply.get_mut(1..17)) {
                head.copy_from_slice(id);
            }
        }
        let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        inbox.extend(
            self.ahead
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .drain(..),
        );
        let mut replies = self.replies.lock().unwrap_or_else(PoisonError::into_inner);
        replies.extend(reply.clone());
        inbox.extend(reply);
        if let (true, Some(deadline)) = (self.hold.load(Ordering::SeqCst), frame.get(17..25)) {
            let deadline = u64::from_be_bytes(deadline.try_into().unwrap_or_default());
            self.clock.set(Timestamp::from_millis(deadline + 1));
        }
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(frame);
        true
    }

    fn receive(&self, until: Timestamp) -> Option<Vec<u8>> {
        let frame = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        if frame.is_none() && self.clock.now() <= until {
            self.clock
                .set(Timestamp::from_millis(until.as_millis() + 1));
        }
        frame
    }
}

pub struct Made {
    pub wire: Arc<Wire>,
    pub port: Wired<Arc<Wire>>,
}

impl Made {
    pub fn new(flaw: Flaw) -> Self {
        let wire = Wire::new(flaw);
        Self {
            port: Wired::new(Arc::clone(&wire), flaw),
            wire,
        }
    }
}

impl Factory for Made {
    fn port(&self) -> &dyn Retrieval {
        &self.port
    }

    fn now(&self) -> Timestamp {
        self.wire.clock.now()
    }

    fn stage(&self, staging: &Staging) -> Result<Option<Revision>, Declined> {
        let mut provider = self.wire.provider();
        match staging {
            Staging::Record(entry) => {
                let readers = entry.readers.iter().map(|reader| reader.scope().to_bytes());
                let revision = provider.record(
                    entry.workspace.scope().to_bytes(),
                    entry.source.as_str(),
                    entry.key.as_str(),
                    entry.content.as_bytes(),
                    readers.collect(),
                    entry.provenance.as_str(),
                );
                return Ok(Revision::new(&revision).ok());
            }
            Staging::Delete(workspace, source, key) => {
                provider.delete(workspace.scope().to_bytes(), source.as_str(), key.as_str());
            }
            Staging::Hide(identity, source, key) => provider.hide(
                identity.workspace().scope().to_bytes(),
                identity.principal().scope().to_bytes(),
                source.as_str(),
                key.as_str(),
            ),
            Staging::TakeSource(identity, source) => provider.take_source(
                identity.workspace().scope().to_bytes(),
                identity.principal().scope().to_bytes(),
                source.as_str(),
            ),
            Staging::Available(up) => provider.set_available(*up),
            Staging::Restart => provider.restart(),
            Staging::Fault(workspace, source, fault) => {
                let fault = match fault {
                    Fault::Down => DOWN,
                    Fault::Part => PART,
                    Fault::Lag => LAG,
                };
                provider.fault(workspace.scope().to_bytes(), source.as_str(), fault);
            }
            Staging::HoldReply => self.wire.hold.store(true, Ordering::SeqCst),
            Staging::ClearFaults => {
                provider.clear_faults();
                self.wire.hold.store(false, Ordering::SeqCst);
            }
        }
        Ok(None)
    }

    fn reset_after_decline(&self) {
        let mut provider = self.wire.provider();
        provider.clear_faults();
        provider.set_available(true);
        self.wire.hold.store(false, Ordering::SeqCst);
    }
}
