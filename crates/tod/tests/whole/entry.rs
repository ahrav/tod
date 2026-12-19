use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod::serve::host::HostFns;
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::setup::source;
use tod::serve::stop::Stop;
use tod::serve::{Host, Stops};
use tod::stores;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{DeliveryId, EventStatus, Key, TaskState};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::system_clock;

use crate::fixture::goal_arrival;
use crate::host::TIMED_OUT;
use crate::serve::WAIT_MS;
use crate::{CUTS, HostEnd, LIMIT_MS, Shape, TIMED, fed, goals, lines_of, new_run, number, role};

const SITES: &str = "entry-sites.log";
const APPENDED: &str = "appended.log";
const FED: &str = "feed.done";
const OPERATOR: &str = "operator.log";
const FEED_MS: &str = "TOD_WHOLE_ENTRY_FEED_MS";
const LATER: usize = 4;

fn layout(root: &Path) -> Layout {
    Layout::new(root).expect("the root resolves")
}

fn name_of(stop: &Stop<'_>) -> String {
    let text = match stop {
        Stop::Stepped(Stepped::Passed(pass)) => format!("step {:?}", pass.did),
        Stop::Stepped(other) => format!("step {other:?}"),
        other => format!("{other:?}"),
    };
    let cut = text.find(['(', '{']).unwrap_or(text.len());
    match stop {
        Stop::Written(status) => format!("Written {}", status.word()),
        Stop::Stepped(Stepped::Passed(pass)) if matches!(pass.did, tod_kernel::PassKind::Ended(_)) => text,
        _ => text[..cut].trim().to_owned(),
    }
}

fn done(root: &Path) -> bool {
    if !root.join(FED).exists() {
        return false;
    }
    let data = layout(root).data().to_path_buf();
    let Ok(opened) = stores::open(&data) else {
        return false;
    };
    let rows = |kind| opened.records.scan(kind).unwrap_or_default();
    let tasks = rows(RecordKind::Task);
    let events = rows(RecordKind::Event);
    let ended = tasks.len() == goals()
        && tasks
            .iter()
            .all(|row| matches!(row.record(), Record::Task(task) if task.state == TaskState::Done));
    let taken = events.len() == goals()
        && events.iter().all(
            |row| matches!(row.record(), Record::Event(event) if event.status == EventStatus::Handled),
        );
    ended && taken
}

pub fn serve(root: &Path) -> i32 {
    let started = Instant::now();
    let limit = Duration::from_millis(number(LIMIT_MS).unwrap_or(60_000) as u64);
    let kill_at = number(crate::KILL_AT).map(|site| site as u64);
    let count = AtomicU64::new(0);
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(SITES))
        .expect("the site log opens");
    let (log, last) = (Mutex::new(log), Mutex::new(String::new()));
    let stops: Stops = Arc::new(move |stop: Stop<'_>| {
        let name = name_of(&stop);
        let n = count.fetch_add(1, Ordering::SeqCst) + 1;
        let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
        writeln!(log, "{n} {name}").expect("the site log takes a line");
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != name {
            eprintln!("entry: {:>6} ms {name}", started.elapsed().as_millis());
            last.clone_from(&name);
        }
        if kill_at == Some(n) {
            println!("AT {n} {name}");
            std::io::stdout().flush().expect("the announcement leaves");
            let mut resume = String::new();
            let read = std::io::stdin().read_line(&mut resume);
            while !read.as_ref().is_ok_and(|read| *read > 0) {
                std::thread::park();
            }
        }
        if matches!(stop, Stop::Stepped(_)) && started.elapsed() > limit {
            eprintln!("entry: unsettled at the limit of {} ms", limit.as_millis());
            std::process::exit(TIMED_OUT);
        }
    });
    let timed_out = Arc::new(AtomicBool::new(false));
    let period = number(WAIT_MS).map(|millis| Duration::from_millis(millis as u64));
    let wait: Wait = {
        let (root, flag) = (root.to_path_buf(), Arc::clone(&timed_out));
        let mut waits = 0_u64;
        Box::new(move |given: Duration| {
            waits += 1;
            if done(&root) {
                let at = started.elapsed().as_millis();
                eprintln!("entry: settled at {at} ms behind {waits} waits");
                return Woke::Done;
            }
            if started.elapsed() > limit {
                eprintln!("entry: unsettled at the limit of {} ms", limit.as_millis());
                flag.store(true, Ordering::SeqCst);
                return Woke::Done;
            }
            std::thread::sleep(period.unwrap_or(given));
            Woke::Again
        })
    };
    let host = Host {
        store_clock: Arc::new(system_clock),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns: HostFns::system(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: crate::support::guarded_read(),
    };
    let stand_in = crate::support::StandIn::serving(&crate::support::keys());
    let references = crate::support::references();
    let status = tod::serve::entry(crate::support::line(), root, host, references, stand_in.program());
    eprintln!("entry: returned {status}");
    if timed_out.load(Ordering::SeqCst) {
        TIMED_OUT
    } else {
        i32::from(status)
    }
}

pub fn feed(root: &Path) {
    let dir = layout(root).data().join(SPOOL);
    let started = Instant::now();
    let limit = Duration::from_secs(180);
    let open = || loop {
        if started.elapsed() > limit {
            eprintln!("feed: no spool inside {} s", limit.as_secs());
            std::process::exit(TIMED_OUT);
        }
        if dir.join(tod_intake_spool::FILE_NAME).exists()
            && let Ok(spool) = IntakeSpool::open(&dir)
        {
            return spool;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let pace = Duration::from_millis(number(FEED_MS).unwrap_or(20) as u64);
    let mut spool = open();
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(APPENDED))
        .expect("the feeder's log opens");
    for goal in 1..=goals() {
        while let Err(error) = spool.append(&source(), &goal_arrival(goal)) {
            eprintln!("feed: goal {goal}: {:?} {}", error.kind(), error.detail());
            std::thread::sleep(Duration::from_millis(5));
            spool = open();
        }
        writeln!(log, "{goal}").expect("the feeder's log takes a line");
        if goal > goals() - fed() {
            std::thread::sleep(pace);
        }
    }
    File::create(root.join(FED)).expect("the feeder's mark");
}

pub fn report(root: &Path) -> Vec<String> {
    let layout = layout(root);
    let data = layout.data().to_path_buf();
    let opened = match stores::open(&data) {
        Ok(opened) => opened,
        Err(error) => return vec![format!("stores refused={error:?}")],
    };
    let spool = match IntakeSpool::open(&data.join(SPOOL)) {
        Ok(spool) => spool,
        Err(error) => return vec![format!("spool refused={error:?}")],
    };
    let store = &opened.records;
    let (mut tasks, mut ended, mut events, mut handled, mut bound) = (0, 0, 0, 0, 0);
    let (mut other, mut failure, mut at) = (0, false, None);
    for kind in RecordKind::ALL {
        for row in store.scan(kind).expect("the store scans") {
            match row.record() {
                Record::Task(task) => {
                    tasks += 1;
                    ended += usize::from(task.state == TaskState::Done);
                }
                Record::Event(event) => {
                    events += 1;
                    handled += usize::from(event.status == EventStatus::Handled);
                    bound += usize::from(event.task.is_some());
                }
                Record::SourceCursor(cursor) => {
                    failure |= cursor.last_failure.is_some();
                    at = Some(cursor.position);
                }
                Record::Scope(_) | Record::TraceEntry(_) | Record::Note(_) => {}
                _ => other += 1,
            }
        }
    }
    let appended = lines_of(&root.join(APPENDED));
    let missing: Vec<&String> = appended
        .iter()
        .filter(|goal| {
            let key = crate::fixture::goal_key(goal.parse().expect("a goal's number"));
            let delivery = DeliveryId::new(source(), key);
            !matches!(store.event_by_delivery(&delivery), Ok(Some(_)))
        })
        .collect();
    let (last, acked) = (spool.last(&source()).ok(), spool.acked(&source()).ok());
    let cursor = store.get(&Key::SourceCursor(source())).ok().flatten();
    let sink = fs::read(data.join(SINK)).map(|bytes| bytes.len());
    let health = fs::read_to_string(layout.health()).unwrap_or_default();
    let word = |name: &str| {
        let open = format!("\"{name}\":");
        let rest = health.find(&open).map(|at| &health[at + open.len()..]);
        rest.and_then(|rest| rest.split([',', '}']).next())
            .unwrap_or_default()
            .trim_matches('"')
            .to_owned()
    };
    let staged = fs::read_dir(layout.tod()).map_or(0, |entries| {
        let named = entries.filter_map(Result::ok);
        named
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("setup-"))
            .count()
    });
    vec![
        format!("tasks total={tasks} done={ended}"),
        format!("events total={events} handled={handled} bound={bound}"),
        format!("appended={} missing={missing:?}", appended.len()),
        format!("rows other={other}"),
        format!(
            "cursor stands={} failure={failure} at_last={}",
            cursor.is_some(),
            at.is_some() && at == last
        ),
        format!("spool acked_last={}", acked.is_some() && acked == last),
        format!("sink bytes={sink:?}"),
        format!("health status={} reason={}", word("status"), word("reason")),
        format!("~ leftovers={staged} sites={}", lines_of(&root.join(SITES)).len()),
    ]
}

fn settled() -> Vec<String> {
    let n = goals();
    vec![
        format!("tasks total={n} done={n}"),
        format!("events total={n} handled={n} bound={n}"),
        format!("appended={n} missing=[]"),
        "rows other=0".to_owned(),
        "cursor stands=true failure=false at_last=true".to_owned(),
        "spool acked_last=true".to_owned(),
        "sink bytes=Ok(0)".to_owned(),
        "health status=unhealthy reason=gate".to_owned(),
    ]
}

#[derive(Debug, Clone, Copy)]
enum Cut {
    None,
    Site(u64),
    After(Duration, bool),
    Pause(Duration, bool),
}

fn operator(root: &Path, word: &str) -> bool {
    let output = Command::new(env!("CARGO_BIN_EXE_tod"))
        .arg(word)
        .arg(layout(root).data())
        .output()
        .expect("the operator's binary runs");
    let line = format!(
        "tod {word}: status {:?} out {:?} err {:?}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(OPERATOR))
        .expect("the operator's log opens");
    writeln!(log, "{line}").expect("the operator's log takes a line");
    output.status.success()
}

fn resume(root: &Path) {
    for _ in 0..5 {
        if operator(root, "resume") {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn host(root: &Path, shape: Shape, cut: Cut, tag: &str) -> HostEnd {
    let err = File::create(root.join(format!("entry-{tag}.err"))).expect("the host's log");
    let mut command = role(root, "entry", shape);
    command.stdout(Stdio::piped()).stderr(err);
    if let Cut::Site(site) = cut {
        command.env(crate::KILL_AT, site.to_string());
    }
    let started = Instant::now();
    let mut child = command.spawn().expect("the entry starts");
    let out = child.stdout.take().expect("the entry's output is piped");
    let mut at = None;
    match cut {
        Cut::None => {}
        Cut::Site(_) => {
            use std::io::BufRead;
            let mut reader = std::io::BufReader::new(out);
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|read| read > 0) {
                if line.starts_with("AT ") {
                    at = Some(line.trim().to_owned());
                    child.kill().expect("the kill is sent");
                    break;
                }
                line.clear();
            }
        }
        Cut::After(delay, term) => {
            std::thread::sleep(delay);
            if term {
                let sent = Command::new("kill")
                    .args(["-TERM", &child.id().to_string()])
                    .status();
                assert!(sent.is_ok(), "the signal is sent");
            } else {
                let _ = child.kill();
            }
        }
        Cut::Pause(delay, kill) => {
            std::thread::sleep(delay);
            operator(root, "pause");
            if kill {
                std::thread::sleep(Duration::from_millis(100));
                let _ = child.kill();
            } else {
                std::thread::sleep(Duration::from_millis(300));
                resume(root);
            }
        }
    }
    let status = child.wait().expect("the entry is collected");
    HostEnd {
        code: status.code(),
        signal: status.signal(),
        took: started.elapsed(),
        at,
    }
}

struct Outcome {
    label: String,
    ends: Vec<HostEnd>,
    differing: Vec<String>,
    notes: Vec<String>,
}

fn cut_root(run: &Path, shape: Shape, name: &str, label: String, cut: Cut) -> Outcome {
    let root = run.join(name);
    fs::create_dir_all(&root).expect("the root's directory is made");
    let ends = std::thread::scope(|scope| {
        let fed = scope.spawn(|| {
            let err = File::create(root.join("feed.err")).expect("the feeder's log");
            role(&root, "entry-feed", shape).stderr(err).status()
        });
        let mut ends = vec![host(&root, shape, cut, "first")];
        if matches!(cut, Cut::Pause(_, true)) {
            let root = &root;
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                resume(root);
            });
        }
        let cut_short = !matches!(cut, Cut::None);
        for nth in 0..LATER {
            let last = ends.last().expect("a host ran");
            if last.code == Some(0) && !(cut_short && ends.len() == 1) {
                break;
            }
            ends.push(host(&root, shape, Cut::None, &format!("later-{nth}")));
        }
        let fed = fed.join().expect("the feeder's thread");
        assert!(fed.is_ok_and(|status| status.success()), "the feeder ends, root {root:?}");
        ends
    });
    let lines = role(&root, "entry-report", shape)
        .stderr(Stdio::inherit())
        .output()
        .expect("the report role runs");
    let text = String::from_utf8_lossy(&lines.stdout).into_owned();
    let (mut notes, judged): (Vec<String>, Vec<String>) = text
        .lines()
        .map(str::to_owned)
        .partition(|line| line.starts_with('~'));
    let commands = lines_of(&root.join(OPERATOR));
    let refused = commands.iter().filter(|line| !line.contains("status Some(0)"));
    notes.push(format!(
        "~ operator lines={} refused={}",
        commands.len(),
        refused.count()
    ));
    let expected = settled();
    let mut differing: Vec<String> = judged
        .iter()
        .filter(|line| !expected.contains(line))
        .cloned()
        .collect();
    if judged.len() != expected.len() {
        differing.push(format!("{} lines of {}", judged.len(), expected.len()));
    }
    if ends.last().is_none_or(|end| end.code != Some(0)) {
        differing.insert(0, "the last start's status".to_owned());
    }
    Outcome {
        label,
        ends,
        differing,
        notes,
    }
}

pub fn sweep() {
    let run = new_run();
    let shape = Shape::of_env();
    let clean = cut_root(&run, shape, "clean", "clean".to_owned(), Cut::None);
    let sites = lines_of(&run.join("clean").join(SITES));
    let took = clean.ends[0].took;
    println!(
        "clean entry of {} goals, {} fed: {:?}, {} sites, differing {:?}, {:?}",
        goals(),
        fed(),
        clean.ends,
        sites.len(),
        clean.differing,
        clean.notes
    );
    for site in &sites {
        println!("  site {site}");
    }
    assert!(clean.differing.is_empty(), "the clean entry settles its root");
    let kinds = std::env::var(CUTS).unwrap_or_else(|_| "kill,timed,term".to_owned());
    let timed = number(TIMED).unwrap_or(24) as u32;
    let mut cuts: Vec<(String, String, Cut)> = Vec::new();
    for kind in kinds.split(',') {
        match kind {
            "kill" => {
                for (at, site) in sites.iter().enumerate() {
                    let ordinal = at as u64 + 1;
                    let name = format!("kill-{ordinal:03}");
                    cuts.push((name, format!("kill {site}"), Cut::Site(ordinal)));
                }
            }
            "timed" | "term" => {
                for nth in 0..timed {
                    let delay = took * 2 * nth / timed.max(1);
                    let label = format!("{kind} {} us", delay.as_micros());
                    let cut = Cut::After(delay, kind == "term");
                    cuts.push((format!("{kind}-{nth:03}"), label, cut));
                }
            }
            "pause" | "pause-kill" => {
                for nth in 0..timed {
                    let delay = took * 2 * nth / timed.max(1);
                    let label = format!("{kind} {} us", delay.as_micros());
                    let cut = Cut::Pause(delay, kind == "pause-kill");
                    cuts.push((format!("{kind}-{nth:03}"), label, cut));
                }
            }
            other => panic!("no cut is named {other}"),
        }
    }
    println!("entry sweep: {} cuts under {run:?}", cuts.len());
    let next = AtomicUsize::new(0);
    let outcomes = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some((name, label, cut)) = cuts.get(at) else {
                        return;
                    };
                    let outcome = cut_root(&run, shape, name, label.clone(), *cut);
                    outcomes
                        .lock()
                        .expect("no worker panicked")
                        .push((at, outcome));
                }
            });
        }
    });
    let mut outcomes = outcomes.into_inner().expect("no worker panicked");
    outcomes.sort_by_key(|(at, _)| *at);
    let (mut failed, mut kills, mut starts) = (0, 0, 0);
    for (_, outcome) in &outcomes {
        let verdict = if outcome.differing.is_empty() {
            "same".to_owned()
        } else {
            failed += 1;
            format!("DIFFERS {:?}", outcome.differing)
        };
        let ends: Vec<String> = outcome
            .ends
            .iter()
            .map(|end| format!("{:?}/{:?}@{}ms", end.code, end.signal, end.took.as_millis()))
            .collect();
        kills += outcome.ends.iter().filter(|end| end.signal.is_some()).count();
        starts += outcome.ends.len();
        let at = outcome.ends[0].at.clone().unwrap_or_default();
        println!(
            "{:<34} {at:<28} {ends:?} {:?}: {verdict}",
            outcome.label, outcome.notes
        );
    }
    println!(
        "entry sweep of {} goals, {} fed: {} cuts, {kills} hosts ended by a signal, {starts} starts, {failed} differ",
        goals(),
        fed(),
        outcomes.len()
    );
    assert_eq!(failed, 0, "every cut ends in the settled state");
}
