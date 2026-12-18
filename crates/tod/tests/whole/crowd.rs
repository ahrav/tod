use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::hold::{self, ASK_AGAIN, HOLD_DEFAULT_MS, HOLD_MS, OP_ARGS};
use crate::pace::{LOAD_STOP, PROBE_STOP, STAY_MS, SYNC_LOAD, Stat};
use crate::{
    Cut, HostEnd, Plan, RACES, STORES, Shape, differences, lines_of, new_run, number, racers,
    report, role, run_host, run_host_with, scratch,
};

const PROBE: &str = "TOD_WHOLE_PROBE";
const OP_GAP_MS: &str = "TOD_WHOLE_OP_GAP_MS";
const AT_ONCE: &str = "TOD_WHOLE_ROOTS_AT_ONCE";
const OP_WORDS: &str = "TOD_WHOLE_OP_WORDS";

/// With `TOD_WHOLE_SYNC_LOAD` the role `load` runs under `run` until the returned guard is dropped, and its
/// line of sync times is printed once it has timed them.
struct Load(Option<(Child, std::path::PathBuf)>);

impl Load {
    fn start(run: &Path) -> Self {
        if number(SYNC_LOAD).unwrap_or(0) == 0 {
            return Self(None);
        }
        let dir = run.join("load");
        std::fs::create_dir_all(&dir).expect("the load's directory");
        let mut child = Command::new(std::env::current_exe().expect("the test binary's path"))
            .env(crate::ROLE, "load")
            .env(crate::ROOT, &dir)
            .stdout(Stdio::piped())
            .spawn()
            .expect("the load starts");
        let out = child.stdout.take().expect("the load's output is piped");
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(out), &mut line);
        println!("{}", line.trim_end());
        Self(Some((child, dir)))
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        if let Some((mut child, dir)) = self.0.take() {
            File::create(dir.join(LOAD_STOP)).expect("the load's stop file");
            let _ = child.wait();
        }
    }
}

/// Runs `work` for each root number below `roots`, `TOD_WHOLE_ROOTS_AT_ONCE` of them at a time, 1 where unset.
fn each_root(roots: usize, work: impl Fn(usize) + Sync) {
    let at_once = number(AT_ONCE).unwrap_or(1).max(1);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..at_once.min(roots) {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    if at >= roots {
                        return;
                    }
                    work(at);
                }
            });
        }
    });
}

/// The probe's counts: `held` of its `samples` asks for the write lock were answered busy.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    samples: u64,
    held: u64,
    other: u64,
}

impl Held {
    fn parse(text: &str) -> Self {
        let mut found = Self::default();
        let line = text.lines().find(|line| line.starts_with("probe: "));
        for field in line.unwrap_or_default().split(' ') {
            match field.split_once('=') {
                Some(("samples", n)) => found.samples = n.parse().unwrap_or(0),
                Some(("held", n)) => found.held = n.parse().unwrap_or(0),
                Some(("other", n)) => found.other = n.parse().unwrap_or(0),
                _ => {}
            }
        }
        found
    }

    fn add(&mut self, other: Self) {
        self.samples += other.samples;
        self.held += other.held;
        self.other += other.other;
    }

    fn share(self) -> f64 {
        self.held as f64 / self.samples.max(1) as f64
    }
}

fn start_probe(root: &Path, shape: Shape) -> Option<Child> {
    if std::env::var(PROBE).is_ok_and(|text| text == "0") {
        return None;
    }
    let probe = role(root, "probe", shape)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn();
    Some(probe.expect("the probe starts"))
}

fn end_probe(root: &Path, probe: Option<Child>) -> Held {
    File::create(root.join(PROBE_STOP)).expect("the probe's stop file");
    let Some(probe) = probe else {
        return Held::default();
    };
    let output = probe.wait_with_output().expect("the probe ends");
    Held::parse(&String::from_utf8_lossy(&output.stdout))
}

/// Merges the tally lines of every host log under `root` by class, and collects each line that names a
/// commit answered `Unavailable`.
fn tallies(root: &Path) -> (BTreeMap<String, Stat>, Vec<String>) {
    let mut merged: BTreeMap<String, Stat> = BTreeMap::new();
    let mut unavailable = Vec::new();
    let entries = std::fs::read_dir(root).expect("the root lists");
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("host-") && name.ends_with(".err")) {
            continue;
        }
        for line in lines_of(&entry.path()) {
            if let Some((class, stat)) = Stat::parse(&line) {
                merged.entry(class).or_default().merge(&stat);
            } else if line.starts_with("host: unavailable ") {
                unavailable.push(format!("{name}: {line}"));
            }
        }
    }
    (merged, unavailable)
}

/// The count of passes in the host logs under `root` that relayed a refusal to a run, the count of runs that
/// ended `PeerGone`, and the hosts' summed processor time in milliseconds.
fn refusals(root: &Path) -> (usize, usize, u64) {
    let (mut refused, mut gone, mut cpu) = (0, 0, 0);
    let entries = std::fs::read_dir(root).expect("the root lists");
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("host-") && name.ends_with(".err") {
            for line in lines_of(&entry.path()) {
                refused += usize::from(line.contains("refused: Some("));
                gone += usize::from(line.contains("Ended(PeerGone)"));
                let spent = line.strip_prefix("host: cpu_ms=");
                cpu += spent.and_then(|ms| ms.parse::<u64>().ok()).unwrap_or(0);
            }
        }
    }
    (refused, gone, cpu)
}

fn is_commit(class: &str) -> bool {
    class != "read" && !class.starts_with("pass:")
}

fn print_stat(name: &str, stat: &Stat) {
    println!(
        "    {name}: n={} ok={} conflict={} fenced={} unavailable={} other={} mean_us={} p50_us<={} \
         p99_us<={} max_us={}",
        stat.n,
        stat.ok,
        stat.conflict,
        stat.fenced,
        stat.unavailable,
        stat.other,
        stat.sum_us / stat.n.max(1),
        stat.quantile_us(0.5),
        stat.quantile_us(0.99),
        stat.max_us
    );
}

/// Prints each class and the sum of the commit classes, with the commits answered `Unavailable` in each
/// 1,000 commits.
fn print_table(merged: &BTreeMap<String, Stat>) -> Stat {
    let mut commits = Stat::default();
    for (class, stat) in merged {
        print_stat(class, stat);
        if is_commit(class) {
            commits.merge(stat);
        }
    }
    print_stat("all-commits", &commits);
    println!(
        "    all-commits unavailable per 1,000: {:.3}",
        1_000.0 * commits.unavailable as f64 / commits.n.max(1) as f64
    );
    commits
}

fn start_hosts(root: &Path, shape: Shape) -> Vec<HostEnd> {
    std::thread::scope(|hosts| {
        let started: Vec<_> = (0..racers())
            .map(|nth| {
                hosts.spawn(move || {
                    let tag = format!("racer-{nth}");
                    run_host(root, shape, &Cut::None, &tag, &mut (None, Vec::new()))
                })
            })
            .collect();
        started
            .into_iter()
            .map(|host| host.join().expect("a racer's thread"))
            .collect()
    })
}

/// `TOD_WHOLE_RACERS` hosts start together on each of `TOD_WHOLE_RACES` roots, with a probe of the write lock
/// beside them. The case prints each root's end and the hosts' tallies summed over the roots, and fails where
/// a commit of a host was answered `Unavailable`.
pub fn hosts_load_one_store() {
    let run = new_run();
    let shape = Shape::of_env();
    let roots = number(RACES).unwrap_or(4);
    let total: Mutex<(BTreeMap<String, Stat>, Held, usize)> = Mutex::default();
    let told: Mutex<(usize, usize, u64)> = Mutex::default();
    let load = Load::start(&run);
    each_root(roots, |at| {
        let root = scratch(&run, &format!("crowd-{at:03}"), shape);
        let probe = start_probe(&root, shape);
        let ends = start_hosts(&root, shape);
        let held = end_probe(&root, probe);
        let mut differing = differences(&report(&root, shape), &shape.settled());
        let codes: Vec<_> = ends.iter().map(|end| end.code).collect();
        if codes.iter().any(|code| *code != Some(0)) {
            differing.insert(0, format!("host statuses={codes:?}"));
        }
        let (merged, unavailable) = tallies(&root);
        let mut commits = Stat::default();
        let classes = merged.iter().filter(|(class, _)| is_commit(class));
        classes.for_each(|(_, stat)| commits.merge(stat));
        let took = ends.iter().map(|end| end.took.as_millis()).max();
        let (refused, gone, cpu) = refusals(&root);
        let mut lines = vec![format!(
            "crowd {at:03}: longest {took:?} ms, lock held in {:.1}% of {} samples ({} other), {} commits, \
             {} unavailable, {refused} relays refused, {gone} runs ended PeerGone, hosts' processor time \
             {cpu} ms, differs {differing:?}",
            100.0 * held.share(),
            held.samples,
            held.other,
            commits.n,
            commits.unavailable
        )];
        {
            let mut told = told.lock().expect("the counts");
            told.0 += refused;
            told.1 += gone;
            told.2 += cpu;
        }
        lines.extend(unavailable.iter().map(|line| format!("    {line}")));
        println!("{}", lines.join("\n"));
        let mut total = total.lock().expect("the totals");
        for (class, stat) in merged {
            total.0.entry(class).or_default().merge(&stat);
        }
        total.1.add(held);
        total.2 += usize::from(!differing.is_empty());
    });
    drop(load);
    let (total, sampled, differ) = total.into_inner().expect("the totals");
    let commits = print_table(&total);
    let (refused, gone, cpu) = told.into_inner().expect("the counts");
    println!(
        "crowd of {shape:?}: {roots} roots of {} hosts, {:?} at once, {differ} differ, lock held in {:.1}% \
         of {} samples, {refused} relays refused, {gone} runs ended PeerGone, hosts' processor time {cpu} ms, \
         under {run:?}",
        racers(),
        number(AT_ONCE).unwrap_or(1),
        100.0 * sampled.share(),
        sampled.samples
    );
    assert!(commits.n > 0, "the hosts' tallies were read");
    assert_eq!(
        commits.unavailable, 0,
        "no commit of a host is answered Unavailable"
    );
}

/// Runs one command of the operator's binary on the root's stores and returns its exit status, its time and
/// its standard error. With `TOD_WHOLE_ASK_AGAIN` set, the command runs in the role `operator` of this test
/// binary, whose record store handle asks again.
fn command(root: &Path, word: &str, task: Option<&str>) -> (Option<i32>, Duration, String) {
    let started = Instant::now();
    let mut command = if std::env::var_os(ASK_AGAIN).is_some() {
        let words: Vec<&str> = std::iter::once(word).chain(task).collect();
        let mut role = Command::new(std::env::current_exe().expect("the test binary's path"));
        role.env(crate::ROLE, "operator")
            .env(crate::ROOT, root)
            .env(OP_ARGS, words.join(" "));
        role
    } else {
        let mut binary = Command::new(env!("CARGO_BIN_EXE_tod"));
        binary.arg(word).arg(root.join(STORES)).args(task);
        binary
    };
    let output = command.output().expect("the operator's command runs");
    let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    (output.status.code(), started.elapsed(), said)
}

/// The ids of the root's stored tasks, from the report's line `~ tasks=`.
fn task_ids(root: &Path, shape: Shape) -> Vec<String> {
    let lines = report(root, shape);
    let ids = lines.iter().find_map(|line| line.strip_prefix("~ tasks="));
    let ids = ids.unwrap_or_default().split(',');
    ids.filter(|id| !id.is_empty()).map(str::to_owned).collect()
}

/// `TOD_WHOLE_RACERS` hosts run on one root while this case gives the commands of `TOD_WHOLE_OP_WORDS` in
/// turn, `status,pause,status,resume` where unset, `TOD_WHOLE_OP_GAP_MS` milliseconds apart, 20 where unset,
/// until every host has ended. The word `cancel` names a stored task that no earlier cancel of the root named,
/// and is left out of a turn where none stands. A resume follows the hosts' end until one answers status 0, at
/// most ten. The case prints each command's count, statuses and times, and each distinct line of a command
/// that answered another status, and fails where a command other than `tod status` answered another status
/// than 0.
pub fn operator_commands_beside_hosts() {
    let run = new_run();
    let shape = Shape::of_env();
    let roots = number(RACES).unwrap_or(1);
    let gap = Duration::from_millis(number(OP_GAP_MS).unwrap_or(20) as u64);
    type Totals = (
        BTreeMap<String, Stat>,
        BTreeMap<String, u64>,
        BTreeMap<String, Stat>,
        Held,
    );
    let totals: Mutex<Totals> = Mutex::default();
    let load = Load::start(&run);
    let listed =
        std::env::var(OP_WORDS).unwrap_or_else(|_| "status,pause,status,resume".to_owned());
    let listed: Vec<&str> = listed.split(',').collect();
    let count = |word: &str, name: &str, root: &Path, task: Option<&str>| -> bool {
        let (code, took, line) = command(root, word, task);
        let mut totals = totals.lock().expect("the totals");
        let stat = totals.0.entry(name.to_owned()).or_default();
        stat.add(took);
        match code {
            Some(0) => stat.ok += 1,
            Some(1) => stat.unavailable += 1,
            _ => stat.other += 1,
        }
        if code != Some(0) {
            let line = format!("{name} {code:?}: {line}");
            *totals.1.entry(line).or_default() += 1;
        }
        code == Some(0)
    };
    each_root(roots, |at| {
        let root = scratch(&run, &format!("beside-{at:03}"), shape);
        let probe = start_probe(&root, shape);
        let ends = std::thread::scope(|scope| {
            let hosts = scope.spawn(|| start_hosts(&root, shape));
            let mut turn = 0;
            let (mut named, mut waiting) = (BTreeSet::new(), Vec::new());
            while !hosts.is_finished() {
                let word = listed[turn % listed.len()];
                if word == "cancel" {
                    if waiting.is_empty() {
                        let ids = task_ids(&root, shape).into_iter();
                        waiting = ids.filter(|id| named.insert(id.clone())).collect();
                    }
                    if let Some(task) = waiting.pop() {
                        count(word, word, &root, Some(&task));
                    }
                } else {
                    count(word, word, &root, None);
                }
                turn += 1;
                std::thread::sleep(gap);
            }
            hosts.join().expect("the hosts' thread")
        });
        let held = end_probe(&root, probe);
        let resumed = (0..10).any(|_| count("resume", "resume-at-end", &root, None));
        let differing = differences(&report(&root, shape), &shape.settled());
        let codes: Vec<_> = ends.iter().map(|end| end.code).collect();
        let (merged, unavailable) = tallies(&root);
        let mut lines = vec![format!(
            "beside {at:03}: host statuses {codes:?}, resumed at the end {resumed}, lock held in {:.1}% of {} \
             samples, differs {differing:?}",
            100.0 * held.share(),
            held.samples
        )];
        lines.extend(unavailable.iter().map(|line| format!("    {line}")));
        println!("{}", lines.join("\n"));
        let mut totals = totals.lock().expect("the totals");
        for (class, stat) in merged {
            totals.2.entry(class).or_default().merge(&stat);
        }
        totals.3.add(held);
    });
    drop(load);
    let (words, said, total, sampled) = totals.into_inner().expect("the totals");
    print_table(&total);
    println!("operator commands, status 0 as ok, status 1 as unavailable:");
    for (word, stat) in &words {
        print_stat(word, stat);
    }
    for (line, times) in &said {
        println!("    {times} x {line}");
    }
    println!(
        "beside of {shape:?}: {roots} roots of {} hosts, {:?} at once, stay {:?} ms, gap {} ms, lock held in \
         {:.1}% of {} samples, under {run:?}",
        racers(),
        number(AT_ONCE).unwrap_or(1),
        number(STAY_MS),
        gap.as_millis(),
        100.0 * sampled.share(),
        sampled.samples
    );
    let writes = words.iter().filter(|(word, _)| *word != "status");
    let failed: u64 = writes.map(|(_, stat)| stat.unavailable + stat.other).sum();
    assert_eq!(failed, 0, "every command that writes answers status 0");
}

/// The field `paused=` of the first line that `tod status` prints for the root.
fn paused(root: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_tod"))
        .arg("status")
        .arg(root.join(STORES))
        .output()
        .expect("the operator's binary runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let field = text
        .split_whitespace()
        .find(|field| field.starts_with("paused="));
    field.map_or_else(
        || format!("status {:?}", output.status.code()),
        str::to_owned,
    )
}

/// A host parks one task of the tool plan behind a job of ten minutes and ends at its limit of 4,000 ms. The
/// case then gives `tod pause`, `tod resume` and `tod cancel` of the parked task, each first under a hold of
/// the store's write lock and then with the lock free. For each command under a hold it prints the status,
/// the time, the line on standard error, the store's digest before the hold, at the release and after it,
/// what `tod status` reads of the pause before the hold, behind the command and behind the release, and
/// the blob store's count of rows before the hold and after the release. The case fails where a command
/// under a hold answers another status than 0.
pub fn operator_commands_under_a_held_lock() {
    let run = new_run();
    let shape = Shape {
        plan: Plan::Tool,
        job_ms: Some(600_000),
        ..Shape::of_env()
    };
    let root = scratch(&run, "held", shape);
    let none = &mut (None, Vec::new());
    let parked = run_host_with(&root, shape, &Cut::None, "parks", none, Some(4_000));
    let task = task_ids(&root, shape).into_iter().next();
    println!("the host that parks: {parked:?}, task {task:?}, under {root:?}");
    let task = task.expect("a task stands");
    let lasts = Duration::from_millis(number(HOLD_MS).map_or(HOLD_DEFAULT_MS, |ms| ms as u64));
    let mut failed = 0;
    for word in ["pause", "resume", "cancel"] {
        let named = (word == "cancel").then_some(task.as_str());
        let (read, blobs) = (paused(&root), hold::blob_rows(&root));
        let held = hold::hold(&root, lasts);
        let before = held.before;
        let (code, took, said) = command(&root, word, named);
        let under = paused(&root);
        let (at_release, held_for) = held.released();
        let after = hold::digest_of(&root);
        println!(
            "under a hold of {} ms: tod {word} status {code:?} in {} ms, said {said:?}; digest before \
             {before}, at the release {at_release}, after {after}, unchanged {}; tod status read {read} \
             before, {under} behind the command, {} behind the release; blob store rows {blobs} before, \
             {} after",
            held_for.as_millis(),
            took.as_millis(),
            before == at_release && before == after,
            paused(&root),
            hold::blob_rows(&root)
        );
        failed += usize::from(code != Some(0));
        let (code, took, said) = command(&root, word, named);
        println!(
            "with the lock free: tod {word} status {code:?} in {} ms, said {said:?}; digest {}; tod \
             status reads {}",
            took.as_millis(),
            hold::digest_of(&root),
            paused(&root)
        );
    }
    assert_eq!(failed, 0, "each command under a hold answers status 0");
    let cancelled = report(&root, shape);
    let tasks = cancelled.iter().find(|line| line.starts_with("tasks "));
    assert!(
        tasks.is_some_and(|line| line.ends_with("cancelled=1")),
        "the parked task is cancelled once: {tasks:?}"
    );
}
