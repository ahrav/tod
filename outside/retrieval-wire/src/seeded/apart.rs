use std::collections::VecDeque;

use super::{Rng, judged, lay};
use crate::consumer::Config;
use crate::provider::{Edit, Provider, Stray};
use crate::sides::Sides;
use crate::wire::{Request, Source, Tick};
use crate::world::{Event, Link, World};

pub const STEPS: u64 = 6;
pub const WAIT: Tick = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Laid {
    pub cancel: Option<Tick>,
    pub term: Option<Tick>,
}

/// `laid` consumes `world.cancel_at`. When present, `Laid::cancel` measures ticks from `world.now` to the cancellation.
pub fn laid(world: &mut World, seed: u64) -> Laid {
    let mut rng = Rng::new(seed);
    lay::upset(&mut rng, world);
    judged::more(&mut rng, world);
    let controls = &mut world.provider.controls;
    if rng.one_in(8) {
        controls.after_find.push(Edit::End);
    }
    if rng.one_in(12) {
        controls.ends_next = 1;
    }
    let behind_a_stray = controls.stray == Stray::Instead && controls.echo;
    let ahead = u64::from(controls.stray == Stray::Ahead || behind_a_stray);
    if (WAIT - 1 - ahead..WAIT).contains(&controls.delay) {
        controls.delay = WAIT;
    }
    let term = match rng.below(16) {
        0 => Some(1),
        1 => Some(2),
        2 => Some(3),
        3 => Some(4),
        4 => Some(7),
        5 => Some(40),
        _ => None,
    };
    let cancel = world.cancel_at.take().map(|at| at - world.now);
    Laid { cancel, term }
}

/// When `laid_more` returns `Some(ticks)`, `ticks` gives the offset from now for switching off when the denied Read returns or one tick later.
pub fn laid_more(world: &mut World, seed: u64) -> Option<Tick> {
    let mut rng = Rng::new(seed ^ 0x5bd1_e995_0000_0001);
    let controls = &mut world.provider.controls;
    let mut off = None;
    if rng.one_in(5) {
        let at = 1 + rng.below(3);
        let source = rng.pick(&[crate::cases::NOTES, crate::cases::MAIL]);
        let returns = (2 + at) * (1 + controls.delay);
        let behind_deadline = WAIT * crate::each::records::CALL + 1;
        off = rng.one_in(2).then(|| returns + rng.below(2));
        off = off.filter(|ticks| *ticks != behind_deadline);
        let deny = match off {
            Some(_) => Edit::DenyRead,
            None => Edit::Deny(source),
        };
        controls.at_read.push((at as u32, deny));
    }
    if rng.one_in(8) {
        controls.rewrites = rng.pick(&[1, 2, 9]);
        controls.rewrites_again = u32::from(rng.one_in(3));
    }
    off
}

pub fn world_of(sides: Sides, lacks_for: Option<&'static str>, third: bool) -> (World, Config) {
    super::pair::made(sides, lacks_for, third)
}

pub fn digest(provider: &Provider) -> u64 {
    let state = (
        &provider.docs,
        &provider.hidden,
        &provider.at_find,
        &provider.grants,
    );
    let mix = |hash: u64, byte: u8| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    format!("{state:?}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, mix)
}

pub trait Stage: Link {
    fn lay(&mut self, seed: u64);

    fn lay_more(&mut self, seed: u64);

    fn delays(&mut self, delays: &[Tick]);

    fn cancel_in(&mut self, ticks: Tick);

    fn clear(&mut self);

    fn revoke(&mut self, principal: &'static str, source: Source);

    fn ticks(&self, ticks: Tick) -> Tick;

    fn provider(&self) -> &Provider;
}

pub struct Made {
    pub world: World,
    delays: VecDeque<Tick>,
}

impl Made {
    pub fn new(world: World) -> Self {
        Made {
            world,
            delays: VecDeque::new(),
        }
    }
}

impl Link for Made {
    fn now(&self) -> Tick {
        self.world.now()
    }

    fn send(&mut self, request: Request) {
        let saved = self.world.provider.controls.delay;
        if let Some(delay) = self.delays.pop_front() {
            self.world.provider.controls.delay = delay;
        }
        self.world.send(request);
        self.world.provider.controls.delay = saved;
    }

    fn wait(&mut self, until: Tick) -> Event {
        self.world.wait(until)
    }

    fn switched_off(&mut self) -> bool {
        self.world.switched_off()
    }
}

impl Stage for Made {
    fn lay(&mut self, seed: u64) {
        let laid = laid(&mut self.world, seed);
        self.world.provider.term = laid.term;
        self.world.cancel_at = laid.cancel.map(|after| self.world.now + after);
    }

    fn lay_more(&mut self, seed: u64) {
        let off = laid_more(&mut self.world, seed);
        self.world.cancel_at = off
            .map(|after| self.world.now + after)
            .or(self.world.cancel_at);
    }

    fn delays(&mut self, delays: &[Tick]) {
        self.delays = delays.iter().copied().collect();
    }

    fn cancel_in(&mut self, ticks: Tick) {
        self.world.cancel_at = Some(self.world.now + ticks);
    }

    fn clear(&mut self) {
        self.world.provider.controls = crate::provider::Controls::default();
        self.world.provider.term = None;
        self.world.cancel_at = None;
        self.delays.clear();
    }

    fn revoke(&mut self, principal: &'static str, source: Source) {
        revoke_in(&mut self.world.provider, principal, source);
    }

    fn ticks(&self, ticks: Tick) -> Tick {
        ticks
    }

    fn provider(&self) -> &Provider {
        &self.world.provider
    }
}

pub mod extra;
mod paired;
pub mod tie;
mod walk;

pub use paired::{Round, Twin, walk_two};
pub use walk::{Form, Out, Played, walk};

pub fn revoke_in(provider: &mut Provider, principal: &'static str, source: Source) {
    if let Some(granted) = provider.grants.get_mut(principal) {
        granted.remove(&source);
    }
}

/// `under_earlier` tells whether a Find sent after `sent` names a binding other than the one made after `made`.
pub fn under_earlier(provider: &Provider, sent: usize, made: usize) -> bool {
    let own = (provider.bindings() > made).then_some(provider.bindings() as u64);
    let other = |request: &Request| match request {
        Request::Find(find) => Some(find.binding.0) != own,
        _ => false,
    };
    provider.log[sent..].iter().any(other)
}
