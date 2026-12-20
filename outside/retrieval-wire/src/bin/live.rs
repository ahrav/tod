use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use retrieval_wire::cases::{ALL, ANA};
use retrieval_wire::gate::Met;
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::live::{Hands, Lay, hands, set};
use retrieval_wire::step::Verdict;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::{TaskState, Timestamp};
use tod_core::verbs::LEASE_TERM_MS;
use tod_kernel::KernelError;

const RENEW_AHEAD_MS: u64 = LEASE_TERM_MS / 3 * 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    Take,
    Cancel,
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    renews: bool,
    loss: Option<Loss>,
}

impl Cell {
    fn name(self) -> String {
        let renews = if self.renews {
            "one renewal"
        } else {
            "no renewal"
        };
        let loss = match self.loss {
            None => "no loss",
            Some(Loss::Take) => "a take",
            Some(Loss::Cancel) => "a cancel",
        };
        format!("{renews}\t{loss}")
    }
}

#[derive(Debug, Clone)]
struct Act {
    began: u64,
    ended: u64,
    error: Option<KernelError>,
    ran: bool,
}

#[derive(Debug)]
struct Call {
    began: u64,
    ended: u64,
    items: usize,
    stopped: bool,
    error: Option<KernelError>,
    checks: Vec<(u64, u64, bool)>,
    lefts: Vec<u64>,
    reads: Vec<u64>,
    renewal: Option<Act>,
    loss: Option<Act>,
    taken: bool,
    cancelled: bool,
    exposed: bool,
    read_private: bool,
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound.max(1)
    }
}

fn nanos(epoch: Instant) -> u64 {
    u64::try_from(epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

fn wait(epoch: Instant, go: &AtomicU64, offset: u64) {
    let mut start = go.load(Ordering::SeqCst);
    while start == 0 {
        std::hint::spin_loop();
        start = go.load(Ordering::SeqCst);
    }
    while nanos(epoch) < start + offset {
        std::hint::spin_loop();
    }
}

fn play(cell: Cell, lay: Lay, on: &Store, ports: &Ports, at: [u64; 3]) -> Call {
    let [lead, renew_at, loss_at] = at;
    let mut made = set(lay, on, ports);
    let Hands {
        holder,
        peer,
        lease,
        task,
        clock,
        store,
    } = hands(&made.gate);
    let epoch = Instant::now();
    let go = Arc::new(AtomicU64::new(0));
    let renewer = cell.renews.then(|| {
        let (go, clock, lease) = (Arc::clone(&go), clock.clone(), lease.clone());
        std::thread::spawn(move || {
            wait(epoch, &go, renew_at);
            clock.advance(LEASE_TERM_MS - RENEW_AHEAD_MS);
            let now = store.now().map_or(0, |now| now.as_millis());
            let due = now >= lease.expires_at.as_millis().saturating_sub(RENEW_AHEAD_MS);
            let began = nanos(epoch);
            let error = match due {
                true => holder.renew(&lease).err(),
                false => None,
            };
            Act {
                began,
                ended: nanos(epoch),
                error,
                ran: due,
            }
        })
    });
    let loser = cell.loss.map(|loss| {
        let go = Arc::clone(&go);
        std::thread::spawn(move || {
            wait(epoch, &go, loss_at);
            let began = nanos(epoch);
            let answer = match loss {
                Loss::Take => {
                    clock.advance(LEASE_TERM_MS + 1);
                    peer.claim(task).map(|_| ())
                }
                Loss::Cancel => peer.cancel_task(task),
            };
            Act {
                began,
                ended: nanos(epoch),
                error: answer.err(),
                ran: true,
            }
        })
    });
    let start = nanos(epoch) + 300_000;
    go.store(start, Ordering::SeqCst);
    while nanos(epoch) < start + lead {
        std::hint::spin_loop();
    }
    let began = nanos(epoch);
    let verdict = made
        .consumer
        .step(&mut made.world, ANA, &ALL, Some("s1"), &made.need);
    let ended = nanos(epoch);
    let renewal = renewer.map(|thread| thread.join().expect("the renewing thread ends"));
    let loss = loser.map(|thread| thread.join().expect("the second thread ends"));
    let since = |at: Instant| u64::try_from(at.duration_since(epoch).as_nanos()).unwrap_or(0);
    let (mut checks, mut lefts) = (Vec::new(), Vec::new());
    let mut reads = Vec::new();
    for stamp in made.gate.stamps() {
        match stamp.met {
            Met::Check(held) => checks.push((since(stamp.began), since(stamp.ended), held)),
            Met::Left => lefts.push(since(stamp.began)),
            Met::Read => reads.push(since(stamp.began)),
        }
    }
    let backed = made.gate.backed().expect("a gate over the kernel");
    let world = backed.world();
    let (row, _) = world.task_row(ANA);
    let (items, stopped) = match verdict {
        Verdict::Go(evidence) => (evidence.items.len(), false),
        Verdict::Stop(_) => (0, true),
        Verdict::Cancelled => (0, false),
    };
    Call {
        began,
        ended,
        items,
        stopped,
        error: made.consumer.by.records.error.clone(),
        checks,
        lefts,
        reads,
        renewal,
        loss,
        taken: row.lease_holder == Some(world.peer_worker()),
        cancelled: row.state == TaskState::Cancelled,
        exposed: row.exposed,
        read_private: row.read_private,
    }
}

#[derive(Default)]
struct Tally {
    calls: u64,
    renewals: u64,
    renewals_inside: u64,
    renewal_errors: BTreeMap<String, u64>,
    landed: u64,
    refused: BTreeMap<String, u64>,
    answered: u64,
    other: BTreeMap<String, u64>,
    in_flight: u64,
    behind_call: [u64; 2],
    behind_check: [u64; 2],
    meets_check: [u64; 2],
    ahead_of_check: [u64; 2],
    held_behind: u64,
    left_behind_failed: u64,
    left_unchecked: u64,
    fact_behind: [u64; 2],
    unlike: BTreeMap<String, u64>,
    lengths: Vec<u64>,
    traces: Vec<String>,
}

fn note(map: &mut BTreeMap<String, u64>, kind: String) {
    *map.entry(kind).or_default() += 1;
}

fn kinds(map: &BTreeMap<String, u64>) -> String {
    let each: Vec<String> = map.iter().map(|(kind, n)| format!("{kind} {n}")).collect();
    match each.is_empty() {
        true => "none".to_owned(),
        false => each.join(", "),
    }
}

fn trace(call: &Call) -> String {
    let rel = |at: u64| (i128::from(at) - i128::from(call.began)) / 1_000;
    let act = |act: &Option<Act>| match act {
        Some(act) => format!("{}..{} {:?}", rel(act.began), rel(act.ended), act.error),
        None => "none".to_owned(),
    };
    let checks: Vec<String> = call
        .checks
        .iter()
        .map(|(began, ended, held)| format!("{}..{}:{held}", rel(*began), rel(*ended)))
        .collect();
    let lefts: Vec<String> = call.lefts.iter().map(|at| rel(*at).to_string()).collect();
    format!(
        "the call 0..{} microseconds\tthe loss {}\tthe renewal {}\tchecks {}\trequests left at {}\titems {}\tstopped {}\terror {:?}\ttaken {}\tcancelled {}\texposed {}",
        rel(call.ended),
        act(&call.loss),
        act(&call.renewal),
        checks.join(" "),
        lefts.join(" "),
        call.items,
        call.stopped,
        call.error,
        call.taken,
        call.cancelled,
        call.exposed
    )
}

impl Tally {
    fn judge(&mut self, call: &Call, cell: Cell, whole: usize) {
        self.calls += 1;
        self.lengths.push(call.ended - call.began);
        if let Some(renewal) = call.renewal.as_ref().filter(|renewal| renewal.ran) {
            self.renewals += 1;
            let inside = (call.began..=call.ended).contains(&renewal.began);
            self.renewals_inside += u64::from(inside);
            if let Some(error) = &renewal.error {
                note(&mut self.renewal_errors, format!("{error:?}"));
            }
        }
        let mut faults = 0;
        let failed = call
            .checks
            .iter()
            .find(|check| !check.2)
            .map(|check| check.1);
        if let Some(at) = failed {
            faults += call.lefts.iter().filter(|left| **left > at).count() as u64;
            self.left_behind_failed += faults;
        }
        let mut earlier = 0;
        for left in &call.lefts {
            let checked =
                |check: &&(u64, u64, bool)| check.2 && check.0 >= earlier && check.1 <= *left;
            let unchecked = u64::from(!call.checks.iter().any(|check| checked(&check)));
            self.left_unchecked += unchecked;
            faults += unchecked;
            earlier = *left;
        }
        if let Some(error) = call.loss.as_ref().and_then(|loss| loss.error.as_ref()) {
            note(&mut self.refused, format!("{error:?}"));
        }
        let Some(loss) = call.loss.as_ref().filter(|loss| loss.error.is_none()) else {
            if call.error.is_some() || call.stopped || call.items != whole {
                let kind = format!("{:?} with {} items", call.error, call.items);
                note(&mut self.unlike, kind);
                faults += 1;
            }
            return self.keep(call, faults);
        };
        self.landed += 1;
        if call
            .reads
            .iter()
            .min()
            .is_some_and(|first| *first > loss.ended)
        {
            self.fact_behind[0] += 1;
            self.fact_behind[1] += u64::from(call.read_private);
        }
        let behind = |check: &&(u64, u64, bool)| check.2 && check.0 > loss.ended;
        let held = call.checks.iter().filter(behind).count() as u64;
        self.held_behind += held;
        faults += held;
        let expected = match cell.loss {
            Some(Loss::Take) => KernelError::LeaseLost,
            _ => KernelError::TaskCancelled,
        };
        match (&call.error, call.checks.last()) {
            (Some(error), _) if *error == expected => self.answered += 1,
            (Some(error), _) => {
                note(&mut self.other, format!("{error:?}"));
                faults += 1;
            }
            (None, last) => {
                let class = match last {
                    _ if loss.ended > call.ended => &mut self.behind_call,
                    Some(last) if loss.ended > last.1 => &mut self.behind_check,
                    Some(last) if loss.ended >= last.0 => &mut self.meets_check,
                    _ => {
                        faults += 1;
                        &mut self.ahead_of_check
                    }
                };
                class[0] += 1;
                class[1] += u64::from(call.items > 0);
                let flying = last.is_some_and(|last| loss.began < last.0);
                self.in_flight += u64::from(flying);
            }
        }
        self.keep(call, faults);
    }

    fn keep(&mut self, call: &Call, faults: u64) {
        let every = std::env::var_os("LIVE_TRACE").is_some();
        if every || (faults > 0 && self.traces.len() < 4) {
            self.traces.push(trace(call));
        }
    }
}

fn middle(values: &[u64]) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted.get(sorted.len() / 2).copied().unwrap_or(0)
}

fn pair(class: [u64; 2]) -> String {
    format!("{}\t{}", class[0], class[1])
}

fn verb(call: &Call) -> u64 {
    call.loss.as_ref().map_or(0, |loss| loss.ended - loss.began)
}

fn run(on: &Store, lay: Lay, calls: usize, seed: u64, ports: &Ports) {
    let mut rng = Rng(seed | 1);
    let cell = |renews: bool, loss: Option<Loss>| Cell { renews, loss };
    let first: Vec<Call> = (0..15)
        .map(|_| play(cell(false, None), lay, on, ports, [0; 3]))
        .collect();
    let whole = first[0].items;
    let lengths: Vec<u64> = first.iter().map(|call| call.ended - call.began).collect();
    let plain = middle(&lengths);
    let lengths: Vec<u64> = (0..15)
        .map(|_| play(cell(true, None), lay, on, ports, [0, rng.below(plain), 0]))
        .map(|call| call.ended - call.began)
        .collect();
    let long = middle(&lengths);
    let lead_of = |loss: Loss| {
        let verbs: Vec<u64> = (0..9)
            .map(|_| verb(&play(cell(false, Some(loss)), lay, on, ports, [0; 3])))
            .collect();
        middle(&verbs)
    };
    let leads = [lead_of(Loss::Take), lead_of(Loss::Cancel)];
    let stand = if lay.home { "at home" } else { "apart" };
    let fresh = if lay.fresh {
        "one more read"
    } else {
        "LeaseLost"
    };
    for loss in [None, Some(Loss::Take), Some(Loss::Cancel)] {
        for renews in [false, true] {
            let cell = cell(renews, loss);
            let span = if renews { long } else { plain };
            let lead = match loss {
                None => 0,
                Some(Loss::Take) => leads[0],
                Some(Loss::Cancel) => leads[1],
            };
            let mut tally = Tally::default();
            for _ in 0..calls {
                let at = [
                    lead,
                    lead + rng.below(plain),
                    rng.below(lead + span + span / 8),
                ];
                let call = play(cell, lay, on, ports, at);
                tally.judge(&call, cell, whole);
            }
            println!(
                "live\t{}\t{}\t{stand}\t{}\t{fresh}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                on.name(),
                lay.kept,
                lay.pause_micros,
                cell.name(),
                tally.calls,
                middle(&tally.lengths) / 1_000,
                lead / 1_000,
                tally.renewals,
                tally.renewals_inside,
                kinds(&tally.renewal_errors),
                tally.landed,
                kinds(&tally.refused),
                tally.answered,
                kinds(&tally.other),
                pair(tally.behind_call),
                pair(tally.behind_check),
                pair(tally.meets_check),
                pair(tally.ahead_of_check),
                tally.in_flight,
                tally.held_behind,
                tally.left_behind_failed,
                tally.left_unchecked,
                kinds(&tally.unlike),
                pair(tally.fact_behind),
            );
            for trace in &tally.traces {
                let (name, kept) = (on.name(), lay.kept);
                println!("trace\t{name}\t{kept}\t{stand}\t{}\t{trace}", cell.name());
            }
        }
    }
}

fn main() {
    let ports = Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    };
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("a directory for the stores"));
    let mut number = |or: u64| args.next().and_then(|text| text.parse().ok()).unwrap_or(or);
    let (calls, seed, pause_micros) = (number(50), number(1), number(0));
    let (only, fresh) = (args.next(), args.next());
    println!(
        "live\tstore\tkept claims\tthe claims stand\tthe provider answers after, microseconds\tbehind a refused fence the put answers\tthe holder\tthe second thread\tcalls\tthe call, microseconds: median\tthe second thread starts ahead of the call by, microseconds\trenewals made\trenewals begun inside the call\tthe renewals' errors\tlosses that landed\tlosses refused, by kind\tcalls ended with the kernel's answer for the loss\tcalls ended with another error, by kind\tno error, the loss returned behind the call's end\twith evidence\tno error, the loss returned behind the last check\twith evidence\tno error, the loss returned inside the last check\twith evidence\tno error, the loss returned ahead of the last check\twith evidence\tno error, the loss in flight at the last check\tchecks that answered held behind a returned loss\trequests behind a failed check\trequests with no check since the request before\tcalls with no landed loss unlike the whole call, by kind\tcalls whose every gate read began behind the returned loss\tof them the task row holds read_private at the end"
    );
    let stores = match only.as_deref() {
        Some("memory") => vec![Store::Memory],
        Some("sqlite") => vec![Store::Sqlite(root)],
        _ => vec![Store::Memory, Store::Sqlite(root)],
    };
    for on in &stores {
        for kept in [1, 8] {
            for home in [false, true] {
                let lay = Lay {
                    kept,
                    home,
                    down: false,
                    ruled: true,
                    fresh: fresh.as_deref() == Some("fresh"),
                    pause_micros,
                };
                run(on, lay, usize::try_from(calls).unwrap_or(50), seed, &ports);
            }
        }
    }
}
