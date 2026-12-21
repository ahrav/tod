//! `inside` lays a taking of the lease inside one verb of the holder. The holder's process stops at one place of
//! the verb until a seeking worker's claim stands on the task row, waits half a second and returns to the verb.
//! Each call of a model, destination, compute or sandbox adapter prints the token state of the task row at its
//! start.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use retrieval_wire::cases::ANA;
use retrieval_wire::gate::counted::Counted;
use retrieval_wire::gate::kernel::{at, tracker};
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::Ports;
use retrieval_wire::live::{Hands, hands, set};
use retrieval_wire::taps::{DELIVER, MODEL_CALL, SUBMIT, Tap, Tapped};
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::records::{Cost, EffectKind, Key as RowKey, RunId, ScopeId, TaskId, WorkerId};
use tod_core::verbs::{EffectRequest, ModelOutcome, ToolRequest};
use tod_kernel::{Kernel, KernelError};

use super::crew::{SET_UP, Seat, begin, field, number, policy, roomy, seat, trace, wall_micros};
use super::{LAY, second_lease};

pub const KINDS: [&str; 3] = ["model", "effect", "tool"];
pub const PLACES: [&str; 3] = ["read", "send", "reply"];
/// The calls that the places `send` and `reply` stall at: one for each verb.
const LEAVES: [&str; 3] = [MODEL_CALL, DELIVER, SUBMIT];
const NONE: u64 = u64::MAX;
const READ: u64 = 0;
const SEND: u64 = 1;
const REPLY: u64 = 2;

struct Watch {
    observer: Arc<dyn RecordStore>,
    task: TaskId,
    epoch: u64,
    own: AtomicU64,
    bound: u64,
    place: AtomicU64,
    open: Mutex<Option<(u64, &'static str)>>,
}

impl Watch {
    fn millis(&self) -> u64 {
        wall_micros().saturating_sub(self.epoch) / 1_000
    }

    fn token(&self) -> u64 {
        let row = self.observer.get(&RowKey::Task(self.task));
        match row.ok().flatten().map(|row| row.into_record()) {
            Some(Record::Task(task)) => task.fencing_token.get(),
            _ => 0,
        }
    }

    fn holder(&self) -> &'static str {
        if self.token() == self.own.load(Ordering::SeqCst) {
            "own"
        } else {
            "taken"
        }
    }

    /// `stall` returns half a second after the task row first reads another token than the holder's, or at
    /// `bound` milliseconds.
    fn stall(&self, place: &str) {
        let began = self.millis();
        let due = Instant::now() + Duration::from_millis(self.bound);
        while Instant::now() < due && self.holder() == "own" {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(500));
        println!(
            "stall\t{place}\t{began}\t{}\t{}",
            self.millis(),
            self.holder()
        );
    }

    fn armed(&self, port: &str, place: u64) -> bool {
        let order = Ordering::SeqCst;
        LEAVES.contains(&port)
            && self
                .place
                .compare_exchange(place, NONE, order, order)
                .is_ok()
    }
}

impl Tap for Watch {
    fn ahead(&self, port: &'static str) {
        if self.armed(port, SEND) {
            self.stall("send");
        }
        let open = (self.millis(), self.holder());
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = Some(open);
    }

    fn behind(&self, port: &'static str, answer: &str) {
        if self.armed(port, REPLY) {
            self.stall("reply");
        }
        let open = self
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (began, state) = open.unwrap_or((0, "unread"));
        println!(
            "port\t{port}\t{began}\t{}\t{state}\t{answer}",
            self.millis()
        );
    }
}

/// `rows` reads the task row's token, version, state and two facts, the scope's settled spend and holds, and
/// the store's trace entries, operations, waits and notes.
fn rows(observer: &Arc<dyn RecordStore>, task: TaskId, scope: ScopeId) -> String {
    let read = |key: RowKey| observer.get(&key).ok().flatten();
    let held = read(RowKey::Task(task)).map(|row| (row.version(), row.into_record()));
    let held = match held {
        Some((version, Record::Task(task))) => format!(
            "token {}, version {version}, {:?}, exposed {}, read_private {}",
            task.fencing_token.get(),
            task.state,
            task.exposed,
            task.read_private
        ),
        _ => "no task row".to_owned(),
    };
    let spend = match read(RowKey::Spend(scope)).map(|row| row.into_record()) {
        Some(Record::Spend(spend)) => format!(
            "settled {}, holds {}",
            spend.settled.billionths(),
            spend.holds.len()
        ),
        _ => "no spend row".to_owned(),
    };
    let all = |kind: RecordKind| observer.scan(kind).unwrap_or_default();
    let states = |kind: RecordKind| -> Vec<String> {
        let state = |row: &Record| match row {
            Record::Operation(operation) if operation.receipt.is_some() => {
                format!("{:?} with a receipt", operation.state)
            }
            Record::Operation(operation) => format!("{:?}", operation.state),
            Record::Wait(wait) => format!("{:?}", wait.state),
            _ => String::new(),
        };
        all(kind).iter().map(|row| state(row.record())).collect()
    };
    format!(
        "{held}\t{spend}\t{}\t{}\t{}\t{}",
        all(RecordKind::TraceEntry).len(),
        states(RecordKind::Operation).join(" "),
        states(RecordKind::Wait).join(" "),
        all(RecordKind::Note).len()
    )
}

fn outcome(answer: Result<ModelOutcome, KernelError>) -> String {
    match answer {
        Ok(ModelOutcome::Answered { charge, .. }) => {
            format!("Answered, charged {}", charge.billionths())
        }
        Ok(ModelOutcome::Faulted { charge, .. }) => {
            format!("Faulted, charged {}", charge.billionths())
        }
        Ok(ModelOutcome::OverLimit) => "OverLimit".to_owned(),
        Err(error) => format!("{error:?}"),
    }
}

fn named<T>(answer: Result<T, KernelError>) -> String {
    match answer {
        Ok(_) => "Ok".to_owned(),
        Err(error) => format!("{error:?}"),
    }
}

/// The holder's child: `kind` indexes `KINDS`, `place` indexes `PLACES`, and `bound` is the longest stall in
/// milliseconds.
pub fn acts(dir: &Path, [epoch, kind, place, bound, ..]: [u64; 7], ports: &Ports) {
    let (made, stop) = seat(dir, epoch, ports);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let counted = Arc::new(Counted::over(backed.world().shelf.open(), Arc::default()));
    let (task, scope, observer, mut wired) = {
        let world = backed.world();
        let store: Arc<dyn RecordStore> = counted.clone();
        let wired = world.shelf.ports_over(store);
        (
            world.tasks[ANA],
            world.scopes[ANA],
            world.shelf.open(),
            wired,
        )
    };
    let watch = Arc::new(Watch {
        observer: Arc::clone(&observer),
        task,
        epoch,
        own: AtomicU64::new(0),
        bound,
        place: AtomicU64::new(NONE),
        open: Mutex::new(None),
    });
    let tap = || -> Arc<dyn Tap> { watch.clone() };
    wired.entropy = Arc::new(InMemoryEntropy::new(41));
    wired.model_access = Arc::new(Tapped(Arc::clone(&wired.model_access), tap()));
    wired.destination = Arc::new(Tapped(Arc::clone(&wired.destination), tap()));
    wired.compute = Arc::new(Tapped(Arc::clone(&wired.compute), tap()));
    wired.sandbox = Arc::new(Tapped(Arc::clone(&wired.sandbox), tap()));
    let worker = WorkerId::mint(at(), 0x900).expect("the start lies inside the id range");
    let kernel = Kernel::new(wired, worker);
    begin(&stop);
    let lease = loop {
        match kernel.claim(task) {
            Ok(lease) => break lease,
            Err(error) => {
                println!("claim\t{}\t{error:?}", watch.millis());
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };
    watch.own.store(lease.token.get(), Ordering::SeqCst);
    let claimed = watch.millis();
    let verb = KINDS[kind as usize % KINDS.len()];
    let run = RunId::mint(at(), 0x901).expect("the start lies inside the id range");
    let effect = EffectKind::new("comment").expect("an effect kind inside its bound");
    let effect = EffectRequest::new(effect, tracker(), b"a report".to_vec());
    let prepared = match verb {
        "model" => kernel.begin_run(&lease, run, &[]).map(|_| None),
        "effect" => kernel.request_effect(&lease, effect).map(Some),
        _ => Ok(None),
    };
    if let Err(error) = &prepared {
        println!("prepare\t{error:?}");
    }
    println!("claimed\t{claimed}\t{}", lease.token.get());
    if place == READ {
        let (watch, mut first) = (Arc::clone(&watch), true);
        let hook = move || {
            if std::mem::take(&mut first) {
                watch.stall("read");
            }
        };
        counted.hooks().after_get = Some((RowKey::Task(task), Box::new(hook)));
    } else {
        watch.place.store(place, Ordering::SeqCst);
    }
    let began = watch.millis();
    let answer = match (verb, prepared) {
        ("model", Ok(_)) => {
            let limit = Cost::from_billionths(u64::MAX);
            let ask = b"Answer in one line.\n";
            outcome(kernel.model_call(&lease, run, &policy(), ask, limit))
        }
        ("effect", Ok(Some(id))) => match kernel.dispatch(&lease, id) {
            Ok(state) => format!("{state:?}"),
            Err(error) => format!("{error:?}"),
        },
        ("tool", Ok(_)) => named(kernel.run_tool(&lease, ToolRequest::new(vec![COMMAND_V1, 7]))),
        _ => "not prepared".to_owned(),
    };
    let (ended, state) = (watch.millis(), watch.holder());
    println!("verb\t{answer}\t{began}\t{ended}\t{state}");
    println!("rows\t{}", rows(&observer, task, scope));
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("last\t{}", rows(&observer, task, scope));
    println!("done");
}

pub struct Lay {
    pub writers: usize,
    pub kind: u64,
    pub place: u64,
    pub seconds: u64,
}

pub const HEAD: &str = "inside\twriting processes beside the holder\tthe verb\tthe place of the stall\tthe holder claimed at, milliseconds\tthe verb began\tthe stall began\tthe stall ended\tthe seeking worker claimed at\tthe verb ended\tthe verb's answer\tport calls that started while the task row held another token\tevery port call: the port, its start, its end, the task row's token state at its start, its answer\tbehind the verb: the task row\tthe spend row\ttrace entries\toperations\twaits\tnotes\tat the play's end: the task row\tthe spend row\ttrace entries\toperations\twaits\tnotes";

fn after(line: Option<&String>, skip: usize) -> String {
    let cells = line.map(|line| line.split('\t').skip(skip).collect::<Vec<_>>());
    cells.map_or(String::new(), |cells| cells.join("\t"))
}

fn first(lines: &[String], word: &str) -> Option<String> {
    let found = lines.iter().find(|line| line.starts_with(word));
    found.cloned()
}

pub fn inside(root: &Path, lay: &Lay, ports: &Ports) -> String {
    let dir = root.join(format!("inside-{}-{}", std::process::id(), wall_micros()));
    {
        let made = set(LAY, &Store::Kept(dir.clone()), ports);
        let Hands { peer, .. } = hands(&made.gate);
        let (second, _) = second_lease(&made);
        peer.cancel_task(second.task)
            .expect("the second task is cancelled");
        roomy(&made);
    }
    let epoch = wall_micros();
    let numbers = [epoch, lay.kind, lay.place, lay.seconds * 1_000, 0, 0, 0];
    let mut holder = Seat::spawn("inside", &dir, numbers);
    let mut writers: Vec<Seat> = (0..lay.writers)
        .map(|place| Seat::spawn("writer", &dir, [epoch, 0, 10 + place as u64, 0, 0, 0, 0]))
        .collect();
    let mut seeker = Seat::spawn("worker", &dir, [epoch, 100_000, 2, 0, 0, 0, 0]);
    holder.tell("go");
    let claimed = holder.until("claimed", SET_UP);
    for seat in &mut writers {
        seat.tell("go");
    }
    seeker.tell("go");
    let verb = holder.until("verb", Duration::from_secs(lay.seconds + 30));
    std::thread::sleep(Duration::from_secs(3));
    let (_, mut kept) = holder.end();
    kept.extend(claimed.iter().cloned());
    kept.extend(verb.iter().cloned());
    trace("holder", &kept);
    let (_, sought) = seeker.end();
    trace("seeker", &sought);
    for seat in writers {
        let _ = seat.end();
    }
    let wall = first(&sought, "wall").map_or(0, |line| number(&line, 1));
    let taken = first(&sought, "claimed").map_or("never".to_owned(), |line| {
        (wall + number(&line, 1)).to_string()
    });
    let stall = first(&kept, "stall").unwrap_or_default();
    let calls: Vec<&String> = kept
        .iter()
        .filter(|line| line.starts_with("port"))
        .collect();
    let stale = calls
        .iter()
        .filter(|line| field(line, 4) == "taken")
        .count();
    let calls: Vec<String> = calls
        .iter()
        .map(|line| line.split('\t').skip(1).collect::<Vec<_>>().join(" | "))
        .collect();
    let verb = verb.unwrap_or_default();
    format!(
        "inside\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{taken}\t{}\t{}\t{stale}\t{}\t{}\t{}",
        lay.writers,
        KINDS[lay.kind as usize % KINDS.len()],
        PLACES[lay.place as usize % PLACES.len()],
        claimed.map_or(0, |line| number(&line, 1)),
        number(&verb, 2),
        number(&stall, 2),
        number(&stall, 3),
        number(&verb, 3),
        field(&verb, 1),
        calls.join("; "),
        after(first(&kept, "rows").as_ref(), 1),
        after(first(&kept, "last").as_ref(), 1),
    )
}
