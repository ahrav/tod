use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::TaskState;
use tod_intake_spool::IntakeSpool;

use crate::fixture::{goal_arrival, goal_key};
use crate::{
    Cut, PEER_LOG, SPOOL, STORES, Shape, differences, draw, fed, goals, lines_of, new_run, number,
    operator, report, role, run_host, scratch, source, standing_peers,
};

pub const GAP_MS: &str = "TOD_WHOLE_FEED_GAP_MS";
pub const DRAWN: &str = "TOD_WHOLE_FEED_DRAWN";
pub const TIMES: &str = "TOD_WHOLE_TIMES";
pub const SETTLED_MS: &str = "TOD_WHOLE_SETTLED_MS";
pub const PAGE: &str = "TOD_WHOLE_PAGE";
pub const TURNS: &str = "TOD_WHOLE_TURNS";
pub const THINK_MS: &str = "TOD_WHOLE_THINK_MS";
const KILLS: &str = "TOD_WHOLE_FEED_KILLS";
const KILL_MIN_MS: &str = "TOD_WHOLE_FEED_KILL_MIN_MS";
const KILL_MAX_MS: &str = "TOD_WHOLE_FEED_KILL_MAX_MS";
const STATUS_MS: &str = "TOD_WHOLE_FEED_STATUS_MS";
const STAND: &str = "TOD_WHOLE_FEED_STAND";
const FEED_LOG: &str = "feed.err";
const STATUS_LOG: &str = "status.log";

pub fn unix_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

pub fn timed() -> bool {
    std::env::var(TIMES).is_ok_and(|set| !set.is_empty())
}

pub fn settled_gap() -> Option<Duration> {
    number(SETTLED_MS).map(|millis| Duration::from_millis(millis as u64))
}

const REPEATS: &str = "TOD_WHOLE_REPEATS";
const REPEAT_OF: &str = "TOD_WHOLE_REPEAT_OF";
const REPEAT_FROM: &str = "TOD_WHOLE_REPEAT_FROM";
const REPEAT_TO_LAST: &str = "TOD_WHOLE_REPEAT_TO_LAST";

/// `repeats` schedules `TOD_WHOLE_REPEATS` append attempts at `TOD_WHOLE_FEED_GAP_MS` intervals from the loop's
/// start, and an overdue attempt proceeds immediately.
pub fn repeats(root: &Path) {
    let spool = IntakeSpool::open(&root.join(SPOOL)).expect("the feeder's spool handle opens");
    let gap = Duration::from_millis(number(GAP_MS).unwrap_or(50) as u64);
    let of = number(REPEAT_OF).unwrap_or(1).max(1);
    let from = number(REPEAT_FROM).unwrap_or(1).max(1);
    let to = if std::env::var_os(REPEAT_TO_LAST).is_some() {
        crate::sources().pop().expect("a source")
    } else {
        source()
    };
    let started = Instant::now();
    let mut refused = 0;
    let count = number(REPEATS).unwrap_or(0);
    for nth in 0..count {
        if let Some(left) = (gap * nth as u32).checked_sub(started.elapsed()) {
            std::thread::sleep(left);
        }
        if spool.append(&to, &goal_arrival(from + nth % of)).is_err() {
            refused += 1;
        }
    }
    eprintln!(
        "repeat: appended={} refused={refused} span_ms={} gap_ms={} of={of}",
        count - refused,
        started.elapsed().as_millis(),
        gap.as_millis()
    );
}

pub fn paced(root: &Path, gap_ms: usize) {
    let open = || IntakeSpool::open(&root.join(SPOOL)).expect("the feeder's spool handle opens");
    let mut spool = open();
    let drawn = std::env::var_os(DRAWN).is_some();
    let mut state = number("TOD_SEED").unwrap_or(0) as u64 ^ 0x5eed;
    let started = Instant::now();
    let mut due = Duration::ZERO;
    for goal in goals() - fed() + 1..=goals() {
        if let Some(left) = due.checked_sub(started.elapsed()) {
            std::thread::sleep(left);
        }
        let late = started.elapsed().saturating_sub(due);
        let began = Instant::now();
        while let Err(error) = spool.append(&source(), &goal_arrival(goal)) {
            eprintln!("feed: goal {goal}: {:?} {}", error.kind(), error.detail());
            std::thread::sleep(Duration::from_millis(5));
            spool = open();
        }
        eprintln!(
            "feed: goal {goal} late_ms={} took_us={} at_ms={}",
            late.as_millis(),
            began.elapsed().as_micros(),
            unix_ms()
        );
        let gap = if drawn {
            let unit = ((draw(&mut state) >> 11) as f64 + 1.0) / (1_u64 << 53) as f64;
            -unit.ln() * gap_ms as f64
        } else {
            gap_ms as f64
        };
        due += Duration::from_secs_f64(gap / 1_000.0);
    }
}

fn field(line: &str, name: &str) -> Option<u64> {
    word(line, name).and_then(|text| text.parse().ok())
}

fn word<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split(' ').find_map(|word| word.strip_prefix(name))
}

struct Peer {
    pid: String,
    start: Option<u64>,
    task: Option<String>,
    end: Option<u64>,
    last: (String, Option<u64>),
}

fn spread(name: &str, values: &mut [u64]) -> String {
    if values.is_empty() {
        return format!("~ {name} n=0");
    }
    values.sort_unstable();
    let n = values.len();
    let at = |share: f64| values[((share * n as f64).ceil() as usize).clamp(1, n) - 1];
    let mean = values.iter().sum::<u64>() / n as u64;
    format!(
        "~ {name} n={n} min={} p50={} p90={} p99={} max={} mean={mean}",
        values[0],
        at(0.5),
        at(0.9),
        at(0.99),
        values[n - 1]
    )
}

fn peers_of(root: &Path) -> Vec<Peer> {
    let mut peers: Vec<Peer> = Vec::new();
    let mut live: BTreeMap<String, usize> = BTreeMap::new();
    for line in lines_of(&root.join(PEER_LOG)) {
        let Some((pid, rest)) = line.split_once(' ') else {
            continue;
        };
        let at = field(rest, "at_ms=");
        if rest.starts_with("start") {
            live.insert(pid.to_owned(), peers.len());
            peers.push(Peer {
                pid: pid.to_owned(),
                start: at,
                task: None,
                end: None,
                last: (String::new(), at),
            });
            continue;
        }
        let Some(peer) = live.get(pid).and_then(|&nth| peers.get_mut(nth)) else {
            continue;
        };
        let said = rest.split(" at_ms=").next().unwrap_or_default();
        peer.last = (said.to_owned(), at);
        if rest.starts_with("wake ") {
            peer.task = word(rest, "task=").map(str::to_owned);
        } else if rest.starts_with("end finished") {
            peer.end = at;
        }
    }
    peers
}

pub fn times(root: &Path) -> Vec<String> {
    let mut appended = BTreeMap::new();
    let (mut lates, mut tooks) = (Vec::new(), Vec::new());
    for line in lines_of(&root.join(FEED_LOG)) {
        let Some(rest) = line.strip_prefix("feed: goal ") else {
            continue;
        };
        let goal = rest.split(' ').next().and_then(|text| text.parse::<usize>().ok());
        if let (Some(goal), Some(at)) = (goal, field(rest, "at_ms=")) {
            appended.insert(goal, at);
            lates.extend(field(rest, "late_ms="));
            tooks.extend(field(rest, "took_us="));
        }
    }
    let peers = peers_of(root);
    let mut runs: BTreeMap<&str, (u64, Option<u64>, usize)> = BTreeMap::new();
    for peer in &peers {
        let (Some(task), Some(start)) = (peer.task.as_deref(), peer.start) else {
            continue;
        };
        let entry = runs.entry(task).or_insert((start, None, 0));
        entry.0 = entry.0.min(start);
        entry.1 = entry.1.max(peer.end);
        entry.2 += 1;
    }
    let opened = match stores::open(&root.join(STORES)) {
        Ok(opened) => opened,
        Err(error) => return vec![format!("stores refused={error:?}")],
    };
    let keys: Vec<_> = (1..=goals()).map(goal_key).collect();
    let mut stored: BTreeMap<usize, (u64, Option<String>)> = BTreeMap::new();
    for row in opened.records.scan(RecordKind::Event).unwrap_or_default() {
        if let Record::Event(event) = row.record()
            && let Some(nth) = keys.iter().position(|key| key == event.delivery_id.key())
        {
            let task = event.task.map(|task| task.to_string());
            stored.insert(nth + 1, (event.created_at.as_millis(), task));
        }
    }
    let (mut total, mut spool, mut pending, mut run) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut starts, mut ends, mut wakes) = (Vec::new(), Vec::new(), 0);
    let mut each = Vec::new();
    for goal in 1..=goals() {
        let Some((taken, task)) = stored.get(&goal) else {
            continue;
        };
        let Some(&(start, end, count)) = task.as_deref().and_then(|task| runs.get(task)) else {
            continue;
        };
        let at = appended.get(&goal).copied();
        wakes += count;
        starts.push(start);
        pending.push(start.saturating_sub(*taken));
        spool.extend(at.map(|at| taken.saturating_sub(at)));
        if let Some(end) = end {
            ends.push(end);
            run.push(end.saturating_sub(start));
            total.extend(at.map(|at| end.saturating_sub(at)));
        }
        each.push(format!(
            "~ goal {goal} appended={at:?} taken={taken} start={start} end={end:?} runs={count}"
        ));
    }
    let first = appended.values().min().or(starts.iter().min()).copied().unwrap_or(0);
    let fed_last = appended.values().max().copied().unwrap_or(first);
    let last = ends.iter().max().copied().unwrap_or(first);
    let first_start = starts.iter().min().copied().unwrap_or(first);
    let per_second = |count: usize, millis: u64| count as f64 * 1_000.0 / millis.max(1) as f64;
    let mut lines = vec![
        format!(
            "~ feed appended={} span_ms={} rate_per_s={:.3}",
            appended.len(),
            fed_last - first,
            per_second(appended.len().saturating_sub(1), fed_last - first)
        ),
        spread("feed_late_ms", &mut lates),
        spread("append_us", &mut tooks),
        format!(
            "~ ends n={} from_first_append_ms={} rate_per_s={:.3} from_first_start_ms={} rate_per_s={:.3}",
            ends.len(),
            last.saturating_sub(first),
            per_second(ends.len(), last.saturating_sub(first)),
            last.saturating_sub(first_start),
            per_second(ends.len(), last.saturating_sub(first_start))
        ),
        spread("goal_ms", &mut total),
        spread("spool_ms", &mut spool),
        spread("pending_ms", &mut pending),
        spread("run_ms", &mut run),
        format!("~ peers started={} with_a_task={wakes}", peers.len()),
    ];
    let span = last.saturating_sub(first).max(1);
    let tenths = (1..=10).map(|tenth| {
        let cut = first + span * tenth / 10;
        let fed = appended.values().filter(|at| **at <= cut).count();
        let done = ends.iter().filter(|end| **end <= cut).count();
        format!("{fed}/{done}")
    });
    let tenths: Vec<String> = tenths.collect();
    lines.push(format!("~ fed/done by tenth of {span} ms: {}", tenths.join(" ")));
    let mut others = 0;
    for row in opened.records.scan(RecordKind::Note).unwrap_or_default() {
        if let Record::Note(note) = row.record() {
            let body = opened.blobs.get(note.compartment, &note.body).ok().flatten();
            let text = body.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let text: String = text.unwrap_or_default().chars().take(120).collect();
            if !text.starts_with("tod alert") {
                others += 1;
                continue;
            }
            let at = note.created_at.as_millis() as i128 - i128::from(first);
            lines.push(format!("~ note at {at} ms: {text:?}"));
        }
    }
    lines.push(format!("~ notes of another kind={others}"));
    let all = std::env::var(TIMES).is_ok_and(|set| set == "all" || set == "runs");
    for row in opened.records.scan(RecordKind::Task).unwrap_or_default() {
        if let Record::Task(task) = row.record()
            && (all || task.state != TaskState::Done)
        {
            lines.push(format!(
                "~ task {} state={:?} grants={} token={}",
                task.id,
                task.state,
                task.grants_since_step,
                task.fencing_token.get()
            ));
        }
    }
    if all {
        let since = |at: Option<u64>| at.map_or(-1, |at| at as i128 - i128::from(first));
        for peer in &peers {
            lines.push(format!(
                "~ run pid={} task={} start={} last={} {:?}",
                peer.pid,
                peer.task.as_deref().unwrap_or("-"),
                since(peer.start),
                since(peer.last.1),
                peer.last.0
            ));
        }
    }
    if std::env::var(TIMES).is_ok_and(|set| set == "all") {
        lines.extend(each);
    }
    lines
}

fn brief(line: &str) -> String {
    let flat = line.replace("\\n", " ").replace('"', " ");
    let pick = |name: &str| word(&flat, name).unwrap_or("-").to_owned();
    let code = flat.split("status ").nth(1).and_then(|rest| rest.split(' ').next());
    let kinds = flat.split(' ').filter_map(|word| word.strip_prefix("kind="));
    let recorded = flat.split(' ').filter_map(|word| word.strip_prefix("recorded="));
    let alerts: Vec<String> = kinds.zip(recorded).map(|(kind, recorded)| format!("{kind}:{recorded}")).collect();
    format!(
        "code={} state={} pending={} oldest_ms={} check_age_ms={} alerts=[{}]",
        code.unwrap_or("-"),
        pick("state="),
        pick("pending="),
        pick("oldest_pending_age_ms="),
        pick("last_good_check_age_ms="),
        alerts.join(",")
    )
}

fn standing(root: &Path) -> Vec<String> {
    let Ok(opened) = stores::open(&root.join(STORES)) else {
        return Vec::new();
    };
    let rows = opened.records.scan(RecordKind::Task).unwrap_or_default();
    let live = rows.iter().filter_map(|row| match row.record() {
        Record::Task(task) if !matches!(task.state, TaskState::Done | TaskState::Cancelled) => {
            Some(task.id.to_string())
        }
        _ => None,
    });
    live.collect()
}

pub fn fed_root_settles() {
    let run = new_run();
    let shape = Shape::of_env();
    let root = scratch(&run, "fed", shape);
    let kills = number(KILLS).unwrap_or(0);
    let least = number(KILL_MIN_MS).unwrap_or(1_000) as u64;
    let most = (number(KILL_MAX_MS).unwrap_or(8_000) as u64).max(least);
    let mut state = number("TOD_SEED").unwrap_or(0) as u64;
    let every = number(STATUS_MS).map(|millis| Duration::from_millis(millis as u64));
    let began = Instant::now();
    let over = AtomicBool::new(false);
    let (ends, samples, mut acts) = std::thread::scope(|scope| {
        let feeder = (fed() > 0).then(|| {
            let root = &root;
            scope.spawn(move || {
                let err = File::create(root.join(FEED_LOG)).expect("the feeder's log");
                role(root, "feed", shape).stderr(err).status()
            })
        });
        let reader = every.map(|every| {
            let (root, over) = (&root, &over);
            scope.spawn(move || {
                let sample = || {
                    let line = brief(&operator(root, "status", None));
                    format!("{:>7} ms {line}", began.elapsed().as_millis())
                };
                let mut samples = Vec::new();
                while !over.load(Ordering::SeqCst) {
                    samples.push(sample());
                    let until = Instant::now() + every;
                    while Instant::now() < until && !over.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                samples.push(sample());
                samples
            })
        });
        let operated = {
            let (root, over) = (&root, &over);
            scope.spawn(move || crate::agent::operate(root, shape, began, over))
        };
        let mut ends = Vec::new();
        for nth in 0..kills {
            let lives = least + draw(&mut state) % (most - least + 1);
            let cut = Cut::After(Duration::from_millis(lives));
            let none = &mut (None, Vec::new());
            ends.push(run_host(&root, shape, &cut, &format!("fed-{nth}"), none));
        }
        let none = &mut (None, Vec::new());
        ends.push(run_host(&root, shape, &Cut::None, "fed-last", none));
        let mut stood = Vec::new();
        if std::env::var_os(STAND).is_some() {
            let at = |what: &str, line: &str| {
                format!("stand {what} at_ms={} {line}", began.elapsed().as_millis())
            };
            stood.push(at("status", &operator(&root, "status", None)));
            for task in standing(&root) {
                let line = operator(&root, "cancel", Some(&task));
                stood.push(at(&format!("cancel-standing task={task}"), &line));
            }
            let none = &mut (None, Vec::new());
            ends.push(run_host(&root, shape, &Cut::None, "fed-after", none));
            stood.push(at("status", &operator(&root, "status", None)));
        }
        over.store(true, Ordering::SeqCst);
        if let Some(feeder) = feeder {
            let fed = feeder.join().expect("the feeder's thread");
            assert!(fed.is_ok_and(|status| status.success()), "the feeder ends");
        }
        let samples = reader.map(|reader| reader.join().expect("the reader's thread"));
        let mut acts = operated.join().expect("the operator's thread");
        acts.extend(stood);
        (ends, samples.unwrap_or_default(), acts)
    });
    std::fs::write(root.join(STATUS_LOG), samples.join("\n")).expect("the status log is written");
    std::fs::write(root.join(crate::agent::OPS_LOG), acts.join("\n")).expect("the operator's log");
    let lines = report(&root, shape);
    let named: std::collections::BTreeSet<String> = acts
        .iter()
        .filter(|act| act.contains(" cancel-") && act.contains("status Some(0)"))
        .filter_map(|act| word(act, "task=").map(str::to_owned))
        .collect();
    let mut differing = if named.is_empty() {
        differences(&lines, &shape.settled())
    } else {
        let tasks = lines.iter().find(|line| line.starts_with("tasks "));
        let count = |name: &str| tasks.and_then(|line| field(line, name)).unwrap_or(u64::MAX);
        let (total, done, cancelled) = (count("total="), count("done="), count("cancelled="));
        let whole = total == shape.goals as u64
            && done.checked_add(cancelled) == Some(total)
            && cancelled == named.len() as u64;
        let kept = |line: &&String| {
            (line.starts_with("tasks ") && !whole)
                || (line.starts_with("oracle ") && !line.ends_with("end=[]"))
                || (line.starts_with("spool ") && line.as_str() != "spool drained=true unread=Ok(0)")
                || (line.starts_with("cursor ") && line.as_str() != "cursor failure=false")
        };
        lines.iter().filter(kept).cloned().collect()
    };
    let last = ends.last().expect("a last host");
    if last.code != Some(0) {
        differing.insert(0, format!("the last host's status {:?}", last.code));
    }
    let orphans = standing_peers(&root, Duration::from_secs(5));
    let killed = ends.iter().filter(|end| end.signal.is_some()).count();
    println!(
        "fed root {root:?} of {shape:?}: {} hosts, {killed} killed, {} ms in all, orphans {orphans}",
        ends.len(),
        began.elapsed().as_millis()
    );
    for end in &ends {
        let took = end.took.as_millis();
        println!("  host code={:?} signal={:?} took_ms={took}", end.code, end.signal);
    }
    for line in lines.iter().chain(&times(&root)) {
        println!("  {line}");
    }
    acts.sort_by_key(|act| field(act, "at_ms="));
    for act in &acts {
        println!("  {act}");
    }
    println!("  cancels accepted={}", named.len());
    let mut shown = String::new();
    for (nth, sample) in samples.iter().enumerate() {
        let state = sample.split(" state=").nth(1).unwrap_or_default();
        let state = state.split(' ').next().unwrap_or_default();
        let alerts = sample.split(" alerts=").nth(1).unwrap_or_default();
        let kind = format!("{state} {alerts}");
        if kind != shown || nth + 1 == samples.len() {
            println!("  status {sample}");
            shown = kind;
        }
    }
    let peak = |name: &str| {
        let values = samples.iter().filter_map(|sample| field(sample, name));
        values.max().unwrap_or(0)
    };
    println!(
        "  status samples={} peak pending={} oldest_ms={} check_age_ms={}",
        samples.len(),
        peak("pending="),
        peak("oldest_ms="),
        peak("check_age_ms=")
    );
    let verdict = if differing.is_empty() && orphans == 0 {
        "same".to_owned()
    } else {
        format!("DIFFERS {differing:?}")
    };
    println!("fed root: {verdict}");
    assert!(differing.is_empty() && orphans == 0, "the fed root ends in the clean run's state");
}
