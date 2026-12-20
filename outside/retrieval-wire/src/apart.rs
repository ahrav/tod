use std::collections::VecDeque;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use tod_core::ports::clock::Clock;

use crate::bytes::{
    ANSWER, CONTROL, REPLY, REQUEST, read_frame, reply_from, request_into, write_frame,
};
use crate::provider::{Controls, Provider};
use crate::seeded::apart::{Stage, laid, laid_more, revoke_in};
use crate::wire::{Reply, Request, Source, Tick};
use crate::world::{Event, Link, World};

pub mod control;
pub mod fanned;
pub mod loose;
pub mod scenes;
pub mod served;

use control::{Control, control_into};

enum Heard {
    Reply(Tick, Reply),
    Cancel(u64),
    Closed,
}

/// `Wired` timestamps incoming replies in milliseconds since connection using `clock`.
pub struct Wired {
    stream: UnixStream,
    clock: Arc<dyn Clock>,
    epoch: u64,
    tick: u64,
    events: Receiver<Heard>,
    feed: Sender<Heard>,
    answers: Receiver<u64>,
    held: VecDeque<(Tick, Reply)>,
    armed: u64,
    off: Arc<AtomicU64>,
    pub mirror: World,
    pub trace: Vec<(Tick, String)>,
    pub unsent: u64,
    pub closed: bool,
}

fn listen(
    mut stream: UnixStream,
    clock: Arc<dyn Clock>,
    epoch: u64,
    feed: Sender<Heard>,
    answers: Sender<u64>,
) {
    while let Ok(Some((kind, body))) = read_frame(&mut stream) {
        let stamp = clock.now().as_millis().saturating_sub(epoch);
        let word = || Some(u64::from_be_bytes(body.get(..8)?.try_into().ok()?));
        let passed = match kind {
            REPLY => {
                reply_from(&body).is_none_or(|reply| feed.send(Heard::Reply(stamp, reply)).is_ok())
            }
            ANSWER => word().is_none_or(|word| answers.send(word).is_ok()),
            _ => true,
        };
        if !passed {
            return;
        }
    }
    let _ = feed.send(Heard::Closed);
}

impl Wired {
    pub fn connect(
        path: &Path,
        tick: u64,
        clock: Arc<dyn Clock>,
        mirror: World,
    ) -> io::Result<Self> {
        let stream = UnixStream::connect(path)?;
        let reader = stream.try_clone()?;
        let epoch = clock.now().as_millis();
        let (feed, events) = mpsc::channel();
        let (answered, answers) = mpsc::channel();
        let (heard, read_clock) = (feed.clone(), clock.clone());
        std::thread::spawn(move || listen(reader, read_clock, epoch, heard, answered));
        Ok(Wired {
            stream,
            clock,
            epoch,
            tick,
            events,
            feed,
            answers,
            held: VecDeque::new(),
            armed: 0,
            off: Arc::new(AtomicU64::new(0)),
            mirror,
            trace: Vec::new(),
            unsent: 0,
            closed: false,
        })
    }

    pub fn control(&mut self, control: &Control) -> Option<u64> {
        write_frame(&mut self.stream, CONTROL, &control_into(control)).ok()?;
        self.answers.recv_timeout(Duration::from_secs(5)).ok()
    }
}

impl Drop for Wired {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

impl Link for Wired {
    fn now(&self) -> Tick {
        self.clock.now().as_millis().saturating_sub(self.epoch)
    }

    fn send(&mut self, request: Request) {
        self.trace.push((self.now(), format!("sent {request:?}")));
        self.mirror.provider.handle(0, &request);
        if write_frame(&mut self.stream, REQUEST, &request_into(&request)).is_err() {
            self.unsent += 1;
        }
    }

    fn wait(&mut self, until: Tick) -> Event {
        let event = self.waited(until);
        self.trace.push((self.now(), format!("{event:?}")));
        event
    }

    fn switched_off(&mut self) -> bool {
        self.armed > 0 && self.off.load(Ordering::SeqCst) == self.armed
    }
}

impl Wired {
    fn waited(&mut self, until: Tick) -> Event {
        loop {
            let in_time = |(stamp, _): &(Tick, Reply)| *stamp <= until;
            if let Some(at) = self.held.iter().position(in_time)
                && let Some((_, reply)) = self.held.remove(at)
            {
                return Event::Reply(reply);
            }
            let now = self.now();
            if now > until {
                return Event::Deadline;
            }
            let left = Duration::from_millis(until - now + 1);
            match self.events.recv_timeout(left) {
                Ok(Heard::Reply(stamp, reply)) => self.held.push_back((stamp, reply)),
                Ok(Heard::Cancel(armed)) if armed == self.armed => return Event::Cancel,
                Ok(Heard::Closed) => self.closed = true,
                Ok(Heard::Cancel(_)) | Err(_) => {}
            }
        }
    }
}

impl Stage for Wired {
    fn lay(&mut self, seed: u64) {
        self.control(&Control::Lay(seed));
        let laid = laid(&mut self.mirror, seed);
        if let Some(after) = laid.cancel {
            self.cancel_in(after);
        }
    }

    fn lay_more(&mut self, seed: u64) {
        self.control(&Control::LayMore(seed));
        if let Some(after) = laid_more(&mut self.mirror, seed) {
            self.cancel_in(after);
        }
    }

    fn delays(&mut self, delays: &[Tick]) {
        self.control(&Control::Delays(delays.to_vec()));
    }

    fn cancel_in(&mut self, ticks: Tick) {
        self.armed += 1;
        let armed = self.armed;
        let after = Duration::from_millis((ticks * self.tick).saturating_sub(self.tick / 4));
        let feed = self.feed.clone();
        let off = self.off.clone();
        if after.is_zero() {
            off.store(armed, Ordering::SeqCst);
        }
        std::thread::spawn(move || {
            std::thread::sleep(after);
            off.store(armed, Ordering::SeqCst);
            let _ = feed.send(Heard::Cancel(armed));
        });
    }

    fn clear(&mut self) {
        self.armed += 1;
        self.control(&Control::Clear);
        self.mirror.provider.controls = Controls::default();
    }

    fn revoke(&mut self, principal: &'static str, source: Source) {
        self.control(&Control::Revoke(principal, source.0));
        revoke_in(&mut self.mirror.provider, principal, source);
    }

    fn ticks(&self, ticks: Tick) -> Tick {
        ticks * self.tick
    }

    fn provider(&self) -> &Provider {
        &self.mirror.provider
    }
}
