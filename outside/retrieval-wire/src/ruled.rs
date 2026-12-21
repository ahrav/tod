use std::collections::BTreeMap;

use tod_core::records::CorrelationId;

use crate::consumer::{Config, Entry};
use crate::host::Ports;
use crate::wire::{Binding, BindingId, Key, Reply, RequestId, Revision, Source, Tick};
use crate::world::{Event, Link};

mod bind;
mod find;
mod lacks;
mod read;
mod step;

pub struct Ruled {
    config: Config,
    ports: Ports,
    held: Option<Binding>,
    bound_as: Option<(&'static str, Vec<Source>, Option<&'static str>)>,
    seen: BTreeMap<(Source, Key), Revision>,
    pub record: Vec<Entry>,
}

enum Waited {
    Reply(Reply),
    Cancelled,
    NoReply,
}

impl Ruled {
    pub fn new(config: Config, ports: Ports) -> Self {
        Ruled {
            config,
            ports,
            held: None,
            bound_as: None,
            seen: BTreeMap::new(),
            record: Vec::new(),
        }
    }

    pub fn binding(&self) -> Option<&Binding> {
        self.held.as_ref()
    }

    pub fn kept_keys(&self) -> Vec<(Source, Key)> {
        self.seen.keys().copied().collect()
    }

    fn mint(&self) -> Option<RequestId> {
        let (at, draw) = (self.ports.clock.now(), self.ports.entropy.next_u128());
        let id = CorrelationId::mint(at, draw)?;
        Some(RequestId(u128::from_be_bytes(id.to_bytes())))
    }

    fn is_reply_to(reply: &Reply, id: RequestId, binding: BindingId) -> bool {
        reply.id() == Some(id) && reply.binding() == Some(binding)
    }

    fn await_reply(
        &mut self,
        link: &mut dyn Link,
        id: RequestId,
        binding: BindingId,
        deadline: Tick,
    ) -> Waited {
        loop {
            match link.wait(deadline) {
                Event::Deadline => return Waited::NoReply,
                Event::Cancel => return Waited::Cancelled,
                Event::Reply(reply) if Self::is_reply_to(&reply, id, binding) => {
                    return Waited::Reply(reply);
                }
                Event::Reply(reply) => self.record.push(Entry::Ignored(reply.id())),
            }
        }
    }

    fn forget(&mut self) {
        self.held = None;
        self.seen.clear();
    }
}
