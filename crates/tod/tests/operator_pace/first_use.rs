use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{
    Case, Side, at_rest, binary, comes_inside, data, ended_by_kill, ended_by_term, file, free_port,
    given, knob, pair_plain, pairs_by, plain, post, rows, shell, start, stores, support, words,
};

fn sized(id: &str, body: usize) -> Vec<u8> {
    let text = "b".repeat(body);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    envelope.into_bytes()
}

fn held(main: &Path) -> Result<rusqlite::Connection, String> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let read = || -> rusqlite::Result<rusqlite::Connection> {
        let reader = rusqlite::Connection::open_with_flags(main, flags)?;
        reader.execute_batch("BEGIN")?;
        let _: i64 =
            reader.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
        Ok(reader)
    };
    read().map_err(|error| error.to_string())
}

fn sizes(root: &Path) -> Vec<String> {
    let pairs = pairs_by(&data(root), pair_plain);
    let told = pairs.iter().map(|pair| {
        format!(
            "{}: log {} bytes, {} committed frames of {} bytes a page, {} left-over frames",
            pair.name, pair.log_bytes, pair.frames, pair.page, pair.tail_frames
        )
    });
    told.collect()
}

fn by_reference(from: &Path, to: &Path) -> bool {
    let line = format!(
        "cp -a --reflink=always {}/var {}/",
        from.display(),
        to.display()
    );
    shell(&line)
}

fn made(label: &str, kept: &Path, keep: Option<&Path>) -> (PathBuf, Vec<String>, Case, Case) {
    let (case, side_case) = (Case::new("bound-root"), Case::new("bound-side"));
    let root = case.root().to_path_buf();
    assert!(
        by_reference(kept, &root),
        "{label}: the kept root is copied"
    );
    let read = format!(
        "find {} -type f -exec cat {{}} + > /dev/null",
        data(&root).display()
    );
    let read = shell(&read);
    let opened = Instant::now();
    let said = binary(&root, &["status"]);
    println!(
        "{label}: the kept root copied; each file read once: {read}; this build's status on the \
         stopped root in {} ms: {said}",
        opened.elapsed().as_millis()
    );
    let mut side = Side::new(side_case.root(), &root);
    side.port = free_port();
    let side = side;
    let body = usize::try_from(knob("TOD_BOUND_BODY", 64)).unwrap_or(64);
    let target = 32 + knob("TOD_BOUND_FRAMES", 2_033) * 4_120;
    let limit = Duration::from_secs(knob("TOD_BOUND_LIMIT_S", 120));
    let named = std::env::var("TOD_BOUND_READERS").unwrap_or_else(|_| "records".to_owned());
    let process = start(&root, &side);
    let mut mains = Vec::new();
    support::files_under(&data(&root), &mut mains);
    mains.retain(|path| path.extension().is_some_and(|end| end == "db"));
    let wanted = |main: &PathBuf| {
        let store = main.strip_prefix(data(&root)).ok();
        let store = store.and_then(|path| path.components().next());
        store.is_some_and(|store| named.split(',').any(|name| store.as_os_str() == name))
    };
    let readers: Vec<_> = mains
        .iter()
        .filter(|main| wanted(main))
        .map(|main| held(main))
        .collect();
    let stood: Vec<String> = readers
        .iter()
        .map(|reader| {
            reader
                .as_ref()
                .map_or_else(Clone::clone, |_| "held".to_owned())
        })
        .collect();
    let (halt, next) = (AtomicBool::new(false), AtomicU64::new(0));
    let answered = Mutex::new(Vec::<String>::new());
    let log = data(&root).join("records/store.db-wal");
    let from = Instant::now();
    std::thread::scope(|scope| {
        let feed = || {
            while !halt.load(Ordering::SeqCst) {
                let id = format!("bound-{}", next.fetch_add(1, Ordering::SeqCst));
                let call = side.call(&post("/v1/intake", &sized(&id, body)));
                if matches!(call, Ok((202, _))) {
                    answered.lock().expect("the answered ids").push(id);
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        };
        let senders: Vec<_> = (0..knob("TOD_BOUND_SENDERS", 2))
            .map(|_| scope.spawn(feed))
            .collect();
        let grown = || fs::metadata(&log).map_or(0, |found| found.len()) >= target;
        while from.elapsed() < limit && !grown() {
            std::thread::sleep(Duration::from_micros(200));
        }
        ended_by_kill(process);
        halt.store(true, Ordering::SeqCst);
        for sender in senders {
            sender.join().expect("a sender ends");
        }
    });
    let ran = from.elapsed().as_millis();
    drop(readers);
    let ids = answered.into_inner().expect("the answered ids");
    println!(
        "{label}: the making life: readers on {named}: {stood:?}; events of {body} body bytes; killed \
         at {ran} ms with {} posts answered 202; the pairs it left: {:#?}",
        ids.len(),
        sizes(&root)
    );
    if let Some(keep) = keep {
        let laid = fs::create_dir_all(keep).is_ok() && by_reference(&root, keep);
        let listed = fs::write(keep.join("ids.txt"), ids.join("\n")).is_ok();
        println!(
            "{label}: the stopped root kept under {}: {laid}, its ids: {listed}",
            keep.display()
        );
    }
    (root, ids, case, side_case)
}

fn status_kb(pid: u32, name: &str) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix(name))?;
    line.trim_start_matches(':')
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn sampled(label: &str, nth: u64, root: &Path, side: &Side) {
    let exe = std::env::current_exe().expect("the test binary's path");
    let trace = side.dir.join(format!("trace-{nth}"));
    let mut command = Command::new("strace");
    command.args(["-f", "-y", "-ttt", "-o"]).arg(&trace);
    command.args(["-e", "trace=pread64,pwrite64,fsync,fdatasync"]);
    for log in ["records/store.db-wal", "spool/spool.db-wal"] {
        command.arg("-P").arg(data(root).join(log));
    }
    command.args(["-e", "inject=pread64:delay_enter=1000"]);
    command.args(["-e", "inject=fsync,fdatasync:delay_enter=100000"]);
    command
        .arg(exe)
        .args(words())
        .envs(given(side))
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(file(side, "out"))
        .stderr(file(side, "err"));
    let epoch = || {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        since.map_or(0, |since| since.as_micros())
    };
    let traced = || {
        let text = fs::read_to_string(&trace).unwrap_or_default();
        let first = text.split_whitespace().next();
        first.and_then(|pid| pid.parse::<u32>().ok())
    };
    let lines = side.lines();
    let mut process = command.spawn().expect("the tracer runs");
    let (from, mut child) = (Instant::now(), None);
    let mut samples: Vec<(u128, u64)> = Vec::new();
    while from.elapsed() < Duration::from_secs(60) && side.lines() <= lines {
        child = child.or_else(traced);
        if let Some(rss) = child.and_then(|pid| status_kb(pid, "VmRSS")) {
            samples.push((epoch(), rss));
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    let came = side.lines() > lines;
    let child = child.or_else(traced);
    let peak = child.and_then(|pid| status_kb(pid, "VmHWM"));
    let ended = child.map(|pid| support::signal(pid, support::SIGTERM));
    let gone = |process: &mut std::process::Child| matches!(process.try_wait(), Ok(Some(_)));
    if !comes_inside(Duration::from_secs(20), || gone(&mut process)) {
        let _ = child.map(|pid| support::signal(pid, 9));
    }
    let _ = process.wait();
    let text = fs::read_to_string(&trace).unwrap_or_default();
    let mut told = Vec::new();
    for line in text.lines().filter(|line| !line.contains("resumed")) {
        let mut fields = line.splitn(3, ' ');
        let (Some(_), Some(at), Some(call)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        let Some((seconds, micros)) = at.split_once('.') else {
            continue;
        };
        let (Ok(seconds), Ok(micros)) = (seconds.parse::<u128>(), micros.parse::<u128>()) else {
            continue;
        };
        let entered = seconds * 1_000_000 + micros;
        let args = call.split(") = ").next().unwrap_or(call);
        let mut last = args.rsplit(", ");
        let (offset, count) = (last.next().unwrap_or(""), last.next().unwrap_or(""));
        let large = count.parse::<u64>().is_ok_and(|count| count >= 65_536);
        if !(large || call.contains("sync(")) {
            continue;
        }
        let log = if call.contains("spool.db-wal") {
            "the spool's log"
        } else {
            "the record store's log"
        };
        let name = call.split('(').next().unwrap_or("");
        let inside = samples.iter().find(|(read, _)| *read >= entered + 300);
        let rss = inside.map(|(_, rss)| *rss);
        let ms = entered.saturating_sub(samples.first().map_or(entered, |first| first.0)) / 1_000;
        let sized = if large {
            format!(" of {count} bytes at {offset}")
        } else {
            String::new()
        };
        told.push(format!("{ms} ms: {name} on {log}{sized}: VmRSS {rss:?} kB"));
    }
    let low = samples.iter().map(|sample| sample.1).min();
    let high = samples.iter().map(|sample| sample.1).max();
    println!(
        "{label}: start {nth}: a start traced with each read of the two logs held 1 ms at its entry and \
         each sync 100 ms; the service's process {child:?}; its start line came={came}; {} samples of \
         VmRSS from {low:?} to {high:?} kB; VmHWM at the start line {peak:?} kB; ended by SIGTERM: \
         {ended:?}; the reads and writes of 65,536 bytes or more and the syncs, each with the first \
         sample 0.3 ms inside its entry: {told:#?}",
        samples.len()
    );
}

fn killed_at(root: &Path, side: &Side, log: &Path, nth: u64) -> String {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new("strace");
    command
        .args(["-f", "-qq", "-o", "/dev/null", "-e", "trace=pwrite64", "-P"])
        .arg(log)
        .arg("-e")
        .arg(format!("inject=pwrite64:signal=KILL:when={nth}"))
        .arg(exe)
        .args(words())
        .envs(given(side))
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(file(side, "out"))
        .stderr(file(side, "err"));
    let mut process = command.spawn().expect("the tracer runs");
    let lines = side.lines();
    let from = Instant::now();
    let gone = |process: &mut std::process::Child| matches!(process.try_wait(), Ok(Some(_)));
    let ended = comes_inside(Duration::from_secs(30), || gone(&mut process));
    if !ended {
        let _ = support::signal(process.id(), support::SIGTERM);
    }
    let status = process.wait().map(|status| status.to_string());
    let came = side.lines() > lines;
    format!(
        "write {nth}: ended by itself={ended} in {} ms ({status:?}), its start line came={came}",
        from.elapsed().as_millis()
    )
}

fn started(label: &str, nth: u64, from: &Path, ids: &[String]) {
    let (case, side_case) = (Case::new("bound-start"), Case::new("bound-start-side"));
    let root = case.root();
    assert!(by_reference(from, root), "{label}: the made root is copied");
    let mut side = Side::new(side_case.root(), root);
    side.port = free_port();
    let side = side;
    let ahead = sizes(root);
    if std::env::var_os("TOD_BOUND_SAMPLE").is_some() {
        sampled(label, nth, root, &side);
    }
    if let Ok(aimed) = std::env::var("TOD_BOUND_KILL_LOG") {
        let log = data(root).join(aimed);
        let kills: Vec<String> = (1..=knob("TOD_BOUND_KILLS", 0))
            .map(|write| killed_at(root, &side, &log, write))
            .collect();
        println!(
            "{label}: start {nth}: kills at a write of {}: {kills:#?}; the pairs behind them: {:?}",
            log.display(),
            sizes(root)
        );
    }
    let lines = side.lines();
    let began = Instant::now();
    let process = plain(root, &side);
    let mut up = false;
    while !up && began.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_micros(500));
        up = side.lines() > lines;
    }
    let up_ms = began.elapsed().as_micros() / 100;
    let up_ms = format!("{}.{}", up_ms / 10, up_ms % 10);
    let at_up = (
        status_kb(process.id(), "VmHWM"),
        status_kb(process.id(), "VmRSS"),
    );
    let id = format!("bound-first-{nth}");
    let sent = Instant::now();
    let call = side.call(&post("/v1/intake", &sized(&id, 64)));
    let rested = comes_inside(Duration::from_secs(180), || at_rest(&side));
    let first_ms = sent.elapsed().as_millis();
    let at_rest_kb = (
        status_kb(process.id(), "VmHWM"),
        status_kb(process.id(), "VmRSS"),
    );
    ended_by_term(process);
    let mut all = ids.to_vec();
    all.push(id);
    let rows = rows(root, &all);
    let sound = rows.faults.iter().all(|count| *count == 0) && rows.events >= all.len();
    println!(
        "{label}: start {nth}: the pairs ahead of it: {ahead:?}; up={up} in {up_ms} ms with (VmHWM, \
         VmRSS) kB {at_up:?}; one arrival answered {:?} and the service at rest={rested} {first_ms} ms \
         behind it with (VmHWM, VmRSS) kB {at_rest_kb:?}; the pairs behind it: {:?}; rows {}",
        call.map(|(code, _)| code),
        sizes(root),
        rows.line()
    );
    assert!(sound, "{label}: the rows: {}", rows.line());
    case.finish();
    side_case.finish();
}

fn opened_alone(label: &str, nth: u64, from: &Path) {
    let case = Case::new("bound-open");
    let root = case.root();
    assert!(by_reference(from, root), "{label}: the made root is copied");
    let ahead = sizes(root);
    let began = Instant::now();
    let stores = stores::open_on(&data(root), tod::load::host_clock());
    let stores_us = began.elapsed().as_micros();
    let stores_said = stores.as_ref().map(|_| ()).map_err(ToString::to_string);
    drop(stores);
    let began = Instant::now();
    let spool = tod_intake_spool::IntakeSpool::open(&data(root).join("spool"));
    let spool_us = began.elapsed().as_micros();
    let spool_said = spool.as_ref().map(|_| ()).map_err(ToString::to_string);
    drop(spool);
    println!(
        "{label}: open {nth}: the pairs ahead of it: {ahead:?}; the two stores opened in {stores_us} us \
         ({stores_said:?}); the spool opened in {spool_us} us ({spool_said:?}); the pairs behind: {:?}",
        sizes(root)
    );
    case.finish();
}

#[test]
fn a_start_over_logs_near_the_first_use_bound_is_read_for_its_memory_and_time() {
    let label = "bound";
    if std::env::var_os("TOD_BOUND_WALK").is_none() {
        return;
    }
    let keep = std::env::var_os("TOD_BOUND_KEEP").map(PathBuf::from);
    let starts = knob("TOD_BOUND_STARTS", 3);
    if let Some(from) = std::env::var_os("TOD_BOUND_FROM").map(PathBuf::from) {
        let ids = fs::read_to_string(from.join("ids.txt")).unwrap_or_default();
        let ids: Vec<String> = ids.lines().map(str::to_owned).collect();
        for nth in 0..knob("TOD_BOUND_OPENS", 0) {
            opened_alone(label, nth, &from);
        }
        for nth in 0..starts {
            started(label, nth, &from, &ids);
        }
        return;
    }
    let kept = PathBuf::from(std::env::var_os("TOD_BOUND_ROOT").expect("a kept root is named"));
    let (root, ids, case, side_case) = made(label, &kept, keep.as_deref());
    for nth in 0..starts {
        started(label, nth, &root, &ids);
    }
    case.finish();
    side_case.finish();
}
