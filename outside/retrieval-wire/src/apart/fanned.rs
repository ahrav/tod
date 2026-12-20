use std::collections::VecDeque;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tod_core::ports::clock::Clock;

use super::Heard;
use super::control::{Control, control_into};
use super::served::Served;
use crate::bytes::{
    ANSWER, CONTROL, REPLY, REQUEST, read_frame, reply_from, request_into, write_frame,
};
use crate::provider::{Controls, Provider};
use crate::seeded::apart::{Laid, laid};
use crate::wire::{Reply, Request, Tick};
use crate::world::{Event, Link, World};

struct Line {
    stream: UnixStream,
    mirror: World,
}

/// `Trunk` is one connection to the provider's process that several branches send on.
pub struct Trunk {
    line: Mutex<Line>,
    answers: Mutex<Receiver<u64>>,
    clock: Arc<dyn Clock>,
    epoch: u64,
    pub tick: u64,
}

/// Every `Branch` of one trunk receives every reply that arrives on the trunk.
pub struct Branch {
    trunk: Arc<Trunk>,
    events: Receiver<Heard>,
    feed: Sender<Heard>,
    held: VecDeque<(Tick, Reply)>,
    armed: u64,
}

fn listen(
    mut stream: UnixStream,
    clock: Arc<dyn Clock>,
    epoch: u64,
    feeds: Vec<Sender<Heard>>,
    answers: Sender<u64>,
) {
    while let Ok(Some((kind, body))) = read_frame(&mut stream) {
        let stamp = clock.now().as_millis().saturating_sub(epoch);
        let word = || Some(u64::from_be_bytes(body.get(..8)?.try_into().ok()?));
        match kind {
            REPLY => {
                if let Some(reply) = reply_from(&body) {
                    for feed in &feeds {
                        let _ = feed.send(Heard::Reply(stamp, reply.clone()));
                    }
                }
            }
            ANSWER => {
                if let Some(word) = word() {
                    let _ = answers.send(word);
                }
            }
            _ => {}
        }
    }
}

impl Trunk {
    pub fn open(
        served: &Served,
        clock: Arc<dyn Clock>,
        mirror: World,
    ) -> io::Result<(Arc<Trunk>, Branch, Branch)> {
        let stream = UnixStream::connect(served.path())?;
        let reader = stream.try_clone()?;
        let epoch = clock.now().as_millis();
        let (first_feed, first_events) = mpsc::channel();
        let (second_feed, second_events) = mpsc::channel();
        let (answered, answers) = mpsc::channel();
        let feeds = vec![first_feed.clone(), second_feed.clone()];
        let read_clock = clock.clone();
        std::thread::spawn(move || listen(reader, read_clock, epoch, feeds, answered));
        let trunk = Arc::new(Trunk {
            line: Mutex::new(Line { stream, mirror }),
            answers: Mutex::new(answers),
            clock,
            epoch,
            tick: served.tick,
        });
        let branch = |feed, events| Branch {
            trunk: trunk.clone(),
            events,
            feed,
            held: VecDeque::new(),
            armed: 0,
        };
        let (first, second) = (
            branch(first_feed, first_events),
            branch(second_feed, second_events),
        );
        Ok((trunk, first, second))
    }

    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn control(&self, control: &Control) -> Option<u64> {
        write_frame(&mut self.line().stream, CONTROL, &control_into(control)).ok()?;
        let answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        answers.recv_timeout(Duration::from_secs(5)).ok()
    }
}

impl Trunk {
    pub fn lay(&self, seed: u64) -> Laid {
        self.control(&Control::Lay(seed));
        laid(&mut self.line().mirror, seed)
    }

    pub fn clear(&self) {
        self.control(&Control::Clear);
        self.line().mirror.provider.controls = Controls::default();
    }

    pub fn read<T>(&self, read: impl FnOnce(&Provider) -> T) -> T {
        read(&self.line().mirror.provider)
    }

    pub fn close(&self) {
        let _ = self.line().stream.shutdown(Shutdown::Both);
    }
}

impl Branch {
    pub fn cancel_in(&mut self, ticks: Tick) {
        self.armed += 1;
        let armed = self.armed;
        let tick = self.trunk.tick;
        let after = Duration::from_millis((ticks * tick).saturating_sub(tick / 4));
        let feed = self.feed.clone();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            let _ = feed.send(Heard::Cancel(armed));
        });
    }

    pub fn disarm(&mut self) {
        self.armed += 1;
    }
}

impl Link for Branch {
    fn now(&self) -> Tick {
        let read = self.trunk.clock.now().as_millis();
        read.saturating_sub(self.trunk.epoch)
    }

    fn send(&mut self, request: Request) {
        let mut line = self.trunk.line();
        line.mirror.provider.handle(0, &request);
        let _ = write_frame(&mut line.stream, REQUEST, &request_into(&request));
    }

    fn wait(&mut self, until: Tick) -> Event {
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
                Ok(Heard::Cancel(_) | Heard::Closed) | Err(_) => {}
            }
        }
    }
}
