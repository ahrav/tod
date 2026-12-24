use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{
    Case, KEY, Side, at_rest, comes_inside, document_line, event, file, given, health_through,
    post, rows, shell, support, words,
};

const ABRT: i32 = 6;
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

fn service(root: &Path, side: &Side, core: Option<&str>, env: &[(&str, String)]) -> (Child, u128) {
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
    let (lines, from) = (side.lines(), Instant::now());
    let process = command.spawn().expect("the child runs");
    let came = comes_inside(Duration::from_secs(120), || {
        side.lines() > lines && health_through(side).is_ok()
    });
    assert!(came, "the service answers its health inside 120 s");
    (process, from.elapsed().as_millis())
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
            other => panic!("no such row: {other}"),
        }
    }
}
