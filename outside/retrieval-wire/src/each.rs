use tod_core::records::CorrelationId;

use crate::consumer::{Config, Entry};
use crate::host::Ports;
use crate::wire::{Binding, BindingId, Reply, RequestId, Tick};
use crate::world::{Event, Link};

mod bind;
pub mod companion;
mod find;
mod lacks;
mod reads;
pub mod records;
mod step;

/// `Each` binds per step and limits its binding and its hits to that step.
pub struct Each {
    config: Config,
    ports: Ports,
    held: Option<Binding>,
    ids_on_bind: bool,
    one_at_a_time: bool,
    pub by: companion::By,
    pub record: Vec<Entry>,
}

enum Waited {
    Reply(Reply),
    Cancelled,
    NoReply,
}

impl Each {
    pub fn new(config: Config, ports: Ports) -> Self {
        Each {
            config,
            ports,
            held: None,
            ids_on_bind: false,
            one_at_a_time: false,
            by: companion::By::default(),
            record: Vec::new(),
        }
    }

    pub fn binding(&self) -> Option<&Binding> {
        self.held.as_ref()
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
}

impl Each {
    pub fn with_ids_on_bind(config: Config, ports: Ports) -> Self {
        Each {
            ids_on_bind: true,
            ..Each::new(config, ports)
        }
    }
}

impl Each {
    pub fn one_read_at_a_time(mut self) -> Self {
        self.one_at_a_time = true;
        self
    }
}
