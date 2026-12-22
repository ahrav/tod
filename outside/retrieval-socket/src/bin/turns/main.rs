mod cells;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use retrieval_port::frames::READ;
use retrieval_port::made::identity;
use retrieval_socket::bench::{Bench, rehome};
use retrieval_socket::remote::Hand;
use retrieval_socket::scene::{entry, query, told};
use tod_core::identity::Identity;
use tod_core::ports::record_store::RecordStore;
use tod_core::ports::retrieval::{SourceName, Staging};
use tod_core::records::TaskId;
use tod_core::verbs::ModelOutcome;
use tod_kernel::{EvidenceTurn, Gathered, Kernel, KernelError, Retriever};

use crate::cells::{Act, Cell, Lay, cells};

fn turned(turn: &Result<EvidenceTurn, KernelError>) -> String {
    match turn {
        Ok(EvidenceTurn::Model(ModelOutcome::Answered { stop, charge, .. })) => {
            format!("answered {stop:?} charge {}", charge.billionths())
        }
        Ok(EvidenceTurn::Model(ModelOutcome::Faulted { recovery, charge })) => {
            format!("faulted {recovery:?} charge {}", charge.billionths())
        }
        Ok(EvidenceTurn::Model(ModelOutcome::OverLimit)) => "over the limit".to_owned(),
        Ok(other) => format!("{other:?}").to_lowercase(),
        Err(error) => format!("error {error:?}"),
    }
}

fn people() -> [Identity; 2] {
    let workspace = 0x00a1_0000_0000_0000_0000_0000_0000_00a1;
    [0xc2_u128, 0xc3].map(|child| identity(workspace, Some(workspace - 0xa1 + child)))
}

fn ms(time: Duration) -> String {
    format!("{:.1}", time.as_micros() as f64 / 1000.0)
}

struct Hands {
    retriever: Arc<Retriever>,
    other: Arc<Kernel>,
    store: Arc<dyn RecordStore>,
    skew: Arc<AtomicU64>,
    dir: PathBuf,
    task: TaskId,
    step: u64,
}

impl Hands {
    fn of(bench: &Bench, dir: &Path) -> Self {
        Self {
            retriever: bench.retriever.clone(),
            other: bench.other.clone(),
            store: bench.store.clone(),
            skew: bench.skew.clone(),
            dir: dir.to_owned(),
            task: bench.places[0].task,
            step: 31_000,
        }
    }

    fn act(&self, act: Act) -> String {
        let people = people();
        match act {
            Act::Off => self.retriever.disable(),
            Act::Cancel => return format!("cancel {:?}", self.other.cancel_task(self.task)),
            Act::Take => {
                self.skew.fetch_add(self.step, Ordering::SeqCst);
                let claimed = self.other.claim(self.task);
                return format!("claim {:?}", claimed.map(|lease| lease.token.get()));
            }
            Act::Move => rehome(&*self.store, self.task, people[1].principal().scope()),
            Act::Deny => {
                let notes = SourceName::new("notes").expect("a source name");
                Hand::open(&self.dir).lay(&Staging::TakeSource(people[0], notes));
            }
        }
        String::new()
    }
}

fn arm(bench: &Bench, dir: &Path, cell: &Cell, said: &Arc<Mutex<String>>) {
    match &cell.lay {
        Lay::Plain | Lay::TurnAt(_) | Lay::Between(_) | Lay::Limit(_) => {}
        Lay::Model(outcome) => bench.model.next(outcome.clone()),
        Lay::Armed(kind, value) => {
            (0..cell.read).for_each(|_| bench.remote.arm(0, READ, 0));
            bench.remote.arm(*kind, READ, *value);
        }
        Lay::Hook(act) => {
            let (act, hands, said) = (*act, Hands::of(bench, dir), said.clone());
            bench.hook.ahead(cell.read, move || {
                *said.lock().unwrap_or_else(PoisonError::into_inner) = hands.act(act);
            });
        }
    }
}

fn play(program: &Path, dir: &Path, cell: &Cell, deadline: u64) -> String {
    let people = people();
    let bench = Bench::new(program, dir, &people, 1 << 50);
    for (key, text) in [("k1", "qzvkt one "), ("k2", "qzvkt two ")] {
        let laid = Staging::Record(entry(people[0], "notes", key, text));
        bench.remote.lay(&laid);
    }
    let asked = query("qzvkt", 8, deadline, &["notes"]);
    let warm = told(&bench.gather(1, &asked));
    let warmed = turned(&bench.turn(1, b"warm ", &[]));
    let said = Arc::new(Mutex::new(String::new()));
    arm(&bench, dir, cell, &said);
    let scopes = [
        people[0].workspace().scope(),
        people[0].principal().scope(),
        people[1].principal().scope(),
    ];
    let spent = |bench: &Bench| scopes.map(|scope| bench.spend(scope));
    let (reads, sent) = (bench.hook.reads(), bench.remote.log().len());
    let (requests, bills) = (bench.model.requests().len(), bench.model.billed().len());
    let before = spent(&bench);
    bench.blobs.taken();
    let arrived = Arc::new(Mutex::new(None));
    let seen = arrived.clone();
    bench.model.rule(Arc::new(move |_| {
        *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        None
    }));
    let mut hands = Hands::of(&bench, dir);
    if matches!(cell.lay, Lay::Between(Act::Take)) {
        let left = bench.places[0].lease.expires_at.as_millis() - (bench.clock)().as_millis();
        bench.skew.fetch_add(left - 100, Ordering::SeqCst);
        hands.step = 101;
    }
    let tally = bench.tally.tally();
    let began = Instant::now();
    let result = bench.gather(0, &asked);
    let gathered = began.elapsed();
    let walked = bench.tally.tally().since(tally);
    if let Lay::TurnAt(at) = cell.lay {
        std::thread::sleep(Duration::from_millis(at).saturating_sub(began.elapsed()));
    }
    if let Lay::Between(act) = cell.lay {
        *said.lock().unwrap_or_else(PoisonError::into_inner) = hands.act(act);
    }
    let items = match &result {
        Ok(Gathered::Whole { items, .. } | Gathered::Partial { items, .. }) => Some(items.clone()),
        Err(_) => None,
    };
    let mut entries = bench.blobs.taken();
    let at = began.elapsed();
    let limit = match cell.lay {
        Lay::Limit(limit) => limit,
        _ => u64::MAX,
    };
    let tally = bench.tally.tally();
    let turn = items.map(|items| bench.turn_within(0, b"own qzown ", &items, limit));
    let cost = bench.tally.tally().since(tally);
    let took = began.elapsed().saturating_sub(at);
    let arrived = *arrived.lock().unwrap_or_else(PoisonError::into_inner);
    let arrived = arrived.map_or_else(String::new, |at| ms(at.duration_since(began)));
    let puts = bench.blobs.taken();
    let wrote = puts.len();
    entries.extend(puts);
    let row = bench.task(0);
    let after = spent(&bench);
    let settled: Vec<String> = (0..3)
        .map(|place| format!("{}/{}", after[place].0 - before[place].0, after[place].1))
        .collect();
    let handed: Vec<String> = bench.model.requests()[requests..]
        .iter()
        .map(|request| String::from_utf8_lossy(&request.data).replace(['\n', '\t'], "|"))
        .collect();
    let billed: u64 = bench.model.billed()[bills..].iter().sum();
    let gaps: Vec<&String> = entries
        .iter()
        .filter(|entry| entry.starts_with("retrieval-gap"))
        .collect();
    let log = bench.remote.log();
    let received = log.iter().skip(sent).filter(|(tag, _)| *tag == READ);
    let moved = row.scope == people[1].principal().scope();
    let said = said.lock().unwrap_or_else(PoisonError::into_inner).clone();
    format!(
        "{}\t{}\t{}\t{}\t{}\t{arrived}\t{wrote}\t{}\t{:?}\t{billed}\t{}\t{}\t{}\t{moved}\t{}\t{}\t{:?}\t{said}\t{warm} / {warmed}\t{}\t{}",
        told(&result),
        ms(gathered),
        ms(at),
        turn.as_ref().map_or_else(|| "no turn".to_owned(), turned),
        ms(took),
        handed.len(),
        handed,
        settled.join(" "),
        row.exposed,
        row.read_private,
        bench.hook.reads() - reads,
        received.count(),
        gaps,
        walked.words(),
        cost.words(),
    )
}

fn main() {
    let mut args = std::env::args().skip(1);
    let base = PathBuf::from(args.next().expect("a directory for the plays"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, repeats, only) = (number(300), number(1), number(u64::MAX));
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    println!(
        "cell\tplay\tgather\tms\tturn starts at ms\tturn\tms\tmodel provider received at ms\tblob puts of the turn\tmodel requests\thanded\tbilled\tsettled/holds: root, own, sibling\texposed\tread_private\ttask row moved\tReads asked\tReads at the provider\tgap entries\thook\twarm-up\tstore calls of the gather\tstore calls of the turn\tdeadline {deadline}"
    );
    for (place, cell) in cells(deadline).into_iter().enumerate() {
        if only != u64::MAX && only != place as u64 {
            continue;
        }
        for repeat in 0..repeats {
            let dir = base.join(format!("c{place}r{repeat}"));
            std::fs::create_dir_all(&dir).expect("the play's directory");
            let (row, rows) = mpsc::channel();
            let (program, held, name) = (program.clone(), dir.clone(), cell.name.clone());
            let cell = cell.clone();
            std::thread::spawn(move || row.send(play(&program, &held, &cell, deadline)));
            let bound = Duration::from_millis(10 * deadline + 10_000);
            match rows.recv_timeout(bound) {
                Ok(row) => println!("{name}\t{repeat}\t{row}"),
                Err(_) => println!("{name}\t{repeat}\tno return in {} ms", bound.as_millis()),
            }
        }
    }
}
