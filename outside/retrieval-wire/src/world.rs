use crate::host::Host;
use crate::marks::{CANCEL, mark};
use crate::provider::Provider;
use crate::wire::{Reply, Request, Tick};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Reply(Reply),
    Cancel,
    Deadline,
}

pub trait Link {
    fn now(&self) -> Tick;

    fn send(&mut self, request: Request);

    /// `wait` returns the earliest reply or cancellation through `until`, inclusive. Cancellation wins ties.
    fn wait(&mut self, until: Tick) -> Event;

    fn switched_off(&mut self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Default)]
pub struct World {
    pub now: Tick,
    pub provider: Provider,
    pub cancel_at: Option<Tick>,
    pub sent: Vec<(Tick, Reply)>,
    pub host: Host,
    arrivals: Vec<(Tick, Reply)>,
}

impl World {
    pub fn new(provider: Provider) -> Self {
        let world = World {
            provider,
            ..World::default()
        };
        crate::host::enter(&world.host);
        world
    }
}

impl Link for World {
    fn now(&self) -> Tick {
        self.host.at(self.now);
        self.now
    }

    fn send(&mut self, request: Request) {
        self.host.at(self.now);
        let replies = self.provider.handle(self.now, &request);
        self.sent.extend(replies.iter().cloned());
        self.arrivals.extend(replies);
    }

    fn wait(&mut self, until: Tick) -> Event {
        let event = self.waited(until);
        self.host.at(self.now);
        event
    }

    fn switched_off(&mut self) -> bool {
        self.cancel_at.is_some_and(|at| at <= self.now)
    }
}

impl World {
    fn waited(&mut self, until: Tick) -> Event {
        let ticks = self.arrivals.iter().map(|(tick, _)| *tick);
        let next = ticks
            .enumerate()
            .min_by_key(|(index, tick)| (*tick, *index));
        let cancel = self.cancel_at.filter(|cancel| *cancel <= until);
        if let Some(cancel) = cancel
            && next.is_none_or(|(_, tick)| cancel <= tick)
        {
            self.cancel_at = None;
            mark(CANCEL);
            self.now = self.now.max(cancel);
            return Event::Cancel;
        }
        match next {
            Some((index, tick)) if tick <= until => {
                self.now = self.now.max(tick);
                Event::Reply(self.arrivals.remove(index).1)
            }
            _ => {
                self.now = self.now.max(until);
                Event::Deadline
            }
        }
    }
}
