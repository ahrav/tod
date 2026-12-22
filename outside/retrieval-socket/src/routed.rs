//! `Routed` matches buffered replies to the sending thread by reply tag and request ID.

use std::collections::{BTreeMap, HashMap};
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, PoisonError, TryLockError, mpsc};
use std::thread::{Thread, ThreadId};
use std::time::{Duration, Instant};

use retrieval_port::adapter::Transport;
use retrieval_port::frames::REPLY;
use tod_core::records::Timestamp;

use crate::link::{Framed, Reading, SLICE, Sending, Waiting, whole, write_frame};

type Named = (u8, [u8; 16]);

const KEPT: usize = 64;
const POLL: Duration = Duration::from_micros(200);

#[derive(Default)]
struct State {
    reader: Option<UnixStream>,
    reading: bool,
    closed: bool,
    pending: Vec<u8>,
    frames: BTreeMap<Named, Vec<u8>>,
    awaited: HashMap<ThreadId, Named>,
    /// `epoch` identifies the connection whose reads and write deadlines apply to `State`.
    epoch: u64,
    live: Option<UnixStream>,
    parked: HashMap<Named, Thread>,
}

/// `limit` holds the nanoseconds from `base` to the limit of the write in flight, and 0 between writes.
/// `watched` publishes its planned wake deadline in `wakes`, using `u64::MAX` for an indefinite wait. An earlier
/// write deadline triggers a notification.
struct Watch {
    base: Instant,
    limit: AtomicU64,
    epoch: AtomicU64,
    wakes: AtomicU64,
    done: AtomicBool,
    idle: Mutex<()>,
    moved: Condvar,
}

impl Watch {
    fn since(&self, at: Instant) -> u64 {
        let nanos = at.saturating_duration_since(self.base).as_nanos();
        u64::try_from(nanos).unwrap_or(u64::MAX - 1).max(1)
    }
}

pub struct Routed {
    path: PathBuf,
    clock: Reading,
    pub sending: Sending,
    pub connecting: Sending,
    pub waiting: Waiting,
    opening: Mutex<Option<mpsc::Receiver<Option<UnixStream>>>>,
    writer: Mutex<Option<UnixStream>>,
    state: Arc<Mutex<State>>,
    moved: Arc<Condvar>,
    watch: Arc<Watch>,
    watching: Once,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn shut(state: &mut State) {
    state.closed = true;
    if let Some(live) = state.live.take() {
        let _ = live.shutdown(Shutdown::Both);
    }
    state.parked.values().for_each(Thread::unpark);
}

fn framed(state: &mut State) -> bool {
    loop {
        match whole(&mut state.pending) {
            Framed::Whole(frame) => {
                if state.frames.len() >= KEPT {
                    state.frames.pop_first();
                }
                if let Some(key) = named(&frame, 0) {
                    state.frames.insert(key, frame);
                }
            }
            Framed::Partial => return true,
            Framed::Oversized => return false,
        }
    }
}

fn pump(mut stream: UnixStream, state: &Mutex<State>, moved: &Condvar, epoch: u64) {
    let mut bytes = [0_u8; 4096];
    loop {
        let read = stream.read(&mut bytes);
        let mut state = locked(state);
        if state.epoch != epoch {
            return;
        }
        match read {
            Ok(count) if count > 0 => {
                state.pending.extend(&bytes[..count]);
                if !framed(&mut state) {
                    shut(&mut state);
                }
                let arrived = |(key, _): &(&Named, &Thread)| state.frames.contains_key(*key);
                let woken = state.parked.iter().filter(arrived);
                woken.for_each(|(_, thread)| thread.unpark());
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Ok(_) | Err(_) => shut(&mut state),
        }
        let closed = state.closed;
        drop(state);
        if closed {
            moved.notify_all();
            return;
        }
    }
}

fn watched(watch: &Watch, state: &Mutex<State>, moved: &Condvar) {
    let mut idle = locked(&watch.idle);
    while !watch.done.load(Ordering::SeqCst) {
        let (limit, now) = (
            watch.limit.load(Ordering::SeqCst),
            watch.since(Instant::now()),
        );
        if limit != 0 && limit <= now {
            let fired = watch
                .limit
                .compare_exchange(limit, 0, Ordering::SeqCst, Ordering::SeqCst);
            if fired.is_ok() {
                let mut state = locked(state);
                if state.epoch == watch.epoch.load(Ordering::SeqCst) {
                    shut(&mut state);
                }
                drop(state);
                moved.notify_all();
            }
            continue;
        }
        let wakes = if limit == 0 { u64::MAX } else { limit };
        watch.wakes.store(wakes, Ordering::SeqCst);
        if watch.limit.load(Ordering::SeqCst) != limit || watch.done.load(Ordering::SeqCst) {
            continue;
        }
        idle = if limit == 0 {
            watch
                .moved
                .wait(idle)
                .unwrap_or_else(PoisonError::into_inner)
        } else {
            let left = Duration::from_nanos(limit - now);
            let waited = watch.moved.wait_timeout(idle, left);
            waited.unwrap_or_else(PoisonError::into_inner).0
        };
    }
}

fn named(frame: &[u8], reply: u8) -> Option<Named> {
    Some((frame.first()? | reply, frame.get(1..17)?.try_into().ok()?))
}

fn polled<T>(length: Duration, mut act: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let began = Instant::now();
    loop {
        match act() {
            Err(error) if error.kind() == ErrorKind::WouldBlock && began.elapsed() < length => {
                std::thread::sleep(POLL);
            }
            other => return other,
        }
    }
}

fn sent(stream: &mut UnixStream, frame: &[u8], length: Duration) -> bool {
    let Ok(count) = u32::try_from(frame.len()) else {
        return false;
    };
    let mut bytes = count.to_be_bytes().to_vec();
    bytes.extend(frame);
    let (mut done, began) = (0, Instant::now());
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    while done < bytes.len() {
        match stream.write(&bytes[done..]) {
            Ok(0) => return false,
            Ok(count) => done += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock && began.elapsed() < length => {
                std::thread::sleep(POLL);
            }
            Err(_) => return false,
        }
    }
    true
}

impl Routed {
    pub fn new(path: PathBuf, clock: Reading) -> Self {
        Self {
            path,
            clock,
            sending: Sending::ByDeadline,
            connecting: Sending::ByDeadline,
            waiting: Waiting::BySocket,
            opening: Mutex::default(),
            writer: Mutex::default(),
            state: Arc::default(),
            moved: Arc::default(),
            watch: Arc::new(Watch {
                base: Instant::now(),
                limit: AtomicU64::new(0),
                epoch: AtomicU64::new(0),
                wakes: AtomicU64::new(u64::MAX),
                done: AtomicBool::new(false),
                idle: Mutex::default(),
                moved: Condvar::new(),
            }),
            watching: Once::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.state)
    }

    fn renewed(&self, state: &mut State, made: Option<UnixStream>) -> Option<UnixStream> {
        let pair = made.and_then(|stream| Some((stream.try_clone().ok()?, stream)));
        let (reader, sender) = pair.unzip();
        shut(state);
        let epoch = state.epoch + 1;
        self.watch.epoch.store(epoch, Ordering::SeqCst);
        *state = State {
            awaited: std::mem::take(&mut state.awaited),
            parked: std::mem::take(&mut state.parked),
            epoch,
            ..State::default()
        };
        match reader {
            Some(reader) if self.waiting == Waiting::ByThread => {
                state.live = reader.try_clone().ok();
                let (shared, moved) = (self.state.clone(), self.moved.clone());
                std::thread::spawn(move || pump(reader, &shared, &moved, epoch));
            }
            reader => state.reader = reader,
        }
        sender
    }

    fn armed(&self, limit: Instant) {
        self.watching.call_once(|| {
            let (watch, state) = (self.watch.clone(), self.state.clone());
            let moved = self.moved.clone();
            std::thread::spawn(move || watched(&watch, &state, &moved));
        });
        let limit = self.watch.since(limit);
        self.watch.limit.store(limit, Ordering::SeqCst);
        if self.watch.wakes.load(Ordering::SeqCst) > limit {
            let _idle = locked(&self.watch.idle);
            self.watch.moved.notify_one();
        }
    }

    fn remaining(&self, until: Timestamp) -> Option<Duration> {
        let left = until.as_millis().checked_sub((self.clock)().as_millis())?;
        Some(Duration::from_millis(left.saturating_add(1)))
    }

    fn writer_by(&self, until: Timestamp) -> Option<MutexGuard<'_, Option<UnixStream>>> {
        loop {
            match self.writer.try_lock() {
                Ok(writer) => return Some(writer),
                Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => {}
            }
            self.remaining(until)?;
            std::thread::sleep(POLL);
        }
    }

    /// Under `Sending::ByDeadline` one helper thread at a time calls `connect`, and `connected` waits for it until
    /// `until`. On expiry, `connected` keeps the result receiver in `opening` for the next `Sending::ByDeadline` call.
    fn connected(&self, until: Timestamp) -> Option<UnixStream> {
        if self.connecting == Sending::Unbounded {
            return UnixStream::connect(&self.path).ok();
        }
        let mut opening = self.opening.lock().unwrap_or_else(PoisonError::into_inner);
        let made = opening.take().unwrap_or_else(|| {
            let (made, taken) = mpsc::channel();
            let path = self.path.clone();
            std::thread::spawn(move || made.send(UnixStream::connect(path).ok()));
            taken
        });
        while let Some(left) = self.remaining(until) {
            match made.recv_timeout(left) {
                Ok(stream) => return stream,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
        *opening = Some(made);
        None
    }

    fn written(&self, frame: &[u8], until: Timestamp) -> bool {
        let Some(mut writer) = self.writer_by(until) else {
            return false;
        };
        if let Some(key) = named(frame, REPLY) {
            self.state()
                .awaited
                .insert(std::thread::current().id(), key);
        }
        for _ in 0..2 {
            if self.remaining(until).is_none() {
                return false;
            }
            let closed = self.state().closed;
            if closed || writer.is_none() {
                let made = self.connected(until);
                *writer = self.renewed(&mut self.state(), made);
            }
            let Some(left) = self.remaining(until) else {
                return false;
            };
            let Some(stream) = writer.as_mut() else {
                return false;
            };
            let wrote = match self.waiting {
                Waiting::BySocket => {
                    let timed = stream.set_write_timeout(Some(left)).is_ok();
                    timed && write_frame(stream, frame).is_ok()
                }
                Waiting::ByPoll => sent(stream, frame, left),
                Waiting::ByThread => {
                    self.armed(Instant::now() + left);
                    let wrote = write_frame(stream, frame).is_ok();
                    self.watch.limit.store(0, Ordering::SeqCst);
                    wrote
                }
            };
            if wrote {
                return true;
            }
            *writer = None;
            shut(&mut self.state());
            self.moved.notify_all();
        }
        false
    }

    fn left(&self, until: Timestamp) -> Option<Duration> {
        let left = until.as_millis().checked_sub((self.clock)().as_millis())?;
        Some(Duration::from_millis(left.saturating_add(1)).min(SLICE))
    }

    fn read(&self, mut stream: UnixStream, slice: Duration) -> MutexGuard<'_, State> {
        let mut bytes = [0_u8; 4096];
        let read = match self.waiting {
            Waiting::BySocket => stream
                .set_read_timeout(Some(slice))
                .and_then(|()| stream.read(&mut bytes)),
            Waiting::ByPoll | Waiting::ByThread => stream
                .set_nonblocking(true)
                .and_then(|()| polled(slice, || stream.read(&mut bytes))),
        };
        let mut state = self.state();
        state.reading = false;
        let waited = |kind| matches!(kind, ErrorKind::WouldBlock | ErrorKind::TimedOut);
        match read {
            Ok(count) if count > 0 => {
                state.pending.extend(&bytes[..count]);
                if framed(&mut state) {
                    state.reader = Some(stream);
                } else {
                    state.closed = true;
                }
            }
            Err(error) if waited(error.kind()) || error.kind() == ErrorKind::Interrupted => {
                state.reader = Some(stream);
            }
            Ok(_) | Err(_) => state.closed = true,
        }
        self.moved.notify_all();
        state
    }
}

impl Drop for Routed {
    fn drop(&mut self) {
        self.watch.done.store(true, Ordering::SeqCst);
        drop(locked(&self.watch.idle));
        self.watch.moved.notify_all();
        shut(&mut self.state());
    }
}

impl Transport for Routed {
    fn send(&self, frame: Vec<u8>) -> bool {
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self.state();
        if let Some(key) = named(&frame, REPLY) {
            state.awaited.insert(std::thread::current().id(), key);
        }
        for _ in 0..2 {
            if state.closed || writer.is_none() {
                let made = UnixStream::connect(&self.path).ok();
                *writer = self.renewed(&mut state, made);
            }
            let Some(stream) = writer.as_mut() else {
                return false;
            };
            if write_frame(stream, &frame).is_ok() {
                return true;
            }
            shut(&mut state);
        }
        false
    }

    fn send_by(&self, frame: Vec<u8>, until: Timestamp) -> bool {
        match self.sending {
            Sending::ByDeadline => self.written(&frame, until),
            Sending::Unbounded => self.send(frame),
        }
    }

    fn receive(&self, until: Timestamp) -> Option<Vec<u8>> {
        let mut state = self.state();
        let key = *state.awaited.get(&std::thread::current().id())?;
        loop {
            if let Some(frame) = state.frames.remove(&key) {
                state.parked.remove(&key);
                return Some(frame);
            }
            let Some(slice) = self.left(until) else {
                state.parked.remove(&key);
                if !state.pending.is_empty() {
                    shut(&mut state);
                }
                self.moved.notify_all();
                return None;
            };
            if state.closed {
                state.parked.remove(&key);
                return None;
            }
            match state.reader.take() {
                Some(stream) => {
                    state.reading = true;
                    drop(state);
                    state = self.read(stream, slice);
                }
                None if self.waiting == Waiting::ByThread => {
                    state.parked.insert(key, std::thread::current());
                    drop(state);
                    std::thread::park_timeout(slice);
                    state = self.state();
                }
                None if state.reading => {
                    let waited = self.moved.wait_timeout(state, slice);
                    state = waited.unwrap_or_else(PoisonError::into_inner).0;
                }
                None => return None,
            }
        }
    }
}
