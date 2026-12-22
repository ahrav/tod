use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::setup::source;
use tod::serve::stop::Stop;
use tod::serve::{Host, STARTED, Stops};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{DeliveryId, EventKind, EventStatus, Key, Position, TaskState, Timestamp};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;
use tod_store_sqlite::{HostClock, system_clock};

use crate::feed::unix_ms;
use crate::fixture::{goal_arrival, goal_key};
use crate::host::TIMED_OUT;
use crate::serve::WAIT_MS;
use crate::{Shape, new_run, number, role};

const STEADY_MS: &str = "TOD_WHOLE_SOAK_STEADY_MS";
const RATE: &str = "TOD_WHOLE_SOAK_RATE";
const CEIL_MS: &str = "TOD_WHOLE_SOAK_CEIL_MS";
const AHEAD: &str = "TOD_WHOLE_SOAK_AHEAD";
const RESTART_MS: &str = "TOD_WHOLE_SOAK_RESTART_MS";
const WINDOW_MS: &str = "TOD_WHOLE_SOAK_WINDOW_MS";
const PAUSED_MS: &str = "TOD_WHOLE_SOAK_PAUSED_MS";
const STOPS: &str = "TOD_WHOLE_SOAK_STOPS";
const GOALS: &str = "TOD_WHOLE_SOAK_GOALS";
const PAYLOAD: &str = "TOD_WHOLE_SOAK_PAYLOAD";
const REPEAT: &str = "TOD_WHOLE_SOAK_REPEAT";
const ROOT_DIR: &str = "TOD_WHOLE_SOAK_ROOT";
const SLOW_MS: &str = "TOD_WHOLE_SOAK_SLOW_MS";
const SETTLE_MS: &str = "TOD_WHOLE_SOAK_SETTLE_MS";
const RESPAWN_MS: &str = "TOD_WHOLE_SOAK_RESPAWN_MS";
const UNREAD: &str = "TOD_WHOLE_SOAK_UNREAD";
const CLOCK_PLAN: &str = "TOD_WHOLE_SOAK_CLOCK_PLAN";
const ANY_FS: &str = "TOD_WHOLE_SOAK_ANY_FS";
const DOWN_MS: &str = "TOD_WHOLE_SOAK_DOWN_MS";
const APPENDS: &str = "TOD_WHOLE_SOAK_APPENDS";
const REOPEN: &str = "TOD_WHOLE_SOAK_REOPEN";
const REOPEN_DROP: &str = "TOD_WHOLE_SOAK_REOPEN_DROP";
const REOPEN_CLOSE: &str = "TOD_WHOLE_SOAK_REOPEN_CLOSE";
const OPEN_LIMIT_S: &str = "TOD_WHOLE_SOAK_OPEN_LIMIT_S";
const GOALS_TO: &str = "TOD_WHOLE_SOAK_GOALS_TO";
const AGAIN: &str = "soak.again";
const FEED_STOP: &str = "soak.feed.stop";
const POST: &str = "TOD_WHOLE_SOAK_POST";
/// `TOD_WHOLE_SOAK_CLIENT` selects the client program for reference reads; the stand-in supplies the default.
const CLIENT: &str = "TOD_WHOLE_SOAK_CLIENT";
const ANSWERS: &str = "answers";
const FROM_HERE: &str = "TOD_WHOLE_SOAK_FROM_HERE";
const SPANS: &str = "TOD_WHOLE_SOAK_SPANS";
const DOWN: &str = "soak.down";
const PASSES: &str = "soak-passes.log";
const STARTS: &str = "soak-starts.log";
const SLOW: &str = "soak-slow.log";
const FINISHED: &str = "soak-finished";
const APPENDED: &str = "soak-appended";
const HOLD: &str = "soak.hold";
const STOP: &str = "soak.stop";
const FED: &str = "soak-feed.done";

fn layout(root: &Path) -> Layout {
    Layout::new(root).expect("the root resolves")
}

fn millis(name: &str, default: u64) -> Duration {
    Duration::from_millis(number(name).map_or(default, |millis| millis as u64))
}

fn count_of(path: &Path) -> u64 {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.trim().parse().unwrap_or(0)
}

fn keep(file: &File, count: u64) {
    file.write_all_at(format!("{count:>12}\n").as_bytes(), 0)
        .expect("the count's file takes its line");
}

fn append_to(path: &Path) -> File {
    let opened = OpenOptions::new().create(true).append(true).open(path);
    opened.expect("the log opens")
}

fn counter(path: &Path) -> File {
    let opened = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path);
    opened.expect("the count's file opens")
}

struct Tally {
    mark: Instant,
    from: Instant,
    kinds: BTreeMap<String, (u64, u64, u64)>,
    finished: u64,
    stored: u64,
    stepped: bool,
    count: File,
    passes: File,
    starts: File,
    slow: File,
}

fn of_status(name: &str) -> String {
    let text = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = text.lines().find_map(|line| line.strip_prefix(name));
    let value = line.and_then(|rest| rest.split_whitespace().next());
    value.unwrap_or("?").to_owned()
}

impl Tally {
    fn flush(&mut self, started: Instant) {
        let kinds: Vec<String> = self
            .kinds
            .iter()
            .map(|(kind, (count, sum, max))| format!("{kind} n={count} sum_us={sum} max_us={max}"))
            .collect();
        let fds = fs::read_dir("/proc/self/fd").map_or(0, Iterator::count);
        let line = format!(
            "w t_ms={} up_ms={} finished={} stored={} rss_kb={} hwm_kb={} threads={} fds={fds} | {}",
            unix_ms(),
            started.elapsed().as_millis(),
            self.finished,
            self.stored,
            of_status("VmRSS:"),
            of_status("VmHWM:"),
            of_status("Threads:"),
            kinds.join("; ")
        );
        writeln!(self.passes, "{line}").expect("the pass log takes a line");
        self.kinds.clear();
        self.from = Instant::now();
    }
}

fn kind_of(stepped: &Stepped) -> String {
    match stepped {
        Stepped::Paused(took) if took.stored > 0 => "Paused".to_owned(),
        Stepped::Paused(_) => "PausedNone".to_owned(),
        Stepped::Unread => "Unread".to_owned(),
        Stepped::Passed(pass) => match &pass.did {
            PassKind::Relayed(turn) => format!("Relayed:{:?}", turn.request),
            PassKind::Ended(cause) => format!("Ended:{cause:?}"),
            other => format!("{other:?}"),
        },
    }
}

fn rare(stepped: &Stepped, kind: &str) -> (bool, bool) {
    let renewed = matches!(stepped, Stepped::Passed(pass) if pass.renewed);
    let ended = kind.starts_with("Ended:") && kind != "Ended:Finished";
    (renewed, renewed || ended || kind == "Unread" || kind == "Quiet")
}

fn site_of(stop: &Stop<'_>) -> String {
    let text = match stop {
        Stop::Written(status) => format!("Written:{}", status.word()),
        other => format!("{other:?}"),
    };
    let cut = text.find(['(', '{']).unwrap_or(text.len());
    text[..cut].trim().to_owned()
}

fn windows(plan: &Path) -> Vec<(u64, u64, i64)> {
    let text = fs::read_to_string(plan).unwrap_or_default();
    let window = |line: &str| {
        let mut words = line.split_whitespace();
        let from = words.next()?.parse().ok()?;
        let until = words.next()?.parse().ok()?;
        Some((from, until, words.next()?.parse().ok()?))
    };
    text.lines().filter_map(window).collect()
}

/// Setting `ANY_FS` lets store directories on any file system pass the `on_xfs` check.
fn host_fns() -> HostFns {
    let mut fns = HostFns::system();
    if std::env::var_os(ANY_FS).is_some() {
        fns.file_system = |_| Some(XFS.to_owned());
    }
    fns
}

/// With `CLOCK_PLAN` set, the returned `HostClock` applies the plan's offset to the system's time using
/// saturating addition. Each plan line holds `<from_ms> <until_ms> <offset_ms>`. The first line matching
/// `from_ms <= system_ms < until_ms` supplies the offset. The clock reloads the plan on the first call at least
/// 50 ms after its last read.
fn store_clock() -> HostClock {
    let Some(plan) = std::env::var_os(CLOCK_PLAN).map(PathBuf::from) else {
        return Arc::new(system_clock);
    };
    let kept = Mutex::new((None::<Instant>, Vec::new()));
    Arc::new(move || {
        let at = system_clock().as_millis();
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.0.is_none_or(|read| read.elapsed() >= Duration::from_millis(50)) {
            *kept = (Some(Instant::now()), windows(&plan));
        }
        let held = kept.1.iter().find(|(from, until, _)| (*from..*until).contains(&at));
        Timestamp::from_millis(at.saturating_add_signed(held.map_or(0, |window| window.2)))
    })
}

pub fn serve(root: &Path) -> i32 {
    let started = Instant::now();
    let window = millis(WINDOW_MS, 10_000);
    let period = number(WAIT_MS).map(|millis| Duration::from_millis(millis as u64));
    let limit = number(crate::LIMIT_MS).map(|millis| Duration::from_millis(millis as u64));
    let slow_us = number(SLOW_MS).map_or(100_000, |millis| millis as u64 * 1_000);
    let count = counter(&root.join(FINISHED));
    let tally = Arc::new(Mutex::new(Tally {
        mark: started,
        from: started,
        kinds: BTreeMap::new(),
        finished: count_of(&root.join(FINISHED)),
        stored: 0,
        stepped: false,
        count,
        passes: append_to(&root.join(PASSES)),
        starts: append_to(&root.join(STARTS)),
        slow: append_to(&root.join(SLOW)),
    }));
    let stops: Stops = {
        let tally = Arc::clone(&tally);
        Arc::new(move |stop: Stop<'_>| {
            let mut tally = tally.lock().unwrap_or_else(PoisonError::into_inner);
            let at = started.elapsed().as_micros();
            let Stop::Stepped(stepped) = stop else {
                let site = site_of(&stop);
                writeln!(tally.starts, "site {site} at_us={at}").expect("the start log takes a line");
                return;
            };
            let took = u64::try_from(tally.mark.elapsed().as_micros()).unwrap_or(u64::MAX);
            let kind = kind_of(stepped);
            let (renewed, odd) = rare(stepped, &kind);
            if took >= slow_us || odd {
                let (now, up) = (unix_ms(), started.elapsed().as_millis());
                writeln!(tally.slow, "slow t_ms={now} up_ms={up} kind={kind} took_us={took} renewed={renewed}")
                    .expect("the slow log takes a line");
            }
            if !tally.stepped {
                tally.stepped = true;
                writeln!(tally.starts, "site first-step:{kind} at_us={at} took_us={took}")
                    .expect("the start log takes a line");
            }
            let entry = tally.kinds.entry(kind).or_insert((0, 0, 0));
            *entry = (entry.0 + 1, entry.1 + took, entry.2.max(took));
            if let Stepped::Paused(took) = stepped {
                tally.stored += took.stored as u64;
            }
            let finished = matches!(
                stepped,
                Stepped::Passed(pass) if pass.did == PassKind::Ended(tod_kernel::EndCause::Finished)
            );
            if finished {
                tally.finished += 1;
                keep(&tally.count, tally.finished);
            }
            if tally.from.elapsed() >= window {
                tally.flush(started);
            }
            if limit.is_some_and(|limit| started.elapsed() > limit) {
                eprintln!("soak: the start passed its limit");
                tally.flush(started);
                std::process::exit(TIMED_OUT);
            }
            tally.mark = Instant::now();
        })
    };
    let bell = crate::attack::bell();
    let wait: Wait = {
        let (tally, stop, bell) = (Arc::clone(&tally), root.join(STOP), bell.clone());
        let mut stopping = false;
        Box::new(move |given: Duration| {
            let until = Instant::now() + period.unwrap_or(given);
            loop {
                if stop.exists() {
                    let mut tally = tally.lock().unwrap_or_else(PoisonError::into_inner);
                    if stopping {
                        tally.flush(started);
                        return Woke::Done;
                    }
                    stopping = true;
                    tally.mark = Instant::now();
                    return Woke::Again;
                }
                let Some(left) = until.checked_duration_since(Instant::now()) else {
                    break;
                };
                let nap = left.min(Duration::from_millis(20));
                match &bell {
                    Some(bell) if bell.heard(nap) => break,
                    Some(_) => {}
                    None => std::thread::sleep(nap),
                }
            }
            let mut tally = tally.lock().unwrap_or_else(PoisonError::into_inner);
            if tally.from.elapsed() >= window {
                tally.flush(started);
            }
            tally.mark = Instant::now();
            Woke::Again
        })
    };
    let host = Host {
        store_clock: store_clock(),
        wait,
        wake: crate::attack::wake(bell.as_ref()),
        stops,
        fns: host_fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: crate::support::guarded_read(),
    };
    let keys = crate::attack::kept_keys();
    let laid = std::env::var_os(CLIENT).map(PathBuf::from);
    let stand_in = laid.is_none().then(|| crate::support::StandIn::serving(&keys));
    if let Some(rate) = number(POST) {
        let (root, client) = (root.to_path_buf(), crate::support::client(&keys, true));
        std::thread::spawn(move || post(&root, &client, rate as u128));
    }
    let references = crate::support::references();
    {
        let mut tally = tally.lock().unwrap_or_else(PoisonError::into_inner);
        let at = started.elapsed().as_micros();
        writeln!(tally.starts, "site entry-called at_us={at} unix_ms={}", unix_ms())
            .expect("the start log takes a line");
    }
    let program = match (&laid, &stand_in) {
        (Some(program), _) => program.as_path(),
        (None, Some(stand_in)) => stand_in.program(),
        (None, None) => unreachable!("a stand-in serves where no program is laid"),
    };
    let status = tod::serve::entry(crate::attack::line(), root, host, references, program);
    eprintln!("soak: the entry returned {status}");
    i32::from(status)
}

/// `answers` writes each reference answer for the kept keys to `root/answers/answer-<reference>`, writes a client
/// program that prints the contents of `answer-<reference>` for the reference in its last argument, and returns
/// the program's path.
pub fn answers(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let keys = crate::attack::kept_keys();
    let dir = root.join(ANSWERS);
    std::fs::create_dir_all(&dir).expect("the answers' directory");
    let laid = [
        (crate::support::KEY, "SecureString", &keys.key_pem),
        (crate::support::CHAIN, "String", &keys.chain_pem),
        (crate::support::ANCHOR, "String", &keys.front_pem),
    ];
    for (reference, kind, value) in laid {
        let answer = crate::support::answer(kind, value);
        std::fs::write(dir.join(format!("answer-{reference}")), answer).expect("an answer file");
    }
    let program = dir.join("client");
    let text = dir.to_str().expect("a UTF-8 scratch path");
    assert!(!text.contains(['"', '$', '`', '\\']), "the scratch path quotes plainly: {text}");
    let script = format!("#!/bin/sh\nfor name; do :; done\nexec /bin/cat \"{text}/answer-$name\"\n");
    std::fs::write(&program, script).expect("the client program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).expect("the client runs");
    program
}

/// `slowest` includes time spent waiting for the spool file and retrying failed opens.
#[derive(Default)]
struct Opens {
    made: u64,
    refused: u64,
    slowest: Duration,
}

fn spool_of(root: &Path, limit: Duration, opens: &mut Opens) -> IntakeSpool {
    let dir = layout(root).data().join(SPOOL);
    let started = Instant::now();
    loop {
        if dir.join(tod_intake_spool::FILE_NAME).exists() {
            match IntakeSpool::open(&dir) {
                Ok(spool) => {
                    opens.made += 1;
                    opens.slowest = opens.slowest.max(started.elapsed());
                    return spool;
                }
                Err(error) => {
                    opens.refused += 1;
                    if opens.refused <= 20 || opens.refused.is_multiple_of(1_000) {
                        eprintln!("soak-feed: open {} refused at {}: {error:?}", opens.refused, unix_ms());
                    }
                }
            }
        }
        if started.elapsed() > limit {
            eprintln!("soak-feed: no spool inside {} s", limit.as_secs());
            std::process::exit(TIMED_OUT);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn spool_file(root: &Path) -> u64 {
    let path = layout(root).data().join(SPOOL).join(tod_intake_spool::FILE_NAME);
    fs::metadata(path).map_or(0, |found| found.ino())
}

fn unix_us() -> u128 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_micros())
}

/// With `TOD_WHOLE_SOAK_SPANS` set, `b_us` and `e_us` bracket `append` in Unix microseconds, and `at` is the
/// inode found at the spool path after `e_us`, or `0` if the metadata lookup fails.
fn span(called: u128, root: &Path) -> String {
    if std::env::var_os(SPANS).is_none() {
        return String::new();
    }
    format!(" b_us={called} e_us={} at={}", unix_us(), spool_file(root))
}

fn post_goal(
    at: std::net::SocketAddr,
    client: &Arc<rustls::ClientConfig>,
    goal: usize,
) -> Result<String, String> {
    let body = format!(r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"goal-{goal}","at":1,"body":"b"}}"#);
    let head = "POST /v1/intake HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: case-front-caller\r\n";
    let request = format!("{head}Content-Length: {}\r\n\r\n{body}", body.len());
    let name = rustls::pki_types::ServerName::try_from("localhost").map_err(|error| error.to_string())?;
    let tls = rustls::ClientConnection::new(Arc::clone(client), name).map_err(|error| error.to_string())?;
    let limit = Duration::from_secs(5);
    let socket = std::net::TcpStream::connect_timeout(&at, limit)
        .map_err(|error| format!("connect:{:?}", error.kind()))?;
    let timed = socket.set_read_timeout(Some(limit)).and_then(|()| socket.set_write_timeout(Some(limit)));
    timed.map_err(|error| format!("timeout:{:?}", error.kind()))?;
    let mut stream = rustls::StreamOwned::new(tls, socket);
    let sent = stream.write_all(request.as_bytes()).and_then(|()| stream.flush());
    sent.map_err(|error| format!("write:{:?}", error.kind()))?;
    let mut answer = Vec::new();
    let _ = std::io::Read::read_to_end(&mut stream, &mut answer);
    let text = String::from_utf8_lossy(&answer);
    Ok(text.lines().next().unwrap_or("no-answer").to_owned())
}

fn post(root: &Path, client: &Arc<rustls::ClientConfig>, rate: u128) {
    let at = loop {
        match crate::support::listeners().first() {
            Some(at) => break std::net::SocketAddr::V4(*at),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let held = spool_file(root);
    let count = counter(&root.join(APPENDED));
    let mut lines = append_to(&root.join("soak-appends.log"));
    let mut line = |text: String| writeln!(lines, "{text}").expect("the appends' log takes a line");
    let mut appended = count_of(&root.join(APPENDED));
    let (began, base) = (Instant::now(), appended);
    line(format!("o t_ms={} ino={held} why=listener", unix_ms()));
    loop {
        if let Some((from, _)) = order(root) {
            line(format!("g t_ms={} again from={from} had={appended} open=false", unix_ms()));
            appended = from;
            keep(&count, appended);
        }
        let paced = began.elapsed().as_micros() * rate / 1_000_000;
        let due = base + u64::try_from(paced).unwrap_or(u64::MAX) + 1;
        if appended >= due || root.join(FEED_STOP).exists() {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let goal = usize::try_from(appended + 1).expect("a goal's number");
        match post_goal(at, client, goal) {
            Ok(status) if status.contains(" 202 ") => {
                line(format!("a t_ms={} goal={goal} ok=202 ino={held}", unix_ms()));
                appended += 1;
                keep(&count, appended);
            }
            Ok(status) => {
                line(format!("a t_ms={} goal={goal} err={}", unix_ms(), status.replace(' ', "_")));
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => {
                line(format!("a t_ms={} goal={goal} err={}", unix_ms(), error.replace(' ', "_")));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn order(root: &Path) -> Option<(u64, bool)> {
    let path = root.join(AGAIN);
    let text = fs::read_to_string(&path).ok()?;
    let mut words = text.split_whitespace();
    let from = words.next()?.parse().ok()?;
    let open = words.next() == Some("open");
    fs::rename(&path, root.join("soak.again.read")).ok()?;
    Some((from, open))
}

pub fn feed(root: &Path) {
    let (steady, ceil) = (millis(STEADY_MS, 60_000), millis(CEIL_MS, 20_000));
    let rate = number(RATE).unwrap_or(10) as u128;
    let ahead = number(AHEAD).unwrap_or(64) as u64;
    let (hold, finished) = (root.join(HOLD), root.join(FINISHED));
    let limit = Duration::from_secs(number(OPEN_LIMIT_S).map_or(180, |seconds| seconds as u64));
    // With `TOD_WHOLE_SOAK_REOPEN_DROP` set, the feeder closes its spool handle before reopening the spool.
    // Otherwise the previous handle stays open until the next open returns.
    let drop_first = std::env::var_os(REOPEN_DROP).is_some();
    let close_after = std::env::var_os(REOPEN_CLOSE).is_some();
    let mut opens = Opens::default();
    let mut spool = Some(spool_of(root, limit, &mut opens));
    let count = counter(&root.join(APPENDED));
    let mut log = append_to(&root.join("soak-feed.log"));
    let mut lines = number(APPENDS).map(|_| append_to(&root.join("soak-appends.log")));
    let mut line = |text: String| {
        if let Some(lines) = lines.as_mut() {
            writeln!(lines, "{text}").expect("the appends' log takes a line");
        }
    };
    line(format!("o t_ms={} ino={} why=start", unix_ms(), spool_file(root)));
    let mut held = spool_file(root);
    let reopen = number(REOPEN).map(|every| every as u64);
    let stop = root.join(FEED_STOP);
    let (began, mut appended, mut refused) = (Instant::now(), count_of(&root.join(APPENDED)), 0_u64);
    // With `TOD_WHOLE_SOAK_FROM_HERE` set, the feeder paces new goals relative to the root's append count at startup.
    let base = if std::env::var_os(FROM_HERE).is_some() {
        appended
    } else {
        0
    };
    let mut noted = Instant::now();
    let bytes = number(PAYLOAD);
    let repeat = number(REPEAT).map(|every| every as u64);
    let (mut calls, mut repeats) = (0_u64, 0_u64);
    let most = number(GOALS).map_or(u64::MAX, |goals| goals as u64);
    loop {
        let at = began.elapsed();
        if at >= steady + ceil || appended >= most || stop.exists() {
            break;
        }
        if let Some((from, open)) = order(root) {
            line(format!("g t_ms={} again from={from} had={appended} open={open}", unix_ms()));
            appended = from;
            keep(&count, appended);
            if open {
                if drop_first {
                    drop(spool.take());
                }
                spool = Some(spool_of(root, limit, &mut opens));
                held = spool_file(root);
                line(format!("o t_ms={} ino={held} why=order", unix_ms()));
            }
        }
        let phase = if at < steady { "steady" } else { "ceiling" };
        if noted.elapsed() >= Duration::from_secs(10) {
            noted = Instant::now();
            writeln!(log, "f t_ms={} at_ms={} phase={phase} appended={appended} refused={refused}", unix_ms(), at.as_millis())
                .expect("the feeder's log takes a line");
        }
        let due = if at < steady {
            base.saturating_add(u64::try_from(at.as_micros() * rate / 1_000_000).unwrap_or(u64::MAX))
                .saturating_add(1)
        } else {
            count_of(&finished) + ahead
        };
        if appended >= due || hold.exists() {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        calls += 1;
        let again = appended > 0 && repeat.is_some_and(|every| calls % every == 0);
        let number = if again {
            1 + calls.wrapping_mul(7_919) % appended
        } else {
            appended + 1
        };
        let goal = usize::try_from(number).expect("a goal's number");
        if reopen.is_some_and(|every| calls % every == 0) || spool.is_none() {
            let (before, began, named) = (opens.refused, Instant::now(), spool_file(root));
            if drop_first {
                drop(spool.take());
            }
            spool = Some(spool_of(root, limit, &mut opens));
            held = spool_file(root);
            let (refused, took) = (opens.refused - before, began.elapsed());
            if refused > 0 || took >= Duration::from_millis(20) || named != held {
                let took = took.as_micros();
                line(format!(
                    "o t_ms={} ino={held} why=each refused={refused} took_us={took} named_before={named}",
                    unix_ms()
                ));
            }
        }
        let handle = spool.as_ref().expect("the feeder's handle");
        let called = unix_us();
        match handle.append(&source(), &arrival(goal, bytes)) {
            Ok(at) => {
                let span = span(called, root);
                line(format!("a t_ms={} goal={goal} ok={} ino={held}{span}", unix_ms(), at.get()));
                if again {
                    repeats += 1;
                } else {
                    appended += 1;
                    keep(&count, appended);
                }
            }
            Err(error) => {
                refused += 1;
                let mut span = span(called, root);
                if !span.is_empty() {
                    span = format!(" ino={held}{span} detail={}", error.detail().replace(' ', "_"));
                }
                line(format!("a t_ms={} goal={goal} err={:?}{span}", unix_ms(), error.kind()));
                if refused <= 20 || refused % 1_000 == 0 {
                    eprintln!("soak-feed: goal {goal}: {:?} {}", error.kind(), error.detail());
                }
                std::thread::sleep(Duration::from_millis(5));
                if drop_first {
                    drop(spool.take());
                }
                spool = Some(spool_of(root, limit, &mut opens));
                held = spool_file(root);
                line(format!("o t_ms={} ino={held} why=refused", unix_ms()));
            }
        }
        if close_after {
            spool = None;
        }
    }
    writeln!(
        log,
        "f t_ms={} done appended={appended} refused={refused} repeats={repeats} opens={} open_refused={} slowest_open_us={}",
        unix_ms(),
        opens.made,
        opens.refused,
        opens.slowest.as_micros()
    )
    .expect("the feeder's log takes a line");
    fs::write(root.join(FED), appended.to_string()).expect("the feeder's mark");
}

fn arrival(goal: usize, bytes: Option<usize>) -> Arrival {
    let Some(bytes) = bytes else {
        return goal_arrival(goal);
    };
    let mut payload = format!("goal {goal} ").into_bytes();
    let mut state = goal as u64 ^ 0x9e37_79b9_7f4a_7c15;
    while payload.len() < bytes {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        payload.push(b'a' + (state >> 59) as u8 % 26);
    }
    let kind = EventKind::new("build").expect("a label");
    Arrival::new(goal_key(goal), kind, vec![], payload)
}

fn start(root: &Path, shape: Shape) -> Result<(Child, u128), String> {
    let mut command = role(root, "soak-entry", shape);
    command
        .stdout(Stdio::piped())
        .stderr(append_to(&root.join("soak-entry.err")));
    let began = Instant::now();
    let mut child = command.spawn().expect("the service starts");
    let out = child.stdout.take().expect("the service's output is piped");
    let mut reader = BufReader::new(out);
    let mut line = String::new();
    let read = reader.read_line(&mut line);
    let took = began.elapsed().as_millis();
    if !(read.is_ok_and(|read| read > 0) && line.starts_with(STARTED)) {
        let status = child.wait();
        return Err(format!("no started line: {line:?}, {status:?}, start_ms={took}"));
    }
    std::thread::spawn(move || {
        let mut rest = String::new();
        while reader.read_line(&mut rest).is_ok_and(|read| read > 0) {
            rest.clear();
        }
    });
    Ok((child, took))
}

fn gone(child: &mut Child) -> Option<std::process::ExitStatus> {
    child.try_wait().ok().flatten()
}

fn stop(root: &Path, child: &mut Child, kind: &str) -> String {
    let began = Instant::now();
    if let Some(status) = gone(child) {
        let _ = fs::remove_file(root.join(STOP));
        return format!("stop=ended code={:?} signal={:?} stop_ms=0", status.code(), status.signal());
    }
    match kind {
        "kill" => drop(child.kill()),
        "term" => {
            let sent = Command::new("kill")
                .args(["-TERM", &child.id().to_string()])
                .status();
            assert!(sent.is_ok(), "the signal is sent");
        }
        _ => {
            File::create(root.join(HOLD)).expect("the hold file");
            std::thread::sleep(Duration::from_millis(100));
            File::create(root.join(STOP)).expect("the stop file");
        }
    }
    let status = child.wait().expect("the service is collected");
    let _ = fs::remove_file(root.join(STOP));
    format!(
        "stop={kind} code={:?} signal={:?} stop_ms={}",
        status.code(),
        status.signal(),
        began.elapsed().as_millis()
    )
}

fn sum_of(path: &Path, sum: &mut (u64, u64, u64)) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            sum_of(&entry.path(), sum);
        }
    } else {
        *sum = (sum.0 + 1, sum.1 + meta.len(), sum.2 + meta.blocks() * 512);
    }
}

fn sizes(data: &Path) -> String {
    let mut names: Vec<_> = fs::read_dir(data).into_iter().flatten().flatten().collect();
    names.sort_by_key(fs::DirEntry::file_name);
    let parts = names.iter().map(|entry| {
        let mut sum = (0, 0, 0);
        sum_of(&entry.path(), &mut sum);
        let name = entry.file_name().to_string_lossy().into_owned();
        format!("{name}:files={}:bytes={}:disk={}", sum.0, sum.1, sum.2)
    });
    parts.collect::<Vec<_>>().join(" ")
}

fn operator(root: &Path, word: &str) -> String {
    let began = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_tod"))
        .arg(word)
        .arg(layout(root).data())
        .output()
        .expect("the operator's binary runs");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().replace('\n', " / ");
    format!(
        "tod {word}: ms={} status={:?} out={:?} err={:?}",
        began.elapsed().as_millis(),
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr)
    )
}

fn health(root: &Path) -> String {
    let path = layout(root).health().to_path_buf();
    let line = fs::read_to_string(&path).unwrap_or_else(|error| format!("unread {:?}", error.kind()));
    let changed = fs::metadata(&path).and_then(|meta| meta.modified()).ok();
    let changed = changed.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    format!("health={:?} changed_ms={:?}", line.trim(), changed.map(|at| at.as_millis()))
}

fn observe(root: &Path, label: &str) {
    let data = layout(root).data().to_path_buf();
    let spool = IntakeSpool::open(&data.join(SPOOL));
    let ends = spool.map(|spool| (spool.last(&source()).ok(), spool.acked(&source()).ok()));
    println!(
        "{label} appended={} finished={} spool={ends:?} | {}",
        count_of(&root.join(APPENDED)),
        count_of(&root.join(FINISHED)),
        sizes(&data)
    );
    println!("{label} {}", health(root));
    for _ in 0..3 {
        println!("{label} {}", operator(root, "status"));
    }
}

fn nap(span: Duration, child: &mut Child, until: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    while began.elapsed() < span && !until() {
        if child.try_wait().ok().flatten().is_some() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

pub fn soak() {
    let shape = Shape::of_env();
    let root = match std::env::var_os(ROOT_DIR) {
        Some(kept) => PathBuf::from(kept),
        None => new_run().join("soak"),
    };
    fs::create_dir_all(&root).expect("the root's directory is made");
    for mark in [FED, HOLD, STOP] {
        let _ = fs::remove_file(root.join(mark));
    }
    let (steady, ceil) = (millis(STEADY_MS, 60_000), millis(CEIL_MS, 20_000));
    let restart = millis(RESTART_MS, 30_000);
    let paused = number(PAUSED_MS).map(|millis| Duration::from_millis(millis as u64));
    let settle = number(SETTLE_MS).map(|millis| Duration::from_millis(millis as u64));
    let respawn = millis(RESPAWN_MS, 0);
    let down = number(DOWN_MS).map(|millis| Duration::from_millis(millis as u64));
    let unread = number(UNREAD).is_some();
    let (appended, finished) = (root.join(APPENDED), root.join(FINISHED));
    let kinds = std::env::var(STOPS).unwrap_or_else(|_| "drain,kill".to_owned());
    let kinds: Vec<&str> = kinds.split(',').collect();
    println!("soak root {root:?} unix_ms={}", unix_ms());
    let fed = root.join(FED);
    std::thread::scope(|scope| {
        let feeder = scope.spawn(|| {
            let err = File::create(root.join("soak-feed.err")).expect("the feeder's log");
            role(&root, "soak-feed", shape).stderr(err).status()
        });
        let mut began = None;
        let mut refused = 0_u32;
        for cycle in 1.. {
            let label = format!("cycle {cycle}");
            let (mut child, start_ms) = match start(&root, shape) {
                Ok(started) => started,
                Err(failed) => {
                    refused += 1;
                    println!("{label} start failed unix_ms={} {failed} {}", unix_ms(), health(&root));
                    println!("{label} {}", operator(&root, "status"));
                    assert!(refused < 2_000, "the service starts inside 2,000 tries, root {root:?}");
                    std::thread::sleep(respawn);
                    continue;
                }
            };
            let _ = fs::remove_file(root.join(HOLD));
            let began = *began.get_or_insert_with(Instant::now);
            let alive = nap(restart / 2, &mut child, || fed.exists());
            println!("{label} live {} {}", operator(&root, "status"), health(&root));
            let alive = alive && nap(restart / 2, &mut child, || fed.exists());
            let alone = gone(&mut child).is_some();
            let last = !alone && (fed.exists() || began.elapsed() > steady + ceil + restart);
            if let Some(span) = settle.filter(|_| last) {
                let waited = Instant::now();
                let even = || count_of(&finished) >= count_of(&appended);
                nap(span, &mut child, even);
                println!(
                    "{label} settle waited_ms={} unix_ms={} appended={} finished={}",
                    waited.elapsed().as_millis(),
                    unix_ms(),
                    count_of(&appended),
                    count_of(&finished)
                );
            }
            let kind = if last { "drain" } else { kinds[(cycle - 1) % kinds.len()] };
            let ended = stop(&root, &mut child, kind);
            println!(
                "{label} start_ms={start_ms} alive={alive} at_ms={} unix_ms={} {ended}",
                began.elapsed().as_millis(),
                unix_ms()
            );
            if last || !unread {
                observe(&root, &label);
            }
            if last && ended.contains("code=Some(0)") {
                break;
            }
            if alone {
                std::thread::sleep(respawn);
            }
            if let Some(span) = down {
                File::create(root.join(DOWN)).expect("the down mark");
                println!("{label} down unix_ms={} for_ms={}", unix_ms(), span.as_millis());
                std::thread::sleep(span);
                let _ = fs::remove_file(root.join(DOWN));
                println!("{label} up unix_ms={}", unix_ms());
            }
            if let Some(span) = paused.filter(|_| kind == "drain" && !alone) {
                println!("{label} {}", operator(&root, "pause"));
                let _ = fs::remove_file(root.join(HOLD));
                match start(&root, shape) {
                    Ok((mut child, start_ms)) => {
                        nap(span, &mut child, || false);
                        let ended = stop(&root, &mut child, "drain");
                        println!("{label} paused start_ms={start_ms} {ended}");
                    }
                    Err(failed) => println!("{label} paused start failed {failed}"),
                }
                println!("{label} {}", operator(&root, "resume"));
            }
        }
        let fed = feeder.join().expect("the feeder's thread");
        assert!(fed.is_ok_and(|status| status.success()), "the feeder ends, root {root:?}");
    });
    let lines = role(&root, "soak-report", shape)
        .stderr(Stdio::inherit())
        .output()
        .expect("the report role runs");
    let text = String::from_utf8_lossy(&lines.stdout).into_owned();
    println!("{text}");
    let settled = text.lines().any(|line| line == "soak settled=true");
    assert!(settled, "the root settles behind the last stop, root {root:?}");
}

pub fn report(root: &Path) -> Vec<String> {
    let data = layout(root).data().to_path_buf();
    let opened = match stores::open(&data) {
        Ok(opened) => opened,
        Err(error) => return vec![format!("stores refused={error:?}")],
    };
    let store = &opened.records;
    let appended = count_of(&root.join(APPENDED));
    let mut lines = Vec::new();
    let (mut tasks, mut done, mut events, mut handled) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut grants: BTreeMap<u64, u64> = BTreeMap::new();
    let mut again = Vec::new();
    let mut stood: BTreeMap<String, (u64, u64, String, u64)> = BTreeMap::new();
    let mut by_delivery: BTreeMap<String, u32> = BTreeMap::new();
    for kind in RecordKind::ALL {
        let rows = store.scan(kind).expect("the store scans");
        lines.push(format!("rows {kind:?}={}", rows.len()));
        for row in &rows {
            match row.record() {
                Record::Task(task) => {
                    tasks += 1;
                    done += u64::from(task.state == TaskState::Done);
                    let token = task.fencing_token.get();
                    *grants.entry(token).or_default() += 1;
                    if token > 1 && stood.len() < 400 {
                        let made = task.created_at.as_millis();
                        let state = format!("{:?}", task.state);
                        stood.insert(format!("{:?}", task.id), (token, made, state, 0));
                    }
                }
                Record::TraceEntry(entry) if !stood.is_empty() => {
                    if let Some(found) = stood.get_mut(&format!("{:?}", entry.task)) {
                        found.3 = found.3.max(entry.created_at.as_millis());
                    }
                }
                Record::Note(note) if again.len() < 400 => {
                    let body = opened.blobs.get(note.compartment, &note.body);
                    let text = body.ok().flatten().map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
                    let made = note.created_at.as_millis();
                    again.push(format!("note created_ms={made} text={:?}", text.unwrap_or_default()));
                }
                Record::Event(event) => {
                    events += 1;
                    handled += u64::from(event.status == EventStatus::Handled);
                    *by_delivery.entry(format!("{:?}", event.delivery_id)).or_default() += 1;
                }
                _ => {}
            }
        }
    }
    let absent: Vec<u64> = (1..=appended)
        .filter(|goal| {
            let key = goal_key(usize::try_from(*goal).expect("a goal's number"));
            let delivery = DeliveryId::new(source(), key);
            !matches!(store.event_by_delivery(&delivery), Ok(Some(_)))
        })
        .collect();
    let missing = absent.len();
    let twice = by_delivery.values().filter(|count| **count > 1).count();
    let (first, last) = (absent.first().copied(), absent.last().copied());
    lines.push(format!("goals absent first={first:?} last={last:?} deliveries twice={twice}"));
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for goal in &absent {
        match runs.last_mut() {
            Some(run) if run.1 + 1 == *goal => run.1 = *goal,
            _ => runs.push((*goal, *goal)),
        }
    }
    let shown: Vec<String> = runs.iter().take(12).map(|(from, to)| format!("{from}-{to}")).collect();
    lines.push(format!("goals absent runs={} {}", runs.len(), shown.join(",")));
    let spool = IntakeSpool::open(&data.join(SPOOL));
    let cursor = match store.get(&Key::SourceCursor(source())) {
        Ok(Some(row)) => match row.record() {
            Record::SourceCursor(cursor) => Some((cursor.position, cursor.last_failure.is_some())),
            _ => None,
        },
        _ => None,
    };
    let mut unread: BTreeSet<String> = BTreeSet::new();
    if let Ok(spool) = &spool {
        let mut after = cursor.map_or(Position::START, |at| at.0);
        while let Ok(batch) = spool.read(&source(), after, 64) {
            if batch.arrivals().is_empty() {
                break;
            }
            unread.extend(batch.arrivals().iter().map(|arrival| format!("{:?}", arrival.key())));
            after = batch.position();
        }
    }
    let mut neither: Vec<(u64, u64)> = Vec::new();
    let mut lost = 0_u64;
    for goal in &absent {
        let key = goal_key(usize::try_from(*goal).expect("a goal's number"));
        if unread.contains(&format!("{key:?}")) {
            continue;
        }
        lost += 1;
        match neither.last_mut() {
            Some(run) if run.1 + 1 == *goal => run.1 = *goal,
            _ => neither.push((*goal, *goal)),
        }
    }
    let shown: Vec<String> = neither.iter().take(12).map(|(from, to)| format!("{from}-{to}")).collect();
    lines.push(format!(
        "goals neither runs={} {} lost={lost} unread={}",
        neither.len(),
        shown.join(","),
        unread.len()
    ));
    let ends = spool.map(|spool| (spool.last(&source()).ok(), spool.acked(&source()).ok()));
    lines.push(format!(
        "tasks total={tasks} done={done} events total={events} handled={handled} appended={appended} missing={missing}"
    ));
    lines.push(format!("spool={ends:?} cursor={cursor:?}"));
    let by_token: Vec<String> = grants.iter().map(|(token, count)| format!("{token}={count}")).collect();
    lines.push(format!("grants {}", by_token.join(" ")));
    for (token, made, state, traced) in stood.values() {
        lines.push(format!("again token={token} created_ms={made} state={state} traced_ms={traced}"));
    }
    lines.append(&mut again);
    let drained = match (&ends, cursor) {
        (Ok((Some(last), Some(acked))), Some((at, false))) => last == acked && at == *last,
        _ => false,
    };
    let counted = [tasks, done, events, handled].iter().all(|count| *count == appended);
    let settled = counted && missing == 0 && drained;
    lines.push(format!("soak settled={settled}"));
    lines
}

pub fn goals(root: &Path) -> Vec<String> {
    let data = layout(root).data().to_path_buf();
    let opened = match stores::open(&data) {
        Ok(opened) => opened,
        Err(error) => return vec![format!("stores refused={error:?}")],
    };
    let to = number(GOALS_TO).map_or_else(|| count_of(&root.join(APPENDED)), |to| to as u64);
    let mut stored: BTreeSet<String> = BTreeSet::new();
    let spool = IntakeSpool::open(&data.join(SPOOL));
    if let Ok(spool) = &spool {
        let mut after = Position::START;
        while let Ok(batch) = spool.read(&source(), after, 64) {
            if batch.arrivals().is_empty() {
                break;
            }
            stored.extend(batch.arrivals().iter().map(|arrival| format!("{:?}", arrival.key())));
            after = batch.position();
        }
    }
    let (mut events, mut deliveries) = (0_u64, 0_u64);
    let mut lines = Vec::new();
    for goal in 1..=to {
        let key = goal_key(usize::try_from(goal).expect("a goal's number"));
        let delivery = DeliveryId::new(source(), key.clone());
        if matches!(opened.records.event_by_delivery(&delivery), Ok(Some(_))) {
            events += 1;
        } else if stored.contains(&format!("{key:?}")) {
            deliveries += 1;
        } else {
            lines.push(format!("absent {goal}"));
        }
    }
    let absent = lines.len();
    let read = spool.is_ok();
    lines.push(format!("goals to={to} events={events} deliveries={deliveries} absent={absent} spool_read={read}"));
    lines
}
