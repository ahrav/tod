use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{
    Case, KEY, Side, Unit, at_rest, binary, comes_inside, ctl, data, document_line, event, file,
    get, health_of, health_through, knob, manager, now_ms, out_of_cache, post, program, rows,
    shell, support,
};

const INT: i32 = 2;
const ABRT: i32 = 6;
const KILL: i32 = 9;
const CONT: i32 = 18;
const STOP: i32 = 19;

fn output_of(line: &str) -> String {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(line).stdin(Stdio::null());
    command.output().map_or_else(
        |error| format!("did not run: {error}"),
        |out| {
            let text = [out.stdout, out.stderr].concat();
            String::from_utf8_lossy(&text).trim().to_owned()
        },
    )
}

fn core_line(pid: u32) -> String {
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap_or_default();
    let line = limits
        .lines()
        .find(|line| line.starts_with("Max core file size"));
    line.map_or_else(
        || "not read".to_owned(),
        |line| {
            line.split_whitespace()
                .skip(4)
                .collect::<Vec<_>>()
                .join(" ")
        },
    )
}

fn ended(mut process: Child, signal: i32) -> String {
    let pid = process.id();
    let from = Instant::now();
    let sent = support::signal(pid, signal);
    let status = process.wait().expect("the child is reaped");
    let took = from.elapsed().as_millis();
    std::thread::sleep(Duration::from_millis(2_000));
    let list = format!("coredumpctl list {pid} --no-pager --no-legend 2>&1 | tail -1");
    format!(
        "signal {signal} sent={sent}; gone {took} ms on; code={:?} signal={:?} core bit={}; \
         coredumpctl for the process: {:?}",
        status.code(),
        status.signal(),
        status.core_dumped(),
        output_of(&list)
    )
}

fn spawned(root: &Path, side: &Side, core: Option<&str>, env: &[(&str, String)]) -> Child {
    let (exe, line, named) = program(root, side);
    let mut command = match core {
        Some(limit) => {
            let mut command = Command::new("prlimit");
            command.arg(format!("--core={limit}")).arg(exe);
            command
        }
        None => Command::new(exe),
    };
    command.args(line).envs(named).current_dir(root);
    for (name, value) in env {
        command.env(name, value);
    }
    command
        .stdin(Stdio::null())
        .stdout(file(side, "out"))
        .stderr(file(side, "err"));
    command.spawn().expect("the child runs")
}

fn service_within(
    root: &Path,
    side: &Side,
    core: Option<&str>,
    env: &[(&str, String)],
    limit: Duration,
) -> (Child, u128) {
    let (lines, from) = (side.lines(), Instant::now());
    let process = spawned(root, side, core, env);
    let came = comes_inside(limit, || {
        side.lines() > lines && health_through(side).is_ok()
    });
    assert!(came, "the service answers its health inside {limit:?}");
    (process, from.elapsed().as_millis())
}

fn service(root: &Path, side: &Side, core: Option<&str>, env: &[(&str, String)]) -> (Child, u128) {
    service_within(root, side, core, env, Duration::from_secs(120))
}

fn posts(side: &Side, prefix: &str, count: u64, fed: &mut Vec<String>) -> (u64, u64) {
    let (mut taken, mut other) = (0, 0);
    for nth in 0..count {
        let id = format!("{prefix}-{nth}");
        if matches!(side.call(&post("/v1/intake", &event(&id))), Ok((202, _))) {
            taken += 1;
            fed.push(id);
        } else {
            other += 1;
        }
    }
    (taken, other)
}

fn posts_by(
    side: &Side,
    prefix: &str,
    count: u64,
    senders: u64,
    fed: &mut Vec<String>,
) -> (u64, u64) {
    if senders <= 1 {
        return posts(side, prefix, count, fed);
    }
    let (mut taken, mut other) = (0, 0);
    std::thread::scope(|scope| {
        let sent: Vec<_> = (0..senders)
            .map(|nth| {
                let share = count / senders + u64::from(nth < count % senders);
                scope.spawn(move || {
                    let mut ids = Vec::new();
                    let counts = posts(side, &format!("{prefix}-s{nth}"), share, &mut ids);
                    (counts, ids)
                })
            })
            .collect();
        for sender in sent {
            let ((took, not), ids) = sender.join().expect("the sender ends");
            taken += took;
            other += not;
            fed.extend(ids);
        }
    });
    (taken, other)
}

fn rested(side: &Side, limit: Duration) -> (bool, u128) {
    std::thread::sleep(Duration::from_millis(400));
    let from = Instant::now();
    let came = comes_inside(limit, || {
        at_rest(side) && {
            std::thread::sleep(Duration::from_millis(300));
            at_rest(side)
        }
    });
    (came, from.elapsed().as_millis())
}

fn limit_alone(label: &str) {
    for limit in ["unlimited", "0", "1"] {
        for run in 0..2 {
            let mut command = Command::new("prlimit");
            command
                .arg(format!("--core={limit}"))
                .args(["sleep", "600"]);
            let process = command.stdin(Stdio::null()).spawn().expect("sleep runs");
            std::thread::sleep(Duration::from_millis(300));
            let core = core_line(process.id());
            println!(
                "{label}: limit-alone: sleep under a core limit of {limit}, run {run}: the limits file: \
                 {core}; {}",
                ended(process, ABRT)
            );
        }
    }
}

fn laid(root: &Path, kept: Option<&Path>) {
    if let Some(kept) = kept {
        let line = format!(
            "cp -a --reflink=always {}/var {}/",
            kept.display(),
            root.display()
        );
        assert!(shell(&line), "the kept root is copied by reference");
    }
}

fn ends(label: &str, kept: Option<&Path>) {
    for limit in [None, Some("unlimited"), Some("0"), Some("1")] {
        let name = limit.unwrap_or("inherited");
        let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
        let root = case.root();
        laid(root, kept);
        let side = Side::new(held.root(), root);
        let mut fed = Vec::new();
        let (process, came) = service(root, &side, limit, &[]);
        let first = posts(&side, &format!("plain-{name}-a"), 5, &mut fed);
        let core = core_line(process.id());
        let said = ended(process, ABRT);
        println!(
            "{label}: ends: core limit {name}: healthy {came} ms behind the start; five keys (202, other) \
             {first:?}; the limits file: {core}; {said}"
        );
        let (process, came) = service(root, &side, limit, &[]);
        let second = posts(&side, &format!("plain-{name}-b"), 3, &mut fed);
        let rest = rested(&side, Duration::from_secs(90));
        let line = document_line(&side);
        let said = ended(process, support::SIGTERM);
        let rows = rows(root, &fed);
        println!(
            "{label}: ends: core limit {name}: the start behind it healthy {came} ms on; three keys \
             {second:?}; at rest {rest:?}; the document: {line}; {said}; rows of {} keys: {}",
            fed.len(),
            rows.line()
        );
        case.finish();
        held.finish();
    }
}

fn suspended(label: &str) {
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    let side = Side::new(held.root(), root);
    let (mut process, came) = service(root, &side, None, &[]);
    let first = posts(&side, "plain-suspended", 3, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let pid = process.id();
    let stopped = support::signal(pid, STOP);
    std::thread::sleep(Duration::from_millis(500));
    let state = support::process_state(pid);
    let termed = support::signal(pid, support::SIGTERM);
    std::thread::sleep(Duration::from_millis(1_000));
    let (still, alive) = (support::process_state(pid), process.try_wait());
    let from = Instant::now();
    let continued = support::signal(pid, CONT);
    let status = process.wait().expect("the child is reaped");
    println!(
        "{label}: suspended: healthy {came} ms behind the start; three keys {first:?}; at rest {rest:?}; \
         SIGSTOP sent={stopped}, state {state}; SIGTERM sent={termed}; 1 s on state {still}, reaped={:?}; \
         SIGCONT sent={continued}; gone {} ms on; code={:?} signal={:?}",
        alive.map(|status| status.is_some()),
        from.elapsed().as_millis(),
        status.code(),
        status.signal()
    );
    let (process, came) = service(root, &side, None, &[]);
    let rest = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: suspended: the start behind it healthy {came} ms on; at rest {rest:?}; {said}; rows of \
         {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn stands(label: &str, row: &str, kept: Option<&Path>) {
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let mark = held.root().join("mark");
    let name = if row == "stand" {
        "TOD_SCRATCH_STAND"
    } else {
        "TOD_SCRATCH_HOLD"
    };
    let env = [(name, mark.display().to_string())];
    let (process, came) = service(root, &side, None, &env);
    let ahead = posts(&side, &format!("plain-{row}-ahead"), 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    std::fs::write(&mark, "").expect("the mark is laid");
    let one = posts(&side, &format!("plain-{row}-one"), 1, &mut fed);
    std::thread::sleep(Duration::from_millis(1_500));
    let inside = document_line(&side);
    let from = Instant::now();
    let beside = posts(&side, &format!("plain-{row}-beside"), 20, &mut fed);
    let beside_ms = from.elapsed().as_millis();
    let still = document_line(&side);
    let said = ended(process, support::SIGTERM);
    let stopped = Instant::now();
    let behind = posts(&side, &format!("plain-{row}-behind"), 3, &mut fed);
    println!(
        "{label}: {row}: healthy {came} ms behind the start; five keys {ahead:?}; at rest {rest:?}; the \
         mark laid and one arrival {one:?}; 1.5 s on the document: {inside}; 20 posts beside it \
         {beside:?} in {beside_ms} ms; the document then: {still}; {said}; three posts behind the stop \
         {behind:?}; the mark stands={}",
        mark.exists()
    );
    let _ = std::fs::remove_file(&mark);
    let (process, came) = service(root, &side, None, &env);
    let first = document_line(&side);
    let rest = rested(&side, Duration::from_secs(120));
    let settled = stopped.elapsed().as_millis();
    let later = posts(&side, &format!("plain-{row}-later"), 3, &mut fed);
    let again = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: {row}: the start behind it healthy {came} ms on; the document: {first}; at rest \
         {rest:?}, {settled} ms behind the stop; three keys {later:?}; at rest {again:?}; {said}; rows of \
         {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn told(status: std::process::ExitStatus) -> String {
    format!(
        "code={:?} signal={:?} core bit={}",
        status.code(),
        status.signal(),
        status.core_dumped()
    )
}

fn waits(label: &str, kept: Option<&Path>) {
    let release = std::env::var("TOD_PLAIN_RELEASE_S").ok();
    let release: Option<u64> = release.and_then(|at| at.parse().ok());
    let kill = knob("TOD_PLAIN_KILL_S", 60);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let mark = held.root().join("mark");
    let env = [("TOD_SCRATCH_STAND", mark.display().to_string())];
    let (mut process, came) = service(root, &side, None, &env);
    let ahead = posts(&side, "plain-waits-ahead", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    std::fs::write(&mark, "").expect("the mark is laid");
    let one = posts(&side, "plain-waits-one", 1, &mut fed);
    std::thread::sleep(Duration::from_millis(1_500));
    let inside = document_line(&side);
    let pid = process.id();
    let from = Instant::now();
    let sent = support::signal(pid, support::SIGTERM);
    let (mut answered, mut other, mut next) = (0, 0, 0);
    let (mut released, mut killed, mut looks) = (None, None, Vec::new());
    let status = loop {
        if let Some(status) = process.try_wait().expect("the child's status reads") {
            break status;
        }
        let on = from.elapsed();
        if release.is_some_and(|at| on.as_secs() >= at) && released.is_none() {
            let _ = std::fs::remove_file(&mark);
            released = Some(on.as_millis());
        }
        if on.as_secs() >= kill && killed.is_none() {
            killed = Some((on.as_millis(), support::signal(pid, KILL)));
        }
        if on.as_secs() >= next && released.is_none() && killed.is_none() {
            next = on.as_secs() + 1;
            let id = format!("plain-waits-in-{next}");
            let (taken, refused) = posts(&side, &id, 1, &mut fed);
            answered += taken;
            other += refused;
            if next % 10 == 1 {
                looks.push(format!(
                    "{} ms on: state {}, the health file {}, the document: {}",
                    from.elapsed().as_millis(),
                    support::process_state(pid),
                    health_of(root),
                    document_line(&side)
                ));
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let gone = from.elapsed().as_millis();
    let stopped = Instant::now();
    let behind = posts(&side, "plain-waits-behind", 3, &mut fed);
    println!(
        "{label}: waits: healthy {came} ms behind the start; five keys {ahead:?}; at rest {rest:?}; the \
         mark laid and one arrival {one:?}; 1.5 s on the document: {inside}; SIGTERM sent={sent}; one \
         post a second while the process stood (202, other) ({answered}, {other}); the mark taken \
         away at {released:?} ms; SIGKILL by the test at (ms, sent) {killed:?}; gone {gone} ms behind \
         SIGTERM; {}; the health file then {}; three posts behind the end {behind:?}; looks: {looks:?}",
        told(status),
        health_of(root)
    );
    let _ = std::fs::remove_file(&mark);
    std::thread::sleep(Duration::from_millis(3_000));
    let (process, came) = service(root, &side, None, &env);
    let first = document_line(&side);
    let rest = rested(&side, Duration::from_secs(120));
    let settled = stopped.elapsed().as_millis();
    let later = posts(&side, "plain-waits-later", 3, &mut fed);
    let again = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: waits: the start 3 s behind it healthy {came} ms on; the document: {first}; at rest \
         {rest:?}, {settled} ms behind the end; three keys {later:?}; at rest {again:?}; {said}; rows \
         of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn decoded(text: &str) -> Vec<u8> {
    let (mut out, mut held, mut bits) = (Vec::new(), 0_u32, 0_u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        held = (held << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(held >> bits).unwrap_or(0));
            held &= (1 << bits) - 1;
        }
    }
    out
}

fn core_key(label: &str) {
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    let side = Side::new(held.root(), root);
    let answer =
        std::fs::read_to_string(side.dir.join(format!("answer-{KEY}"))).unwrap_or_default();
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap_or_default();
    let pem = answer["Parameter"]["Value"].as_str().unwrap_or("");
    let lines: Vec<&str> = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let der = decoded(&lines.concat());
    for limit in ["unlimited", "0", "1"] {
        let (process, came) = service(root, &side, Some(limit), &[]);
        let first = posts(&side, &format!("plain-core-{limit}"), 3, &mut fed);
        let rest = rested(&side, Duration::from_secs(60));
        let pid = process.id();
        let said = ended(process, ABRT);
        let core = side.dir.join(format!("core-{pid}"));
        let mut dump = Command::new("coredumpctl");
        dump.args(["dump", &pid.to_string(), "-o"]).arg(&core);
        let dumped = dump.stdin(Stdio::null()).output();
        let dumped = dumped.map_or(None, |out| out.status.code());
        let bytes = std::fs::read(&core).unwrap_or_default();
        let _ = std::fs::remove_file(&core);
        let holds = |needle: &[u8]| {
            !needle.is_empty() && bytes.windows(needle.len()).any(|window| window == needle)
        };
        let inner = der.get(36..60).unwrap_or(&[]);
        let found = lines.iter().filter(|line| holds(line.as_bytes())).count();
        println!(
            "{label}: core-key: core limit {limit}: healthy {came} ms behind the start; three keys \
             {first:?}; at rest {rest:?}; {said}; coredumpctl dump: status {dumped:?}, {} bytes read back; \
             the listener's made key is {} bytes of DER; the core holds the whole DER={}, bytes 36 to 59 \
             of it={}, {found} of the {} lines of its PEM",
            bytes.len(),
            der.len(),
            holds(&der),
            holds(inner),
            lines.len()
        );
    }
    case.finish();
    held.finish();
}

fn feed(side: &Side, prefix: &str, gap: u64, halt: &AtomicBool) -> (Vec<String>, u64) {
    let (mut taken, mut other) = (Vec::new(), 0);
    for nth in 0_u64.. {
        if halt.load(Ordering::SeqCst) {
            break;
        }
        let id = format!("{prefix}-{nth}");
        if matches!(side.call(&post("/v1/intake", &event(&id))), Ok((202, _))) {
            taken.push(id);
        } else {
            other += 1;
        }
        std::thread::sleep(Duration::from_millis(gap));
    }
    (taken, other)
}

fn passes_behind(side: &Side, at: u64) -> Vec<(u64, String)> {
    let notes = side.text("notes");
    let passed = |line: &str| {
        let mut fields = line.splitn(3, ' ');
        let noted = fields.next()?.parse::<u64>().ok()?;
        let word = fields.next()?;
        let rest = fields.next().unwrap_or("").to_owned();
        (noted >= at && (word == "pass" || word == "left"))
            .then(|| (noted - at, format!("{word} {rest}")))
    };
    notes.lines().filter_map(passed).collect()
}

fn works(label: &str, kept: Option<&Path>) {
    let each = knob("TOD_PLAIN_EACH_MS", 500);
    let times = knob("TOD_PLAIN_TIMES", 10);
    let gap = knob("TOD_PLAIN_GAP_MS", 100);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let env = [
        ("TOD_SCRATCH_EACH_MS", each.to_string()),
        ("TOD_CLOCK_PASSES", "1".to_owned()),
    ];
    let mut ends = Vec::new();
    for time in 0..times {
        let (mut process, came) = service(root, &side, None, &env);
        let ahead = posts(&side, &format!("plain-works-{time}-a"), 4, &mut fed);
        let (halt, pid) = (AtomicBool::new(false), process.id());
        let span = 700 + (time * 617) % (2 * each.max(250) + 1);
        let prefix = format!("plain-works-{time}-f");
        let (line, at, sent, gone, status, (taken, other)) = std::thread::scope(|scope| {
            let feeder = scope.spawn(|| feed(&side, &prefix, gap, &halt));
            std::thread::sleep(Duration::from_millis(span));
            let line = document_line(&side);
            let at = now_ms();
            let from = Instant::now();
            let sent = support::signal(pid, stop_signal());
            let status = loop {
                if let Some(status) = process.try_wait().expect("the child's status reads") {
                    break status;
                }
                std::thread::sleep(Duration::from_micros(200));
            };
            let gone = from.elapsed().as_micros();
            halt.store(true, Ordering::SeqCst);
            let fed = feeder.join().expect("the feeder ends");
            (line, at, sent, gone, status, fed)
        });
        let count = taken.len();
        fed.extend(taken);
        let behind = passes_behind(&side, at);
        let passed = behind.iter().filter(|(_, word)| word.starts_with("pass"));
        ends.push((gone, passed.count()));
        println!(
            "{label}: works: stop {time}: each run's first call lasts {each} ms; healthy {came} ms behind \
             the start; four keys {ahead:?}; a post each {gap} ms beside it (202, other) ({count}, \
             {other}); {span} ms on the document: {line}; signal {} sent={sent}; gone {gone} us on; {}; \
             notes behind the signal (ms on, note): {behind:?}",
            stop_signal(),
            told(status)
        );
    }
    let (process, came) = service(root, &side, None, &[]);
    let rest = rested(&side, Duration::from_secs(600));
    let said = ended(process, support::SIGTERM);
    ends.sort_unstable();
    println!(
        "{label}: works: {times} stops, each run's first call {each} ms: (us from the signal to the \
         end, passes noted behind the signal) in order: {ends:?}; the last start, its calls not \
         slowed, healthy {came} ms on; at rest {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn step(label: &str, row: &str, kept: Option<&Path>) {
    let signal = if row == "step-int" {
        INT
    } else {
        support::SIGTERM
    };
    let at = knob("TOD_PLAIN_STEP_AT_MS", 2_000);
    let kill = knob("TOD_PLAIN_KILL_S", 60);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let store = data(root).join("records/store.db");
    let layout = || output_of(&format!("od -An -tu1 -j60 -N4 {}", store.display()));
    let by_engine = || {
        output_of(&format!(
            "sqlite3 -readonly {} 'PRAGMA user_version;'",
            store.display()
        ))
    };
    let cached = || output_of(&format!("fincore --noheadings -o RES {}", store.display()));
    let size = std::fs::metadata(&store).map_or(0, |held| held.len());
    out_of_cache(&[&data(root)]);
    let before = (layout(), cached());
    let side = Side::new(held.root(), root);
    let lines = side.lines();
    let mut process = spawned(root, &side, None, &[]);
    let pid = process.id();
    std::thread::sleep(Duration::from_millis(at));
    let ahead = format!(
        "state {}, the health file {}, start lines {}",
        support::process_state(pid),
        health_of(root),
        side.lines() - lines
    );
    let from = Instant::now();
    let sent = support::signal(pid, signal);
    let (mut killed, mut looks, mut next) = (None, Vec::new(), 0);
    let status = loop {
        if let Some(status) = process.try_wait().expect("the child's status reads") {
            break status;
        }
        let on = from.elapsed();
        if signal != INT && on.as_secs() >= kill && killed.is_none() {
            killed = Some((on.as_millis(), support::signal(pid, KILL)));
        }
        if on.as_secs() >= next {
            next = on.as_secs() + 10;
            looks.push(format!(
                "{} s on: state {}, the health file {}, start lines {}, cached {}",
                on.as_secs(),
                support::process_state(pid),
                health_of(root),
                side.lines() - lines,
                cached()
            ));
        }
        assert!(
            on < Duration::from_secs(1_500),
            "the open ends inside 1,500 s"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let gone = from.elapsed().as_millis();
    println!(
        "{label}: {row}: a copy by reference of the kept root, its record store {size} bytes; ahead of \
         the start (the layout bytes, cached) {before:?}; {at} ms behind the start: {ahead}; signal \
         {signal} sent={sent}; SIGKILL by the test at (ms, sent) {killed:?}; gone {gone} ms behind the \
         signal; {}; start lines {}; standard error: {:?}; the layout bytes {}; cached {}; the health \
         file {}; looks: {looks:?}",
        told(status),
        side.lines() - lines,
        side.text("err"),
        layout(),
        cached(),
        health_of(root)
    );
    std::thread::sleep(Duration::from_millis(3_000));
    let (process, came) = service_within(root, &side, None, &[], Duration::from_secs(900));
    let raised = layout();
    let two = posts(&side, &format!("plain-{row}"), 2, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: {row}: the start 3 s behind it healthy {came} ms on; the layout bytes {raised}; two \
         keys {two:?}; at rest {rest:?}; {said}; behind that stop the layout bytes {}, and the layout \
         by the host's sqlite3 opened read-only: {}",
        layout(),
        by_engine()
    );
    case.finish();
    held.finish();
}

fn lease(label: &str) {
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let first = posts(&side, "plain-lease-a", 20, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let (shown, main) = (data(root), data(root).join("records/store.db"));
    let say = "'PRAGMA wal_checkpoint(TRUNCATE); PRAGMA integrity_check;'";
    let under = output_of(&format!(
        "flock -n {} sqlite3 {} {say}; echo exit=$?",
        shown.display(),
        main.display()
    ));
    let word = output_of(&format!(
        "{} status {}; echo exit=$?",
        env!("CARGO_BIN_EXE_tod"),
        shown.display()
    ));
    let bare = output_of(&format!("sqlite3 {} {say}; echo exit=$?", main.display()));
    let second = posts(&side, "plain-lease-b", 20, &mut fed);
    let again = rested(&side, Duration::from_secs(60));
    let line = document_line(&side);
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: lease: a service that runs, healthy {came} ms behind the start; 20 keys {first:?}; at \
         rest {rest:?}; the way on under flock on the data directory: {under:?}; the status word beside \
         the service: {:?}; the way on with no lease taken: {bare:?}; 20 keys behind it {second:?}; at \
         rest {again:?}; the document: {line}; {said}",
        word.replace(&shown.display().to_string(), "<data>")
    );
    let stopped = output_of(&format!(
        "flock -n {} sqlite3 {} {say}; echo exit=$?",
        shown.display(),
        main.display()
    ));
    let (process, came) = service(root, &side, None, &[]);
    let third = posts(&side, "plain-lease-c", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: lease: on the stopped root the way on under flock: {stopped:?}; the start behind it \
         healthy {came} ms on; five keys {third:?}; at rest {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn shown_line(unit: &Unit) -> String {
    let names = "ActiveState,SubState,Result,ExecMainCode,ExecMainStatus,NRestarts,MainPID";
    let (_, text) = ctl(&["show", &unit.name, "-p", names]);
    text.trim().replace('\n', " ")
}

fn main_pid(unit: &Unit) -> u32 {
    let shown = unit.show();
    let pid = shown.get("MainPID").and_then(|pid| pid.parse().ok());
    pid.unwrap_or(0)
}

fn manager_said(unit: &Unit, at: u64) -> Vec<(u64, String)> {
    let lines = unit.journal().into_iter();
    let behind = lines.filter(|(noted, _)| *noted + 5 >= at);
    behind
        .map(|(noted, said)| (noted.saturating_sub(at), said))
        .collect()
}

fn unit_settings(ends: &Path, each: u64) -> Vec<String> {
    let mut settings = vec![
        format!("TimeoutStopSec={}", knob("TOD_PLAIN_STOP_S", 30)),
        format!("Environment=TOD_SCRATCH_EACH_MS={each}"),
        "Environment=TOD_CLOCK_PASSES=1".to_owned(),
        format!(
            "ExecStopPost=/bin/sh -c 'echo \"${{SERVICE_RESULT}} ${{EXIT_CODE}} ${{EXIT_STATUS}}\" >> {}'",
            ends.display()
        ),
    ];
    if let Ok(more) = std::env::var("TOD_PLAIN_SETTINGS") {
        settings.extend(more.split(';').map(str::to_owned));
    }
    settings
}

fn ends_read(ends: &Path) -> String {
    let text = std::fs::read_to_string(ends).unwrap_or_default();
    text.trim().replace('\n', " | ")
}

fn managed(label: &str, kept: Option<&Path>) {
    if !manager() {
        return;
    }
    let each = knob("TOD_PLAIN_EACH_MS", 0);
    let gap = knob("TOD_PLAIN_GAP_MS", 400);
    let times = knob("TOD_PLAIN_TIMES", 2);
    let into = knob("TOD_PLAIN_INTO_MS", 1_500);
    let act = std::env::var("TOD_PLAIN_ACT").unwrap_or_else(|_| "stop".to_owned());
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let ends = held.root().join("ends");
    let settings = unit_settings(&ends, each);
    let on_disk = std::env::var_os("TOD_PLAIN_UNIT_FILE")
        .map(|_| std::env::current_exe().expect("the test binary's path"));
    let looks_at = std::env::var("TOD_PLAIN_LOOKS").unwrap_or_default();
    let looks_at: Vec<u64> = looks_at
        .split(',')
        .filter_map(|at| at.parse().ok())
        .collect();
    let mut linked = None;
    println!(
        "{label}: managed: the unit's settings: {settings:?}; a unit file on disk, linked into the \
         user's manager: {}",
        on_disk.is_some()
    );
    for time in 0..times {
        let (lines, from) = (side.lines(), Instant::now());
        let unit = on_disk.as_ref().map_or_else(
            || Unit::service("plain", &settings, root, &side),
            |exe| Unit::file_of(exe, &settings, root, &side),
        );
        if on_disk.is_some() {
            linked = Some(unit.name.clone());
        }
        let came = comes_inside(Duration::from_secs(120), || {
            side.lines() > lines && health_through(&side).is_ok()
        });
        let came_ms = from.elapsed().as_millis();
        let pid = main_pid(&unit);
        let core = core_line(pid);
        let ahead = posts(&side, &format!("plain-unit-{time}-a"), 4, &mut fed);
        let halt = AtomicBool::new(false);
        let prefix = format!("plain-unit-{time}-f");
        let (line, at, took, said, during, state, back, later, (taken, other)) =
            std::thread::scope(|scope| {
                let feeder = scope.spawn(|| feed(&side, &prefix, gap, &halt));
                std::thread::sleep(Duration::from_millis(into));
                let line = document_line(&side);
                let (lines, at, from) = (side.lines(), now_ms(), Instant::now());
                let during = scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(1_000));
                    (shown_line(&unit), health_of(root), document_line(&side))
                });
                let said = ctl(&[act.as_str(), &unit.name]);
                let took = from.elapsed().as_millis();
                let state = shown_line(&unit);
                let back = (act == "restart").then(|| {
                    let came = comes_inside(Duration::from_secs(120), || {
                        side.lines() > lines && health_through(&side).is_ok()
                    });
                    let on = from.elapsed().as_millis();
                    std::thread::sleep(Duration::from_millis(1_000));
                    (came, on, shown_line(&unit))
                });
                let behind = Instant::now();
                let mut later = Vec::new();
                for at in &looks_at {
                    let until = Duration::from_secs(*at);
                    std::thread::sleep(until.saturating_sub(behind.elapsed()));
                    later.push((*at, shown_line(&unit), health_of(root)));
                }
                halt.store(true, Ordering::SeqCst);
                let fed = feeder.join().expect("the feeder ends");
                let during = during.join().expect("the look ends");
                (line, at, took, said, during, state, back, later, fed)
            });
        let count = taken.len();
        fed.extend(taken);
        std::thread::sleep(Duration::from_millis(500));
        let last = (act == "restart").then(|| unit.stop());
        std::thread::sleep(Duration::from_millis(300));
        let (journal, notes) = (manager_said(&unit, at), passes_behind(&side, at));
        drop(unit);
        println!(
            "{label}: managed: {act} {time}: each run's first call lasts {each} ms; healthy={came} \
             {came_ms} ms behind the unit's start; pid {pid}, the limits file: {core}; four keys \
             {ahead:?}; a post each {gap} ms beside it (202, other) ({count}, {other}); {into} ms on \
             the document: {line}; systemctl {act} said {said:?} and took {took} ms; one second \
             into it (the unit, the health file, the document): {during:?}; the unit behind it: \
             {state}; for a restart (healthy, ms from the word, the unit one second on): {back:?}, \
             and the stop behind it took {last:?} ms; seconds behind the word's return (s, the \
             unit, the health file): {later:?}; what the manager gave its stop hook, one \
             line an end: {}; the manager's lines from the word on (ms, line): {journal:?}; notes \
             behind the word (ms on, note): {notes:?}",
            ends_read(&ends)
        );
    }
    if let Some(name) = linked {
        let unlinked = ctl(&["disable", "--runtime", &name]);
        println!(
            "{label}: managed: the unit file's link taken out of the manager: {}",
            unlinked.0
        );
    }
    let (process, came) = service(root, &side, None, &[]);
    let rest = rested(&side, Duration::from_secs(600));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: managed: the last start, a child of the test with its calls not slowed, healthy \
         {came} ms on; at rest {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn managed_core(label: &str) {
    if !manager() {
        return;
    }
    let forms = std::env::var("TOD_PLAIN_CORES").unwrap_or_else(|_| "0,infinity,unset".to_owned());
    for form in forms.split(',') {
        let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
        let (root, mut fed) = (case.root(), Vec::new());
        let side = Side::new(held.root(), root);
        let ends = held.root().join("ends");
        let mut settings = unit_settings(&ends, 0);
        settings.extend([
            "Restart=on-failure".to_owned(),
            "RestartSec=200ms".to_owned(),
        ]);
        if form != "unset" {
            settings.push(format!("LimitCORE={form}"));
        }
        let (lines, from) = (side.lines(), Instant::now());
        let unit = Unit::service("core", &settings, root, &side);
        let came = comes_inside(Duration::from_secs(120), || {
            side.lines() > lines && health_through(&side).is_ok()
        });
        let came_ms = from.elapsed().as_millis();
        let pid = main_pid(&unit);
        let core = core_line(pid);
        let first = posts(&side, &format!("plain-core-{form}-a"), 3, &mut fed);
        let rest = rested(&side, Duration::from_secs(60));
        let (lines, at, from) = (side.lines(), now_ms(), Instant::now());
        let sent = support::signal(pid, ABRT);
        let back = comes_inside(Duration::from_secs(60), || {
            let now = main_pid(&unit);
            now != 0 && now != pid && side.lines() > lines && health_through(&side).is_ok()
        });
        let on = from.elapsed().as_millis();
        let (state, next) = (shown_line(&unit), main_pid(&unit));
        std::thread::sleep(Duration::from_millis(2_000));
        let list = format!("coredumpctl list {pid} --no-pager --no-legend 2>&1 | tail -1");
        let stored = output_of(&list);
        let second = posts(&side, &format!("plain-core-{form}-b"), 3, &mut fed);
        let again = rested(&side, Duration::from_secs(60));
        let took = unit.stop();
        std::thread::sleep(Duration::from_millis(300));
        let journal = manager_said(&unit, at);
        drop(unit);
        println!(
            "{label}: managed-core: LimitCORE {form}: healthy={came} {came_ms} ms behind the unit's \
             start; pid {pid}, the limits file: {core}; three keys {first:?}; at rest {rest:?}; \
             SIGABRT sent={sent}; the manager's restart healthy={back} {on} ms on, the unit then: \
             {state}, pid {next}; coredumpctl for the first process: {stored:?}; three keys behind \
             it {second:?}; at rest {again:?}; systemctl stop took {took} ms; what the manager \
             gave its stop hook, one line an end: {}; the manager's lines from the signal on (ms, \
             line): {journal:?}; rows of {} keys: {}",
            ends_read(&ends),
            fed.len(),
            rows(root, &fed).line()
        );
        case.finish();
        held.finish();
    }
}

fn bare_fed(label: &str, kept: Option<&Path>) {
    let times = knob("TOD_PLAIN_TIMES", 20);
    let gap = knob("TOD_PLAIN_GAP_MS", 20);
    let every = knob("TOD_PLAIN_EVERY_MS", 500);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let (shown, main) = (data(root), data(root).join("records/store.db"));
    let chosen = std::env::var("TOD_PLAIN_SAY").unwrap_or_default();
    let say = match chosen.as_str() {
        "checkpoint" => "'PRAGMA wal_checkpoint(TRUNCATE);'",
        "check" => "'PRAGMA integrity_check;'",
        "quick" => "'PRAGMA quick_check;'",
        _ => "'PRAGMA wal_checkpoint(TRUNCATE); PRAGMA integrity_check;'",
    };
    let halt = AtomicBool::new(false);
    let (said, slowest, log, (taken, other)) = std::thread::scope(|scope| {
        let feeder = scope.spawn(|| feed(&side, "plain-bare-f", gap, &halt));
        let mut said = std::collections::BTreeMap::<String, u64>::new();
        let (mut slowest, mut log) = (0, Vec::new());
        for _ in 0..times {
            std::thread::sleep(Duration::from_millis(every));
            let ahead = std::fs::metadata(format!("{}-wal", main.display())).map(|log| log.len());
            let from = Instant::now();
            let out = output_of(&format!("sqlite3 {} {say}; echo exit=$?", main.display()));
            let took = from.elapsed().as_millis();
            slowest = slowest.max(took);
            let behind = std::fs::metadata(format!("{}-wal", main.display())).map(|log| log.len());
            log.push((ahead.unwrap_or(0), behind.unwrap_or(0), took));
            *said.entry(out.replace('\n', " ")).or_default() += 1;
        }
        halt.store(true, Ordering::SeqCst);
        let fed = feeder.join().expect("the feeder ends");
        (said, slowest, log, fed)
    });
    let count = taken.len();
    fed.extend(taken);
    let rest = rested(&side, Duration::from_secs(120));
    let line = document_line(&side);
    let ended_by = ended(process, support::SIGTERM);
    let word = output_of(&format!(
        "{} status {}; echo exit=$?",
        env!("CARGO_BIN_EXE_tod"),
        shown.display()
    ));
    println!(
        "{label}: bare-fed: a service that runs, healthy {came} ms behind the start; a post each {gap} \
         ms (202, other) ({count}, {other}); beside it {times} statements by the host's sqlite3 with \
         no lease taken ({say}), one each {every} ms, what each said and how often: {said:?}; the \
         slowest took {slowest} ms; the log's bytes and the statement's time (ahead, behind, ms) of \
         each: {log:?}; at rest {rest:?}; the \
         document: {line}; {ended_by}; the status word on the stopped root: {:?}",
        word.replace(&shown.display().to_string(), "<data>")
    );
    let (process, came) = service(root, &side, None, &[]);
    let third = posts(&side, "plain-bare-c", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: bare-fed: the start behind it healthy {came} ms on; five keys {third:?}; at rest \
         {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn held_ahead(label: &str, kept: Option<&Path>) {
    let hold = knob("TOD_PLAIN_HOLD_S", 12);
    let kind = std::env::var("TOD_PLAIN_HOLDER").unwrap_or_else(|_| "read".to_owned());
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let first = posts(&side, "plain-held-a", 20, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let shown = data(root);
    let statement = if kind == "read" {
        "BEGIN; SELECT count(*) FROM sqlite_master;"
    } else {
        "SELECT 1;"
    };
    let line = format!(
        "(echo '{statement}'; sleep {hold}) | sqlite3 {}/spool/spool.db 2>&1",
        shown.display()
    );
    let mut holder = Command::new("/bin/sh");
    holder.arg("-c").arg(&line).stdin(Stdio::null());
    holder.stdout(Stdio::piped()).stderr(Stdio::piped());
    let (holder, from) = (holder.spawn().expect("the holder runs"), Instant::now());
    std::thread::sleep(Duration::from_millis(700));
    let second = posts(&side, "plain-held-b", 5, &mut fed);
    let again = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    let binary = env!("CARGO_BIN_EXE_tod");
    let by_word = |word: &str| {
        let line = format!("{binary} {word} {}; echo exit=$?", shown.display());
        output_of(&line).replace(&shown.display().to_string(), "<data>")
    };
    let (at, word, status) = (
        from.elapsed().as_millis(),
        by_word("replace-spool"),
        by_word("status"),
    );
    let names = output_of(&format!("ls {}", shown.display())).replace('\n', " ");
    let out = holder.wait_with_output().expect("the holder ends");
    let held_for = from.elapsed().as_millis();
    let out = String::from_utf8_lossy(&out.stdout)
        .trim()
        .replace('\n', " ");
    let (later, then) = (by_word("replace-spool"), by_word("status"));
    println!(
        "{label}: held-ahead: a service that runs, healthy {came} ms behind the start; 20 keys {first:?}; \
         at rest {rest:?}; the host's sqlite3 opens the spool's main file beside the service and \
         holds it ({kind}: {statement}) for {hold} s; five keys beside the holder {second:?}; at \
         rest {again:?}; {said}; {at} ms behind the holder's start the word: {word:?}; the status \
         word: {status:?}; under data: {names}; the holder ended {held_for} ms behind its start \
         and said {out:?}; the word then: {later:?}; the status word then: {then:?}"
    );
    let (process, came) = service(root, &side, None, &[]);
    let third = posts(&side, "plain-held-c", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: held-ahead: the start behind it healthy {came} ms on; five keys {third:?}; at rest \
         {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn aside_leased(label: &str, kept: Option<&Path>) {
    let times = knob("TOD_PLAIN_TIMES", 10);
    let gap = knob("TOD_PLAIN_GAP_MS", 10);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let first = posts(&side, "plain-aside-a", 20, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let shown = data(root);
    let copy = |name: &str| {
        let (to, from) = (held.root().join(name), Instant::now());
        let line = format!(
            "flock -n {d} cp -a --reflink=auto {d} {}; echo exit=$?",
            to.display(),
            d = shown.display()
        );
        let said = output_of(&line).replace('\n', " ");
        (said, from.elapsed().as_micros(), to.exists())
    };
    let against = |name: &str| {
        let line = format!(
            "diff -rq {} {} > /dev/null 2>&1 && echo same || echo differs",
            held.root().join(name).display(),
            shown.display()
        );
        output_of(&line)
    };
    let quiet = copy("aside-live-rest");
    let halt = AtomicBool::new(false);
    let (live, (taken, other)) = std::thread::scope(|scope| {
        let feeder = scope.spawn(|| feed(&side, "plain-aside-f", gap, &halt));
        let mut live = Vec::new();
        for nth in 0..times {
            std::thread::sleep(Duration::from_millis(200));
            live.push(copy(&format!("aside-live-{nth}")));
        }
        halt.store(true, Ordering::SeqCst);
        (live, feeder.join().expect("the feeder ends"))
    });
    let count = taken.len();
    fed.extend(taken);
    let again = rested(&side, Duration::from_secs(120));
    let said = ended(process, support::SIGTERM);
    let stopped = copy("aside-stopped");
    let ahead = against("aside-stopped");
    let word = output_of(&format!(
        "{} status {}; echo exit=$?",
        env!("CARGO_BIN_EXE_tod"),
        shown.display()
    ));
    let behind = against("aside-stopped");
    println!(
        "{label}: aside-leased: a service that runs, healthy {came} ms behind the start; 20 keys \
         {first:?}; at rest {rest:?}; the whole data directory copied by reference under flock with \
         no wait, beside the service at rest (said, us, a copy stands): {quiet:?}; beside the \
         service under a post each {gap} ms (202, other) ({count}, {other}): {live:?}; at rest \
         {again:?}; {said}; on the stopped root: {stopped:?}; the root against the copy: {ahead}; \
         the first status word behind it: {:?}; the root against the copy then: {behind}",
        word.replace(&shown.display().to_string(), "<data>")
    );
    let (process, came) = service(root, &side, None, &[]);
    let third = posts(&side, "plain-aside-c", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: aside-leased: the start behind it healthy {came} ms on; five keys {third:?}; at rest \
         {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn step_unit(label: &str, kept: Option<&Path>) {
    if !manager() {
        return;
    }
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let store = data(root).join("records/store.db");
    let layout = || output_of(&format!("od -An -tu1 -j60 -N4 {}", store.display()));
    let cached = || output_of(&format!("fincore --noheadings -o RES {}", store.display()));
    let size = std::fs::metadata(&store).map_or(0, |held| held.len());
    out_of_cache(&[&data(root)]);
    let before = (layout(), cached());
    let side = Side::new(held.root(), root);
    let ends = held.root().join("ends");
    let settings = unit_settings(&ends, 0);
    let exe = std::env::current_exe().expect("the test binary's path");
    let (lines, at, from) = (side.lines(), now_ms(), Instant::now());
    let unit = Unit::file_of(&exe, &settings, root, &side);
    let asked = from.elapsed().as_millis();
    let (mut active, mut healthy, mut looks, mut next) = (None, None, Vec::new(), 0);
    while healthy.is_none() && from.elapsed() < Duration::from_secs(900) {
        let shown = shown_line(&unit);
        let on = from.elapsed();
        if active.is_none() && shown.contains("ActiveState=active") {
            active = Some(on.as_millis());
        }
        if side.lines() > lines && health_through(&side).is_ok() {
            healthy = Some(on.as_millis());
        }
        if on.as_secs() >= next || healthy.is_some() {
            next = on.as_secs() + 10;
            looks.push(format!(
                "{} s: {shown}; the health file {}; start lines {}; cached {}",
                on.as_secs(),
                health_of(root),
                side.lines() - lines,
                cached()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let raised = layout();
    let two = posts(&side, "plain-step-unit", 2, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let line = document_line(&side);
    let took = unit.stop();
    std::thread::sleep(Duration::from_millis(300));
    let (state, journal, name) = (
        shown_line(&unit),
        manager_said(&unit, at),
        unit.name.clone(),
    );
    drop(unit);
    let unlinked = ctl(&["disable", "--runtime", &name]);
    println!(
        "{label}: step-unit: a copy by reference of the kept root, its record store {size} bytes; the \
         unit's settings {settings:?}, a unit file on disk linked into the user's manager; ahead of \
         the start (the layout bytes, cached) {before:?}; systemctl start with no block returned \
         {asked} ms on; the manager first read the unit active {active:?} ms behind the start; the \
         service answered its health {healthy:?} ms behind the start; the layout bytes then \
         {raised}; looks: {looks:?}; two keys {two:?}; at rest {rest:?}; the document: {line}; \
         systemctl stop took {took} ms, the unit then: {state}; what the manager gave its stop \
         hook: {}; the manager's lines (ms from the start, line): {journal:?}; the link taken \
         out: {}; rows of {} keys: {}",
        ends_read(&ends),
        unlinked.0,
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn tried(root: &Path, side: &Side, limit: Duration) -> (Option<Child>, String) {
    let (lines, seen, from) = (side.lines(), side.text("err").len(), Instant::now());
    let mut process = spawned(root, side, None, &[]);
    let mut left = None;
    while left.is_none() && from.elapsed() < limit {
        left = process.try_wait().expect("the child's status reads");
        if left.is_none() && side.lines() > lines && health_through(side).is_ok() {
            let took = from.elapsed().as_millis();
            return (Some(process), format!("healthy {took} ms on"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let took = from.elapsed().as_millis();
    let err = side.text("err");
    let err = err.get(seen..).unwrap_or("").trim().to_owned();
    let shown = data(root).display().to_string();
    let said = match left {
        Some(status) => format!("the start left by itself {took} ms on, {}", told(status)),
        None => format!("no health inside {limit:?}; {}", ended(process, KILL)),
    };
    let said = format!(
        "{said}; standard error {:?}; the health file {}",
        err.replace(&shown, "<data>"),
        health_of(root)
    );
    (None, said)
}

fn aside_bare(label: &str, kept: Option<&Path>) {
    let times = knob("TOD_PLAIN_TIMES", 6);
    let gap = knob("TOD_PLAIN_GAP_MS", 10);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let root = case.root();
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let mut ahead = Vec::new();
    let first = posts(&side, "plain-bare-aside-a", 20, &mut ahead);
    let rest = rested(&side, Duration::from_secs(60));
    let shown = data(root);
    let halt = AtomicBool::new(false);
    let stamped = || {
        let mut taken = Vec::new();
        for nth in 0_u64.. {
            if halt.load(Ordering::SeqCst) {
                break;
            }
            let id = format!("plain-bare-aside-f-{nth}");
            if matches!(side.call(&post("/v1/intake", &event(&id))), Ok((202, _))) {
                taken.push((id, now_ms()));
            }
            std::thread::sleep(Duration::from_millis(gap));
        }
        taken
    };
    let (copies, taken) = std::thread::scope(|scope| {
        let feeder = scope.spawn(stamped);
        let mut copies = Vec::new();
        for nth in 0..times {
            std::thread::sleep(Duration::from_millis(300));
            let (to, from) = (held.root().join(format!("bare-{nth}")), Instant::now());
            let began = now_ms();
            let line = format!(
                "cp -a --reflink=auto {} {}; echo exit=$?",
                shown.display(),
                to.display()
            );
            let said = output_of(&line).replace('\n', " ");
            copies.push((said, from.elapsed().as_micros(), began));
        }
        halt.store(true, Ordering::SeqCst);
        (copies, feeder.join().expect("the feeder ends"))
    });
    let again = rested(&side, Duration::from_secs(120));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: aside-bare: a service that runs, healthy {came} ms behind the start; 20 keys \
         {first:?}; at rest {rest:?}; then a post each {gap} ms, {} answered 202, and \
         beside it {times} copies of the whole data directory by reference with no lease taken \
         (said, us, began at ms): {copies:?}; at rest {again:?}; {said}",
        taken.len()
    );
    let live = held.root().join("live-root-moved-away");
    std::fs::rename(&shown, &live).expect("the stopped root is moved away");
    let binary = env!("CARGO_BIN_EXE_tod");
    for nth in 0..times {
        let copy = held.root().join(format!("bare-{nth}"));
        let names = output_of(&format!(
            "cd {} && find . -type f -printf '%p=%s '",
            copy.display()
        ));
        let lay = format!(
            "cp -a --reflink=auto {} {}; echo exit=$?",
            copy.display(),
            shown.display()
        );
        let laid = output_of(&lay);
        let (process, start) = tried(root, &side, Duration::from_secs(120));
        let up = process.is_some();
        let life = process.map(|process| {
            let mut new = Vec::new();
            let two = posts(&side, &format!("plain-bare-aside-n{nth}"), 2, &mut new);
            let rest = rested(&side, Duration::from_secs(120));
            let line = document_line(&side);
            (two, rest, line, ended(process, support::SIGTERM))
        });
        let began = copies[usize::try_from(nth).unwrap_or(0)].2;
        let answered_ahead: Vec<String> = taken
            .iter()
            .filter(|(_, at)| *at < began)
            .map(|(id, _)| id.clone())
            .collect();
        let all: Vec<String> = taken.iter().map(|(id, _)| id.clone()).collect();
        let held_rows = up.then(|| {
            (
                rows(root, &ahead).line(),
                answered_ahead.len(),
                rows(root, &answered_ahead).line(),
                all.len(),
                rows(root, &all).line(),
            )
        });
        let check = output_of(&format!(
            "sqlite3 {}/records/store.db 'PRAGMA quick_check;'; echo exit=$?",
            shown.display()
        ));
        let word = output_of(&format!(
            "{binary} status {}; echo exit=$?",
            shown.display()
        ));
        println!(
            "{label}: aside-bare: copy {nth}: laid in the root's place: {laid:?}; a \
             start over it: {start}; two new keys, at rest, the document, the end: {life:?}; the \
             20 keys answered at rest ahead of every copy (rows); the keys of the feed answered \
             ahead of this copy's start (count, rows); every key of the feed (count, rows): \
             {held_rows:?}; the host's quick check of the record \
             store then: {:?}; the status word then: {:?}; the copy's files {names}",
            check.replace('\n', " "),
            word.replace(&shown.display().to_string(), "<data>")
        );
        std::fs::remove_dir_all(&shown).expect("the laid copy is removed");
    }
    std::fs::rename(&live, &shown).expect("the stopped root is laid back");
    case.finish();
    held.finish();
}

fn status_twice(label: &str, kept: Option<&Path>) {
    let wait = knob("TOD_PLAIN_WAIT_S", 65);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let first = posts(&side, "plain-status-a", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    let shown = data(root);
    let sums = || {
        output_of(&format!(
            "cd {} && find . -type f | sort | while read f; do echo \"$f $(stat -c %s \"$f\") \
             $(sha256sum \"$f\" | cut -c1-16)\"; done",
            shown.display()
        ))
    };
    let word = || {
        let line = format!(
            "{} status {}; echo exit=$?",
            env!("CARGO_BIN_EXE_tod"),
            shown.display()
        );
        let said = output_of(&line).replace(&shown.display().to_string(), "<data>");
        said.replace('\n', " | ")
    };
    let moved = |ahead: &str, behind: &str| -> Vec<String> {
        let name = |line: &str| line.split(' ').next().unwrap_or("").to_owned();
        let other = behind
            .lines()
            .filter(|line| !ahead.lines().any(|held| held == *line));
        let gone = ahead
            .lines()
            .filter(|line| !behind.lines().any(|held| name(held) == name(line)));
        other
            .map(str::to_owned)
            .chain(gone.map(|line| format!("gone: {line}")))
            .collect()
    };
    let mut listed = vec![sums()];
    let mut words = Vec::new();
    for nth in 0..4 {
        if nth == 2 {
            std::thread::sleep(Duration::from_secs(wait));
        }
        words.push(word());
        listed.push(sums());
    }
    println!(
        "{label}: status-twice: a service healthy {came} ms behind the start; five keys {first:?}; at rest \
         {rest:?}; {said}; the files under data ahead of the first word: {:?}",
        listed[0].replace('\n', " | ")
    );
    for (nth, said) in words.iter().enumerate() {
        println!(
            "{label}: status-twice: word {} ({} s of wait ahead of word 3): {said}; files that read \
             otherwise behind it: {:?}",
            nth + 1,
            wait,
            moved(&listed[nth], &listed[nth + 1])
        );
    }
    let (process, came) = service(root, &side, None, &[]);
    let two = posts(&side, "plain-status-b", 2, &mut fed);
    let rest = rested(&side, Duration::from_secs(60));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: status-twice: the start behind the words healthy {came} ms on; two keys {two:?}; at \
         rest {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

#[test]
fn the_service_of_this_tree_is_started_stopped_and_ended_as_a_child_of_the_test() {
    let label = "plain";
    if std::env::var_os("TOD_PLAIN_WALK").is_none() {
        return;
    }
    let kept = std::env::var_os("TOD_PLAIN_ROOT").map(std::path::PathBuf::from);
    let kept = kept.as_deref();
    let chosen = std::env::var("TOD_PLAIN_ROWS").unwrap_or_else(|_| "limit-alone".to_owned());
    println!(
        "{label}: the host's core pattern: {:?}",
        output_of("cat /proc/sys/kernel/core_pattern")
    );
    for row in chosen.split(',') {
        match row {
            "limit-alone" => limit_alone(label),
            "ends" => ends(label, kept),
            "suspended" => suspended(label),
            "core-key" => core_key(label),
            "stand" | "held" => stands(label, row, kept),
            "waits" => waits(label, kept),
            "works" => works(label, kept),
            "step-term" | "step-int" => step(label, row, kept),
            "lease" => lease(label),
            "managed" => managed(label, kept),
            "managed-core" => managed_core(label),
            "bare-fed" => bare_fed(label, kept),
            "held-ahead" => held_ahead(label, kept),
            "aside-leased" => aside_leased(label, kept),
            "aside-bare" => aside_bare(label, kept),
            "step-unit" => step_unit(label, kept),
            "status-twice" => status_twice(label, kept),
            "stops" => stops(label, kept),
            "streams" => streams(label, kept),
            "unit-stops" => unit_stops(label, kept),
            "unit-streams" => unit_streams(label, kept),
            "unit-step-stop" => unit_step_stop(label, kept),
            "refused" => refused(label, kept),
            "put-back" => put_back(label, kept),
            "judged" => judged(label, kept),
            "unit-mark" => unit_mark(label, kept),
            "failed-laying" => failed_laying(label, kept),
            "log-bound" => log_bound(label, kept),
            "bound-posts" => bound_posts(label, kept),
            "unit-laying" => unit_laying(label, kept),
            "seconds-hold" => seconds_hold(label, kept),
            "runbook-play" => runbook_play(label, kept),
            "first-day" => first_day(label, kept),
            "lay-back" => lay_back(label, kept),
            "mark-cuts" => mark_cuts(label, kept),
            "pass-times" => pass_times(label, kept),
            "file-lag" => file_lag(label, kept),
            other => panic!("no such row: {other}"),
        }
    }
}

fn stop_signal() -> i32 {
    match std::env::var("TOD_PLAIN_SIGNAL").as_deref() {
        Ok("INT") => INT,
        _ => support::SIGTERM,
    }
}

fn owner_of(pid: u32) -> String {
    output_of(&format!(
        "stat -c %U /proc/{pid}/environ /proc/{pid}/mem 2>&1 | tr '\\n' ' '"
    ))
}

const SIGNALS: [(i32, &str); 4] = [
    (support::SIGTERM, "SIGTERM"),
    (INT, "SIGINT"),
    (KILL, "SIGKILL"),
    (ABRT, "SIGABRT"),
];

fn stops(label: &str, kept: Option<&Path>) {
    let limits = std::env::var("TOD_PLAIN_LIMITS").unwrap_or_else(|_| "unlimited,0".to_owned());
    for limit in limits.split(',') {
        let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
        let (root, mut fed) = (case.root(), Vec::new());
        laid(root, kept);
        let side = Side::new(held.root(), root);
        let core = (limit != "inherited").then_some(limit);
        for (signal, name) in SIGNALS {
            let (lines, seen) = (side.lines(), side.text("err").len());
            let (process, came) = service(root, &side, core, &[]);
            let pid = process.id();
            let keys = posts(&side, &format!("served-{limit}-{name}"), 3, &mut fed);
            let rest = rested(&side, Duration::from_secs(90));
            let (limits, owner, health) = (core_line(pid), owner_of(pid), health_of(root));
            let said = ended(process, signal);
            let err = side.text("err");
            println!(
                "{label}: stops: core limit {limit}, {name}: healthy {came} ms behind the start; three \
                 keys {keys:?}; at rest {rest:?}; the limits file: {limits}; the owner of the \
                 process's environ and mem files: {owner}; the health file {health}; {said}; the \
                 health file behind it {}; start lines of this life {}; standard error of this \
                 life: {:?}",
                health_of(root),
                side.lines() - lines,
                &err[seen.min(err.len())..]
            );
        }
        let (process, came) = service(root, &side, core, &[]);
        let rest = rested(&side, Duration::from_secs(120));
        let said = ended(process, support::SIGTERM);
        println!(
            "{label}: stops: core limit {limit}: the last start healthy {came} ms on; at rest {rest:?}; \
             {said}; standard output whole: {:?}; rows of {} keys: {}",
            side.text("out"),
            fed.len(),
            rows(root, &fed).line()
        );
        case.finish();
        held.finish();
    }
}

type Chunks = Vec<(u128, String)>;

fn chunks_of(
    mut from: impl std::io::Read + Send + 'static,
    mut copy: Option<std::fs::File>,
    began: Instant,
) -> std::thread::JoinHandle<Chunks> {
    std::thread::spawn(move || {
        use std::io::Write;
        let (mut chunks, mut buffer) = (Vec::new(), [0_u8; 4096]);
        while let Ok(count) = from.read(&mut buffer) {
            if count == 0 {
                break;
            }
            if let Some(copy) = copy.as_mut() {
                let _ = copy.write_all(&buffer[..count]);
            }
            let text = String::from_utf8_lossy(&buffer[..count]).into_owned();
            chunks.push((began.elapsed().as_micros(), text));
        }
        chunks
    })
}

fn streams(label: &str, kept: Option<&Path>) {
    let lives: [(i32, i32, u64, Option<u64>); 5] = [
        (support::SIGTERM, INT, 0, None),
        (INT, support::SIGTERM, 200, None),
        (support::SIGTERM, support::SIGTERM, 900, None),
        (INT, INT, 0, None),
        (
            support::SIGTERM,
            INT,
            100,
            Some(knob("TOD_PLAIN_EARLY_MS", 40)),
        ),
    ];
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    for (nth, (first, second, gap, early)) in lives.into_iter().enumerate() {
        let (exe, line, named) = program(root, &side);
        let mut command = Command::new(exe);
        command.args(line).envs(named).current_dir(root);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (lines, began) = (side.lines(), Instant::now());
        let mut process = command.spawn().expect("the child runs");
        let pid = process.id();
        let out = process.stdout.take().expect("the child's standard output");
        let err = process.stderr.take().expect("the child's standard error");
        let out = chunks_of(out, Some(file(&side, "out")), began);
        let err = chunks_of(err, None, began);
        let ahead = if let Some(early) = early {
            std::thread::sleep(Duration::from_millis(early));
            format!("no wait for a healthy start, the stops {early} ms behind the spawn")
        } else {
            let came = comes_inside(Duration::from_secs(120), || {
                side.lines() > lines && health_through(&side).is_ok()
            });
            let healthy = began.elapsed().as_millis();
            let keys = posts(&side, &format!("served-streams-{nth}"), 3, &mut fed);
            let rest = rested(&side, Duration::from_secs(90));
            format!(
                "healthy={came} {healthy} ms behind the spawn; three keys {keys:?}; at rest {rest:?}"
            )
        };
        let health = health_of(root);
        let at = began.elapsed().as_micros();
        let sent = support::signal(pid, first);
        std::thread::sleep(Duration::from_millis(gap));
        let again = support::signal(pid, second);
        let status = process.wait().expect("the child is reaped");
        let gone = began.elapsed().as_micros();
        let (out, err) = (out.join(), err.join());
        println!(
            "{label}: streams: life {nth}: {ahead}; the health file {health}; signal {first} \
             sent={sent} {at} us behind the spawn, signal {second} sent={again} {gap} ms on; the \
             process ended {gone} us behind the spawn; {}; the health file behind it {}; standard \
             output by read (us behind the spawn, bytes): {:?}; standard error by read: {:?}",
            told(status),
            health_of(root),
            out.unwrap_or_default(),
            err.unwrap_or_default()
        );
    }
    let (process, came) = service(root, &side, None, &[]);
    let rest = rested(&side, Duration::from_secs(120));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: streams: the last start healthy {came} ms on; at rest {rest:?}; {said}; rows of {} \
         keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn file_unit(hint: &str, settings: &[String], root: &Path, side: &Side) -> Unit {
    let exe = std::env::current_exe().expect("the test binary's path");
    Unit::file_named(hint, &exe, settings, root, side)
}

fn stored(pid: u32) -> String {
    output_of(&format!(
        "coredumpctl list {pid} --no-pager --no-legend 2>&1 | tail -1"
    ))
}

fn down(unit: &Unit, limit: Duration) -> bool {
    comes_inside(limit, || {
        let shown = shown_line(unit);
        shown.contains("ActiveState=inactive") || shown.contains("ActiveState=failed")
    })
}

fn unit_stops(label: &str, kept: Option<&Path>) {
    if !manager() {
        return;
    }
    let cores = std::env::var("TOD_PLAIN_CORES").unwrap_or_else(|_| "infinity,0".to_owned());
    for kill in ["SIGTERM", "SIGINT"] {
        for form in cores.split(',') {
            let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
            let (root, mut fed) = (case.root(), Vec::new());
            laid(root, kept);
            let side = Side::new(held.root(), root);
            let ends = held.root().join("ends");
            let mut settings = unit_settings(&ends, 0);
            settings.push(format!("KillSignal={kill}"));
            settings.push(format!("LimitCORE={form}"));
            let hint = format!("{}-{form}", kill.to_lowercase());
            let mut linked = String::new();
            for act in ["stop", "KILL", "ABRT"] {
                let (lines, at, from) = (side.lines(), now_ms(), Instant::now());
                let unit = file_unit(&hint, &settings, root, &side);
                linked.clone_from(&unit.name);
                let came = comes_inside(Duration::from_secs(120), || {
                    side.lines() > lines && health_through(&side).is_ok()
                });
                let came_ms = from.elapsed().as_millis();
                let pid = main_pid(&unit);
                let (limits, owner) = (core_line(pid), owner_of(pid));
                let keys = posts(&side, &format!("served-unit-{hint}-{act}"), 3, &mut fed);
                let rest = rested(&side, Duration::from_secs(90));
                let from = Instant::now();
                let said = if act == "stop" {
                    ctl(&["stop", &unit.name]).0
                } else {
                    ctl(&["kill", &format!("--signal={act}"), &unit.name]).0
                };
                let ended = down(&unit, Duration::from_secs(60));
                let took = from.elapsed().as_millis();
                let state = shown_line(&unit);
                std::thread::sleep(Duration::from_millis(2_000));
                let (core, journal) = (stored(pid), manager_said(&unit, at));
                drop(unit);
                println!(
                    "{label}: unit-stops: KillSignal={kill} LimitCORE={form}, {act}: healthy={came} \
                     {came_ms} ms behind the unit's start; pid {pid}, the limits file: {limits}; the \
                     owner of the process's environ and mem files: {owner}; three keys {keys:?}; at \
                     rest {rest:?}; the word said={said}, the unit down={ended} {took} ms on: {state}; \
                     coredumpctl for the process: {core:?}; what the manager gave its stop hook, one \
                     line an end: {}; the health file {}; the manager's lines (ms from the start, \
                     line): {journal:?}",
                    ends_read(&ends),
                    health_of(root)
                );
            }
            let unlinked = ctl(&["disable", "--runtime", &linked]);
            let (process, came) = service(root, &side, None, &[]);
            let rest = rested(&side, Duration::from_secs(120));
            let said = ended(process, support::SIGTERM);
            println!(
                "{label}: unit-stops: KillSignal={kill} LimitCORE={form}: the link taken out: {}; the \
                 last start, a plain child, healthy {came} ms on; at rest {rest:?}; {said}; standard \
                 output whole: {:?}; standard error whole: {:?}; rows of {} keys: {}",
                unlinked.0,
                side.text("out"),
                side.text("err"),
                fed.len(),
                rows(root, &fed).line()
            );
            case.finish();
            held.finish();
        }
    }
}

fn health_text(root: &Path) -> String {
    std::fs::read_to_string(root.join("var/tod/health.json"))
        .unwrap_or_else(|error| format!("not read: {error}"))
}

fn journal_of(name: &str) -> String {
    output_of(&format!(
        "journalctl --user -u {name} --no-pager -o json \
         --output-fields=MESSAGE,_PID,_STREAM_ID,_TRANSPORT,PRIORITY,__REALTIME_TIMESTAMP"
    ))
}

fn unit_streams(label: &str, kept: Option<&Path>) {
    if !manager() {
        return;
    }
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let root = case.root();
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let ends = held.root().join("ends");
    let mut settings = unit_settings(&ends, 0);
    settings.push("StandardOutput=journal".to_owned());
    settings.push("StandardError=journal".to_owned());
    let mark = root.join("var/tod/restoring");
    let lives = [
        ("two", "stop", "INT", 200_u64),
        ("back", "kill --signal=INT", "TERM", 0),
        ("mark", "", "", 0),
    ];
    for (hint, first, second, gap) in lives {
        let marked = hint == "mark";
        if marked {
            std::fs::write(&mark, "").expect("the mark is laid");
        }
        let from = Instant::now();
        let unit = file_unit(&format!("journal-{hint}"), &settings, root, &side);
        let came = comes_inside(Duration::from_secs(60), || {
            let read = health_of(root);
            read.starts_with("healthy/") || (marked && read.starts_with("unhealthy/"))
        });
        let came_ms = from.elapsed().as_millis();
        std::thread::sleep(Duration::from_millis(500));
        let (pid, health, state) = (main_pid(&unit), health_text(root), shown_line(&unit));
        let from = Instant::now();
        let said = if marked {
            (true, true)
        } else {
            let one = shell(&format!(
                "systemctl --user --no-block {first} {}",
                unit.name
            ));
            std::thread::sleep(Duration::from_millis(gap));
            let two = ctl(&["kill", &format!("--signal={second}"), &unit.name]).0;
            (one, two)
        };
        let ended = down(&unit, Duration::from_secs(60));
        let took = from.elapsed().as_millis();
        std::thread::sleep(Duration::from_millis(1_000));
        let (behind, lines, name) = (shown_line(&unit), journal_of(&unit.name), unit.name.clone());
        drop(unit);
        let unlinked = ctl(&["disable", "--runtime", &name]);
        println!(
            "{label}: unit-streams: life {hint}: both streams to the journal; the mark of a root under \
             restore laid={marked}; the health file told={came} {came_ms} ms behind the unit's start; \
             half a second on: pid {pid}, the unit {state}, the health file's bytes {health:?}; the \
             words ({first:?}, then signal {second:?} {gap} ms on) said={said:?}; the unit \
             down={ended} {took} ms on: {behind}; the health file's bytes behind it {:?}; what the \
             manager gave its stop hook: {}; the link taken out: {}; the unit's journal by entry: \
             {lines}",
            health_text(root),
            ends_read(&ends),
            unlinked.0
        );
        if marked {
            std::fs::remove_file(&mark).expect("the mark is taken away");
        }
    }
    let (process, came) = service(root, &side, None, &[]);
    let rest = rested(&side, Duration::from_secs(120));
    let (health, said) = (health_text(root), ended(process, support::SIGTERM));
    println!(
        "{label}: unit-streams: the last start, a plain child, healthy {came} ms on; at rest {rest:?}; \
         the health file's bytes {health:?}; {said}; the health file's bytes behind the stop {:?}",
        health_text(root)
    );
    case.finish();
    held.finish();
}

fn unit_step_stop(label: &str, kept: Option<&Path>) {
    if !manager() {
        return;
    }
    let at = knob("TOD_PLAIN_STEP_AT_MS", 2_000);
    let kill = if stop_signal() == INT {
        "SIGINT"
    } else {
        "SIGTERM"
    };
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let store = data(root).join("records/store.db");
    let layout = || output_of(&format!("od -An -tu1 -j60 -N4 {}", store.display()));
    let size = std::fs::metadata(&store).map_or(0, |held| held.len());
    out_of_cache(&[&data(root)]);
    let before = layout();
    let side = Side::new(held.root(), root);
    let ends = held.root().join("ends");
    let mut settings = unit_settings(&ends, 0);
    settings.push(format!("KillSignal={kill}"));
    let (lines, began, from) = (side.lines(), now_ms(), Instant::now());
    let unit = file_unit("step-stop", &settings, root, &side);
    std::thread::sleep(Duration::from_millis(at));
    let pid = main_pid(&unit);
    let ahead = format!(
        "pid {pid}, the unit {}, the health file's bytes {:?}, start lines {}",
        shown_line(&unit),
        health_text(root),
        side.lines() - lines
    );
    let from_stop = Instant::now();
    let said = shell(&format!("systemctl --user --no-block stop {}", unit.name));
    let mut looks = Vec::new();
    let ended = comes_inside(Duration::from_secs(1_200), || {
        let on = from_stop.elapsed().as_secs();
        if on / 20 >= looks.len() as u64 {
            looks.push(format!(
                "{on} s: {}; the health file {}; start lines {}",
                shown_line(&unit),
                health_of(root),
                side.lines() - lines
            ));
        }
        let shown = shown_line(&unit);
        shown.contains("ActiveState=inactive") || shown.contains("ActiveState=failed")
    });
    let took = from_stop.elapsed().as_millis();
    let whole = from.elapsed().as_millis();
    std::thread::sleep(Duration::from_millis(1_000));
    let (state, journal, name) = (
        shown_line(&unit),
        manager_said(&unit, began),
        unit.name.clone(),
    );
    drop(unit);
    let unlinked = ctl(&["disable", "--runtime", &name]);
    println!(
        "{label}: unit-step-stop: a copy by reference of the kept root, its record store {size} bytes, \
         out of the cache; the unit's settings {settings:?}; the layout bytes ahead {before}; {at} ms \
         behind the unit's start: {ahead}; systemctl stop with no block said={said}; the unit \
         down={ended} {took} ms behind the word, {whole} ms behind the start: {state}; what the \
         manager gave its stop hook: {}; start lines {}; standard error: {:?}; the layout bytes {}; \
         the health file's bytes {:?}; the core list for the process: {:?}; looks: {looks:?}; the \
         manager's lines (ms from the start, line): {journal:?}; the link taken out: {}",
        ends_read(&ends),
        side.lines() - lines,
        side.text("err"),
        layout(),
        health_text(root),
        stored(pid),
        unlinked.0
    );
    let (process, came) = service_within(root, &side, None, &[], Duration::from_secs(900));
    let raised = layout();
    let two = posts(&side, "served-step-stop", 2, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let said = ended_by(process);
    println!(
        "{label}: unit-step-stop: the start behind it, a plain child, healthy {came} ms on; the layout \
         bytes {raised}; two keys {two:?}; at rest {rest:?}; {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn ended_by(process: Child) -> String {
    ended(process, support::SIGTERM)
}

fn refused(label: &str, kept: Option<&Path>) {
    let goals = knob("TOD_PLAIN_GOALS", 1_000);
    let wait = knob("TOD_PLAIN_WAIT_MS", 0);
    let times = knob("TOD_PLAIN_TIMES", 2);
    let senders = knob("TOD_PLAIN_SENDERS", 8);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let mark = held.root().join("refuse");
    let env = [("TOD_SCRATCH_REFUSE", mark.display().to_string())];
    for time in 0..times {
        let (mut process, came) = service(root, &side, None, &env);
        let pid = process.id();
        std::fs::write(&mark, "").expect("the mark is laid");
        let from = Instant::now();
        let (mut taken, mut other) = (0, 0);
        std::thread::scope(|scope| {
            let each = goals / senders;
            let sent: Vec<_> = (0..senders)
                .map(|nth| {
                    let side = &side;
                    scope.spawn(move || {
                        let mut ids = Vec::new();
                        let prefix = format!("served-refused-{time}-{nth}");
                        let counts = posts(side, &prefix, each, &mut ids);
                        (counts, ids)
                    })
                })
                .collect();
            for sender in sent {
                let ((took, not), ids) = sender.join().expect("the sender ends");
                taken += took;
                other += not;
                fed.extend(ids);
            }
        });
        let fed_ms = from.elapsed().as_millis();
        std::thread::sleep(Duration::from_millis(wait));
        let (line, health) = (document_line(&side), health_of(root));
        let from = Instant::now();
        let sent = support::signal(pid, stop_signal());
        let status = loop {
            if let Some(status) = process.try_wait().expect("the child's status reads") {
                break status;
            }
            std::thread::sleep(Duration::from_micros(200));
        };
        let gone = from.elapsed().as_micros();
        println!(
            "{label}: refused: life {time}: healthy {came} ms behind the start; the mark laid, so each \
             submit is refused; {goals} goals by {senders} senders (202, other) ({taken}, {other}) in \
             {fed_ms} ms; {wait} ms on the document: {line}; the health file {health}; signal {} \
             sent={sent}; gone {gone} us on; {}; open tasks behind it: {}",
            stop_signal(),
            told(status),
            rows(root, &fed).line()
        );
    }
    std::fs::remove_file(&mark).expect("the mark is taken away");
    let (process, came) = service(root, &side, None, &env);
    let rest = rested(&side, Duration::from_secs(900));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: refused: the last start, no submit refused, healthy {came} ms on; at rest {rest:?}; \
         {said}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn sums_of(dir: &Path) -> Vec<String> {
    let line = format!(
        "cd {} && find . -type f | sort | while IFS= read -r f; do printf '%s %s %s\\n' \"$f\" \
         \"$(stat -c %s \"$f\")\" \"$(sha256sum < \"$f\" | cut -c1-16)\"; done",
        dir.display()
    );
    output_of(&line).lines().map(str::to_owned).collect()
}

fn moved(from: &[String], to: &[String]) -> String {
    let gone = from.iter().filter(|line| !to.contains(line));
    let new = to.iter().filter(|line| !from.contains(line));
    let gone: Vec<String> = gone.map(|line| format!("-{line}")).collect();
    let new: Vec<String> = new.map(|line| format!("+{line}")).collect();
    if gone.is_empty() && new.is_empty() {
        format!("no file differs ({} files)", to.len())
    } else {
        format!("{gone:?} {new:?}")
    }
}

fn stands_in(dir: &Path) -> String {
    output_of(&format!(
        "ls -la --time-style=+%T {} 2>&1 | awk 'NR>1 {{printf \"%s:%s:%s \", $7, $1, $5}}'",
        dir.display()
    ))
}

fn put_back(label: &str, kept: Option<&Path>) {
    let marked = knob("TOD_PLAIN_MARK", 1) == 1;
    let inside = knob("TOD_PLAIN_INSIDE_MS", 0);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (tod, data) = (root.join("var/tod"), data(root));
    let (process, came) = service_within(root, &side, None, &[], Duration::from_secs(900));
    let keys = posts(&side, "put-back-a", 10, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let said = ended(process, support::SIGTERM);
    let tag = now_ms();
    let aside = tod.join(format!("data.aside-{tag}"));
    let away = tod.join(format!("data.away-{tag}"));
    let mark = tod.join("restoring");
    let shown = |path: &Path| path.display().to_string();
    let ahead = sums_of(&data);
    let copied = output_of(&format!(
        "flock -n {0} cp -a --reflink=auto {0} {1}; echo exit=$?",
        shown(&data),
        shown(&aside)
    ));
    let copy = sums_of(&aside);
    if marked {
        std::fs::write(&mark, "").expect("the mark is laid");
    }
    let moved_away = output_of(&format!(
        "mv {} {}; echo exit=$?",
        shown(&data),
        shown(&away)
    ));
    let from = Instant::now();
    let mut laying = None;
    let laid_said = if inside == 0 {
        output_of(&format!(
            "cp -a --reflink=auto {} {}; echo exit=$?",
            shown(&aside),
            shown(&data)
        ))
    } else {
        let mut command = if std::env::var_os("TOD_PLAIN_LAY_SYNC").is_some() {
            let hold = knob("TOD_PLAIN_LAY_HOLD_S", 0);
            let (first, flag, last) = if hold == 0 {
                ("", "oflag=dsync", String::new())
            } else {
                let last = format!(
                    "; sleep {hold}; find . -type f -name '*-wal' | sort | while IFS= read -r f; do \
                     dd if=\"$f\" of={}/\"$f\" bs=1M status=none; done",
                    shown(&data)
                );
                ("! -name '*-wal'", "", last)
            };
            let script = format!(
                "umask 077; mkdir {1} && cd {0} && find . -type f {first} | sort | while IFS= read -r \
                 f; do mkdir -p \"$(dirname {1}/\"$f\")\"; dd if=\"$f\" of={1}/\"$f\" bs=1M {flag} \
                 status=none; done{last}",
                shown(&aside),
                shown(&data)
            );
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg(script);
            command
        } else {
            let mut command = Command::new("cp");
            command
                .args(["-a", "--reflink=never"])
                .arg(&aside)
                .arg(&data);
            command
        };
        let mut child = command
            .stdin(Stdio::null())
            .spawn()
            .expect("the laying runs");
        std::thread::sleep(Duration::from_millis(inside));
        let runs = child
            .try_wait()
            .expect("the laying's status reads")
            .is_none();
        laying = Some(child);
        format!("by bytes, {inside} ms in flight at the start, still running={runs}")
    };
    let stood = (
        stands_in(&tod),
        stands_in(&data),
        format!(
            "{} and blobs held {} and spool held {}",
            stands_in(&data.join("records")),
            stands_in(&data.join("blobs")),
            stands_in(&data.join("spool"))
        ),
    );
    let word = binary(root, &["status"]);
    let (process, start) = tried(root, &side, Duration::from_secs(60));
    let health = health_text(root);
    let still = laying.as_mut().map(|laying| {
        let ran = laying.try_wait().expect("the laying's status reads");
        (from.elapsed().as_millis(), ran.is_none())
    });
    println!(
        "{label}: put-back: the laying behind the start's answer (ms behind its own start, still \
         running): {still:?}"
    );
    println!(
        "{label}: put-back: mark={marked} inside={inside}: the first life healthy {came} ms on; ten keys \
         {keys:?}; at rest {rest:?}; {said}; the files under data: {ahead:?}; the copy aside under the \
         lease: {copied:?}; the copy against the root: {}; the mark laid={marked}; the move away: \
         {moved_away:?}; the laying: {laid_said}; at the start var/tod held {}, data held {}, records \
         held {}; the status word ahead of the start: {word}; the start: {start}; the health file's \
         bytes {health:?}",
        moved(&ahead, &copy),
        stood.0,
        stood.1,
        stood.2
    );
    let came_up = process.is_some();
    if let Some(process) = process {
        let line = document_line(&side);
        let beside = posts(&side, "put-back-inside", 3, &mut fed);
        let laying_end = laying.take().map(|mut laying| {
            let status = laying.wait().expect("cp is reaped");
            (from.elapsed().as_millis(), status.code())
        });
        let then = document_line(&side);
        let later = posts(&side, "put-back-behind", 3, &mut fed);
        std::thread::sleep(Duration::from_millis(1_000));
        let last = document_line(&side);
        let said = ended(process, support::SIGTERM);
        println!(
            "{label}: put-back: the start served inside the laying: the document: {line}; three keys \
             {beside:?}; the laying ended (ms behind its start, code) {laying_end:?}; the document \
             then: {then}; three keys {later:?}; one second on: {last}; {said}; the health file's \
             bytes {:?}",
            health_text(root)
        );
    }
    let laying_end = laying.take().map(|mut laying| {
        let status = laying.wait().expect("cp is reaped");
        (from.elapsed().as_millis(), status.code())
    });
    let (root_now, word) = (sums_of(&data), binary(root, &["status"]));
    if marked {
        std::fs::remove_file(&mark).expect("the mark is taken away");
    }
    let store = data.join("records/store.db");
    let checked = output_of(&format!(
        "sqlite3 {} 'PRAGMA integrity_check;' 2>&1 | head -5 | tr '\\n' '|'",
        shown(&store)
    ));
    let behind = sums_of(&data);
    let (process, start) = tried(root, &side, Duration::from_secs(120));
    let health = health_text(root);
    let ended_line = process.map_or_else(
        || "no process to stop".to_owned(),
        |process| {
            let keys = posts(&side, "put-back-b", 5, &mut fed);
            let rest = rested(&side, Duration::from_secs(120));
            format!(
                "five keys {keys:?}; at rest {rest:?}; {}",
                ended(process, support::SIGTERM)
            )
        },
    );
    println!(
        "{label}: put-back: mark={marked} inside={inside}: the first start came up={came_up}; the \
         laying's end where it still ran (ms, code) {laying_end:?}; data against the copy aside as \
         first read: {}; the status word, the mark still standing={marked}: {word}; the mark taken \
         away; the engine's integrity check by the host's sqlite3: {checked:?}; data against the \
         copy behind the check: {}; the start behind it: {start}; the health file's bytes \
         {health:?}; {ended_line}; the copy aside against its first read: {}; the directory moved \
         away against the root as it stood: {}; var/tod holds {}; rows of {} keys: {}",
        moved(&copy, &root_now),
        moved(&copy, &behind),
        moved(&copy, &sums_of(&aside)),
        moved(&ahead, &sums_of(&away)),
        stands_in(&tod),
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn judged(label: &str, kept: Option<&Path>) {
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let root = case.root();
    laid(root, kept);
    let side = Side::new(held.root(), root);
    for (signal, name) in [(support::SIGTERM, "SIGTERM"), (INT, "SIGINT")] {
        let (exe, line, named) = program(root, &side);
        let mut command = Command::new(exe);
        command.args(line).envs(named).current_dir(root);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let began = Instant::now();
        let mut process = command.spawn().expect("the child runs");
        let pid = process.id();
        let out = process.stdout.take().expect("the child's standard output");
        let err = process.stderr.take().expect("the child's standard error");
        let (out, err) = (chunks_of(out, None, began), chunks_of(err, None, began));
        let came = comes_inside(Duration::from_secs(20), || {
            let read = health_of(root);
            read.starts_with("healthy/") && read.ends_with("alive=true")
        });
        let healthy = began.elapsed().as_millis();
        std::thread::sleep(Duration::from_millis(500));
        let from = Instant::now();
        let sent = support::signal(pid, signal);
        let mut status = None;
        while status.is_none() && from.elapsed() < Duration::from_secs(20) {
            status = process.try_wait().expect("the child's status reads");
            std::thread::sleep(Duration::from_millis(1));
        }
        let gone = from.elapsed().as_millis();
        let ended = status.map_or_else(
            || {
                let killed = support::signal(pid, KILL);
                let status = process.wait().expect("the child is reaped");
                format!(
                    "no end inside 20 s; SIGKILL sent={killed}; {}",
                    told(status)
                )
            },
            told,
        );
        println!(
            "{label}: judged: {name}: the health file healthy={came} {healthy} ms behind the spawn; \
             half a second on signal {signal} sent={sent}; {gone} ms on: {ended}; standard output by \
             read (us behind the spawn, bytes): {:?}; standard error by read: {:?}; the health file \
             {}",
            out.join().unwrap_or_default(),
            err.join().unwrap_or_default(),
            health_of(root)
        );
    }
    case.finish();
    held.finish();
}

fn unit_mark(label: &str, kept: Option<&Path>) {
    if !manager() {
        return;
    }
    let watch = knob("TOD_PLAIN_WATCH_S", 8);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let keys = posts(&side, "unit-mark-a", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(90));
    let said = ended(process, support::SIGTERM);
    let mark = root.join("var/tod/restoring");
    std::fs::write(&mark, "").expect("the mark is laid");
    let ends = held.root().join("ends");
    let settings = unit_settings(&ends, 0);
    let (lines, at, from) = (side.lines(), now_ms(), Instant::now());
    let unit = file_unit("mark", &settings, root, &side);
    let mut looks = Vec::new();
    for second in 1..=watch {
        std::thread::sleep(Duration::from_secs(second).saturating_sub(from.elapsed()));
        looks.push(format!(
            "{second} s: {}; the health file {}",
            shown_line(&unit),
            health_of(root)
        ));
    }
    let refused = side.text("err").lines().count();
    let removed = Instant::now();
    std::fs::remove_file(&mark).expect("the mark is taken away");
    let came_up = comes_inside(Duration::from_secs(20), || {
        side.lines() > lines && health_through(&side).is_ok()
    });
    let came_ms = removed.elapsed().as_millis();
    let state = shown_line(&unit);
    let behind = posts(&side, "unit-mark-b", 5, &mut fed);
    let again = rested(&side, Duration::from_secs(30));
    let word = ctl(&["start", &unit.name]);
    std::thread::sleep(Duration::from_millis(1_500));
    let (worded, health) = (shown_line(&unit), health_of(root));
    let later = posts(&side, "unit-mark-c", 3, &mut fed);
    let later_rest = rested(&side, Duration::from_secs(30));
    let took = unit.stop();
    std::thread::sleep(Duration::from_millis(500));
    let journal = manager_said(&unit, at);
    let count = |word: &str| {
        journal
            .iter()
            .filter(|(_, line)| line.contains(word))
            .count()
    };
    let counts = (
        count("Scheduled restart job"),
        count("Failed with result"),
        count("Start request repeated too quickly"),
        count("Started"),
    );
    let last: Vec<&(u64, String)> = journal.iter().rev().take(8).collect();
    let name = unit.name.clone();
    drop(unit);
    let unlinked = ctl(&["disable", "--runtime", &name]);
    println!(
        "{label}: unit-mark: the unit's settings {settings:?}; a first life by a plain child healthy \
         {came} ms on, five keys {keys:?}, at rest {rest:?}, {said}; the mark laid and the unit \
         started; looks: {looks:?}; lines on standard error by then: {refused}; the mark taken away \
         {watch} s behind the unit's start; healthy by itself={came_up} {came_ms} ms behind the \
         removal, the unit then: {state}; five keys {behind:?}; at rest {again:?}; systemctl start \
         said {word:?}, 1.5 s on the unit: {worded}, the health file {health}; three keys {later:?}; \
         at rest {later_rest:?}; systemctl stop took {took} ms; what the manager gave its stop hook, \
         one line an end: {}; the manager's lines by kind (scheduled restarts, failed results, \
         start limit, started): {counts:?}; its last eight lines, newest first: {last:?}; the link \
         taken out: {}; rows of {} keys: {}",
        ends_read(&ends),
        unlinked.0,
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn failed_laying(label: &str, kept: Option<&Path>) {
    let way = std::env::var("TOD_PLAIN_FAIL").unwrap_or_else(|_| "source".to_owned());
    let budget = knob("TOD_PLAIN_BUDGET_MIB", 400);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (tod, data) = (root.join("var/tod"), data(root));
    let (process, came) = service_within(root, &side, None, &[], Duration::from_secs(900));
    let keys = posts(&side, "failed-laying-a", 10, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let said = ended(process, support::SIGTERM);
    let tag = now_ms();
    let aside = tod.join(format!("data.aside-{tag}"));
    let away = tod.join(format!("data.away-{tag}"));
    let mark = tod.join("restoring");
    let shown = |path: &Path| path.display().to_string();
    let run =
        |line: String| output_of(&format!("{line}; echo exit=$?")).replace(&shown(&tod), "<tod>");
    let ahead = sums_of(&data);
    let copied = run(format!(
        "flock -n {0} cp -a --reflink=auto {0} {1}",
        shown(&data),
        shown(&aside)
    ));
    let copy = sums_of(&aside);
    std::fs::write(&mark, "").expect("the mark is laid");
    if way == "move" {
        std::fs::write(&away, "").expect("a file stands at the name of the move");
    }
    let moved_away = run(format!("mv {} {}", shown(&data), shown(&away)));
    let laying = match way.as_str() {
        "source" => run(format!(
            "cp -a --reflink=auto {}.gone {}",
            shown(&aside),
            shown(&data)
        )),
        "empty" => {
            let pattern = std::env::var("TOD_PLAIN_EMPTY").unwrap_or_else(|_| "*-wal".to_owned());
            run(format!(
                "umask 077; mkdir {1} && cd {0} && find . -type f | sort | while IFS= read -r f; do \
                 mkdir -p \"$(dirname {1}/\"$f\")\"; case \"$f\" in {pattern}) : > {1}/\"$f\" ;; *) dd \
                 if=\"$f\" of={1}/\"$f\" bs=1M status=none ;; esac; done; echo \"the laying wrote \
                 no byte of the files named {pattern}\" >&2; false",
                shown(&aside),
                shown(&data)
            ))
        }
        "cut" => run(format!(
            "umask 077; left=$(({budget} * 1048576)); mkdir {1} && cd {0} && find . -type f | sort | \
             while IFS= read -r f; do mkdir -p \"$(dirname {1}/\"$f\")\"; size=$(stat -c %s \"$f\"); \
             if [ \"$size\" -le \"$left\" ]; then dd if=\"$f\" of={1}/\"$f\" bs=1M status=none; \
             left=$((left - size)); else head -c \"$left\" \"$f\" > {1}/\"$f\"; left=0; fi; done; \
             echo 'the laying wrote its budget of bytes and no byte more' >&2; false",
            shown(&aside),
            shown(&data)
        )),
        _ => run(format!(
            "cp -a --reflink=auto {} {}",
            shown(&aside),
            shown(&data)
        )),
    };
    let stood = (stands_in(&tod), sums_of(&data));
    let word_marked = binary(root, &["status"]);
    let (process, start_marked) = tried(root, &side, Duration::from_secs(60));
    assert!(process.is_none(), "a start beside the mark leaves");
    let unchanged = moved(&stood.1, &sums_of(&data));
    std::fs::remove_file(&mark).expect("the mark is taken away");
    let word = binary(root, &["status"]);
    let (process, start) = tried(root, &side, Duration::from_secs(60));
    let health = health_text(root);
    let served = process.map_or_else(
        || "no process".to_owned(),
        |process| {
            let line = document_line(&side);
            let keys = posts(&side, "failed-laying-b", 3, &mut fed);
            let rest = rested(&side, Duration::from_secs(60));
            let said = ended(process, support::SIGTERM);
            format!("the document: {line}; three keys {keys:?}; at rest {rest:?}; {said}")
        },
    );
    println!(
        "{label}: failed-laying: {way}: the first life healthy {came} ms on; ten keys {keys:?}; at rest \
         {rest:?}; {said}; the copy aside under the lease: {copied:?}, against the root: {}; the mark \
         laid; the move away: {moved_away:?}; the laying: {laying:?}; var/tod then held {}; data then \
         against the copy aside: {}; beside the mark the status word: {word_marked}; the start: \
         {start_marked}; data behind both: {unchanged}; the mark taken away; the status word: {word}; \
         the start: {start}; the health file's bytes {health:?}; {served}; data then against the copy \
         aside: {}; var/tod holds {}; rows of the {} keys answered so far, read where data stands and \
         a status word ends at status 0: {}",
        moved(&ahead, &copy),
        stood.0,
        moved(&copy, &stood.1),
        moved(&copy, &sums_of(&data)),
        stands_in(&tod),
        fed.len(),
        if binary(root, &["status"]).starts_with("code=Some(0)") {
            rows(root, &fed).line()
        } else {
            "not read".to_owned()
        }
    );
    std::fs::write(&mark, "").expect("the mark is laid again");
    let failed = tod.join(format!("data.failed-{tag}"));
    let again = run(format!(
        "if [ -e {0} ]; then mv {0} {1}; fi; cp -a --reflink=auto {2} {0}",
        shown(&data),
        shown(&failed),
        shown(&aside)
    ));
    std::fs::remove_file(&mark).expect("the mark is taken away again");
    let (process, start) = tried(root, &side, Duration::from_secs(120));
    let ended_line = process.map_or_else(
        || "no process to stop".to_owned(),
        |process| {
            let keys = posts(&side, "failed-laying-c", 5, &mut fed);
            let rest = rested(&side, Duration::from_secs(120));
            format!(
                "five keys {keys:?}; at rest {rest:?}; {}",
                ended(process, support::SIGTERM)
            )
        },
    );
    println!(
        "{label}: failed-laying: {way}: the way back under the mark (what stands at data moved to a \
         name of its own, the copy aside laid by reference): {again:?}; the start behind the removal: \
         {start}; {ended_line}; the copy aside against its first read: {}; var/tod holds {}; rows of {} \
         keys: {}",
        moved(&copy, &sums_of(&aside)),
        stands_in(&tod),
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn log_bound(label: &str, kept: Option<&Path>) {
    let goals = knob("TOD_PLAIN_GOALS", 12_000);
    let hold = knob("TOD_PLAIN_HOLD_S", 90);
    let senders = knob("TOD_PLAIN_SENDERS", 8);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let main = data(root).join("records/store.db");
    let log = || std::fs::metadata(format!("{}-wal", main.display())).map_or(0, |log| log.len());
    let reader = format!(
        "(printf 'BEGIN;\\nSELECT count(*) FROM sqlite_master;\\n'; sleep {hold}) | sqlite3 {}",
        main.display()
    );
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(reader).stdin(Stdio::null());
    let mut reader = command
        .stdout(Stdio::null())
        .spawn()
        .expect("the reader runs");
    let reader_pid = reader.id();
    std::thread::sleep(Duration::from_millis(500));
    let (from, halt) = (Instant::now(), AtomicBool::new(false));
    let (mut taken, mut other, mut looks, mut word) = (0, 0, Vec::new(), None);
    std::thread::scope(|scope| {
        let ender = scope.spawn(move || {
            let after = knob("TOD_PLAIN_END_READER_S", 0);
            if after == 0 {
                return "no signal was sent to the reader's engine".to_owned();
            }
            std::thread::sleep(Duration::from_secs(after));
            let signal = std::env::var("TOD_PLAIN_END_SIGNAL");
            let signal = signal.unwrap_or_else(|_| "TERM".to_owned());
            let line = format!("pkill -{signal} -P {reader_pid} sqlite3; echo exit=$?");
            let said = output_of(&line);
            format!(
                "the reader's engine was sent {signal} {} ms on: {said:?}",
                from.elapsed().as_millis()
            )
        });
        let each = goals / senders;
        let sent: Vec<_> = (0..senders)
            .map(|nth| {
                let side = &side;
                scope.spawn(move || {
                    let mut ids = Vec::new();
                    let counts = posts(side, &format!("log-bound-{nth}"), each, &mut ids);
                    (counts, ids, from.elapsed().as_millis())
                })
            })
            .collect();
        let watcher = scope.spawn(|| {
            let (mut looks, mut word) = (Vec::new(), None);
            while !halt.load(Ordering::SeqCst) {
                let on = from.elapsed().as_secs();
                let size = log();
                looks.push(format!(
                    "{on} s: the log {size} bytes; the health file {}; the document: {}",
                    health_of(root),
                    document_line(&side)
                ));
                if word.is_none() && size >= 256 << 20 {
                    word = Some((on, binary(root, &["status"])));
                }
                std::thread::sleep(Duration::from_secs(3));
            }
            (looks, word)
        });
        let mut ends = Vec::new();
        for sender in sent {
            let ((took, not), ids, at) = sender.join().expect("the sender ends");
            taken += took;
            other += not;
            fed.extend(ids);
            ends.push(at);
        }
        let gone = reader.wait().expect("the reader is reaped");
        looks.push(format!(
            "the senders ended {ends:?} ms on; the reader ended {} ms on with {gone:?}",
            from.elapsed().as_millis()
        ));
        looks.push(ender.join().expect("the ender ends"));
        std::thread::sleep(Duration::from_secs(9));
        halt.store(true, Ordering::SeqCst);
        let (seen, said) = watcher.join().expect("the watcher ends");
        looks.extend(seen);
        word = said;
    });
    let rest = rested(&side, Duration::from_secs(900));
    let (size, err) = (log(), side.text("err"));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: log-bound: healthy {came} ms behind the start; a reader of the host's sqlite3 holds one \
         read of the record store open for {hold} s; {goals} goals by {senders} senders (202, other) \
         ({taken}, {other}); the status word at the first look with the log at 256 MiB or more (s, \
         word): {word:?}; at rest behind the reader {rest:?}; the log then {size} bytes; standard \
         error whole: {err:?}; {said}; rows of {} keys: {}; looks: {looks:?}",
        fed.len(),
        rows(root, &fed).line()
    );
    case.finish();
    held.finish();
}

fn sized(id: &str, body: usize) -> Vec<u8> {
    let text = "b".repeat(body);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    envelope.into_bytes()
}

type Told = (Vec<String>, std::collections::BTreeMap<String, u64>, u128);

/// Posts `count` envelopes with `body` bytes of text one behind the other and stops behind `give_up`
/// answers in a row that are not 202. Returns the keys answered 202, the count of each answer and the
/// slowest call in ms.
fn told_posts(side: &Side, prefix: &str, count: u64, body: usize, give_up: u64) -> Told {
    let (mut taken, mut answers) = (Vec::new(), std::collections::BTreeMap::new());
    let (mut slowest, mut row) = (0, 0);
    for nth in 0..count {
        let id = format!("{prefix}-{nth}");
        let from = Instant::now();
        let answer = match side.call(&post("/v1/intake", &sized(&id, body))) {
            Ok((code, body)) => format!("{code} with {} bytes", body.len()),
            Err(cause) => cause,
        };
        slowest = slowest.max(from.elapsed().as_millis());
        if answer.starts_with("202 ") {
            taken.push(id);
            row = 0;
        } else {
            row += 1;
        }
        *answers.entry(answer).or_insert(0) += 1;
        if row >= give_up {
            break;
        }
    }
    (taken, answers, slowest)
}

fn bound_posts(label: &str, kept: Option<&Path>) {
    let goals = knob("TOD_PLAIN_GOALS", 12_000);
    let hold = knob("TOD_PLAIN_HOLD_S", 600);
    let senders = knob("TOD_PLAIN_SENDERS", 8);
    let each_wave = knob("TOD_PLAIN_WAVE", 200);
    let every = knob("TOD_PLAIN_EVERY_S", 20);
    let watch = knob("TOD_PLAIN_WATCH_S", 10);
    let fill = knob("TOD_PLAIN_FILL", 0);
    let fill_body = usize::try_from(knob("TOD_PLAIN_FILL_BODY", 1_048_300)).expect("a body length");
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (process, came) = service(root, &side, None, &[]);
    let pid = process.id();
    let main = data(root).join("records/store.db");
    let spool = data(root).join("spool/spool.db");
    let size = |path: String| std::fs::metadata(path).map_or(0, |file| file.len());
    let log = || size(format!("{}-wal", main.display()));
    let spooled = || {
        (
            size(spool.display().to_string()),
            size(format!("{}-wal", spool.display())),
        )
    };
    let page = output_of(&format!(
        "od -A n -t u1 -j 16 -N 2 {} | tr -s ' '",
        spool.display()
    ));
    let reader = format!(
        "(printf 'BEGIN;\\nSELECT count(*) FROM sqlite_master;\\n'; sleep {hold}) | sqlite3 {}",
        main.display()
    );
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(reader).stdin(Stdio::null());
    let mut reader = command
        .stdout(Stdio::null())
        .spawn()
        .expect("the reader runs");
    std::thread::sleep(Duration::from_millis(500));
    let (from, halt) = (Instant::now(), AtomicBool::new(false));
    let aged = || {
        let read = side.call(&get("/v1/health")).ok();
        let read =
            read.and_then(|(_, body)| serde_json::from_slice::<serde_json::Value>(&body).ok());
        read.map_or_else(
            || "unread".to_owned(),
            |read| {
                let age = read["host_ms"]
                    .as_u64()
                    .map(|at| now_ms().saturating_sub(at));
                format!(
                    "made {age:?} ms ago, passes {}, unread {}",
                    read["passes"], read["sources"][0]["unread"]
                )
            },
        )
    };
    let look = || {
        format!(
            "{} s: the log {} bytes; the spool's file and log {:?}; the health file {}; standard error \
             {} bytes; the process stands={}; the document, {}: {}",
            from.elapsed().as_secs(),
            log(),
            spooled(),
            health_of(root),
            side.text("err").len(),
            Path::new(&format!("/proc/{pid}")).exists(),
            aged(),
            document_line(&side)
        )
    };
    let (mut lines, mut looks) = (Vec::new(), Vec::new());
    std::thread::scope(|scope| {
        let each = goals / senders;
        let sent: Vec<_> = (0..senders)
            .map(|nth| {
                let side = &side;
                let prefix = format!("bound-posts-first-{nth}");
                scope.spawn(move || told_posts(side, &prefix, each, 64, u64::MAX))
            })
            .collect();
        let watcher = scope.spawn(|| {
            let mut looks = Vec::new();
            while !halt.load(Ordering::SeqCst) {
                looks.push(look());
                std::thread::sleep(Duration::from_secs(watch));
            }
            looks.push(look());
            looks
        });
        for sender in sent {
            let (ids, answers, slowest) = sender.join().expect("the sender ends");
            fed.extend(ids);
            lines.push(format!(
                "first posts: {answers:?}, slowest {slowest} ms, ended {} ms on",
                from.elapsed().as_millis()
            ));
        }
        let reached = comes_inside(Duration::from_secs(180), || log() >= 256 << 20);
        lines.push(format!(
            "the log at 256 MiB or more={reached} {} ms on",
            from.elapsed().as_millis()
        ));
        let end = Duration::from_secs(hold);
        let (mut nth, mut filled) = (0_u64, fill == 0);
        while from.elapsed() + Duration::from_secs(3) < end {
            nth += 1;
            let on = from.elapsed().as_millis();
            if !filled && nth > 2 {
                filled = true;
                let each = fill / senders;
                let fills: Vec<_> = (0..senders)
                    .map(|nth| {
                        let side = &side;
                        let prefix = format!("bound-posts-fill-{nth}");
                        scope.spawn(move || {
                            let said = told_posts(side, &prefix, each, fill_body, 5);
                            (said, from.elapsed().as_millis())
                        })
                    })
                    .collect();
                for sender in fills {
                    let ((ids, answers, slowest), at) = sender.join().expect("the sender ends");
                    lines.push(format!(
                        "fill from {on} ms, {} keys taken: {answers:?}, slowest {slowest} ms, ended \
                         {at} ms on; the spool's file and log then {:?}",
                        ids.len(),
                        spooled()
                    ));
                    fed.extend(ids);
                }
                continue;
            }
            let prefix = format!("bound-posts-wave-{nth}");
            let (ids, answers, slowest) = told_posts(&side, &prefix, each_wave, 64, u64::MAX);
            fed.extend(ids);
            lines.push(format!(
                "wave {nth} from {on} ms: {answers:?}, slowest {slowest} ms, ended {} ms on; the log \
                 {} bytes; the spool's file and log {:?}",
                from.elapsed().as_millis(),
                log(),
                spooled()
            ));
            let left = end.saturating_sub(from.elapsed() + Duration::from_secs(3));
            std::thread::sleep(left.min(Duration::from_secs(every)));
        }
        let gone = reader.wait().expect("the reader is reaped");
        let behind = Instant::now();
        lines.push(format!(
            "the reader ended {} ms on with {gone:?}",
            from.elapsed().as_millis()
        ));
        for (nth, wait) in [1_u64, 4, 10, 15, 30, 60].into_iter().enumerate() {
            std::thread::sleep(Duration::from_secs(wait));
            let on = behind.elapsed().as_millis();
            let prefix = format!("bound-posts-behind-{nth}");
            let (ids, answers, slowest) = told_posts(&side, &prefix, each_wave, 64, u64::MAX);
            fed.extend(ids);
            lines.push(format!(
                "behind the reader, from {on} ms: {answers:?}, slowest {slowest} ms; the log {} \
                 bytes; the spool's file and log {:?}; the document: {}",
                log(),
                spooled(),
                document_line(&side)
            ));
        }
        halt.store(true, Ordering::SeqCst);
        looks = watcher.join().expect("the watcher ends");
    });
    let rest = rested(&side, Duration::from_secs(knob("TOD_PLAIN_REST_S", 1_800)));
    let (last, err) = (look(), side.text("err"));
    let word = binary(root, &["status"]);
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: bound-posts: healthy {came} ms behind the start; the spool's page size bytes \
         {page:?}; a reader of the host's sqlite3 holds one read of the record store open for {hold} \
         s; {goals} first posts by {senders} senders, then waves of {each_wave} every {every} s; a \
         fill of at most {fill} posts of {fill_body} bytes; at rest behind the last wave {rest:?}; \
         the last look: {last}; the status word beside the service: {word}; standard error whole: \
         {err:?}; {said}; {} keys answered 202",
        fed.len()
    );
    for line in &lines {
        println!("{label}: bound-posts: {line}");
    }
    for look in &looks {
        println!("{label}: bound-posts: look: {look}");
    }
    if knob("TOD_PLAIN_REPLACE", 0) > 0 {
        let listed = || {
            output_of(&format!(
                "cd {} && for d in spool*; do find \"$d\" -maxdepth 1 -printf '%p %s bytes; '; done; \
                 df -B1 --output=used . | tail -1",
                data(root).display()
            ))
        };
        let before = listed();
        let from = Instant::now();
        let word = binary(root, &["replace-spool"]);
        let took = from.elapsed().as_millis();
        let behind = listed();
        let status = binary(root, &["status"]);
        println!(
            "{label}: bound-posts: the replacement word behind the service's end: under data ahead of \
             it, with the volume's used bytes: {before}; the word inside {took} ms: {word}; under data \
             behind it: {behind}; the status word: {status}"
        );
        let (process, came) = service(root, &side, None, &[]);
        let (ids, answers, slowest) =
            told_posts(&side, "bound-posts-replaced", each_wave, 64, u64::MAX);
        fed.extend(ids);
        let rest = rested(&side, Duration::from_secs(600));
        let document = document_line(&side);
        let said = ended(process, support::SIGTERM);
        println!(
            "{label}: bound-posts: the start behind the word healthy {came} ms on; {each_wave} posts \
             {answers:?}, slowest {slowest} ms; at rest {rest:?}; the spool's file and log {:?}; the \
             document: {document}; {said}; under data: {}",
            spooled(),
            listed()
        );
    }
    println!(
        "{label}: bound-posts: rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    for line in granted_again(root) {
        println!("{label}: bound-posts: a record that names a task granted more than once: {line}");
    }
    case.finish();
    held.finish();
}

/// `traced_task` returns the ID of the first `Running` task put on the last matching line of the trace file.
fn traced_task(trace: &Path) -> Option<String> {
    let said = std::fs::read_to_string(trace).unwrap_or_default();
    let running = said.lines().rev().find_map(|line| {
        let puts = line.split("task ").skip(1);
        let mut ids = puts.filter(|put| put.contains(" Running "));
        ids.next().and_then(|put| put.split(' ').next())
    });
    running.map(str::to_owned)
}

/// `granted_again` returns each record of `root`, with its version, whose text names a task whose fencing token
/// is above 1, cut to 1,500 characters.
fn granted_again(root: &Path) -> Vec<String> {
    let opened = tod::stores::open_on(&data(root), tod::load::host_clock());
    let opened = opened.expect("the stores open");
    let tasks = support::tasks(&opened.records);
    let again = tasks.iter().filter(|task| task.fencing_token.get() > 1);
    let again: Vec<(String, String)> = again
        .map(|task| (task.id.to_string(), format!("{:?}", task.id)))
        .collect();
    let mut said = Vec::new();
    for kind in support::versioned(&opened.records) {
        for row in kind {
            let text = format!("{row:?}");
            let names = |(shown, debug): &(String, String)| {
                text.contains(shown.as_str()) || text.contains(debug.as_str())
            };
            if again.iter().any(names) {
                said.push(text.chars().take(1_500).collect());
            }
        }
    }
    said
}

/// `rows_or_refusal` reports a store-open failure for any panic that unwinds from `rows(root, fed).line()`.
fn rows_or_refusal(root: &Path, fed: &[String]) -> String {
    let read = std::panic::catch_unwind(|| rows(root, fed).line());
    read.unwrap_or_else(|_| "the stores did not open for the read of the rows".to_owned())
}

/// `clocked` treats each run of exactly 13 ASCII digits as a millisecond timestamp and formats its signed offset
/// from `zero`.
fn clocked(line: &str, zero: u64) -> String {
    let (mut said, mut digits) = (String::new(), String::new());
    let close = |digits: &mut String, said: &mut String| {
        match digits.parse::<u64>() {
            Ok(at) if digits.len() == 13 => {
                let on = i128::from(at) - i128::from(zero);
                said.push_str(&format!("{on:+}ms"));
            }
            _ => said.push_str(digits),
        }
        digits.clear();
    };
    for letter in line.chars() {
        if letter.is_ascii_digit() {
            digits.push(letter);
        } else {
            close(&mut digits, &mut said);
            said.push(letter);
        }
    }
    close(&mut digits, &mut said);
    said
}

/// `seconds_hold` uses `scratch-held` as the signal to start timing the hold.
fn seconds_hold(label: &str, kept: Option<&Path>) {
    let hold = knob("TOD_PLAIN_HOLD_MS", 5_000);
    let turns = knob("TOD_PLAIN_TURNS", 6);
    let turn_ms = knob("TOD_PLAIN_TURN_MS", 500);
    let ahead = knob("TOD_PLAIN_AHEAD", 3);
    let after = knob("TOD_PLAIN_AFTER_S", 45);
    let every = knob("TOD_PLAIN_EVERY_MS", 5_000);
    let arm = std::env::var("TOD_PLAIN_ARM").unwrap_or_else(|_| "commit".to_owned());
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let beside = |name: &str| held.root().join(name);
    let (mark, armed, trace) = (
        beside("scratch-held"),
        beside("scratch-arm"),
        beside("scratch-trace"),
    );
    let env = [
        ("TOD_SCRATCH_HELD", mark.display().to_string()),
        ("TOD_SCRATCH_ARM", armed.display().to_string()),
        ("TOD_SCRATCH_TRACE", trace.display().to_string()),
        ("TOD_SCRATCH_TURNS", turns.to_string()),
        ("TOD_SCRATCH_TURN_MS", turn_ms.to_string()),
    ];
    let (process, came) = service(root, &side, None, &env);
    let pid = process.id();
    let first = posts(&side, "seconds-ahead", ahead, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    std::fs::write(&armed, format!("{arm}\n")).expect("the arm file is written");
    let posted = now_ms();
    let one = posts(&side, "seconds-armed", knob("TOD_PLAIN_ARMED", 1), &mut fed);
    let wait = Instant::now();
    while !mark.exists() && wait.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(2));
    }
    let (from, began) = (Instant::now(), now_ms());
    println!(
        "{label}: seconds-hold: healthy {came} ms behind the start; {ahead} keys ahead {first:?}; at rest \
         {rest:?}; the arm {arm:?}; runs of {turns} turns of {turn_ms} ms; the armed key {one:?}; the mark \
         stands={} {} ms behind that post; the hold {hold} ms; a post every {every} ms beside it",
        mark.exists(),
        began.saturating_sub(posted)
    );
    if !mark.exists() {
        println!(
            "{label}: seconds-hold: {}",
            ended(process, support::SIGTERM)
        );
        case.finish();
        held.finish();
        return;
    }
    let look = || {
        let read = side.call(&get("/v1/health")).ok();
        let read =
            read.and_then(|(_, body)| serde_json::from_slice::<serde_json::Value>(&body).ok());
        let age = read.as_ref().and_then(|read| read["host_ms"].as_u64());
        let age = age.map(|at| now_ms().saturating_sub(at));
        let passes = read.as_ref().map(|read| read["passes"].clone());
        format!(
            "{} ms: the mark stands={}; the health file {}; standard error {} bytes; the process \
             stands={}; the document made {age:?} ms ago, passes {passes:?}: {}",
            from.elapsed().as_millis(),
            mark.exists(),
            health_of(root),
            side.text("err").len(),
            Path::new(&format!("/proc/{pid}")).exists(),
            document_line(&side)
        )
    };
    let (mut lines, mut released, mut nth) = (Vec::new(), None, 0_u64);
    let reads = std::env::var("TOD_PLAIN_STATUS_S").unwrap_or_default();
    let mut reads: std::collections::VecDeque<u64> =
        reads.split(',').filter_map(|at| at.parse().ok()).collect();
    let mut cancel = Some(knob("TOD_PLAIN_CANCEL_S", 0)).filter(|at| *at > 0);
    let whole = || {
        let read = side.call(&get("/v1/health"));
        read.map_or_else(
            |error| error,
            |(code, body)| format!("{code} {}", String::from_utf8_lossy(&body)),
        )
    };
    let through = |word: &str, task: Option<&str>| {
        let before = Instant::now();
        let said = super::word_through(&side, word, task);
        let said = said.map_or_else(
            |error| error,
            |said| format!("exit={} out={:?} err={:?}", said.exit, said.out, said.err),
        );
        format!("{said} inside {} ms", before.elapsed().as_millis())
    };
    let (length, end) = (
        Duration::from_millis(hold),
        Duration::from_millis(hold) + Duration::from_secs(after),
    );
    let (mut next_look, mut next_post) = (Duration::ZERO, Duration::from_millis(every));
    while from.elapsed() < end {
        let on = from.elapsed();
        if released.is_none() && on >= length {
            std::fs::remove_file(&mark).expect("the mark is taken away");
            released = Some(from.elapsed().as_millis());
        }
        if on >= next_look {
            lines.push(format!("look: {}", look()));
            next_look += Duration::from_secs(1);
        }
        if reads
            .front()
            .is_some_and(|at| on >= Duration::from_secs(*at))
        {
            reads.pop_front();
            let health =
                std::fs::read_to_string(root.join("var/tod/health.json")).unwrap_or_default();
            lines.push(format!(
                "status at {} ms: the word through the service's endpoint: {}; the binary's word with no front \
                 named: {}; the document whole: {}; the health file whole: {}",
                on.as_millis(),
                through("status", None),
                binary(root, &["status"]),
                whole(),
                health.trim()
            ));
        }
        if cancel.is_some_and(|at| on >= Duration::from_secs(at)) {
            cancel = None;
            let said = through("status", None);
            let by_trace = std::env::var("TOD_PLAIN_CANCEL_BY").is_ok_and(|by| by == "trace");
            let subject = if by_trace {
                traced_task(&trace)
            } else {
                let subject = said.split("alert kind=restarts subject=").nth(1);
                subject
                    .and_then(|rest| rest.split(' ').next())
                    .map(str::to_owned)
            };
            let word = subject.as_ref().map(|id| through("cancel", Some(id)));
            lines.push(format!(
                "cancel at {} ms: the status word through the endpoint ahead of it: {said}; the task id given \
                 to the cancel, from the trace={by_trace}, else from the alert's line: {subject:?}; the cancel \
                 word through the endpoint with it: {word:?}; \
                 the status word behind it: {}; the document whole: {}",
                on.as_millis(),
                through("status", None),
                whole()
            ));
        }
        if every > 0 && on >= next_post {
            nth += 1;
            let id = format!("seconds-beside-{nth}");
            let before = Instant::now();
            let answer = match side.call(&post("/v1/intake", &event(&id))) {
                Ok((code, body)) => format!("{code} with {} bytes", body.len()),
                Err(cause) => cause,
            };
            if answer.starts_with("202 ") {
                fed.push(id);
            }
            lines.push(format!(
                "post {nth} at {} ms: {answer} inside {} ms",
                on.as_millis(),
                before.elapsed().as_millis()
            ));
            next_post += Duration::from_millis(every);
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    let rest = rested(&side, Duration::from_secs(knob("TOD_PLAIN_REST_S", 600)));
    let (last, err) = (look(), side.text("err"));
    let said = ended(process, support::SIGTERM);
    println!(
        "{label}: seconds-hold: the mark was taken away {released:?} ms behind its laying; at rest behind \
         the last post {rest:?}; the last look: {last}; standard error whole: {err:?}; {said}"
    );
    for line in &lines {
        println!("{label}: seconds-hold: {line}");
    }
    let said = std::fs::read_to_string(&trace).unwrap_or_default();
    let from_post = |line: &&str| {
        let at = line.split(' ').next().and_then(|at| at.parse::<u64>().ok());
        at.is_some_and(|at| at + 500 >= posted)
    };
    for line in said.lines().filter(from_post) {
        println!("{label}: seconds-hold: trace: {}", clocked(line, began));
    }
    let opened = tod::stores::open_on(&data(root), tod::load::host_clock());
    let opened = opened.expect("the stores open");
    let mut tokens = std::collections::BTreeMap::new();
    for task in support::tasks(&opened.records) {
        let key = format!("token {} {:?}", task.fencing_token.get(), task.state);
        *tokens.entry(key).or_insert(0_u64) += 1;
    }
    drop(opened);
    println!(
        "{label}: seconds-hold: tasks by fencing token and state: {tokens:?}; rows of {} keys: {}",
        fed.len(),
        rows(root, &fed).line()
    );
    for line in granted_again(root) {
        println!(
            "{label}: seconds-hold: a record that names a task granted more than once: {}",
            clocked(&line, began)
        );
    }
    case.finish();
    held.finish();
}

/// The `TOD_PLAIN_PLAY` script receives the case root as `$1`, the unit name as `$2`, the `tod` binary directory
/// as `$3`, and the `deployment-copy` path as `$4`.
fn runbook_play(label: &str, kept: Option<&Path>) {
    let Some(script) = std::env::var_os("TOD_PLAIN_PLAY") else {
        return;
    };
    if !manager() {
        return;
    }
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let settings = unit_settings(&held.root().join("ends"), 0);
    let lines = side.lines();
    let unit = file_unit("play", &settings, root, &side);
    let came = comes_inside(Duration::from_secs(60), || {
        side.lines() > lines && health_through(&side).is_ok()
    });
    let first = posts(&side, "play-ahead", knob("TOD_PLAIN_GOALS", 20), &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    println!(
        "{label}: runbook-play: the unit's settings {settings:?}; healthy={came}; keys ahead of the \
         play {first:?}; at rest {rest:?}; the unit: {}",
        shown_line(&unit)
    );
    let binary = Path::new(env!("CARGO_BIN_EXE_tod"));
    let mut command = Command::new("/bin/sh");
    command.arg(&script).arg(root).arg(&unit.name);
    command.arg(binary.parent().expect("the binary's directory"));
    command.arg(held.root().join("deployment-copy"));
    let status = command.stdin(Stdio::null()).status();
    let status = status.expect("the play runs");
    let came = comes_inside(Duration::from_secs(30), || health_through(&side).is_ok());
    let later = posts(&side, "play-behind", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let state = shown_line(&unit);
    let took = unit.stop();
    let name = unit.name.clone();
    drop(unit);
    let unlinked = ctl(&["disable", "--runtime", &name]);
    println!(
        "{label}: runbook-play: the play ended with {status:?}; healthy behind it={came}; five keys \
         {later:?}; at rest {rest:?}; the unit then: {state}; systemctl stop took {took} ms; the link \
         taken out: {}; rows of {} keys: {}",
        unlinked.0,
        fed.len(),
        rows_or_refusal(root, &fed)
    );
    case.finish();
    held.finish();
}

/// The `TOD_PLAIN_PLAY` script of `first_day` receives the case root as `$1`, the unit name as `$2`, the side's
/// directory as `$3` and the phase as `$4`. `first_day` writes the unit file after the phase 0 script exits.
fn first_day(label: &str, kept: Option<&Path>) {
    let Some(script) = std::env::var_os("TOD_PLAIN_PLAY") else {
        return;
    };
    if !manager() {
        return;
    }
    let phases = knob("TOD_PLAIN_PHASES", 3);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let settings = unit_settings(&held.root().join("ends"), 0);
    let name = format!("tod-walk-{}-day.service", std::process::id());
    let played = |phase: u64| {
        let mut command = Command::new("/bin/sh");
        command.arg(&script).arg(root).arg(&name);
        command.arg(held.root()).arg(phase.to_string());
        let status = command.stdin(Stdio::null()).status();
        status.expect("the play runs")
    };
    let halt = AtomicBool::new(false);
    let from_journal = format!(
        "journalctl --user -u {name} -o cat --no-pager 2> /dev/null | grep -F '{} '",
        tod::serve::STARTED
    );
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !halt.load(Ordering::SeqCst) {
                let said = output_of(&from_journal);
                if said.lines().count() > side.lines() {
                    side.put("out", &format!("{said}\n"));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let ahead = played(0);
        let lines = side.lines();
        let unit = file_unit("day", &settings, root, &side);
        let came = comes_inside(Duration::from_secs(60), || {
            side.lines() > lines && health_through(&side).is_ok()
        });
        println!(
            "{label}: first-day: phase 0 ended with {ahead:?}; the unit's settings {settings:?}; the unit {}; \
             healthy behind the first start={came}; the unit: {}",
            unit.name,
            shown_line(&unit)
        );
        for phase in 1..=phases {
            let status = played(phase);
            let came = comes_inside(Duration::from_secs(30), || health_through(&side).is_ok());
            let keys = posts(&side, &format!("day-{phase}"), 5, &mut fed);
            let rest = rested(&side, Duration::from_secs(120));
            println!(
                "{label}: first-day: phase {phase} ended with {status:?}; healthy behind it={came}; five keys \
                 {keys:?}; at rest {rest:?}; the unit: {}; the document: {}",
                shown_line(&unit),
                document_line(&side)
            );
        }
        let took = unit.stop();
        let (state, name) = (shown_line(&unit), unit.name.clone());
        drop(unit);
        let unlinked = ctl(&["disable", "--runtime", &name]);
        halt.store(true, Ordering::SeqCst);
        println!(
            "{label}: first-day: systemctl stop took {took} ms, the unit then: {state}; the link taken out: {}; \
             what the manager gave its stop hook, one line an end: {}; rows of {} keys: {}",
            unlinked.0,
            ends_read(&held.root().join("ends")),
            fed.len(),
            rows_or_refusal(root, &fed)
        );
    });
    case.finish();
    held.finish();
}

fn unit_laying(label: &str, kept: Option<&Path>) {
    if !manager() {
        return;
    }
    let hold = knob("TOD_PLAIN_LAY_HOLD_S", 8);
    let watch = knob("TOD_PLAIN_WATCH_S", 12);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (root, mut fed) = (case.root(), Vec::new());
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let (tod, data) = (root.join("var/tod"), data(root));
    let (process, came) = service(root, &side, None, &[]);
    let keys = posts(&side, "unit-laying-a", 10, &mut fed);
    let fill = knob("TOD_PLAIN_LAY_FILL", 0);
    let fill_body = usize::try_from(knob("TOD_PLAIN_LAY_FILL_BODY", 1_048_300));
    let fill_body = fill_body.expect("a body length");
    let (filled, answers, slowest) = told_posts(&side, "unit-laying-fill", fill, fill_body, 5);
    fed.extend(filled);
    println!(
        "{label}: unit-laying: a fill of {fill} posts of {fill_body} bytes: {answers:?}, slowest {slowest} ms"
    );
    let rest = rested(&side, Duration::from_secs(knob("TOD_PLAIN_REST_S", 120)));
    let said = ended(process, KILL);
    let tag = now_ms();
    let aside = tod.join(format!("data.aside-{tag}"));
    let failed = tod.join(format!("data.failed-{tag}"));
    let shown = |path: &Path| path.display().to_string();
    let copied = output_of(&format!(
        "flock -n {0} cp -a --reflink=auto {0} {1}; echo exit=$?",
        shown(&data),
        shown(&aside)
    ));
    let copy = sums_of(&aside);
    let damaged = output_of(&format!(
        "dd if=/dev/zero of={0}/records/store.db bs=4096 count=1 conv=notrunc status=none && : > \
         {0}/records/store.db-wal; echo exit=$?",
        shown(&data)
    ));
    let ends = held.root().join("ends");
    let settings = unit_settings(&ends, 0);
    let (lines, at, from) = (side.lines(), now_ms(), Instant::now());
    let unit = file_unit("laying", &settings, root, &side);
    let mut looks = Vec::new();
    for second in (2..=watch).step_by(2) {
        std::thread::sleep(Duration::from_secs(second).saturating_sub(from.elapsed()));
        looks.push(format!(
            "{second} s: {}; the health file {}; lines on standard error {}",
            shown_line(&unit),
            health_of(root),
            side.text("err").lines().count()
        ));
    }
    let phases = held.root().join("phases");
    let marked = knob("TOD_PLAIN_LAY_MARK", 0) == 1;
    let stopped_ahead = knob("TOD_PLAIN_LAY_STOP", 0) == 1;
    let mark = tod.join("restoring");
    let unit_text = std::fs::read_to_string(held.root().join(&unit.name)).unwrap_or_default();
    let ahead = if stopped_ahead {
        let took = unit.stop();
        format!(
            "systemctl stop said ahead of the laying, {took} ms; the unit then: {}",
            shown_line(&unit)
        )
    } else {
        "no word to the manager ahead of the laying".to_owned()
    };
    if marked {
        std::fs::write(&mark, "").expect("the mark is laid");
    }
    let moved_away = output_of(&format!(
        "mv {} {}; echo exit=$?",
        shown(&data),
        shown(&failed)
    ));
    let sparse = match knob("TOD_PLAIN_LAY_CP", 0) {
        2 => "never --sparse=always",
        3 => "auto",
        _ => "never",
    };
    let synced = if knob("TOD_PLAIN_LAY_SYNC_CP", 0) == 1 {
        " sync; stamp synced;"
    } else {
        ""
    };
    let by_cp = format!(
        "umask 077; stamp() {{ echo \"$1 $(date +%s%3N)\" >> {2}; }}; stamp begun; cp -a --reflink={sparse} \
         {0} {1}; stamp \"cp-status-$?\";{synced} stamp ended",
        shown(&aside),
        shown(&data),
        shown(&phases)
    );
    let script = format!(
        "umask 077; stamp() {{ echo \"$1 $(date +%s%3N)\" >> {2}; }}; stamp begun; mkdir {1} && cd {0} \
         && find . -type f ! -name '*-wal' | sort | while IFS= read -r f; do mkdir -p \
         \"$(dirname {1}/\"$f\")\"; dd if=\"$f\" of={1}/\"$f\" bs=1M status=none; done; stamp main-files; \
         sleep {hold}; stamp logs-begun; find . -type f -name '*-wal' | sort | while IFS= read -r f; \
         do dd if=\"$f\" of={1}/\"$f\" bs=1M status=none; done; stamp ended",
        shown(&aside),
        shown(&data),
        shown(&phases)
    );
    let script = if knob("TOD_PLAIN_LAY_CP", 0) >= 1 {
        by_cp
    } else {
        script
    };
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(script).stdin(Stdio::null());
    let (laying_at, mut laying) = (now_ms(), command.spawn().expect("the laying runs"));
    let (mut starts, mut seen, mut code) = (Vec::new(), lines, None);
    let alone = knob("TOD_PLAIN_LAY_ALONE_S", 0);
    let cp_stamp = || {
        let text = std::fs::read_to_string(&phases).unwrap_or_default();
        let line = text
            .lines()
            .find_map(|line| line.strip_prefix("cp-status-0 ").map(str::to_owned));
        line.and_then(|at| at.trim().parse::<u64>().ok())
    };
    let looked = || {
        let (state, file) = (shown_line(&unit), health_of(root));
        let asked = side.call_within(&get("/v1/health"), Duration::from_millis(1_000));
        let answer = asked.map_or_else(
            |error| format!("no answer ({error})"),
            |(code, body)| {
                let status = super::Document::of(&body)
                    .map_or_else(|| "unread".to_owned(), |read| read.status);
                format!("{code} {status}")
            },
        );
        let healthy = file == "healthy/-/alive=true" && answer == "200 healthy";
        (
            format!("{state}; the health file {file}; the listener: {answer}"),
            healthy,
            file,
        )
    };
    let (mut reads, mut last, mut count, mut looked_at) =
        (Vec::new(), String::new(), 0_u64, Instant::now());
    while code.is_none() {
        let now = side.lines();
        if now > seen {
            seen = now;
            starts.push(format!(
                "a start line {} ms behind the laying's start; records then held {}; blobs {}; spool {}",
                now_ms().saturating_sub(laying_at),
                stands_in(&data.join("records")),
                stands_in(&data.join("blobs")),
                stands_in(&data.join("spool"))
            ));
        }
        if alone > 0
            && looked_at.elapsed() >= Duration::from_millis(250)
            && let Some(zero) = cp_stamp()
        {
            let at = now_ms();
            let (look, _, _) = looked();
            (count, looked_at) = (count + 1, Instant::now());
            if look != last {
                reads.push(format!(
                    "+{} ms, inside the laying: {look}",
                    at.saturating_sub(zero)
                ));
                last = look;
            }
        }
        code = laying.try_wait().expect("the laying's status reads");
        std::thread::sleep(Duration::from_millis(20));
    }
    let phases_text = std::fs::read_to_string(&phases).unwrap_or_default();
    let cp_ended = cp_stamp();
    let phases_said = phases_text;
    let stamp = |line: &str| {
        let (name, at) = line.split_once(' ')?;
        let at = at.trim().parse::<u64>().ok()?;
        Some(format!("{name} {} ms", at.saturating_sub(laying_at)))
    };
    let phases_said: Vec<String> = phases_said.lines().filter_map(stamp).collect();
    let up = || side.lines() > seen && health_through(&side).is_ok();
    let left_alone = match cp_ended {
        Some(zero) if alone > 0 && !marked && !stopped_ahead => {
            let (mut file_at, mut answer_at) = (None, None);
            let since = |at: u64| at.saturating_sub(zero);
            while since(now_ms()) < alone * 1_000 {
                let at = now_ms();
                let (look, healthy, file) = looked();
                count += 1;
                if file == "healthy/-/alive=true" && file_at.is_none() {
                    file_at = Some(since(at));
                }
                if look != last {
                    reads.push(format!("+{} ms: {look}", since(at)));
                    last = look;
                }
                if healthy {
                    answer_at = Some(since(now_ms()));
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            format!(
                "left alone behind cp's end with a limit of {alone} s: {count} looks from cp's end on; the health \
                 file read healthy at the look {file_at:?} ms behind cp's end, the listener's healthy answer had \
                 {answer_at:?} ms; the health file whole then: {}; the looks, each where a read changed: {reads:?}",
                std::fs::read_to_string(root.join("var/tod/health.json"))
                    .unwrap_or_default()
                    .trim()
            )
        }
        _ => "not left alone".to_owned(),
    };
    let behind = if marked {
        let refused = side.text("err").lines().count();
        let state = shown_line(&unit);
        let removed = Instant::now();
        std::fs::remove_file(&mark).expect("the mark is taken away");
        let came_up = comes_inside(Duration::from_secs(15), up);
        format!(
            "under the mark at the laying's end the unit: {state}, {refused} lines on standard error; \
             the mark taken away; healthy by itself={came_up} {} ms behind the removal",
            removed.elapsed().as_millis()
        )
    } else if stopped_ahead {
        let state = shown_line(&unit);
        let from = Instant::now();
        let said_at = cp_ended.map_or(0, |zero| now_ms().saturating_sub(zero));
        let word = ctl(&["start", &unit.name]);
        let came_up = comes_inside(Duration::from_secs(alone.max(15)), up);
        format!(
            "the stopped unit at the laying's end: {state}; systemctl start said {word:?} {said_at} ms behind \
             cp's end; healthy={came_up} {} ms behind the word; the health file whole then: {}",
            from.elapsed().as_millis(),
            std::fs::read_to_string(root.join("var/tod/health.json"))
                .unwrap_or_default()
                .trim()
        )
    } else {
        "no mark and no stop".to_owned()
    };
    std::thread::sleep(Duration::from_millis(1_500));
    let (state, health, document) = (shown_line(&unit), health_of(root), document_line(&side));
    let serves = health_through(&side).is_ok();
    let beside = if serves {
        let keys = posts(&side, "unit-laying-b", 3, &mut fed);
        format!(
            "three keys {keys:?}; at rest {:?}",
            rested(&side, Duration::from_secs(30))
        )
    } else {
        "no post told".to_owned()
    };
    let mut worked = Vec::new();
    let work = knob("TOD_PLAIN_LAY_WORK", 0);
    let each = knob("TOD_PLAIN_LAY_WORK_EACH", 30);
    let work_body = usize::try_from(knob("TOD_PLAIN_LAY_WORK_BODY", 1_048_300));
    let work_body = work_body.expect("a body length");
    let shared = || {
        let main = shown(&data.join("records/store.db"));
        output_of(&format!(
            "stat -c 'main file %s bytes' {main}; filefrag -v {main} | awk -F: '/shared/ {{ blocks += $4 }} \
             END {{ print blocks + 0, \"shared blocks\" }}'; filefrag -v {main} | tail -1"
        ))
        .replace('\n', ", ")
    };
    if serves && work > 0 {
        worked.push(format!(
            "the record store ahead of the work, with its shared blocks of 4,096 bytes: {}",
            shared()
        ));
        let calls = std::env::var("TOD_PLAIN_LAY_STRACE").ok().map(|file| {
            let (_, main) = ctl(&["show", "-p", "MainPID", "--value", &unit.name]);
            let mut command = Command::new("strace");
            command.args(["-f", "-y", "-e"]);
            command.arg("trace=write,pwrite64,writev,pwritev,fsync,fdatasync");
            command.args(["-o", &file, "-p", main.trim()]);
            let traced = command.stdin(Stdio::null()).stderr(Stdio::null()).spawn();
            std::thread::sleep(Duration::from_millis(500));
            traced.expect("strace runs")
        });
        for nth in 0..work {
            let from = Instant::now();
            let prefix = format!("unit-laying-work-{nth}");
            let (taken, answers, slowest) = told_posts(&side, &prefix, each, work_body, 5);
            let took = from.elapsed().as_millis();
            fed.extend(taken);
            let whole = side.call(&get("/v1/health")).map_or_else(
                |error| error,
                |(_, body)| String::from_utf8_lossy(&body).into_owned(),
            );
            let sizes = output_of(&format!(
                "stat -c '%n %s' {0}/records/store.db-wal {0}/blobs/*.db-wal {0}/spool/* | sed -e 's#.*/##' | tr '\\n' ' '",
                shown(&data)
            ));
            worked.push(format!(
                "chunk {nth}: {answers:?} inside {took} ms, slowest {slowest} ms; the document then: {}; \
                 whole: {whole}; the logs and the spool's files then: {sizes}",
                document_line(&side)
            ));
        }
        let rest = rested(&side, Duration::from_secs(120));
        worked.push(format!("at rest {rest:?}"));
        if let Some(mut traced) = calls {
            let drained = comes_inside(Duration::from_secs(120), || {
                let whole = side.call(&get("/v1/health")).map_or_else(
                    |error| error,
                    |(_, body)| String::from_utf8_lossy(&body).into_owned(),
                );
                ["\"unread\":0", "\"pending\":0", "\"state\":\"quiet\""]
                    .iter()
                    .all(|member| whole.contains(member))
            });
            std::thread::sleep(Duration::from_secs(2));
            let ended = support::signal(traced.id(), support::SIGTERM);
            let status = traced.wait().expect("strace is reaped");
            worked.push(format!(
                "the document read unread 0, pending 0 and quiet ahead of strace's end: {drained}; strace \
                 ended by TERM sent={ended}: {status:?}; the document then: {}",
                document_line(&side)
            ));
        }
        worked.push(format!(
            "the record store behind the rest, with its shared blocks of 4,096 bytes: {}",
            shared()
        ));
    }
    let beside =
        format!("{beside}; chunks of {each} posts of {work_body} bytes behind it: {worked:?}");
    let took = unit.stop();
    std::thread::sleep(Duration::from_millis(500));
    let journal = manager_said(&unit, at);
    let count = |word: &str| {
        journal
            .iter()
            .filter(|(_, line)| line.contains(word))
            .count()
    };
    let counts = (
        count("Scheduled restart job"),
        count("Failed with result"),
        count("Start request repeated too quickly"),
        count("Started"),
    );
    let (stopped, name) = (shown_line(&unit), unit.name.clone());
    let by_the_journal: Vec<String> = unit
        .journal()
        .into_iter()
        .map(|(noted, line)| format!("{} ms: {line}", i128::from(noted) - i128::from(laying_at)))
        .collect();
    drop(unit);
    let unlinked = ctl(&["disable", "--runtime", &name]);
    let err = side.text("err").replace(&shown(&data), "<data>");
    let mut reasons: Vec<&str> = err.lines().collect();
    reasons.dedup();
    let root_now = sums_of(&data);
    let word = binary(root, &["status"]);
    let held_rows = rows_or_refusal(root, &fed);
    let (process, start) = tried(root, &side, Duration::from_secs(60));
    let next = process.map_or_else(
        || "no process to stop".to_owned(),
        |process| {
            let rest = rested(&side, Duration::from_secs(60));
            format!("at rest {rest:?}; {}", ended(process, support::SIGTERM))
        },
    );
    let next_rows = rows_or_refusal(root, &fed);
    let wrong = tod.join(format!("data.wrong-{tag}"));
    let back = output_of(&format!(
        "mv {0} {1} && cp -a --reflink=auto {2} {0}; echo exit=$?",
        shown(&data),
        shown(&wrong),
        shown(&aside)
    ));
    let (process, again) = tried(root, &side, Duration::from_secs(60));
    let last = process.map_or_else(
        || "no process to stop".to_owned(),
        |process| {
            let rest = rested(&side, Duration::from_secs(60));
            format!("at rest {rest:?}; {}", ended(process, support::SIGTERM))
        },
    );
    println!(
        "{label}: unit-laying: the unit's settings {settings:?}; a first life by a plain child healthy \
         {came} ms on, ten keys {keys:?}, at rest {rest:?}, {said}; the copy aside under the lease: \
         {copied:?}, its files {copy:?}; the first page of the record store's main file zeroed and its log emptied: \
         {damaged:?}; the unit started on that root; looks: {looks:?}; {ahead}; the mark laid={marked}; \
         the move away: {moved_away:?}; \
         the laying, the logs {hold} s behind the main files: phases {phases_said:?}, \
         code {code:?}; start lines inside it: {starts:?}; {left_alone}; {behind}; 1.5 s on the unit: \
         {state}, the health file {health}, the document: {document}; {beside}; systemctl stop took \
         {took} ms, the unit then: {stopped}; what the manager gave its stop hook, one line an end: \
         {}; the manager's lines by kind (scheduled restarts, failed results, start limit, \
         started): {counts:?}; the link taken out: {}; the reasons on standard error, repeats \
         joined: {reasons:?}",
        ends_read(&ends),
        unlinked.0
    );
    println!(
        "{label}: unit-laying: the unit file whole: {unit_text:?}; the manager's journal of the unit, \
         each line by its ms from the laying's start: {by_the_journal:?}"
    );
    println!(
        "{label}: unit-laying: what the root holds behind the unit's stop: data against the copy \
         aside: {}; the status word: {word}; rows of {} keys: {held_rows}; the next start by a plain \
         child: {start}; {next}; rows behind it: {next_rows}; the way back (data moved to a name of \
         its own, the copy aside laid by reference): {back:?}; the start: {again}; {last}; rows of \
         {} keys: {}; the copy aside against its first read: {}; var/tod holds {}",
        moved(&copy, &root_now),
        fed.len(),
        fed.len(),
        rows_or_refusal(root, &fed),
        moved(&copy, &sums_of(&aside)),
        stands_in(&tod)
    );
    case.finish();
    held.finish();
}

struct Back<'a> {
    root: &'a Path,
    side: &'a Side,
    settings: Vec<String>,
    by_unit: bool,
    trace: Option<String>,
    unit: Option<Unit>,
    child: Option<Child>,
    starts: u64,
}

struct Began {
    answered: bool,
    ms: u128,
    ended: Option<String>,
    said: Vec<String>,
    health: String,
    document: String,
    mark: String,
}

impl Began {
    fn line(&self) -> String {
        format!(
            "answered={} inside {} ms; ended={:?}; lines on standard error behind the start: {:?}; the health \
             file: {}; the document: {}; the mark: {}",
            self.answered, self.ms, self.ended, self.said, self.health, self.document, self.mark
        )
    }
}

fn mark_path(root: &Path) -> std::path::PathBuf {
    let beside = data(root).parent().map(|home| home.join("reached"));
    let beside = beside.filter(|path| path.exists());
    beside.unwrap_or_else(|| data(root).join("mark"))
}

fn mark_text(root: &Path) -> String {
    let beside = data(root).parent().map(|home| home.join("reached"));
    let beside = beside.filter(|path| path.exists());
    match std::fs::read(beside.unwrap_or_else(|| data(root).join("mark"))) {
        Ok(bytes) => format!("{:?}", String::from_utf8_lossy(&bytes)),
        Err(error) => format!("not read: {:?}", error.kind()),
    }
}

fn whole_document(side: &Side) -> String {
    side.call(&get("/v1/health")).map_or_else(
        |error| format!("no answer ({error})"),
        |(code, body)| format!("{code} {}", String::from_utf8_lossy(&body)),
    )
}

impl<'a> Back<'a> {
    fn new(root: &'a Path, side: &'a Side, ends: &Path) -> Self {
        Self {
            root,
            side,
            settings: unit_settings(ends, 0),
            by_unit: knob("TOD_PLAIN_BACK_UNIT", 0) == 1,
            trace: std::env::var("TOD_PLAIN_BACK_STRACE").ok(),
            unit: None,
            child: None,
            starts: 0,
        }
    }

    fn exe_of(&self, starts: u64) -> std::path::PathBuf {
        let (exe, _, _) = program(self.root, self.side);
        let builds = std::env::var("TOD_PLAIN_BACK_BINS").unwrap_or_default();
        let builds: Vec<&str> = builds.split(',').filter(|path| !path.is_empty()).collect();
        let nth = usize::try_from(starts).unwrap_or(1).saturating_sub(1);
        match builds.get(nth).or(builds.last()) {
            Some(path) => std::path::PathBuf::from(path),
            None => exe,
        }
    }

    fn linked(&self, starts: u64) -> std::path::PathBuf {
        let exe = self.exe_of(starts);
        let (link, new) = (
            self.side.dir.join("program"),
            self.side.dir.join("program.new"),
        );
        let _ = std::fs::remove_file(&new);
        std::os::unix::fs::symlink(&exe, &new).expect("the link to the build");
        std::fs::rename(&new, &link).expect("the link takes its name");
        println!(
            "start {starts}: the unit's program {} is a link to {}",
            link.display(),
            exe.display()
        );
        link
    }

    fn watched(&mut self, limit: Duration) -> String {
        let Some(unit) = &self.unit else {
            return "no unit stands".to_owned();
        };
        let from = Instant::now();
        let (mut seen, mut last, mut serves) = (Vec::new(), String::new(), false);
        while from.elapsed() < limit {
            let shown = unit.show();
            let field = |name: &str| shown.get(name).cloned().unwrap_or_default();
            let now = format!(
                "{}/{}/{}",
                field("ActiveState"),
                field("SubState"),
                field("NRestarts")
            );
            if now != last {
                seen.push(format!("{} ms {now}", from.elapsed().as_millis()));
                last = now;
            }
            serves = field("ActiveState") == "active" && health_through(self.side).is_ok();
            if serves || field("ActiveState") == "failed" {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if serves {
            self.starts += 1;
        }
        format!(
            "serves={serves} {} ms on; the unit's states (active state, sub state, restarts): {seen:?}; {}; the \
             health file: {}; the document: {}; the mark: {}",
            from.elapsed().as_millis(),
            shown_line(unit),
            health_text(self.root).trim(),
            whole_document(self.side),
            mark_text(self.root)
        )
    }

    fn spawn(&self) -> Child {
        let (_, line, named) = program(self.root, self.side);
        let exe = self.exe_of(self.starts);
        println!("start {}: the program {}", self.starts, exe.display());
        let mut command = match &self.trace {
            Some(prefix) => {
                let mut command = Command::new("strace");
                if knob("TOD_PLAIN_BACK_STRACE_STAMPS", 0) == 1 {
                    command.arg("-tt");
                }
                command.args(["-f", "-y", "-e"]);
                command.arg(
                    "trace=openat,read,pread64,write,pwrite64,fsync,fdatasync,rename,renameat,renameat2",
                );
                command
                    .arg("-o")
                    .arg(format!("{prefix}-{}.trace", self.starts));
                command.arg(exe);
                command
            }
            None => Command::new(exe),
        };
        command.args(line).envs(named).current_dir(self.root);
        command
            .stdin(Stdio::null())
            .stdout(file(self.side, "out"))
            .stderr(file(self.side, "err"));
        command.spawn().expect("the child runs")
    }

    fn ended_now(&mut self) -> Option<String> {
        if let Some(unit) = &self.unit {
            let shown = shown_line(unit);
            let down =
                shown.contains("ActiveState=failed") || shown.contains("ActiveState=inactive");
            return down.then_some(shown);
        }
        let status = self.child.as_mut()?.try_wait().ok()??;
        Some(told(status))
    }

    fn start(&mut self, limit: Duration) -> Began {
        let (side, root) = (self.side, self.root);
        let (lines, from) = (side.lines(), Instant::now());
        let errs = side.text("err").lines().count();
        self.starts += 1;
        if self.by_unit {
            let link = self.linked(self.starts);
            match &self.unit {
                None => {
                    self.unit = Some(Unit::file_named("back", &link, &self.settings, root, side));
                }
                Some(unit) => {
                    let _ = ctl(&["start", &unit.name]);
                }
            }
        } else {
            self.child = Some(self.spawn());
        }
        let mut ended = None;
        let answered = comes_inside(limit, || {
            if side.lines() > lines && health_through(side).is_ok() {
                return true;
            }
            if from.elapsed() > Duration::from_millis(1_000) {
                ended = self.ended_now();
            }
            ended.is_some()
        });
        let answered = answered && ended.is_none();
        let text = side.text("err");
        let said = text.lines().skip(errs).map(str::to_owned);
        Began {
            answered,
            ms: from.elapsed().as_millis(),
            ended,
            said: said.collect(),
            health: health_text(root).trim().to_owned(),
            document: whole_document(side),
            mark: mark_text(root),
        }
    }

    fn pid(&self, child: &Child) -> u32 {
        if self.trace.is_none() {
            return child.id();
        }
        let text = health_text(self.root);
        let pid = text.split("\"pid\":").nth(1);
        let pid = pid.and_then(|rest| rest.split([',', '}']).next());
        pid.and_then(|pid| pid.trim().parse().ok()).unwrap_or(0)
    }

    fn end(&mut self, signal: i32) -> String {
        if let Some(unit) = &self.unit {
            let from = Instant::now();
            if signal == KILL {
                if knob("TOD_PLAIN_BACK_RACE", 0) == 1 {
                    let _ = self.linked(self.starts + 1);
                    let _ = ctl(&["kill", "--signal=KILL", &unit.name]);
                    return format!(
                        "signal {signal} by the manager, with no wait for the unit's end; {}",
                        shown_line(unit)
                    );
                }
                let _ = ctl(&["kill", "--signal=KILL", &unit.name]);
            } else {
                let _ = unit.stop();
            }
            let down = down(unit, Duration::from_secs(40));
            return format!(
                "signal {signal} by the manager; down={down} inside {} ms; {}",
                from.elapsed().as_millis(),
                shown_line(unit)
            );
        }
        let Some(mut child) = self.child.take() else {
            return "no process stands".to_owned();
        };
        let from = Instant::now();
        let gone = child.try_wait().expect("the child's status reads");
        let pid = self.pid(&child);
        let sent = gone.is_none() && pid > 0 && support::signal(pid, signal);
        let status = child.wait().expect("the child is reaped");
        format!(
            "signal {signal} sent={sent}; gone {} ms on; {}",
            from.elapsed().as_millis(),
            told(status)
        )
    }

    fn finish(&mut self) -> String {
        let Some(unit) = self.unit.take() else {
            return "no unit stands".to_owned();
        };
        let name = unit.name.clone();
        drop(unit);
        format!(
            "the link taken out: {}",
            ctl(&["disable", "--runtime", &name]).0
        )
    }
}

fn hooked(root: &Path, side: &Path, phase: &str) -> String {
    let Some(script) = std::env::var_os("TOD_PLAIN_BACK_HOOK") else {
        return "no hook".to_owned();
    };
    let mut command = Command::new("/bin/sh");
    command.arg(script).arg(root).arg(side).arg(phase);
    command.stdin(Stdio::null()).output().map_or_else(
        |error| format!("did not run: {error}"),
        |out| {
            let text = [out.stdout, out.stderr].concat();
            let text = String::from_utf8_lossy(&text).trim().replace('\n', " | ");
            format!("status {:?}: {text}", out.status.code())
        },
    )
}

fn lay_back(label: &str, kept: Option<&Path>) {
    if knob("TOD_PLAIN_BACK_UNIT", 0) == 1 && !manager() {
        return;
    }
    let (n, m) = (knob("TOD_PLAIN_BACK_N", 20), knob("TOD_PLAIN_BACK_M", 10));
    let (k, again) = (knob("TOD_PLAIN_BACK_K", 3), knob("TOD_PLAIN_BACK_AGAIN", 0));
    let wait = Duration::from_secs(knob("TOD_PLAIN_BACK_WAIT_S", 30));
    let rest = Duration::from_secs(120);
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let root = case.root();
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let mut back = Back::new(root, &side, &held.root().join("ends"));
    let (mut fed_n, mut fed_m, mut fed_k) = (Vec::new(), Vec::new(), Vec::new());
    let by_unit = back.by_unit;
    println!(
        "{label}: lay-back: by a unit file={by_unit}; N={n} M={m} K={k}; start 1: {}",
        back.start(wait).line()
    );
    let keys = posts(&side, "back-n", n, &mut fed_n);
    let rested_n = rested(&side, rest);
    println!(
        "{label}: lay-back: N keys {keys:?}; at rest {rested_n:?}; the document: {}; the mark: {}",
        whole_document(&side),
        mark_text(root)
    );
    println!(
        "{label}: lay-back: the stop: {}; the hook at stopped: {}",
        back.end(support::SIGTERM),
        hooked(root, held.root(), "stopped")
    );
    println!("{label}: lay-back: start 2: {}", back.start(wait).line());
    let (senders, each) = (
        knob("TOD_PLAIN_BACK_SENDERS", 1),
        knob("TOD_PLAIN_BACK_EACH_MS", 0),
    );
    let keys = if each > 0 {
        let (mut taken, mut other) = (0, 0);
        for nth in 0..m {
            if nth > 0 {
                std::thread::sleep(Duration::from_millis(each));
            }
            let (took, not) = posts(&side, &format!("back-m{nth}"), 1, &mut fed_m);
            taken += took;
            other += not;
        }
        (taken, other)
    } else {
        posts_by(&side, "back-m", m, senders, &mut fed_m)
    };
    let last_post = Instant::now();
    let early = knob("TOD_PLAIN_BACK_NO_REST", 0) == 1;
    let (rested_m, mut killed) = ((false, 0), None);
    let rested_m = if early {
        std::thread::sleep(Duration::from_millis(knob("TOD_PLAIN_BACK_KILL_MS", 0)));
        let at = last_post.elapsed().as_micros();
        let mark = mark_text(root);
        killed = Some(format!(
            "sent {at} us behind the last answer, the mark just ahead of it: {mark}; {}",
            back.end(KILL)
        ));
        rested_m
    } else {
        rested(&side, rest)
    };
    println!(
        "{label}: lay-back: M keys {keys:?} from {senders} senders, {each} ms between two keys; at rest \
         {rested_m:?}; the document: {}; the mark: {}",
        whole_document(&side),
        mark_text(root)
    );
    if !early {
        println!(
            "{label}: lay-back: the hook at running: {}",
            hooked(root, held.root(), "running")
        );
    }
    let ending = if knob("TOD_PLAIN_BACK_END_STOP", 0) == 1 {
        support::SIGTERM
    } else {
        KILL
    };
    let killed = killed.unwrap_or_else(|| back.end(ending));
    println!(
        "{label}: lay-back: the kill: {killed}; the hook at killed: {}; the mark then: {}",
        hooked(root, held.root(), "killed"),
        mark_text(root)
    );
    let race = by_unit && knob("TOD_PLAIN_BACK_RACE", 0) == 1;
    let mut served = false;
    if race {
        let said = back.watched(Duration::from_secs(knob("TOD_PLAIN_BACK_WATCH_S", 25)));
        served = said.starts_with("serves=true");
        println!("{label}: lay-back: behind the laying, by the manager alone: {said}");
    }
    if served {
        println!("{label}: lay-back: start 3: none of mine, the manager's start serves");
    } else {
        println!("{label}: lay-back: start 3: {}", back.start(wait).line());
    }
    for nth in 0..=again {
        if health_through(&side).is_ok() && k > 0 {
            let keys = posts(&side, &format!("back-k{nth}"), k, &mut fed_k);
            let rested_k = rested(&side, rest);
            println!(
                "{label}: lay-back: K keys {keys:?}; at rest {rested_k:?}; the document: {}; the mark: {}",
                whole_document(&side),
                mark_text(root)
            );
        }
        if nth < again {
            println!(
                "{label}: lay-back: a stop: {}; the hook at again: {}",
                back.end(support::SIGTERM),
                hooked(root, held.root(), "again")
            );
            println!(
                "{label}: lay-back: start {}: {}",
                nth + 4,
                back.start(wait).line()
            );
        }
    }
    println!(
        "{label}: lay-back: the last stop: {}; {}; the hook at ended: {}; the unit's ends: {}",
        back.end(support::SIGTERM),
        back.finish(),
        hooked(root, held.root(), "ended"),
        ends_read(&held.root().join("ends"))
    );
    println!(
        "{label}: lay-back: rows of the {} keys of N: {}; of the {} keys of M: {}; of the {} keys of K: {}; \
         the mark at the end: {}",
        fed_n.len(),
        rows_or_refusal(root, &fed_n),
        fed_m.len(),
        rows_or_refusal(root, &fed_m),
        fed_k.len(),
        rows_or_refusal(root, &fed_k),
        mark_text(root)
    );
    case.finish();
    held.finish();
}

fn mark_sum(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in text.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn mark_cuts(label: &str, kept: Option<&Path>) {
    let wait = Duration::from_secs(knob("TOD_PLAIN_BACK_WAIT_S", 30));
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let (other, other_held) = (Case::new("plain-other"), Case::new("plain-other-side"));
    let root = case.root();
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let mut back = Back::new(root, &side, &held.root().join("ends"));
    let mut fed = Vec::new();
    let first = back.start(wait).line();
    let keys = posts(&side, "cuts", 5, &mut fed);
    let rest = rested(&side, Duration::from_secs(120));
    let stop = back.end(support::SIGTERM);
    println!(
        "{label}: mark-cuts: start 1: {first}; five keys {keys:?}; at rest {rest:?}; the stop: {stop}"
    );
    let mark = mark_path(root);
    let Ok(whole) = std::fs::read(&mark) else {
        println!("{label}: mark-cuts: no mark stands on this tree, so the row ends here");
        case.finish();
        held.finish();
        other.finish();
        other_held.finish();
        return;
    };
    let digits = |text: &str| -> String {
        let mut said = String::new();
        for (nth, part) in text.split(|c: char| c.is_ascii_digit()).enumerate() {
            if nth > 0 && !said.ends_with('N') {
                said.push('N');
            }
            said.push_str(part);
        }
        said
    };
    let tried = |back: &mut Back, laid: &[u8], name: &str| -> String {
        let began = back.start(wait);
        let after = match std::fs::read(&mark) {
            Ok(bytes) if bytes == laid => "as laid".to_owned(),
            Ok(bytes) if bytes == whole => "the whole mark".to_owned(),
            Ok(bytes) => format!("other bytes: {:?}", String::from_utf8_lossy(&bytes)),
            Err(error) => format!("not read: {:?}", error.kind()),
        };
        let new = mark.with_extension("new").exists();
        let said: Vec<String> = began.said.iter().map(|line| digits(line)).collect();
        let lacks = began.document.split("\"lacks\":").nth(1).map(str::to_owned);
        let stop = back.end(support::SIGTERM);
        let stop = digits(&stop);
        if std::env::var_os("TOD_PLAIN_CUT_SHOWN").is_some() {
            println!("{label}: mark-cuts: {name}: {}", began.line());
        }
        format!(
            "answered={} ended={:?} health={} lacks={lacks:?} said={said:?} the mark then: {after}; mark.new \
             stands={new}; the stop: {stop}",
            began.answered,
            began.ended.as_deref().map(digits),
            health_of(root)
        )
    };
    let mut tally = std::collections::BTreeMap::<String, Vec<usize>>::new();
    let step = usize::try_from(knob("TOD_PLAIN_CUT_STEP", 1)).expect("a step");
    let from = Instant::now();
    for cut in (0..whole.len()).step_by(step.max(1)) {
        std::fs::write(&mark, &whole[..cut]).expect("the cut mark is laid");
        let read = tried(&mut back, &whole[..cut], &format!("cut at {cut}"));
        tally.entry(read).or_default().push(cut);
    }
    println!(
        "{label}: mark-cuts: the whole mark is {} bytes: {:?}; {} starts inside {} ms",
        whole.len(),
        String::from_utf8_lossy(&whole),
        tally.values().map(Vec::len).sum::<usize>(),
        from.elapsed().as_millis()
    );
    for (read, cuts) in &tally {
        println!(
            "{label}: mark-cuts: {} cuts, from {:?} to {:?}: {read}",
            cuts.len(),
            cuts.first(),
            cuts.last()
        );
    }
    std::fs::remove_file(&mark).expect("the mark is removed");
    std::fs::create_dir(&mark).expect("a directory at the mark's name");
    println!(
        "{label}: mark-cuts: a directory at the mark's name: {}",
        tried(&mut back, b"", "a directory")
    );
    std::fs::remove_dir(&mark).expect("the directory is removed");
    let other_side = Side::new(other_held.root(), other.root());
    let mut second = Back::new(other.root(), &other_side, &other_held.root().join("ends"));
    let began = second.start(wait).line();
    let keys = posts(&other_side, "other", 2, &mut fed);
    let rest = rested(&other_side, Duration::from_secs(120));
    let stop = second.end(support::SIGTERM);
    let foreign = std::fs::read(mark_path(other.root())).expect("the second root's mark");
    println!(
        "{label}: mark-cuts: a second root: {began}; two keys {keys:?}; at rest {rest:?}; the stop: {stop}; its \
         mark: {:?}",
        String::from_utf8_lossy(&foreign)
    );
    std::fs::write(&mark, &foreign).expect("the second root's mark is laid");
    println!(
        "{label}: mark-cuts: the mark of the second root: {}",
        tried(&mut back, &foreign, "another root")
    );
    let text = String::from_utf8_lossy(&whole).into_owned();
    let mut words: Vec<&str> = text.trim_end().split(' ').collect();
    let made = "0".repeat(31) + "1";
    words[2] = &made;
    words.pop();
    let body = words.join(" ");
    let crafted = format!("{body} {:016x}\n", mark_sum(&body));
    std::fs::write(&mark, &crafted).expect("the made mark is laid");
    println!(
        "{label}: mark-cuts: a line of the mark's form with another compartment ({crafted:?}): {}",
        tried(&mut back, crafted.as_bytes(), "another compartment")
    );
    std::fs::write(&mark, &whole).expect("the whole mark is laid again");
    println!(
        "{label}: mark-cuts: the whole mark laid again: {}",
        tried(&mut back, &whole, "whole")
    );
    case.finish();
    held.finish();
    other.finish();
    other_held.finish();
}

fn passes_of(side: &Side) -> Option<u64> {
    let (_, body) = side.call(&get("/v1/health")).ok()?;
    let read: serde_json::Value = serde_json::from_slice(&body).ok()?;
    read["passes"].as_u64()
}

fn service_pid(side: &Side) -> Option<u64> {
    let (_, body) = side.call(&get("/v1/health")).ok()?;
    let read: serde_json::Value = serde_json::from_slice(&body).ok()?;
    Some(read["pid"].as_u64()?).filter(|pid| *pid > 0)
}

fn write_count(pid: u64) -> u64 {
    let text = std::fs::read_to_string(format!("/proc/{pid}/io")).unwrap_or_default();
    let line = text.lines().find_map(|line| line.strip_prefix("syscw: "));
    line.and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

fn last_write(pid: u64, quiet: Duration, poll: Duration) -> Instant {
    let (mut seen, mut last) = (write_count(pid), Instant::now());
    while last.elapsed() < quiet {
        let now = write_count(pid);
        if now != seen {
            seen = now;
            last = Instant::now();
        }
        std::thread::sleep(poll);
    }
    last
}

fn pass_times(label: &str, kept: Option<&Path>) {
    let chunks = knob("TOD_PLAIN_TIMES_CHUNKS", 101);
    let (each, senders) = (
        knob("TOD_PLAIN_TIMES_KEYS", 100),
        knob("TOD_PLAIN_TIMES_SENDERS", 1),
    );
    let (pause, poll) = (
        knob("TOD_PLAIN_TIMES_PAUSE_MS", 0),
        knob("TOD_PLAIN_TIMES_POLL_US", 2_000),
    );
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let root = case.root();
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let mut back = Back::new(root, &side, &held.root().join("ends"));
    println!(
        "{label}: pass-times: {chunks} chunks of {each} keys from {senders} senders, {pause} ms between two \
         chunks, a read of the rest each {poll} us; start: {}",
        back.start(Duration::from_secs(60)).line()
    );
    let mut fed = Vec::new();
    let (mut all_posted, mut all_whole) = (Vec::new(), Vec::new());
    let quiet = knob("TOD_PLAIN_TIMES_QUIET_MS", 0);
    let pid = service_pid(&side).filter(|_| quiet > 0);
    println!(
        "{label}: pass-times: the end of a chunk is read as {}",
        match pid {
            Some(pid) => format!(
                "the last change of the count of write calls of the process {pid}, by /proc, ahead of {quiet} ms \
                 with no change"
            ),
            None => "the health document with no pending arrival and no lease held".to_owned(),
        }
    );
    let began = Instant::now();
    for nth in 0..chunks {
        let ahead = passes_of(&side).unwrap_or(0);
        let from = Instant::now();
        let keys = posts_by(&side, &format!("t{nth}"), each, senders, &mut fed);
        let posted = from.elapsed().as_micros();
        let whole = if let Some(pid) = pid {
            let last = last_write(
                pid,
                Duration::from_millis(quiet),
                Duration::from_micros(poll),
            );
            last.duration_since(from).as_micros()
        } else {
            let until = Instant::now() + Duration::from_secs(120);
            while !at_rest(&side) && Instant::now() < until {
                std::thread::sleep(Duration::from_micros(poll));
            }
            from.elapsed().as_micros()
        };
        let passes = passes_of(&side).unwrap_or(0).saturating_sub(ahead);
        all_posted.push(posted);
        all_whole.push(whole);
        println!(
            "{label}: pass-times: chunk {nth} ahead of it {} keys: {keys:?}; posts {posted} us; to rest {whole} \
             us; passes {passes}; us for each pass {}",
            nth * each,
            whole / u128::from(passes.max(1))
        );
        std::thread::sleep(Duration::from_millis(pause));
    }
    println!(
        "{label}: pass-times: us of the posts of a chunk: {}; us to rest of a chunk: {}",
        spread(all_posted),
        spread(all_whole)
    );
    println!(
        "{label}: pass-times: {} keys inside {} ms; the document: {}; the mark: {}; the stop: {}; rows: {}",
        fed.len(),
        began.elapsed().as_millis(),
        whole_document(&side),
        mark_text(root),
        back.end(support::SIGTERM),
        rows_or_refusal(root, &fed)
    );
    case.finish();
    held.finish();
}

fn reached_read(root: &Path) -> Option<[u64; 3]> {
    let beside = data(root).parent()?.join("reached");
    let text = std::fs::read_to_string(beside).ok()?;
    let words: Vec<&str> = text.split_whitespace().collect();
    let number = |at: usize| -> Option<u64> {
        let whole = words.get(at)?.parse::<u64>().ok()?;
        Some(whole % (1 << 20))
    };
    Some([number(3)?, number(4)?, number(5)?])
}

fn spread(mut values: Vec<u128>) -> String {
    values.sort_unstable();
    let at = |part: usize| values.get(values.len() * part / 100).copied().unwrap_or(0);
    format!(
        "{} values, median {}, ninth decile {}, most {}",
        values.len(),
        at(50),
        at(90),
        values.last().copied().unwrap_or(0)
    )
}

fn file_lag(label: &str, kept: Option<&Path>) {
    let keys = knob("TOD_PLAIN_LAG_KEYS", 1_500);
    let each = usize::try_from(knob("TOD_PLAIN_LAG_DOC_EACH", 25)).expect("a count");
    let (case, held) = (Case::new("plain-root"), Case::new("plain-side"));
    let root = case.root();
    laid(root, kept);
    let side = Side::new(held.root(), root);
    let mut back = Back::new(root, &side, &held.root().join("ends"));
    println!(
        "{label}: file-lag: the span named to the child: {:?}; start: {}",
        std::env::var("TOD_SCRATCH_REACHED_SPAN_MS").ok(),
        back.start(Duration::from_secs(60)).line()
    );
    let mut fed = Vec::new();
    let (began, mut changed_at) = (Instant::now(), Instant::now());
    let mut last_read = reached_read(root);
    let (mut gaps, mut behind, mut ages, mut unhandled) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for nth in 0..keys {
        let id = format!("lag-{nth}");
        if matches!(side.call(&post("/v1/intake", &event(&id))), Ok((202, _))) {
            fed.push(id);
        }
        let read = reached_read(root);
        if read != last_read {
            gaps.push(changed_at.elapsed().as_millis());
            changed_at = Instant::now();
            last_read = read;
        }
        let answered = u128::try_from(fed.len()).expect("a count");
        let file = read.unwrap_or([0; 3]);
        behind.push(answered.saturating_sub(u128::from(file[0])));
        ages.push(changed_at.elapsed().as_millis());
        if fed.len() % each.max(1) == 0
            && let Ok(shown) = health_through(&side)
        {
            let handled = shown
                .accepted
                .unwrap_or(0)
                .saturating_sub(shown.pending.unwrap_or(0));
            unhandled.push(u128::from(handled.saturating_sub(file[2])));
        }
    }
    let posted = began.elapsed().as_millis();
    let at_end = reached_read(root);
    let rest = rested(&side, Duration::from_secs(120));
    println!(
        "{label}: file-lag: {} keys answered 202 inside {posted} ms; the file changed {} times between two \
         of my reads, ms between two changes: {}; answers ahead of the file's last position at each read: \
         {}; ms since the file's last change at each read: {}; handled events ahead of the file's cursor at \
         each {each}th answer: {}; the file at the last answer {at_end:?}; at rest {rest:?}, the file then \
         {:?}; the document: {}",
        fed.len(),
        gaps.len(),
        spread(gaps.clone()),
        spread(behind),
        spread(ages),
        spread(unhandled),
        reached_read(root),
        whole_document(&side)
    );
    println!(
        "{label}: file-lag: the stop: {}; the file behind the stop {:?}; rows: {}",
        back.end(support::SIGTERM),
        reached_read(root),
        rows_or_refusal(root, &fed)
    );
    case.finish();
    held.finish();
}
