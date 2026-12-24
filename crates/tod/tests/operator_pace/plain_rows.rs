use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{
    Case, KEY, Side, Unit, at_rest, comes_inside, ctl, data, document_line, event, file, given,
    health_of, health_through, knob, manager, now_ms, out_of_cache, post, rows, shell, support,
    words,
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
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = match core {
        Some(limit) => {
            let mut command = Command::new("prlimit");
            command.arg(format!("--core={limit}")).arg(exe);
            command
        }
        None => Command::new(exe),
    };
    command.args(words()).envs(given(side)).current_dir(root);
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
            let sent = support::signal(pid, support::SIGTERM);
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
             {other}); {span} ms on the document: {line}; SIGTERM sent={sent}; gone {gone} us on; {}; \
             notes behind the signal (ms on, note): {behind:?}",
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
            other => panic!("no such row: {other}"),
        }
    }
}
