use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};
use std::io::Write as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use retrieval_wire::apart::control::{Control, control_from};
use retrieval_wire::bytes::{
    ANSWER, CONTROL, REPLY, REQUEST, read_frame, reply_into, request_from, write_frame,
};
use retrieval_wire::provider::{Controls, Edit};
use retrieval_wire::seeded::apart::{digest, laid, laid_more, revoke_in, world_of};
use retrieval_wire::sides::Sides;
use retrieval_wire::wire::{BindReply, BindingId, Reply, Source, Tick};
use retrieval_wire::world::World;

type Due = (Instant, u64, u8, Vec<u8>);

struct Served {
    world: World,
    tick: u64,
    delays: VecDeque<Tick>,
    term: Option<Tick>,
    ends: BTreeMap<BindingId, Instant>,
    exit_at: Option<u64>,
    sent: u64,
    due: Sender<Due>,
}

fn write_when_due(mut stream: UnixStream, due: Receiver<Due>) {
    let mut waiting: BinaryHeap<Reverse<Due>> = BinaryHeap::new();
    loop {
        let now = Instant::now();
        while waiting.peek().is_some_and(|next| next.0.0 <= now) {
            let Some(Reverse((_, _, kind, body))) = waiting.pop() else {
                break;
            };
            if write_frame(&mut stream, kind, &body).is_err() {
                return;
            }
        }
        let next = waiting.peek().map(|next| next.0.0);
        let wait = next.map_or(Duration::from_secs(3600), |at| {
            at.saturating_duration_since(now)
        });
        match due.recv_timeout(wait) {
            Ok(frame) => waiting.push(Reverse(frame)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Served {
    fn queue(&mut self, at: Instant, kind: u8, body: Vec<u8>) {
        self.sent += 1;
        let _ = self.due.send((at, self.sent, kind, body));
    }

    fn ticks(&self, ticks: Tick) -> Duration {
        Duration::from_millis(ticks * self.tick)
    }

    fn on_request(&mut self, body: &[u8]) {
        let at = Instant::now();
        let Some(request) = request_from(body) else {
            return;
        };
        if let Some(left) = self.exit_at.as_mut() {
            if *left == 0 {
                std::process::exit(7);
            }
            *left -= 1;
        }
        let over = |(id, end): (&BindingId, &Instant)| (*end <= at).then_some(*id);
        let over: Vec<BindingId> = self.ends.iter().filter_map(over).collect();
        self.world.provider.ended.extend(over);
        let saved = self.world.provider.controls.delay;
        if let Some(delay) = self.delays.pop_front() {
            self.world.provider.controls.delay = delay;
        }
        let replies = self.world.provider.handle(0, &request);
        self.world.provider.controls.delay = saved;
        for (tick, mut reply) in replies {
            if let (Reply::Bind(BindReply::Bound(binding)), Some(term)) = (&mut reply, self.term) {
                let quarter = Duration::from_millis(self.tick / 4);
                let end = at + self.ticks(term).saturating_sub(quarter);
                self.ends.insert(binding.id, end);
                let left = end.saturating_duration_since(Instant::now());
                let stated = SystemTime::now() + left;
                let since = stated.duration_since(UNIX_EPOCH).unwrap_or_default();
                binding.ends = Some(since.as_millis() as u64);
            }
            self.queue(at + self.ticks(tick), REPLY, reply_into(&reply));
        }
    }

    fn on_control(&mut self, body: &[u8]) {
        let Some(control) = control_from(body) else {
            return;
        };
        match control {
            Control::Make {
                other_ids,
                lacks_for,
                third,
            } => {
                let sides = match other_ids {
                    true => Sides::only(10),
                    false => Sides::FIRST,
                };
                self.world = world_of(sides, lacks_for, third).0;
                self.delays.clear();
                self.ends.clear();
                self.term = None;
            }
            Control::Lay(seed) => self.term = laid(&mut self.world, seed).term,
            Control::LayMore(seed) => {
                laid_more(&mut self.world, seed);
            }
            Control::Clear => {
                self.world.provider.controls = Controls::default();
                self.delays.clear();
                self.term = None;
            }
            Control::Delays(delays) => self.delays = delays.into(),
            Control::Term(term) => self.term = term,
            Control::State => {}
            Control::ExitAt(requests) => self.exit_at = Some(requests),
            Control::Revoke(principal, source) => {
                revoke_in(&mut self.world.provider, principal, Source(source));
            }
            Control::DenyAt(at, source) => {
                let deny = Edit::Deny(Source(source));
                self.world.provider.controls.at_read.push((at, deny));
            }
        }
        let state = digest(&self.world.provider).to_be_bytes().to_vec();
        self.queue(Instant::now(), ANSWER, state);
    }
}

fn serve(stream: UnixStream, tick: u64) {
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    let (due, queued) = mpsc::channel();
    std::thread::spawn(move || write_when_due(writer, queued));
    let mut served = Served {
        world: world_of(Sides::FIRST, None, false).0,
        tick,
        delays: VecDeque::new(),
        term: None,
        ends: BTreeMap::new(),
        exit_at: None,
        sent: 0,
        due,
    };
    let mut stream = stream;
    while let Ok(Some((kind, body))) = read_frame(&mut stream) {
        match kind {
            REQUEST => served.on_request(&body),
            CONTROL => served.on_control(&body),
            _ => {}
        }
    }
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(path), Some(tick)) = (args.first(), args.get(1)) else {
        return Err(std::io::Error::other(
            "usage: served <socket path> <milliseconds a tick>",
        ));
    };
    let tick: u64 = tick.parse().map_err(std::io::Error::other)?;
    let listener = UnixListener::bind(path)?;
    println!("ready");
    std::io::stdout().flush()?;
    for stream in listener.incoming().flatten() {
        std::thread::spawn(move || serve(stream, tick));
    }
    Ok(())
}
