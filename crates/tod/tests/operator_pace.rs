#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

#[path = "operator_pace/row_read.rs"]
mod row_read;

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::serve::host::HostFns;
use tod::serve::run::{Stepped, Wait, Wake, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, References};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{EventStatus, TaskState};
use tod_kernel::PassKind;

use support::Case;

use row_read::{
    Step, Views, ahead_by_two_views, ahead_of_the_log, big_word, committed, leafed, stepped,
    stepped_by,
};

const CHILD: &str = "child";

const ROLE: &str = "TOD_CLOCK_ROLE";

const SIDE: &str = "TOD_CLOCK_SIDE";

const TOKEN: &str = "TOD_CLOCK_TOKEN";

const CLIENT: &str = "TOD_CLOCK_CLIENT";

const PORT: &str = "TOD_CLOCK_PORT";

const DIES: &str = "dies-at-a-claim";

const DIED: i32 = 86;

const CALL: Duration = Duration::from_secs(5);

const RETRY: Duration = Duration::from_millis(100);

const GIVE_UP_MS: u64 = 120_000;

const PRINCIPAL: &str = "walk-caller";

const KEY: &str = "walk-key";

const CHAIN: &str = "walk-chain";

const ANCHOR: &str = "walk-anchor";

const LEASE_MS: u64 = 30_000;

const POLL: Duration = Duration::from_millis(50);

const WINDOW_MS: u64 = 60_000;

const SETTLED_MS: u64 = 10_000;

const RENEWED_MS: u64 = 6_000;

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.expect("a clock behind 1970");
    u64::try_from(since.as_millis()).expect("a time in milliseconds")
}

fn built_read(_main: &Path) -> Option<Option<&'static str>> {
    None
}

fn scratch_calls() -> Vec<u64> {
    Vec::new()
}

fn forbid_core_dumps() -> std::io::Result<()> {
    Err(std::io::Error::other(
        "the draft of issue 223 supplies the call that ends core dumps",
    ))
}

fn knob(name: &str, default: u64) -> u64 {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
}

fn timed() -> bool {
    std::env::var_os("TOD_CLOCK_TIMED").is_some()
}

fn earlier_cases() -> bool {
    std::env::var_os("TOD_CLOCK_CASES").is_some()
}

fn range_cases() -> bool {
    std::env::var_os("TOD_RANGE_CASES").is_some()
}

fn note(file: &mut File, text: &str) {
    let line = format!("{} {text}\n", now_ms());
    let _ = file.write_all(line.as_bytes());
}

fn cell_line(token: &str, root: &Path) -> String {
    format!("{token} {}\n", root.display())
}

#[test]
fn child() {
    if std::env::var(ROLE).is_err() {
        return;
    }
    let root = std::env::current_dir().expect("the child's working directory");
    let side = PathBuf::from(std::env::var_os(SIDE).expect("the parent names the side"));
    let token = std::env::var(TOKEN).expect("the parent names the token");
    let marked = fs::read_to_string(side.join("cell")).unwrap_or_default();
    assert_eq!(
        marked,
        cell_line(&token, &root),
        "the child refuses a root that its case did not mark"
    );
    let open = || {
        let mut options = File::options();
        let file = options.create(true).append(true).open(side.join("notes"));
        file.expect("the notes file opens")
    };
    let (mut waits, mut waited) = (open(), 0_u64);
    let (waker, woken) = mpsc::channel::<()>();
    let wake: Wake = Arc::new(move || {
        let _ = waker.send(());
    });
    let slept = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let sleeps = Arc::clone(&slept);
    let wait: Wait = Box::new(move |period| {
        waited += 1;
        note(&mut waits, &format!("wait {waited}"));
        note(&mut waits, &format!("calls {:?}", scratch_calls()));
        let from = Instant::now();
        let _ = woken.recv_timeout(period);
        while woken.try_recv().is_ok() {}
        let micros = u64::try_from(from.elapsed().as_micros()).unwrap_or(u64::MAX);
        sleeps.fetch_add(micros, Ordering::SeqCst);
        Woke::Again
    });
    let hooked = Mutex::new((open(), 0_u64, 0_u64, [0_u64; 7], [0_u64; 7], Instant::now()));
    let dies = side.join(DIES);
    let (limit, limited) = (side.join(FILE_LIMIT), open());
    let limited = Mutex::new(limited);
    let stops = support::stops(move |stop| {
        if let Stop::Written(status) = stop {
            let mut notes = limited.lock().expect("the notes of the file limit");
            limit_files(&limit, &format!("{status:?}"), &mut notes);
        }
        let Stop::Stepped(stepped) = stop else {
            return;
        };
        let mut hooked = hooked.lock().expect("the notes of the hook");
        let (notes, claimed, ended, kinds, micros, last) = &mut *hooked;
        let turn = u64::try_from(last.elapsed().as_micros()).unwrap_or(u64::MAX);
        let turn = turn.saturating_sub(slept.swap(0, Ordering::SeqCst));
        *last = Instant::now();
        micros[kind_of(stepped)] += turn;
        let Stepped::Passed(pass) = stepped else {
            kinds[6] += 1;
            return;
        };
        match &pass.did {
            PassKind::Claimed => {
                kinds[1] += 1;
                *claimed += 1;
                note(notes, &format!("claimed {claimed}"));
                if dies.exists() {
                    std::process::exit(DIED);
                }
            }
            PassKind::Ended(cause) => {
                kinds[5] += 1;
                *ended += 1;
                let [idle, claims, started, quiet, relayed, ends, other] = *kinds;
                let spent: Vec<String> = micros.iter().map(u64::to_string).collect();
                note(
                    notes,
                    &format!(
                        "ended {ended} {cause:?} passes {idle} {claims} {started} {quiet} \
                         {relayed} {ends} {other} micros {}",
                        spent.join(" ")
                    ),
                );
            }
            PassKind::Idle => kinds[0] += 1,
            PassKind::Started => kinds[2] += 1,
            PassKind::Quiet => kinds[3] += 1,
            PassKind::Relayed(_) => kinds[4] += 1,
        }
    });
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        wake,
        stops,
        fns: HostFns::system(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: Box::new(tod_reference_reader::Ended::within),
    };
    let client = PathBuf::from(std::env::var_os(CLIENT).expect("the parent names the client"));
    let names = References {
        key: Some(KEY.to_owned()),
        chain: Some(CHAIN.to_owned()),
        anchor: Some(ANCHOR.to_owned()),
    };
    let port = std::env::var(PORT).unwrap_or_else(|_| "0".to_owned());
    let line = support::LINE.map(|word| if word == "0" { port.as_str() } else { word });
    note(&mut open(), &format!("entry {}", std::process::id()));
    let status = tod::serve::entry(support::words(&line), &root, host, names, &client);
    note(&mut open(), &format!("left {status}"));
    std::process::exit(i32::from(status));
}

const AT_ONCE: &str = "exec /bin/cat \"$dir/answer-$name\"\n";

const FILE_LIMIT: &str = "file-limit";

/// A `<bytes> <status>` mark requests a soft file size limit of `<bytes>` for the child when `Stop::Written`
/// reports the matching status.
fn limit_files(mark: &Path, status: &str, notes: &mut File) {
    let Ok(text) = fs::read_to_string(mark) else {
        return;
    };
    let mut words = text.split_whitespace();
    let (Some(bytes), Some(at)) = (words.next(), words.next()) else {
        return;
    };
    if at != status {
        return;
    }
    let own = std::process::id().to_string();
    let mut set = Command::new("prlimit");
    set.args(["--pid", &own, &format!("--fsize={bytes}:")]);
    let set = set.stdin(Stdio::null()).status();
    note(notes, &format!("file-limit {bytes} at {status}: {set:?}"));
}

#[derive(Debug, Clone, Default)]
struct Life {
    pid: u32,
    began: u64,
    claims: Vec<u64>,
    ends: Vec<u64>,
    waits: Vec<u64>,
    last: u64,
    left: Option<String>,
}

impl Life {
    fn stood(&self) -> bool {
        self.claims.len() > self.ends.len()
    }

    fn task_ms(&self, from: u64, to: u64) -> (usize, u64) {
        let pairs = self.claims.iter().zip(&self.ends);
        let inside = pairs.filter(|(_, end)| (from..to).contains(*end));
        let mut took: Vec<u64> = inside.map(|(claim, end)| end - claim).collect();
        took.sort_unstable();
        (took.len(), took.get(took.len() / 2).copied().unwrap_or(0))
    }
}

struct Side {
    dir: PathBuf,
    client: PathBuf,
    token: String,
    port: u16,
    caller: Arc<rustls::ClientConfig>,
}

impl Side {
    fn new(dir: &Path, root: &Path) -> Self {
        let text = dir.to_str().expect("a UTF-8 scratch path");
        let plain = |text: &str| !text.contains(['\'', '"', '$', '`', '\\', ' ', '%']);
        assert!(
            plain(text) && plain(&root.display().to_string()),
            "the scratch paths quote plainly: {text}"
        );
        let client = dir.join("client");
        let script = format!(
            "#!/bin/sh\nfor name; do :; done\ndir='{text}'\n\
             printf '%s %s\\n' \"$$\" \"$name\" >> \"$dir/calls\"\n\
             . \"$dir/plan-$name\"\n"
        );
        fs::write(&client, script).expect("the made client");
        fs::set_permissions(&client, fs::Permissions::from_mode(0o700)).expect("the client runs");
        let token = format!("{}-{}", std::process::id(), now_ms());
        fs::write(dir.join("cell"), cell_line(&token, root)).expect("the cell's mark");
        let keys = support::keys();
        let fixed = std::env::var("TOD_CLOCK_PORTS").is_ok_and(|ports| ports == "fixed");
        let free = || {
            let held = TcpListener::bind("127.0.0.1:0").expect("a free port");
            held.local_addr().expect("the port's address").port()
        };
        let side = Self {
            dir: dir.to_path_buf(),
            client,
            token,
            port: if fixed { free() } else { 0 },
            caller: support::client(&keys, true),
        };
        let answers = [
            (KEY, "SecureString", &keys.key_pem),
            (CHAIN, "String", &keys.chain_pem),
            (ANCHOR, "String", &keys.front_pem),
        ];
        for (name, kind, pem) in answers {
            side.put(&format!("answer-{name}"), &support::answer(kind, pem));
            side.put(&format!("plan-{name}"), AT_ONCE);
        }
        side
    }

    fn put(&self, name: &str, text: &str) {
        let new = self.dir.join(format!("{name}.new"));
        fs::write(&new, text).expect("a file of the side");
        fs::rename(new, self.dir.join(name)).expect("a file of the side takes its name");
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn lines(&self) -> usize {
        let out = self.text("out");
        let lined = |line: &&str| support::started(line).is_some();
        out.lines().filter(lined).count()
    }

    fn address(&self) -> Option<SocketAddr> {
        let out = self.text("out");
        out.lines().filter_map(support::started).next_back()
    }

    fn call(&self, request: &[u8]) -> Result<(u16, Vec<u8>), String> {
        let answer = self.raw(request)?;
        let (status, _, body) = support::parts(&answer);
        let code = status.split(' ').nth(1).and_then(|code| code.parse().ok());
        Ok((code.ok_or_else(|| format!("status {status}"))?, body))
    }

    fn raw(&self, request: &[u8]) -> Result<Vec<u8>, String> {
        self.raw_within(request, CALL)
    }

    fn call_within(&self, request: &[u8], limit: Duration) -> Result<(u16, Vec<u8>), String> {
        let answer = self.raw_within(request, limit)?;
        let (status, _, body) = support::parts(&answer);
        let code = status.split(' ').nth(1).and_then(|code| code.parse().ok());
        Ok((code.ok_or_else(|| format!("status {status}"))?, body))
    }

    fn raw_within(&self, request: &[u8], limit: Duration) -> Result<Vec<u8>, String> {
        let at = self.address().ok_or_else(|| "no start line".to_owned())?;
        let told = |what: &str, error: &std::io::Error| format!("{what} {:?}", error.kind());
        let name = rustls::pki_types::ServerName::try_from("localhost");
        let name = name.map_err(|error| error.to_string())?;
        let tls = rustls::ClientConnection::new(Arc::clone(&self.caller), name);
        let tls = tls.map_err(|error| format!("client {error}"))?;
        let socket = TcpStream::connect_timeout(&at, limit);
        let socket = socket.map_err(|error| told("connect", &error))?;
        let bounded = socket.set_read_timeout(Some(limit));
        let bounded = bounded.and_then(|()| socket.set_write_timeout(Some(limit)));
        let bounded = bounded.and_then(|()| socket.set_nodelay(true));
        bounded.map_err(|error| told("bound", &error))?;
        let mut stream = rustls::StreamOwned::new(tls, socket);
        while stream.conn.is_handshaking() {
            let shaken = stream.conn.complete_io(&mut stream.sock);
            shaken.map_err(|error| told("handshake", &error))?;
        }
        let written = stream.write_all(request).and_then(|()| stream.flush());
        written.map_err(|error| told("write", &error))?;
        let mut answer = Vec::new();
        let read = stream.read_to_end(&mut answer);
        let headed = answer.windows(4).any(|window| window == b"\r\n\r\n");
        if !headed {
            let cause = read.err().map_or_else(
                || "Closed".to_owned(),
                |error| format!("{:?}", error.kind()),
            );
            return Err(format!("read {cause} bytes={}", answer.len()));
        }
        Ok(answer)
    }

    fn lives(&self) -> Vec<Life> {
        let mut lives: Vec<Life> = Vec::new();
        for line in self.text("notes").lines() {
            let mut fields = line.splitn(3, ' ');
            let at = fields.next().and_then(|at| at.parse::<u64>().ok());
            let (Some(at), Some(word)) = (at, fields.next()) else {
                continue;
            };
            let rest = fields.next().unwrap_or("");
            if word == "entry" {
                lives.push(Life {
                    pid: rest.parse().unwrap_or(0),
                    began: at,
                    last: at,
                    ..Life::default()
                });
                continue;
            }
            let Some(life) = lives.last_mut() else {
                continue;
            };
            life.last = at;
            match word {
                "claimed" => life.claims.push(at),
                "ended" => life.ends.push(at),
                "wait" => life.waits.push(at),
                "left" => life.left = Some(rest.to_owned()),
                _ => {}
            }
        }
        lives
    }

    fn rested_behind(&self, at: u64) -> bool {
        let lives = self.lives();
        let rest = lives
            .last()
            .and_then(|life| life.waits.last().map(|wait| (*wait, life.last)));
        rest.is_some_and(|(wait, last)| wait == last && wait > at)
    }

    fn settled(&self, fed: usize) -> bool {
        let lives = self.lives();
        let Some(life) = lives.last() else {
            return false;
        };
        let ended: usize = lives.iter().map(|life| life.ends.len()).sum();
        let resting = life.waits.last().is_some_and(|wait| *wait == life.last);
        resting && (ended >= fed || life.last >= life.began + LEASE_MS + RENEWED_MS)
    }
}

fn file(side: &Side, name: &str) -> File {
    let mut options = File::options();
    let file = options.create(true).append(true).open(side.dir.join(name));
    file.expect("a file of the side")
}

fn given(side: &Side) -> Vec<(&'static str, String)> {
    let shown = |path: &Path| path.display().to_string();
    let role = (ROLE, "up".to_owned());
    let (side_dir, token) = ((SIDE, shown(&side.dir)), (TOKEN, side.token.clone()));
    let port = (PORT, side.port.to_string());
    vec![role, side_dir, token, port, (CLIENT, shown(&side.client))]
}

fn words() -> [&'static str; 4] {
    [CHILD, "--exact", "--nocapture", "--test-threads=1"]
}

fn plain(root: &Path, side: &Side) -> std::process::Child {
    let exe = std::env::current_exe().expect("the test binary's path");
    // When the child ignores SIGXFSZ, a nonempty write starting at the file size limit fails with EFBIG.
    let mut command = if std::env::var_os("TOD_PACE_IGNORE_XFSZ").is_some() {
        let mut command = Command::new("env");
        command.arg("--ignore-signal=XFSZ").arg(exe);
        command
    } else {
        Command::new(exe)
    };
    command
        .args(words())
        .envs(given(side))
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(file(side, "out"))
        .stderr(file(side, "err"));
    command.spawn().expect("the child runs")
}

fn manager() -> bool {
    static ANSWERS: OnceLock<bool> = OnceLock::new();
    *ANSWERS.get_or_init(|| {
        let mut probe = Command::new("systemd-run");
        probe.args(["--user", "--scope", "--quiet", "--collect", "/bin/true"]);
        probe.stdin(Stdio::null()).stderr(Stdio::null());
        let answers = probe.status().is_ok_and(|status| status.success());
        if !answers {
            println!("clock: no user manager answers here, so the case did not run");
        }
        answers
    })
}

fn ctl(words: &[&str]) -> (bool, String) {
    let mut command = Command::new("systemctl");
    command.arg("--user").args(words).stdin(Stdio::null());
    let output = command.output().expect("systemctl runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.success(), text)
}

fn made(mut command: Command, name: &str) {
    let output = command.stdin(Stdio::null()).output();
    let output = output.expect("systemd-run runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "the unit {name} is made: {said}");
}

struct Unit {
    name: String,
    plan: Option<String>,
}

impl Drop for Unit {
    fn drop(&mut self) {
        self.unplanned();
        let _ = ctl(&["kill", "--signal=KILL", &self.name]);
        let _ = ctl(&["stop", &self.name]);
        let _ = ctl(&["reset-failed", &self.name]);
    }
}

impl Unit {
    fn service(hint: &str, settings: &[String], root: &Path, side: &Side) -> Self {
        let exe = std::env::current_exe().expect("the test binary's path");
        Self::service_of(&exe, hint, settings, root, side)
    }

    fn service_of(exe: &Path, hint: &str, settings: &[String], root: &Path, side: &Side) -> Self {
        let name = format!(
            "tod-walk-{}-{hint}-{}.service",
            std::process::id(),
            now_ms()
        );
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--quiet", "--no-block", "-p", "Type=exec"]);
        command.arg(format!("--unit={name}"));
        command.arg(format!("--working-directory={}", root.display()));
        for (stream, name) in [("StandardOutput", "out"), ("StandardError", "err")] {
            let path = side.dir.join(name);
            command.args(["-p", &format!("{stream}=append:{}", path.display())]);
        }
        for setting in settings {
            command.args(["-p", setting]);
        }
        for (name, value) in given(side) {
            command.arg(format!("--setenv={name}={value}"));
        }
        command.arg(exe).args(words());
        made(command, &name);
        Self { name, plan: None }
    }

    fn file_of(link: &Path, settings: &[String], root: &Path, side: &Side) -> Self {
        let name = format!("tod-walk-{}-one.service", std::process::id());
        let file = side.dir.join(&name);
        if !file.exists() {
            let mut text = format!(
                "[Service]\nType=exec\nWorkingDirectory={}\n",
                root.display()
            );
            for (stream, to) in [("StandardOutput", "out"), ("StandardError", "err")] {
                let path = side.dir.join(to);
                text.push_str(&format!("{stream}=append:{}\n", path.display()));
            }
            for setting in settings {
                text.push_str(&format!("{setting}\n"));
            }
            for (key, value) in given(side) {
                text.push_str(&format!("Environment=\"{key}={value}\"\n"));
            }
            text.push_str(&format!(
                "ExecStart={} {}\n",
                link.display(),
                words().join(" ")
            ));
            fs::write(&file, text).expect("the unit file is written");
            let linked = ctl(&["link", "--runtime", &file.display().to_string()]);
            assert!(linked.0, "the unit file {name} is linked: {}", linked.1);
        }
        let started = ctl(&["start", "--no-block", &name]);
        assert!(started.0, "the unit {name} is started: {}", started.1);
        Self { name, plan: None }
    }

    fn planned(&mut self, interval_s: u64) {
        let plan = self.name.replace(".service", "-plan");
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--quiet", "--timer-property=AccuracySec=100ms"]);
        command.arg(format!("--unit={plan}"));
        command.arg(format!("--on-active={interval_s}s"));
        command.arg(format!("--on-unit-active={interval_s}s"));
        command.args(["systemctl", "--user", "restart", &self.name]);
        made(command, &plan);
        self.plan = Some(plan);
    }

    fn unplanned(&mut self) {
        if let Some(plan) = self.plan.take() {
            let _ = ctl(&["stop", &format!("{plan}.timer")]);
            let _ = ctl(&["stop", &format!("{plan}.service")]);
        }
    }
}

impl Unit {
    fn show(&self) -> BTreeMap<String, String> {
        let names = "ActiveState,SubState,Result,NRestarts,MainPID,ControlGroup";
        let (_, text) = ctl(&["show", &self.name, "-p", names]);
        let pairs = text.lines().filter_map(|line| line.split_once('='));
        pairs
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    fn stop(&self) -> u128 {
        let began = Instant::now();
        let _ = ctl(&["stop", &self.name]);
        began.elapsed().as_millis()
    }

    fn journal(&self) -> Vec<(u64, String)> {
        let mut command = Command::new("journalctl");
        command.args(["--user", "-o", "short-unix", "--no-pager", "-u", &self.name]);
        let output = command.stdin(Stdio::null()).output();
        let text = output.map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
        let text = text.unwrap_or_default();
        let mut lines = Vec::new();
        for line in text.lines() {
            let Some((stamp, rest)) = line.split_once(' ') else {
                continue;
            };
            let Ok(seconds) = stamp.parse::<f64>() else {
                continue;
            };
            let said = rest.split_once(": ").map_or(rest, |(_, said)| said);
            lines.push((
                (seconds * 1_000.0) as u64,
                said.replace(&self.name, "<unit>"),
            ));
        }
        lines
    }
}

fn state_of(shown: &BTreeMap<String, String>) -> String {
    let of = |name: &str| shown.get(name).map_or("-", String::as_str).to_owned();
    let (active, sub, result) = (of("ActiveState"), of("SubState"), of("Result"));
    format!("{active}/{sub}/{result}/restarts={}", of("NRestarts"))
}

#[derive(Debug, Clone, Copy, Default)]
struct Memory {
    at: u64,
    current: u64,
    anon: u64,
    cache: u64,
    at_max: u64,
    kills: u64,
    rss_kb: u64,
}

fn memory_in(group: &str, pid: &str) -> Option<Memory> {
    if group.is_empty() {
        return None;
    }
    let read = |name: &str| {
        fs::read_to_string(format!("/sys/fs/cgroup{group}/{name}")).unwrap_or_default()
    };
    let (stat, events) = (read("memory.stat"), read("memory.events"));
    let field = |text: &str, name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|rest| rest.trim().parse::<u64>().ok())
    };
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let rss = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    let rss = rss.and_then(|line| line.split_whitespace().next());
    Some(Memory {
        at: now_ms(),
        current: read("memory.current").trim().parse().ok()?,
        anon: field(&stat, "anon ")?,
        cache: field(&stat, "file ")?,
        at_max: field(&events, "max ").unwrap_or(0),
        kills: field(&events, "oom_kill ").unwrap_or(0),
        rss_kb: rss.and_then(|value| value.parse().ok()).unwrap_or(0),
    })
}

fn health_of(root: &Path) -> String {
    let Ok(text) = fs::read_to_string(root.join("var/tod/health.json")) else {
        return "absent".to_owned();
    };
    let Ok(line) = serde_json::from_str::<serde_json::Value>(&text) else {
        return "unread".to_owned();
    };
    let word = |name: &str| line[name].as_str().unwrap_or("-").to_owned();
    let pid = line["pid"].as_u64().unwrap_or(0);
    let alive = Path::new(&format!("/proc/{pid}")).exists();
    format!("{}/{}/alive={alive}", word("status"), word("reason"))
}

fn until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) -> u128 {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < limit, "{what}: not inside {limit:?}");
        std::thread::sleep(POLL);
    }
    began.elapsed().as_millis()
}

fn ended_by_term(mut process: std::process::Child) {
    assert!(
        support::signal(process.id(), support::SIGTERM),
        "the signal is sent"
    );
    let status = process.wait().expect("the child is reaped");
    assert_eq!(
        status.signal(),
        Some(support::SIGTERM),
        "the stop: {status}"
    );
}

fn build(root: &Path, side: &Side) {
    let lines = side.lines();
    let process = plain(root, side);
    until("the first start's line", Duration::from_secs(60), || {
        side.lines() > lines
    });
    ended_by_term(process);
}

fn event(id: &str) -> Vec<u8> {
    let text = "b".repeat(64);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    envelope.into_bytes()
}

fn post(path: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

fn get(path: &str) -> Vec<u8> {
    let head =
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\r\n");
    head.into_bytes()
}

fn data(root: &Path) -> PathBuf {
    root.join("var/tod/data")
}

#[derive(Debug, Default)]
struct Fed {
    ids: Vec<String>,
    at: Vec<u64>,
    taken: Vec<u64>,
    refused: Vec<(u64, String)>,
    slowest: u64,
    gave_up: bool,
}

impl Fed {
    fn offer(&mut self, side: &Side, id: &str, due: u64, halt: &AtomicBool) -> bool {
        let request = post("/v1/intake", &event(id));
        loop {
            let from = now_ms();
            match side.call(&request) {
                Ok((202, _)) => {
                    self.slowest = self.slowest.max(now_ms() - from);
                    return true;
                }
                Ok((code, _)) => self.refused.push((from, code.to_string())),
                Err(cause) => self.refused.push((from, cause)),
            }
            if halt.load(Ordering::SeqCst) || now_ms() > due + GIVE_UP_MS {
                return false;
            }
            std::thread::sleep(RETRY);
        }
    }
}

const SENDER_A_SECOND: u64 = 8;

fn feed_by_the_clock(side: &Side, a_second: u64, seconds: u64, halt: &AtomicBool) -> Fed {
    feed_tagged(side, "clock", a_second, seconds, halt)
}

fn feed_tagged(side: &Side, tag: &str, a_second: u64, seconds: u64, halt: &AtomicBool) -> Fed {
    let (began, senders) = (now_ms(), a_second.div_ceil(SENDER_A_SECOND).max(1));
    let send = |sender: u64| {
        let mut fed = Fed::default();
        for nth in (sender..a_second * seconds).step_by(senders as usize) {
            let due = began + nth * 1_000 / a_second;
            let ahead = due.saturating_sub(now_ms());
            std::thread::sleep(Duration::from_millis(ahead));
            let id = format!("{tag}-{nth}");
            if halt.load(Ordering::SeqCst) || !fed.offer(side, &id, due, halt) {
                fed.gave_up = true;
                halt.store(true, Ordering::SeqCst);
                break;
            }
            fed.ids.push(id);
            fed.at.push(due);
            fed.taken.push(now_ms());
        }
        fed
    };
    let parts: Vec<Fed> = std::thread::scope(|scope| {
        let senders: Vec<_> = (0..senders)
            .map(|sender| scope.spawn(move || send(sender)))
            .collect();
        let ended = senders
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        ended.collect()
    });
    let mut fed = Fed::default();
    let mut sent = Vec::new();
    for part in parts {
        sent.extend(part.ids.into_iter().zip(part.at).zip(part.taken));
        fed.refused.extend(part.refused);
        fed.slowest = fed.slowest.max(part.slowest);
        fed.gave_up |= part.gave_up;
    }
    sent.sort_by_key(|((_, due), _)| *due);
    fed.refused.sort();
    for ((id, due), taken) in sent {
        fed.ids.push(id);
        fed.at.push(due);
        fed.taken.push(taken);
    }
    fed
}

struct Rows {
    events: usize,
    tasks: usize,
    done: usize,
    regranted: usize,
    again: HashSet<usize>,
    open: Vec<String>,
    faults: [usize; 5],
}

impl Rows {
    fn whole(&self, fed: usize) -> bool {
        self.faults.iter().all(|count| *count == 0)
            && (self.events, self.tasks, self.done) == (fed, fed, fed)
    }

    fn line(&self) -> String {
        let [unhandled, unbound, unheld, doubled, missing] = self.faults;
        format!(
            "events={} tasks={} done={} granted_twice={} open={:?} unhandled={unhandled} \
             unbound={unbound} unheld={unheld} doubled={doubled} missing={missing}",
            self.events, self.tasks, self.done, self.regranted, self.open
        )
    }
}

fn rows(root: &Path, fed: &[String]) -> Rows {
    let opened = stores::open_on(&data(root), tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let done = tasks.iter().filter(|task| task.state == TaskState::Done);
    let done: HashSet<String> = done.map(|task| task.id.to_string()).collect();
    let open = tasks.iter().filter(|task| task.state != TaskState::Done);
    let open: Vec<String> = open.map(|task| format!("{:?}", task.state)).collect();
    let regranted = tasks.iter().filter(|task| task.fencing_token.get() > 1);
    let regranted: HashSet<String> = regranted.map(|task| task.id.to_string()).collect();
    let twice = |event: &&tod_core::records::Event| {
        let task = event.task.map(|id| id.to_string());
        task.is_some_and(|id| regranted.contains(&id))
    };
    let twice: HashSet<&str> = events
        .iter()
        .filter(twice)
        .map(|event| event.delivery_id.key().as_str())
        .collect();
    let again = fed
        .iter()
        .enumerate()
        .filter(|(_, id)| twice.contains(id.as_str()));
    let again: HashSet<usize> = again.map(|(index, _)| index).collect();
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut unhandled, mut unbound, mut unheld) = (0, 0, 0);
    for event in &events {
        *keys.entry(event.delivery_id.key().as_str()).or_default() += 1;
        unhandled += usize::from(event.status != EventStatus::Handled);
        let task = event.task.map(|id| id.to_string());
        unbound += usize::from(!task.is_some_and(|id| done.contains(&id)));
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        unheld += usize::from(!matches!(stored, Ok(Some(_))));
    }
    let doubled = keys.values().filter(|count| **count > 1).count();
    let missing = fed.iter().filter(|id| !keys.contains_key(id.as_str()));
    Rows {
        events: events.len(),
        tasks: tasks.len(),
        done: done.len(),
        regranted: regranted.len(),
        again,
        open,
        faults: [unhandled, unbound, unheld, doubled, missing.count()],
    }
}

fn status_of(root: &Path) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("status").arg(data(root)).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    let source = out.lines().find(|line| line.starts_with("source="));
    let field = |name: &str| {
        let words = source.unwrap_or("").split_whitespace();
        let found = words.filter_map(|word| word.strip_prefix(name)).next();
        found.unwrap_or("-").to_owned()
    };
    let alerts = out.lines().filter(|line| line.starts_with("alert "));
    format!(
        "code={:?} state={} pending={} alerts={}",
        output.status.code(),
        field("state="),
        field("pending="),
        alerts.count(),
    )
}

fn at_rest(side: &Side) -> bool {
    let read = health_through(side).ok();
    read.is_some_and(|read| read.pending == Some(0) && read.leases == 0)
}

fn finish(root: &Path, side: &Side, fed: &[String], label: &str) -> Rows {
    let before = side.lives().len();
    let process = plain(root, side);
    let limit = Duration::from_millis(LEASE_MS * 3);
    until("the last start settles", limit, || {
        side.lives().len() > before && side.settled(fed.len())
    });
    let (from, bound) = (
        Instant::now(),
        Duration::from_millis(LEASE_MS + 2 * RENEWED_MS),
    );
    let mut rested = at_rest(side);
    while !rested && from.elapsed() < bound {
        std::thread::sleep(POLL);
        rested = at_rest(side);
    }
    println!(
        "{label}: the last service rests by its document: {rested}, {} ms behind its count of ended tasks",
        from.elapsed().as_millis()
    );
    ended_by_term(process);
    let rows = rows(root, fed);
    println!("{label}: rows {}", rows.line());
    rows
}

#[derive(Debug, Default)]
struct Mapped {
    end: Vec<Option<u64>>,
    stood: Vec<(usize, usize, u64)>,
}

fn mapped(lives: &[Life], count: usize, again: &HashSet<usize>) -> Mapped {
    let mut found = Mapped {
        end: vec![None; count],
        stood: Vec::new(),
    };
    let (mut next, mut open) = (0_usize, VecDeque::<(usize, u64)>::new());
    for (nth, life) in lives.iter().enumerate() {
        let mut last = None;
        for (at, claim) in life.claims.iter().enumerate() {
            let due = open.front().is_some_and(|(_, from)| claim >= from);
            let taken = if due { open.pop_front() } else { None };
            let arrival = taken.map_or(next, |(arrival, _)| arrival);
            next += usize::from(taken.is_none());
            last = Some((arrival, *claim));
            if let (Some(end), Some(slot)) = (life.ends.get(at), found.end.get_mut(arrival)) {
                *slot = Some(*end);
            }
        }
        match last.filter(|_| life.stood()) {
            Some((arrival, claim)) if again.contains(&arrival) => {
                open.push_back((arrival, claim + LEASE_MS));
                found.stood.push((nth, arrival, claim));
            }
            Some((arrival, _)) => {
                if let Some(slot) = found.end.get_mut(arrival) {
                    *slot = Some(life.last);
                }
            }
            None if again.contains(&next) => {
                open.push_back((next, life.last + LEASE_MS));
                found.stood.push((nth, next, life.last));
                next += 1;
            }
            None => {}
        }
    }
    found
}

fn spread(values: &mut [u64]) -> String {
    values.sort_unstable();
    let at = |share: usize| values.get((values.len() * share / 100).min(values.len().max(1) - 1));
    let of = |share: usize| at(share).copied().unwrap_or(0);
    format!(
        "n={} min={} p50={} p90={} p99={} max={}",
        values.len(),
        of(0),
        of(50),
        of(90),
        of(99),
        of(100)
    )
}

#[derive(Debug, Clone, Default)]
struct Document {
    pid: u64,
    status: String,
    paused: Option<bool>,
    leases: u64,
    state: String,
    accepted: Option<u64>,
    pending: Option<u64>,
    oldest_ms: Option<u64>,
    refused: (Option<u64>, Option<u64>),
    failed: Option<String>,
    failed_ms: Option<u64>,
}

impl Document {
    fn of(body: &[u8]) -> Option<Self> {
        let read: serde_json::Value = serde_json::from_slice(body).ok()?;
        let source = &read["sources"][0];
        Some(Self {
            pid: read["pid"].as_u64()?,
            status: read["status"].as_str()?.to_owned(),
            paused: read["paused"].as_bool(),
            leases: read["leases_held"].as_u64()?,
            state: source["state"].as_str()?.to_owned(),
            accepted: source["accepted"].as_u64(),
            pending: source["pending"].as_u64(),
            oldest_ms: source["oldest_pending_age_ms"].as_u64(),
            refused: (
                read["gate"]["refused_direct"].as_u64(),
                read["gate"]["refused_verified"].as_u64(),
            ),
            failed: source["append_failure_kind"].as_str().map(str::to_owned),
            failed_ms: source["append_failure_age_ms"].as_u64(),
        })
    }

    fn line(&self) -> String {
        let Self {
            pid,
            status,
            paused,
            leases,
            state,
            accepted,
            pending,
            oldest_ms,
            refused,
            failed,
            failed_ms,
        } = self;
        format!(
            "pid={pid} status={status} paused={paused:?} leases_held={leases} state={state} \
             accepted={accepted:?} pending={pending:?} oldest_pending_age_ms={oldest_ms:?} \
             refused={refused:?} append_failure_kind={failed:?} append_failure_age_ms={failed_ms:?}"
        )
    }
}

fn health_through(side: &Side) -> Result<Document, String> {
    let (code, body) = side.call(&get("/v1/health"))?;
    let read = Document::of(&body).filter(|_| code == 200);
    read.ok_or_else(|| format!("{code} {}", String::from_utf8_lossy(&body)))
}

#[derive(Debug, Clone, Default)]
struct Said {
    exit: u64,
    out: Vec<String>,
    err: Vec<String>,
}

fn word_through(side: &Side, word: &str, task: Option<&str>) -> Result<Said, String> {
    word_within(side, word, task, CALL)
}

fn word_within(
    side: &Side,
    word: &str,
    task: Option<&str>,
    limit: Duration,
) -> Result<Said, String> {
    let body = match task {
        Some(task) => serde_json::json!({"v": 1, "command": word, "task": task}),
        None => serde_json::json!({"v": 1, "command": word}),
    };
    let request = post("/v1/operator", body.to_string().as_bytes());
    let (code, body) = side.call_within(&request, limit)?;
    let read: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
    let read = read.filter(|_| code == 200);
    let read = read.ok_or_else(|| format!("{code} {}", String::from_utf8_lossy(&body)))?;
    let lines = |name: &str| {
        let lines = read[name].as_array().cloned().unwrap_or_default();
        let texts = lines
            .iter()
            .filter_map(|line| line.as_str().map(str::to_owned));
        texts.collect::<Vec<_>>()
    };
    Ok(Said {
        exit: read["exit"].as_u64().ok_or("an answer with no exit")?,
        out: lines("out"),
        err: lines("err"),
    })
}

#[derive(Default)]
struct Watched {
    seen: Vec<(u64, String, String)>,
    memory: BTreeMap<String, (u64, Memory, Memory)>,
    health: Vec<(u64, u64, Result<Document, String>)>,
    status: Vec<(u64, u64, Result<Said, String>)>,
    words: Vec<(u64, u64, &'static str, Result<Said, String>)>,
}

impl Watched {
    fn read(&mut self, side: &Side) {
        let at = now_ms();
        if self
            .health
            .last()
            .is_none_or(|(last, _, _)| at >= last + 1_000)
        {
            let read = health_through(side);
            self.health.push((at, now_ms() - at, read));
        }
        let at = now_ms();
        if self
            .status
            .last()
            .is_none_or(|(last, _, _)| at >= last + 10_000)
        {
            let read = word_through(side, "status", None);
            self.status.push((at, now_ms() - at, read));
        }
    }

    fn look(&mut self, unit: &Unit) -> String {
        let shown = unit.show();
        let of = |name: &str| shown.get(name).cloned().unwrap_or_default();
        let (state, pid) = (state_of(&shown), of("MainPID"));
        let last = self.seen.last();
        if last.is_none_or(|(_, was, held)| *was != state || *held != pid) {
            self.seen.push((now_ms(), state.clone(), pid.clone()));
        }
        if let Some(sample) = memory_in(&of("ControlGroup"), &pid).filter(|_| pid != "0") {
            let held = self.memory.get(&pid).copied();
            let (began, first, _) = held.unwrap_or((sample.at, sample, sample));
            let first = if first.at < began + SETTLED_MS {
                sample
            } else {
                first
            };
            self.memory.insert(pid, (began, first, sample));
        }
        state
    }

    fn memory_of(&self, life: &Life) -> (Memory, Memory) {
        let held = self.memory.get(&life.pid.to_string()).copied();
        held.map_or_else(Default::default, |(_, first, last)| (first, last))
    }

    fn stop_of(&self, life: &Life, journal: &[(u64, String)]) -> Option<u64> {
        let ends = [
            "Stopping",
            "Main process exited",
            "Failed with result",
            "OOM killer",
        ];
        let behind = journal.iter().filter(|(at, _)| *at > life.began);
        let mut told = behind.filter(|(_, said)| ends.iter().any(|end| said.contains(end)));
        if let Some((at, _)) = told.next() {
            return Some(*at);
        }
        let pid = life.pid.to_string();
        let behind = self.seen.iter().filter(|(at, _, _)| *at > life.began);
        let mut ended =
            behind.filter(|(_, state, held)| *held != pid || !state.starts_with("active/running"));
        ended.next().map(|(at, _, _)| *at)
    }

    fn states(&self, from: u64, to: u64) -> String {
        let inside = self
            .seen
            .iter()
            .filter(|(at, _, _)| (from..=to).contains(at));
        let shown = inside.map(|(at, state, _)| format!("{state}@+{}", at - from));
        shown.collect::<Vec<_>>().join(" ")
    }
}

struct Arm {
    label: &'static str,
    form: &'static str,
    a_second: u64,
    seconds: u64,
    interval_s: u64,
    bound_mb: u64,
}

impl Arm {
    fn settings(&self) -> Vec<String> {
        let mut settings = vec![
            "Restart=always".to_owned(),
            "RestartSec=5s".to_owned(),
            "StartLimitIntervalSec=0".to_owned(),
            "UMask=0077".to_owned(),
            format!("MemoryMax={}M", self.bound_mb),
            "MemorySwapMax=0".to_owned(),
        ];
        if self.form == "runtime" {
            settings.push(format!("RuntimeMaxSec={}s", self.interval_s));
        }
        settings
    }
}

struct Ran {
    lives: Vec<Life>,
    first: usize,
    after: usize,
    fed: Fed,
    began: u64,
    watched: Watched,
    journal: Vec<(u64, String)>,
}

impl Ran {
    fn waits(&self, found: &Mapped, from: u64, to: u64) -> Vec<u64> {
        let pairs = self.fed.at.iter().zip(&found.end);
        let ended = pairs.filter_map(|(at, end)| end.map(|end| (*at, end)));
        let inside = ended.filter(|(_, end)| (from..to).contains(end));
        inside.map(|(at, end)| end.saturating_sub(at)).collect()
    }
}

fn lives_told(arm: &Arm, ran: &Ran, found: &Mapped, held: (u64, u64)) -> Vec<u64> {
    let label = arm.label;
    let mut tails = Vec::new();
    for (nth, life) in ran.lives[ran.first..ran.after].iter().enumerate() {
        let (from, to) = (life.began, life.last);
        let (head_n, head_ms) = life.task_ms(from, from + WINDOW_MS);
        let (tail_n, tail_ms) = life.task_ms(to.saturating_sub(WINDOW_MS), to + 1);
        let mut waits = ran.waits(found, from, to + 1);
        let mut late = ran.waits(found, to.saturating_sub(WINDOW_MS), to + 1);
        let whole = to - from >= 2 * WINDOW_MS + LEASE_MS;
        let paused = to >= held.0 && to.saturating_sub(WINDOW_MS) <= held.1 + LEASE_MS;
        if whole && !paused && nth + 1 < ran.after - ran.first {
            tails.push(tail_n as u64 * 1_000 / WINDOW_MS.max(1));
        }
        let (first, last) = ran.watched.memory_of(life);
        let by = |at: u64| life.ends.iter().filter(|end| **end <= at).count() as u64;
        let between = by(last.at).saturating_sub(by(first.at));
        println!(
            "{label}: life nth={nth} pid={} at_s={} lasted_ms={} claims={} ends={} stood={} \
             idle_waits={} left={:?} first_60s ended={head_n} task_ms={head_ms} last_60s \
             ended={tail_n} task_ms={tail_ms} waits_ms {} last_60s_waits_ms {}",
            life.pid,
            from.saturating_sub(ran.began) / 1_000,
            to - from,
            life.claims.len(),
            life.ends.len(),
            life.stood(),
            life.waits.len(),
            life.left,
            spread(&mut waits),
            spread(&mut late),
        );
        println!(
            "{label}: life nth={nth} memory anon_first={} anon_last={} between={between} \
             bytes_an_arrival={} current={} cache={} rss_kb={} at_max={} kills={} \
             under_bound={}",
            first.anon,
            last.anon,
            last.anon.saturating_sub(first.anon) / between.max(1),
            last.current,
            last.cache,
            last.rss_kb,
            last.at_max,
            last.kills,
            (arm.bound_mb << 20).saturating_sub(last.anon),
        );
    }
    tails
}

#[derive(Default)]
struct Costs {
    down: Vec<u64>,
    quiet: Vec<u64>,
    late: Vec<u64>,
    longest: Vec<u64>,
    stood: Vec<u64>,
    shut: Vec<u64>,
    unlevel: usize,
}

fn watch_told(arm: &Arm, ran: &Ran) {
    let (label, watched) = (arm.label, &ran.watched);
    let good = watched
        .health
        .iter()
        .filter_map(|(_, took, read)| Some((*took, read.as_ref().ok()?)));
    let good: Vec<(u64, &Document)> = good.collect();
    let mut took: Vec<u64> = good.iter().map(|(took, _)| *took).collect();
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    for (_, read) in &good {
        let paused = read
            .paused
            .map_or("null", |paused| if paused { "paused" } else { "unpaused" });
        *tally
            .entry(format!("{}/{}/{paused}", read.status, read.state))
            .or_default() += 1;
    }
    let most =
        |of: fn(&Document) -> Option<u64>| good.iter().filter_map(|(_, read)| of(read)).max();
    let steps = good.windows(2).filter(|pair| {
        let (before, after) = (pair[0].1, pair[1].1);
        before.pid == after.pid && after.accepted < before.accepted
    });
    println!(
        "{label}: health reads={} failed={} took_ms {} kinds={tally:?} most pending={:?} \
         oldest_pending_age_ms={:?} leases_held={:?} accepted_fell={} last [{}]",
        good.len(),
        watched.health.len() - good.len(),
        spread(&mut took),
        most(|read| read.pending),
        most(|read| read.oldest_ms),
        most(|read| Some(read.leases)),
        steps.count(),
        good.last()
            .map_or_else(String::new, |(_, read)| read.line()),
    );
    let said = watched
        .status
        .iter()
        .filter_map(|(_, took, read)| Some((*took, read.as_ref().ok()?)));
    let said: Vec<(u64, &Said)> = said.collect();
    let mut took: Vec<u64> = said.iter().map(|(took, _)| *took).collect();
    let mut exits: BTreeMap<u64, usize> = BTreeMap::new();
    for (_, read) in &said {
        *exits.entry(read.exit).or_default() += 1;
    }
    println!(
        "{label}: status reads={} failed={} took_ms {} exits={exits:?} last={:?}",
        said.len(),
        watched.status.len() - said.len(),
        spread(&mut took),
        said.last().map(|(_, read)| read),
    );
    for (at, took, name, read) in &watched.words {
        let at = at.saturating_sub(ran.began);
        println!("{label}: word {name} at_ms={at} took_ms={took} {read:?}");
    }
}

fn restarts_told(arm: &Arm, ran: &Ran, found: &Mapped) -> Costs {
    let (label, mut costs) = (arm.label, Costs::default());
    let lives = &ran.lives[ran.first..ran.after];
    for (nth, pair) in lives.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        let stop = ran.watched.stop_of(a, &ran.journal);
        let stop = stop.unwrap_or(a.last).min(b.began);
        let last_end = a.ends.last().copied().unwrap_or(a.began);
        let since = |at: Option<&u64>| at.map(|at| at.saturating_sub(b.began));
        let level = b.waits.first().copied();
        let appended = || ran.fed.at.iter().zip(&found.end).enumerate();
        let came = appended().filter(|(_, (at, _))| (stop..b.began).contains(*at));
        let standing = appended()
            .filter(|(_, (at, end))| **at <= b.began && end.is_none_or(|end| end > b.began));
        let drained = b
            .ends
            .iter()
            .filter(|end| level.is_some_and(|level| **end <= level));
        let stood = found
            .stood
            .iter()
            .find(|(life, _, _)| *life == ran.first + nth);
        let held = stood.map(|(_, arrival, _)| *arrival);
        let (from, to) = (
            stop.saturating_sub(1_000),
            (stop + 2 * LEASE_MS).min(b.last),
        );
        let around =
            appended().filter(|(index, (at, _))| (from..=to).contains(*at) && Some(*index) != held);
        let ended =
            around.filter_map(|(_, (at, end))| end.map(|end| (end.saturating_sub(*at), end)));
        let ended: Vec<(u64, u64)> = ended.collect();
        let waits: Vec<u64> = ended.iter().map(|(wait, _)| *wait).collect();
        let longest = waits.iter().max().copied().unwrap_or(0);
        let late = ended.iter().filter(|(wait, _)| *wait > 1_000);
        let late_until = late.map(|(_, end)| end.saturating_sub(stop)).max();
        let over = waits.iter().filter(|wait| **wait > 1_000).count();
        let stood_wait = held.and_then(|arrival| {
            let end = found.end.get(arrival).copied().flatten()?;
            Some(end.saturating_sub(*ran.fed.at.get(arrival)?))
        });
        let quiet = b.ends.first().map(|end| end.saturating_sub(last_end));
        let (_, ahead) = ran.watched.memory_of(a);
        println!(
            "{label}: restart nth={nth} at_s={} idle_before_stop_ms={} down_ms={} first_claim_ms={:?} \
             first_end_ms={:?} first_idle_ms={:?} quiet_ms={quiet:?} came_while_down={} \
             standing_at_entry={} first_drain={} longest_wait_ms={longest} waits_over_1s={over} \
             late_until_ms={late_until:?} \
             of={} stood={:?} stood_wait_ms={stood_wait:?} ahead anon={} current={} rss_kb={} \
             at_max={} kills={} states [{}]",
            stop.saturating_sub(ran.began) / 1_000,
            stop.saturating_sub(last_end),
            b.began - stop,
            since(b.claims.first()),
            since(b.ends.first()),
            since(b.waits.first()),
            came.count(),
            standing.count(),
            drained.count(),
            waits.len(),
            stood.map(|(_, arrival, claim)| (*arrival, stop.saturating_sub(*claim))),
            ahead.anon,
            ahead.current,
            ahead.rss_kb,
            ahead.at_max,
            ahead.kills,
            ran.watched.states(stop, b.began + 500),
        );
        let near = |at: &u64| (stop.saturating_sub(1_500)..=b.began + 1_500).contains(at);
        for (at, said) in ran.journal.iter().filter(|(at, _)| near(at)) {
            let behind = i128::from(*at) - i128::from(stop);
            println!("{label}: restart nth={nth} journal at_ms={behind} {said}");
        }
        let reach = LEASE_MS.min(arm.interval_s * 500);
        let window = stop.saturating_sub(1_000)..b.began + reach;
        let refused = ran.fed.refused.iter().filter(|(at, _)| window.contains(at));
        let refused: Vec<&(u64, String)> = refused.collect();
        let mut causes: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, cause) in &refused {
            *causes.entry(cause.as_str()).or_default() += 1;
        }
        let shut = refused.first().map(|(at, _)| *at);
        let taken = |last: u64| ran.fed.taken.iter().find(|taken| **taken > last).copied();
        let open = refused.last().and_then(|(last, _)| taken(*last));
        let shut_ms = shut.zip(open).map(|(shut, open)| open - shut);
        let reads = &ran.watched.health;
        let dark = reads
            .iter()
            .filter(|(at, _, read)| window.contains(at) && read.is_err());
        let dark: Vec<u64> = dark.map(|(at, _, _)| *at).collect();
        let lit = dark.last().and_then(|last| {
            let behind = reads.iter().find(|(at, _, read)| at > last && read.is_ok());
            behind.map(|(at, took, _)| at + took)
        });
        let before = dark.first().and_then(|first| {
            let ahead = reads
                .iter()
                .rev()
                .find(|(at, _, read)| at < first && read.is_ok());
            ahead.map(|(at, _, _)| *at)
        });
        println!(
            "{label}: restart nth={nth} intake refused_tries={} causes={causes:?} shut_ms={shut_ms:?} \
             shut_at_ms={:?} health dark_reads={} dark_at_most_ms={:?}",
            refused.len(),
            shut.map(|shut| i128::from(shut) - i128::from(stop)),
            dark.len(),
            lit.zip(before).map(|(lit, before)| lit - before),
        );
        costs.shut.extend(shut_ms);
        costs.down.push(b.began - stop);
        costs.quiet.extend(quiet);
        costs.late.extend(late_until);
        costs.longest.push(longest);
        costs.stood.extend(stood_wait);
        costs.unlevel += usize::from(level.is_none());
    }
    costs
}

fn run_of(arm: &Arm, root: &Path, side: &Side) -> (Ran, String, u128) {
    let label = arm.label;
    build(root, side);
    let first = side.lives().len();
    let settings = arm.settings();
    println!(
        "{label}: form={} a_second={} seconds={} interval_s={} bound_mb={} settings={settings:?}",
        arm.form, arm.a_second, arm.seconds, arm.interval_s, arm.bound_mb
    );
    let mut unit = Unit::service(label, &settings, root, side);
    until("the unit's first wait", Duration::from_secs(60), || {
        side.lives().len() > first && side.settled(0)
    });
    if arm.form == "timer" {
        unit.planned(arm.interval_s);
    }
    let (began, halt, mut watched) = (now_ms(), AtomicBool::new(false), Watched::default());
    let pause_at = knob("TOD_CLOCK_PAUSE_AT_S", u64::MAX / 2_000);
    let pause_s = knob("TOD_CLOCK_PAUSE_S", 10);
    let mut words = [("pause", pause_at), ("resume", pause_at + pause_s)].into_iter();
    let mut word = words.next();
    let fed = std::thread::scope(|scope| {
        let feeder = scope.spawn(|| feed_by_the_clock(side, arm.a_second, arm.seconds, &halt));
        while !feeder.is_finished() {
            let state = watched.look(&unit);
            if state.starts_with("failed") {
                halt.store(true, Ordering::SeqCst);
            }
            watched.read(side);
            if let Some((name, _)) = word.filter(|(_, at)| now_ms() >= began + at * 1_000) {
                let (at, said) = (now_ms(), word_through(side, name, None));
                word = if said.is_ok() { words.next() } else { word };
                watched.words.push((at, now_ms() - at, name, said));
            }
            std::thread::sleep(POLL);
        }
        feeder.join().expect("the feeder ends")
    });
    unit.unplanned();
    let (settling, mut judged) = (Instant::now(), Instant::now());
    let limit = Duration::from_millis(LEASE_MS * 3);
    let mut level = false;
    while !level && settling.elapsed() < limit {
        let state = watched.look(&unit);
        watched.read(side);
        if judged.elapsed() > Duration::from_secs(1) {
            level = side.settled(fed.ids.len()) || !state.starts_with("activ");
            judged = Instant::now();
        }
        std::thread::sleep(POLL);
    }
    let state = watched.look(&unit);
    let (health, lines) = (health_of(root), side.lines());
    let stopped = unit.stop();
    let (journal, lives) = (unit.journal(), side.lives());
    let said = |word: &str| {
        journal
            .iter()
            .filter(|(_, said)| said.contains(word))
            .count()
    };
    println!(
        "{label}: fed={} gave_up={} refused_tries={} slowest_post_ms={} settle_ms={} level={level} unit={state} \
         health={health} lives={} lines={lines} stop_ms={stopped} status={} journal limit={} \
         failed={} scheduled={} stopping={} started={} oom={}",
        fed.ids.len(),
        fed.gave_up,
        fed.refused.len(),
        fed.slowest,
        settling.elapsed().as_millis(),
        lives.len(),
        status_of(root),
        said("runtime time limit"),
        said("Failed with result"),
        said("Scheduled restart job"),
        said("Stopping "),
        said("Started "),
        said("OOM killer"),
    );
    assert!(
        if timed() {
            lives.len() == lines
        } else {
            lines > 0
        },
        "{label}: each life printed its start line: lives={} lines={lines}",
        lives.len()
    );
    drop(unit);
    let ran = Ran {
        after: lives.len(),
        lives,
        first,
        fed,
        began,
        watched,
        journal,
    };
    (ran, state, stopped)
}

fn kept(dir: &Path, arm: &Arm, ran: &Ran, rows: &Rows, side: &Side, state: &str) {
    let mut text = format!(
        "arm {} {} {} {} {}\nran {} {} {} {} {state}\n",
        arm.form,
        arm.a_second,
        arm.seconds,
        arm.interval_s,
        arm.bound_mb,
        ran.began,
        ran.first,
        ran.after,
        rows.regranted,
    );
    for (at, taken) in ran.fed.at.iter().zip(&ran.fed.taken) {
        text.push_str(&format!("at {at} {taken}\n"));
    }
    for (at, cause) in &ran.fed.refused {
        text.push_str(&format!("refused {at} {cause}\n"));
    }
    for (at, took, read) in &ran.watched.health {
        let read = read
            .as_ref()
            .map_or_else(|cause| format!("failed {cause}"), Document::line);
        text.push_str(&format!("health {at} {took} {read}\n"));
    }
    for (at, took, read) in &ran.watched.status {
        text.push_str(&format!("status {at} {took} {read:?}\n"));
    }
    let mut again: Vec<&usize> = rows.again.iter().collect();
    again.sort_unstable();
    for index in again {
        text.push_str(&format!("again {index}\n"));
    }
    for (at, state, pid) in &ran.watched.seen {
        text.push_str(&format!("seen {at} {pid} {state}\n"));
    }
    let numbers = |memory: &Memory| {
        let Memory {
            at,
            current,
            anon,
            cache,
            at_max,
            kills,
            rss_kb,
        } = memory;
        format!("{at} {current} {anon} {cache} {at_max} {kills} {rss_kb}")
    };
    for (pid, (began, first, last)) in &ran.watched.memory {
        let (first, last) = (numbers(first), numbers(last));
        text.push_str(&format!("memory {pid} {began} {first} {last}\n"));
    }
    for (at, said) in &ran.journal {
        text.push_str(&format!("journal {at} {said}\n"));
    }
    let named = |kind: &str| dir.join(format!("{}.{kind}", arm.label));
    fs::write(named("kept"), text).expect("the kept readings");
    fs::copy(side.dir.join("notes"), named("notes")).expect("the kept notes");
}

fn an_arm(arm: &Arm) {
    let label = arm.label;
    let (case, held) = (Case::new("clock-root"), Case::new("clock-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let (mut ran, state, _) = run_of(arm, root, &side);
    let rows = finish(root, &side, &ran.fed.ids, label);
    ran.lives = side.lives();
    if let Some(dir) = std::env::var_os("TOD_CLOCK_KEEP") {
        kept(Path::new(&dir), arm, &ran, &rows, &side, &state);
    }
    let shifted = mapped(&ran.lives, ran.fed.at.len(), &rows.again);
    let pause_at = knob("TOD_CLOCK_PAUSE_AT_S", u64::MAX / 2_000);
    let pause_to = pause_at + knob("TOD_CLOCK_PAUSE_S", 10);
    let held_from = ran.began.saturating_add(pause_at.saturating_mul(1_000));
    let held_to = ran.began.saturating_add(pause_to.saturating_mul(1_000));
    let tails = lives_told(arm, &ran, &shifted, (held_from, held_to));
    let mut costs = restarts_told(arm, &ran, &shifted);
    watch_told(arm, &ran);
    let mut waits = ran.waits(&shifted, 0, u64::MAX);
    let unended = shifted.end.iter().filter(|end| end.is_none()).count();
    let lives = &ran.lives[ran.first..ran.after];
    let left = lives.iter().filter(|life| life.left.is_some()).count();
    let kills = ran
        .watched
        .memory
        .values()
        .map(|(_, _, last)| last.kills)
        .max();
    println!(
        "{label}: summary restarts={} down_ms {} intake_shut_ms {} quiet_ms {} late_until_ms {} longest_wait_ms {} \
         stood_wait_ms {} unlevel={} all_waits_ms {} unended={unended} last_60s_a_second={tails:?} \
         left={left} kills={kills:?} unit={state}",
        lives.len().saturating_sub(1),
        spread(&mut costs.down),
        spread(&mut costs.shut),
        spread(&mut costs.quiet),
        spread(&mut costs.late),
        spread(&mut costs.longest),
        spread(&mut costs.stood),
        costs.unlevel,
        spread(&mut waits),
    );
    assert!(
        state.starts_with("active/running"),
        "{label}: the unit at the end: {state}"
    );
    assert_eq!(left, 0, "{label}: no start ended by itself");
    let planned = arm.form != "none";
    assert!(
        !planned || kills.unwrap_or(0) == 0,
        "{label}: a life ended at the bound"
    );
    assert!(
        rows.whole(ran.fed.ids.len()),
        "{label}: the root's rows: {}",
        rows.line()
    );
    println!(
        "{label}: stood by_the_store={} by_the_notes={} placed={}",
        rows.regranted,
        lives.iter().filter(|life| life.stood()).count(),
        shifted.stood.len(),
    );
    if arm.seconds > arm.interval_s + 10 && planned {
        assert!(lives.len() > 1, "{label}: no planned restart came");
    }
    if timed() && planned {
        assert_eq!(
            costs.unlevel, 0,
            "{label}: a life never came level with the feed"
        );
        let slow = tails
            .iter()
            .filter(|rate| **rate * 10 < arm.a_second * 9)
            .count();
        assert_eq!(
            slow, 0,
            "{label}: a life fell behind the feed ahead of its restart: {tails:?}"
        );
    }
    case.finish();
    held.finish();
}

#[test]
fn a_unit_of_the_conditions_under_a_feed_by_the_clock_restarts_by_its_interval_and_keeps_each_arrival()
 {
    if !earlier_cases() || !manager() {
        return;
    }
    let a_second = knob("TOD_CLOCK_NEW", 8);
    let seconds = knob("TOD_CLOCK_SECONDS", 26);
    let interval_s = knob("TOD_CLOCK_INTERVAL_S", 10);
    let bound_mb = knob("TOD_CLOCK_BOUND_MB", 64);
    let forms = std::env::var("TOD_CLOCK_FORMS").unwrap_or_else(|_| "runtime,timer".to_owned());
    let arms = [
        ("runtime", "clock-runtime"),
        ("timer", "clock-timer"),
        ("none", "clock-none"),
    ];
    std::thread::scope(|scope| {
        for (form, label) in arms {
            if !forms.split(',').any(|named| named.trim() == form) {
                continue;
            }
            let arm = Arm {
                label,
                form,
                a_second,
                seconds,
                interval_s,
                bound_mb,
            };
            scope.spawn(move || an_arm(&arm));
        }
    });
}

fn binary(root: &Path, words: &[&str]) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg(words[0]).arg(data(root)).args(&words[1..]);
    let output = command.stdin(Stdio::null()).output();
    let output = output.expect("the built binary runs");
    let shown = data(root).display().to_string();
    let text = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes).replace(&shown, "<data>");
        text.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    format!(
        "code={:?} out={:?} err={:?}",
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr)
    )
}

fn stamped_under(dir: &Path) -> Vec<String> {
    use std::hash::Hasher;

    let mut lines = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(next) = open.pop() {
        let Ok(listed) = fs::read_dir(&next) else {
            continue;
        };
        for entry in listed.flatten() {
            let path = entry.path();
            let Ok(found) = entry.metadata() else {
                continue;
            };
            if found.is_dir() {
                open.push(path);
                continue;
            }
            let mut sum = std::collections::hash_map::DefaultHasher::new();
            if path.to_string_lossy().ends_with("-wal") {
                sum.write(&fs::read(&path).unwrap_or_default());
            }
            let name = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .display()
                .to_string();
            lines.push(format!(
                "{name} {} {:?} {}",
                found.len(),
                found.modified().ok(),
                sum.finish()
            ));
        }
    }
    lines.sort();
    lines
}

fn traced_status(root: &Path, scratch: &Path) -> String {
    let trace = scratch.join(format!("status-{}.trace", now_ms()));
    let mut command = Command::new("strace");
    command.args(["-f", "-qq", "-e", "trace=open,openat,openat2", "-o"]);
    command.arg(&trace).arg(env!("CARGO_BIN_EXE_tod"));
    command.arg("status").arg(data(root));
    let Ok(output) = command.stdin(Stdio::null()).output() else {
        return "strace did not run".to_owned();
    };
    let shown = data(root).display().to_string();
    let text = fs::read_to_string(&trace).unwrap_or_default();
    let _ = fs::remove_file(&trace);
    let named = |line: &&str| line.contains(&shown) || !line.contains(", \"/");
    let under: Vec<String> = text
        .lines()
        .filter(named)
        .map(|line| {
            let call = line.split_once(' ').map_or(line, |(_, call)| call);
            call.replace(&shown, "<data>")
        })
        .collect();
    let err = String::from_utf8_lossy(&output.stderr).replace(&shown, "<data>");
    format!(
        "code={:?} err={:?}; {} opens in all; those under the data directory or by a relative name: \
         {under:#?}",
        output.status.code(),
        err.lines().collect::<Vec<_>>(),
        text.lines().count()
    )
}

fn open_tasks(root: &Path) -> Vec<(String, String)> {
    let opened = stores::open_on(&data(root), tod::load::host_clock()).expect("the stores open");
    let tasks = support::tasks(&opened.records);
    let open = tasks.iter().filter(|task| task.state != TaskState::Done);
    open.map(|task| (task.id.to_string(), format!("{:?}", task.state)))
        .collect()
}

struct Walk<'a> {
    root: &'a Path,
    side: &'a Side,
    began: u64,
}

impl Walk<'_> {
    fn at(&self) -> u64 {
        now_ms() - self.began
    }

    fn until(&self, at_ms: u64) {
        std::thread::sleep(Duration::from_millis(at_ms.saturating_sub(self.at())));
    }

    fn word(&self, place: &str, word: &str, task: Option<&str>) -> Option<Said> {
        let (from, said) = (now_ms(), word_through(self.side, word, task));
        let shown = self.root.display().to_string();
        let told = format!("{said:?}").replace(&shown, "<root>");
        println!(
            "walk: at_ms={} {place} word={word} took_ms={} {told}",
            self.at(),
            now_ms() - from
        );
        said.ok()
    }

    fn health(&self, place: &str) -> Option<Document> {
        let (from, read) = (now_ms(), health_through(self.side));
        let told = read.as_ref().map_or_else(Clone::clone, Document::line);
        println!(
            "walk: at_ms={} {place} health took_ms={} {told}",
            self.at(),
            now_ms() - from
        );
        read.ok()
    }

    fn reads(&self, place: &str) -> (Option<Said>, Option<Document>) {
        (self.word(place, "status", None), self.health(place))
    }
}

fn start(root: &Path, side: &Side) -> std::process::Child {
    let lines = side.lines();
    let process = plain(root, side);
    until("the start's line", Duration::from_secs(60), || {
        side.lines() > lines
    });
    process
}

fn stop_in_a_drain(walk: &Walk, process: std::process::Child, nth: u64) -> Vec<(String, String)> {
    walk.word("stop", "pause", None);
    std::thread::sleep(Duration::from_secs(3));
    walk.health("stop");
    walk.word("stop", "resume", None);
    std::thread::sleep(Duration::from_millis(knob("TOD_WALK_INTO_MS", 150)));
    ended_by_term(process);
    let open = open_tasks(walk.root);
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, state) in &open {
        *kinds.entry(state.as_str()).or_default() += 1;
    }
    println!(
        "walk: at_ms={} stop nth={nth} open={kinds:?} the binary on the stopped root: {}",
        walk.at(),
        binary(walk.root, &["status"])
    );
    let (stood, pending): (Vec<_>, Vec<_>) =
        open.into_iter().partition(|(_, state)| state == "Running");
    let late = pending.into_iter().rev().take(2);
    stood.into_iter().chain(late).collect()
}

fn level(walk: &Walk, place: &str, limit: Duration) -> Option<u128> {
    let from = Instant::now();
    while from.elapsed() < limit {
        let read = health_through(walk.side).ok();
        if read.is_some_and(|read| read.pending == Some(0) && read.leases == 0) {
            let took = from.elapsed().as_millis();
            println!("walk: at_ms={} {place} level_ms={took}", walk.at());
            return Some(took);
        }
        std::thread::sleep(POLL);
    }
    println!(
        "walk: at_ms={} {place} not level inside {limit:?}",
        walk.at()
    );
    None
}

#[test]
fn the_endpoint_takes_a_pause_a_resume_and_a_cancel_beside_a_producer_and_shows_the_work() {
    if !earlier_cases() {
        return;
    }
    let (a_second, seconds) = (knob("TOD_WALK_NEW", 8), knob("TOD_WALK_SECONDS", 30));
    let (case, held) = (Case::new("walk-root"), Case::new("walk-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    println!(
        "walk: a_second={a_second} seconds={seconds} the binary on the new stopped root: {}",
        binary(root, &["status"])
    );
    let first = start(root, &side);
    let halt = AtomicBool::new(false);
    let walk = Walk {
        root,
        side: &side,
        began: now_ms(),
    };
    walk.reads("idle");
    let (fed, cancelled, process) = std::thread::scope(|scope| {
        let mut process = first;
        let feeder = scope.spawn(|| feed_by_the_clock(&side, a_second, seconds, &halt));
        walk.until(2_000);
        let (said, _) = walk.reads("working");
        assert!(
            said.is_some_and(|said| said.exit == 0),
            "a status beside the feed"
        );
        let patient = Duration::from_secs(30);
        let counted = shown_within(&side, patient, |read| read.accepted > Some(0));
        println!(
            "walk: at_ms={} the document counts the feed, read again for ms={counted:?}",
            walk.at()
        );
        assert!(counted.is_some(), "the document counts the feed");
        println!(
            "walk: at_ms={} working, the binary beside the service: {}",
            walk.at(),
            binary(root, &["status"])
        );
        walk.until(3_000);
        let paused = walk.word("pause", "pause", None);
        let lined = |said: Said| said.exit == 0 && said.out.len() == 1 && said.err.is_empty();
        assert!(paused.is_some_and(lined), "the pause through the endpoint");
        let held = 3_000 + knob("TOD_WALK_PAUSE_MS", 2_000);
        while walk.at() + 10_000 < held {
            walk.until(walk.at() + 10_000);
            walk.reads("paused on");
        }
        walk.until(held);
        walk.reads("paused");
        let holds = |read: &Document| read.paused == Some(true) && read.pending > Some(0);
        let shown = shown_within(&side, patient, holds);
        println!(
            "walk: at_ms={} the document shows the pause and what it holds, read again for ms={shown:?}",
            walk.at()
        );
        assert!(
            shown.is_some(),
            "the document shows the pause and what it holds"
        );
        walk.word("paused", "pause", None);
        let resumed = walk.word("resume", "resume", None);
        assert!(
            resumed.is_some_and(|said| said.exit == 0),
            "the resume through the endpoint"
        );
        let drained = level(&walk, "resumed", Duration::from_secs(60));
        assert!(
            drained.is_some(),
            "the service comes level behind the resume"
        );
        walk.reads("resumed");
        let mut cancelled = Vec::new();
        for nth in 0..knob("TOD_WALK_STOPS", 2) {
            let stood = |(_, state, _): &(String, String, Option<u64>)| state == "Running";
            if feeder.is_finished() || cancelled.iter().any(stood) {
                break;
            }
            let open = stop_in_a_drain(&walk, process, nth);
            process = start(root, &side);
            walk.reads("started");
            for (id, state) in &open {
                let said = walk.word("cancel", "cancel", Some(id));
                walk.word("cancel again", "cancel", Some(id));
                walk.reads("cancelled");
                cancelled.push((id.clone(), state.clone(), said.map(|said| said.exit)));
            }
            level(&walk, "started", Duration::from_secs(60));
        }
        walk.word("unknown", "cancel", Some("no-such-task"));
        let fed = feeder.join().expect("the feeder ends");
        let last = fed.taken.last().copied().unwrap_or(0);
        let rested = until("the loop rests behind the last post", patient, || {
            side.rested_behind(last)
        });
        println!(
            "walk: at_ms={} the loop rests behind the last post, waited ms={rested}",
            walk.at()
        );
        walk.reads("fed");
        (fed, cancelled, process)
    });
    ended_by_term(process);
    for word in ["pause", "status", "resume", "status"] {
        println!(
            "walk: the binary on the stopped root, {word}: {}",
            binary(root, &[word])
        );
    }
    let rows = rows(root, &fed.ids);
    let mut causes: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, cause) in &fed.refused {
        *causes.entry(cause.as_str()).or_default() += 1;
    }
    println!(
        "walk: fed={} gave_up={} refused_tries={causes:?} slowest_post_ms={} cancelled={cancelled:?} \
         lives={} rows {} the binary on the stopped root: {}",
        fed.ids.len(),
        fed.gave_up,
        fed.slowest,
        side.lives().len(),
        rows.line(),
        binary(root, &["status"]),
    );
    let [unhandled, unbound, unheld, doubled, missing] = rows.faults;
    assert!(!fed.gave_up, "the producer gave an arrival up");
    assert_eq!(
        (rows.events, rows.tasks),
        (fed.ids.len(), fed.ids.len()),
        "one event and one task an arrival"
    );
    assert_eq!(
        (unhandled, unheld, doubled, missing),
        (0, 0, 0, 0),
        "{}",
        rows.line()
    );
    assert_eq!(rows.done + rows.open.len(), rows.tasks, "{}", rows.line());
    assert!(
        unbound <= cancelled.len(),
        "an event with no done task beyond the cancelled: {}",
        rows.line()
    );
    case.finish();
    held.finish();
}

fn shown_within(side: &Side, limit: Duration, shows: impl Fn(&Document) -> bool) -> Option<u64> {
    let from = now_ms();
    while now_ms() - from < limit.as_millis() as u64 {
        if health_through(side).is_ok_and(|read| shows(&read)) {
            return Some(now_ms() - from);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

#[test]
fn the_document_follows_a_word_at_the_loops_next_pass_and_a_resume_wakes_no_idle_loop() {
    if !earlier_cases() {
        return;
    }
    let rounds = knob("TOD_WALK_LAGS", 2);
    let (case, held) = (Case::new("lag-root"), Case::new("lag-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let process = start(root, &side);
    let walk = Walk {
        root,
        side: &side,
        began: now_ms(),
    };
    walk.reads("idle");
    let reports = side.call(&get("/v1/reports"));
    let reports = reports.map(|(code, body)| (code, String::from_utf8_lossy(&body).into_owned()));
    println!("lag: reports {reports:?}");
    let bare = side.call(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n");
    println!(
        "lag: a caller with no principal reads {:?}",
        bare.map(|(code, body)| (code, body.len()))
    );
    walk.reads("refused");
    let limit = Duration::from_secs(20);
    let (mut fed, mut ids, halt) = (Fed::default(), Vec::new(), AtomicBool::new(false));
    for round in 0..rounds {
        let phase = Duration::from_millis(700 + round * 1_300 % 4_000);
        for (word, paused) in [("pause", true), ("resume", false)] {
            std::thread::sleep(phase);
            let said = walk.word("lag", word, None);
            assert!(
                said.is_some_and(|said| said.exit == 0),
                "the {word} through the endpoint"
            );
            let lag = shown_within(&side, limit, |read| read.paused == Some(paused));
            println!("lag: round={round} word={word} the document follows in ms={lag:?}");
            assert!(lag.is_some(), "the document follows the {word}");
        }
        walk.word("held", "pause", None);
        for nth in 0..10 {
            let id = format!("held-{round}-{nth}");
            assert!(
                fed.offer(&side, &id, now_ms(), &halt),
                "a post under a pause"
            );
            ids.push(id);
        }
        let held = shown_within(&side, limit, |read| read.pending == Some(10));
        std::thread::sleep(phase);
        walk.word("held", "resume", None);
        let level = |read: &Document| read.pending == Some(0) && read.leases == 0;
        let drained = shown_within(&side, limit, level);
        println!(
            "lag: round={round} ten held in ms={held:?} and behind the resume ended in ms={drained:?}"
        );
        assert!(drained.is_some(), "the held arrivals end behind the resume");
    }
    ended_by_term(process);
    let rows = rows(root, &ids);
    println!("lag: rows {}", rows.line());
    assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
    case.finish();
    held.finish();
}

#[test]
fn the_intake_takes_repeats_of_one_key_as_fast_as_senders_post_and_keeps_one_event() {
    if !earlier_cases() {
        return;
    }
    let (senders, seconds) = (knob("TOD_FLOOD_SENDERS", 2), knob("TOD_FLOOD_SECONDS", 3));
    let (case, held) = (Case::new("flood-root"), Case::new("flood-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let process = start(root, &side);
    let walk = Walk {
        root,
        side: &side,
        began: now_ms(),
    };
    walk.reads("idle");
    let (to, request) = (
        now_ms() + seconds * 1_000,
        post("/v1/intake", &event("flood-one")),
    );
    let send = || {
        let (mut taken, mut refused, mut slowest) = (0_u64, 0_u64, 0_u64);
        while now_ms() < to {
            let from = now_ms();
            let answered = side.call(&request);
            let took = matches!(answered, Ok((202, _)));
            (taken, refused) = (taken + u64::from(took), refused + u64::from(!took));
            slowest = slowest.max(now_ms() - from);
        }
        (taken, refused, slowest)
    };
    let sent: Vec<(u64, u64, u64)> = std::thread::scope(|scope| {
        let senders: Vec<_> = (0..senders).map(|_| scope.spawn(send)).collect();
        let ended = senders
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        ended.collect()
    });
    let taken: u64 = sent.iter().map(|(taken, _, _)| taken).sum();
    let refused: u64 = sent.iter().map(|(_, refused, _)| refused).sum();
    let slowest = sent.iter().map(|(_, _, slowest)| *slowest).max();
    println!(
        "flood: senders={senders} seconds={seconds} taken={taken} a_second={} refused={refused} \
         slowest_post_ms={slowest:?}",
        taken / seconds.max(1)
    );
    walk.reads("flooded");
    let counted = shown_within(&side, Duration::from_secs(60), |read| {
        read.accepted == Some(taken) && read.pending == Some(0) && read.leases == 0
    });
    println!("flood: the document counts the {taken} taken and no pending in ms={counted:?}");
    walk.reads("level");
    ended_by_term(process);
    let rows = rows(root, &["flood-one".to_owned()]);
    println!(
        "flood: rows {} the binary on the stopped root: {}",
        rows.line(),
        binary(root, &["status"])
    );
    assert!(
        taken > 0 && counted.is_some(),
        "the document counts each taken post"
    );
    assert!(rows.whole(1), "the root's rows: {}", rows.line());
    case.finish();
    held.finish();
}

#[test]
fn a_task_at_the_restart_bound_reads_through_the_endpoint_and_a_cancel_by_its_id_ends_the_stand() {
    if std::env::var_os("TOD_BOUND_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("bound-root"), Case::new("bound-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    build(root, &side);
    let (mut fed, halt, began) = (Fed::default(), AtomicBool::new(false), now_ms());
    side.put(DIES, "");
    for grant in 1..=tod_core::verbs::RESTART_BOUND {
        let mut process = start(root, &side);
        if grant == 1 {
            let posted = side.call(&post("/v1/intake", &event("bound-one")));
            println!(
                "bound: the one post read {:?}",
                posted.map(|(code, _)| code)
            );
        }
        let status = process.wait().expect("the child that dies at its claim");
        println!(
            "bound: grant={grant} at_ms={} the service left with {status}",
            now_ms() - began
        );
        assert_eq!(status.code(), Some(DIED), "the child died at a claim");
    }
    fs::remove_file(side.dir.join(DIES)).expect("the mark goes");
    println!(
        "bound: the binary on the stopped root: {}",
        binary(root, &["status"])
    );
    let process = start(root, &side);
    let walk = Walk {
        root,
        side: &side,
        began,
    };
    let mut id = None;
    for _ in 0..knob("TOD_BOUND_READS", 14) {
        let (said, _) = walk.reads("at the bound");
        let lines = said.map(|said| said.out).unwrap_or_default();
        let alert = lines.iter().find(|line| line.contains("kind=restarts"));
        let hex =
            |word: &str| word.len() == 32 && word.bytes().all(|byte| byte.is_ascii_hexdigit());
        let words = alert.map(|line| line.split(['=', ' ']).filter(|word| hex(word)));
        id = words.and_then(|mut words| words.next().map(str::to_owned));
        if id.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    let id = id.expect("the restart alert names the task");
    let cancelled = walk.word("cancel", "cancel", Some(&id));
    assert!(
        cancelled.is_some_and(|said| said.exit == 0),
        "the cancel by the alert's id"
    );
    walk.reads("cancelled");
    assert!(
        fed.offer(&side, "bound-two", now_ms(), &halt),
        "a post behind the cancel"
    );
    level(&walk, "behind the cancel", Duration::from_secs(30));
    walk.reads("level");
    ended_by_term(process);
    let rows = rows(root, &["bound-one".to_owned(), "bound-two".to_owned()]);
    println!(
        "bound: rows {} the binary on the stopped root: {}",
        rows.line(),
        binary(root, &["status"])
    );
    let [unhandled, unbound, unheld, doubled, missing] = rows.faults;
    assert_eq!(
        (rows.events, rows.tasks, rows.done),
        (2, 2, 1),
        "{}",
        rows.line()
    );
    assert_eq!(
        (unhandled, unbound, unheld, doubled, missing),
        (0, 1, 0, 0, 0),
        "{}",
        rows.line()
    );
    case.finish();
    held.finish();
}

#[test]
fn a_kept_root_reads_each_arrival_as_one_event() {
    let Some(root) = std::env::var_os("TOD_CLOCK_READ_ROOT") else {
        return;
    };
    let count = knob("TOD_CLOCK_READ_COUNT", 0);
    let ids: Vec<String> = (0..count).map(|nth| format!("clock-{nth}")).collect();
    let rows = rows(Path::new(&root), &ids);
    println!("read: rows {}", rows.line());
    assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
}

const RANGE: u64 = 1 << 20;

fn new_each() -> u64 {
    knob("TOD_RANGE_NEW_EACH", 64).max(1)
}

fn range_id(nth: u64) -> String {
    format!("range-{}", nth - nth % new_each())
}

#[derive(Default)]
struct Sent {
    taken: u64,
    refused: Vec<(u64, u64, String)>,
    held: Vec<u64>,
    slowest: u64,
    high: u64,
    took: Vec<u64>,
}

struct Posts {
    next: std::sync::atomic::AtomicU64,
    taken: std::sync::atomic::AtomicU64,
    first_refusal: std::sync::atomic::AtomicU64,
    ended: std::sync::atomic::AtomicU64,
    halt: AtomicBool,
    bound: u64,
    each: u64,
    pace_ms: u64,
    stagger_ms: u64,
}

impl Posts {
    fn new(bound: u64, each: u64) -> Self {
        let zero = || std::sync::atomic::AtomicU64::new(0);
        Self {
            next: zero(),
            taken: zero(),
            first_refusal: zero(),
            ended: zero(),
            halt: AtomicBool::new(false),
            bound,
            each,
            pace_ms: 0,
            stagger_ms: 0,
        }
    }
}

fn range_sender(side: &Side, posts: &Posts) -> Sent {
    let mut sent = Sent::default();
    let mut first = true;
    'posts: while !posts.halt.load(Ordering::SeqCst) {
        let nth = posts.next.fetch_add(1, Ordering::SeqCst);
        if nth >= posts.bound {
            break;
        }
        if first {
            first = false;
            std::thread::sleep(Duration::from_millis(nth.min(64) * posts.stagger_ms));
        }
        let id = format!("range-{}", nth - nth % posts.each);
        let request = post("/v1/intake", &event(&id));
        loop {
            let from = now_ms();
            let answered = side.call(&request);
            if matches!(answered, Ok((202, _))) {
                sent.taken += 1;
                sent.high = sent.high.max(nth);
                if posts.each == 1 {
                    sent.took.push(nth);
                }
                posts.taken.fetch_add(1, Ordering::SeqCst);
                sent.slowest = sent.slowest.max(now_ms() - from);
                std::thread::sleep(Duration::from_millis(posts.pace_ms));
                break;
            }
            let cause = answered.map_or_else(|cause| cause, |(code, _)| code.to_string());
            sent.refused.push((from, nth, cause));
            let first = &posts.first_refusal;
            let _ = first.compare_exchange(0, from, Ordering::SeqCst, Ordering::SeqCst);
            if posts.halt.load(Ordering::SeqCst) {
                sent.held.push(nth);
                break 'posts;
            }
            std::thread::sleep(RETRY);
        }
    }
    posts.ended.fetch_add(1, Ordering::SeqCst);
    sent
}

fn kept_file(dir: &Path, name: &str) -> File {
    let mut options = File::options();
    let file = options.create(true).append(true).open(dir.join(name));
    file.expect("a kept file opens")
}

fn alert_kinds(lines: &[String]) -> Vec<String> {
    let alerts = lines.iter().filter(|line| line.starts_with("alert "));
    let kind = |line: &String| {
        let words = line.split_whitespace();
        let found = words.filter_map(|word| word.strip_prefix("kind=")).next();
        found.unwrap_or("-").to_owned()
    };
    alerts.map(kind).collect()
}

fn source_line(lines: &[String]) -> String {
    let found = lines.iter().find(|line| line.starts_with("source="));
    found
        .cloned()
        .unwrap_or_else(|| "no source line".to_owned())
}

struct Seen {
    at: u64,
    line: String,
    accepted: Option<u64>,
    failed: Option<String>,
}

type Statuses = Vec<(u64, Vec<String>)>;

fn watch_the_range(
    side: &Side,
    posts: &Posts,
    keep: &Path,
    plan: (u64, u64),
) -> (Vec<Seen>, Statuses) {
    let (senders, behind_ms) = plan;
    let mut health = kept_file(keep, "health.log");
    let mut status = kept_file(keep, "status.log");
    let (mut docs, mut said) = (Vec::new(), Vec::new());
    let (began, mut next_status, mut next_told) = (now_ms(), 0_u64, 0_u64);
    loop {
        let at = now_ms();
        let first = posts.first_refusal.load(Ordering::SeqCst);
        let over = first != 0 && at > first + behind_ms;
        if over || posts.ended.load(Ordering::SeqCst) >= senders {
            break;
        }
        let read = health_through(side);
        let line = read.as_ref().map_or_else(Clone::clone, Document::line);
        let _ = writeln!(health, "{at} {line}");
        let failed = read.as_ref().ok().and_then(|read| read.failed.clone());
        let accepted = read.ok().and_then(|read| read.accepted);
        if at >= next_told {
            next_told = at + 60_000;
            let taken = posts.taken.load(Ordering::SeqCst);
            println!("range: at_s={} taken={taken} {line}", (at - began) / 1_000);
        }
        docs.push(Seen {
            at,
            line,
            accepted,
            failed,
        });
        if at >= next_status {
            next_status = at + 10_000;
            let answered = word_through(side, "status", None);
            let unread = |cause: String| vec![format!("unread {cause}")];
            let lines = answered.map_or_else(unread, |said| said.out);
            let _ = writeln!(status, "{at} {}", lines.join(" | "));
            said.push((at, lines));
        }
        std::thread::sleep(Duration::from_millis(1_000 - now_ms() % 1_000));
    }
    (docs, said)
}

fn told_around(docs: &[Seen], said: &Statuses, first: u64) {
    let ahead = [300, 240, 180, 120, 60, 30, 10, 5, 3, 2, 1];
    for seconds in ahead {
        let mark = first.saturating_sub(seconds * 1_000);
        let seen = docs.iter().rev().find(|seen| seen.at <= mark);
        if let Some(seen) = seen {
            println!(
                "range: {seconds} s ahead of the first refusal the document read {}",
                seen.line
            );
        }
    }
    for seconds in [0, 1, 2, 5, 10, 30, 59] {
        let mark = first + seconds * 1_000;
        let seen = docs.iter().find(|seen| seen.at >= mark);
        if let Some(seen) = seen {
            println!(
                "range: {} ms behind the first refusal the document read {}",
                seen.at - first,
                seen.line
            );
        }
    }
    let full = docs.iter().find(|seen| seen.accepted == Some(RANGE));
    let short = docs.iter().rev().find(|seen| seen.accepted != Some(RANGE));
    println!(
        "range: the first document with accepted={RANGE} came {:?} ms against the first refusal; \
         the last document below it read {:?}",
        full.map(|seen| seen.at as i64 - first as i64),
        short.map(|seen| (seen.at as i64 - first as i64, seen.accepted))
    );
    let named = docs.iter().find(|seen| seen.failed.is_some());
    let early = docs
        .iter()
        .filter(|seen| seen.at < first && seen.failed.is_some());
    println!(
        "range: the first document with a failure kind came {:?} ms against the first refusal and read \
         {:?}; documents with a kind ahead of the first refusal: {}",
        named.map(|seen| seen.at as i64 - first as i64),
        named.and_then(|seen| seen.failed.clone()),
        early.count()
    );
    let before: Vec<_> = said.iter().filter(|(at, _)| *at < first).collect();
    for (at, lines) in before.iter().rev().take(4).rev() {
        println!(
            "range: {} ms ahead of the first refusal a status through the endpoint read {lines:?}",
            first - at
        );
    }
    for (at, lines) in said.iter().filter(|(at, _)| *at >= first) {
        println!(
            "range: {} ms behind the first refusal a status through the endpoint read {lines:?}",
            at - first
        );
    }
    let mut kinds: BTreeMap<(bool, String), u64> = BTreeMap::new();
    for (at, lines) in said {
        for kind in alert_kinds(lines) {
            *kinds.entry((*at < first, kind)).or_default() += 1;
        }
    }
    println!(
        "range: statuses={} ahead={} the alert lines by (ahead of the refusal, kind): {kinds:?}",
        said.len(),
        before.len()
    );
}

fn end_reads(root: &Path, side: &Side) -> Vec<String> {
    let fresh = post("/v1/intake", &event("held-0"));
    let answer = side.raw(&fresh);
    let shown = answer.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    println!("range: a post of a new id at the end is answered {shown:?}");
    let mut codes: BTreeMap<String, u64> = BTreeMap::new();
    let mut held = Vec::new();
    for nth in 0..20 {
        let id = format!("held-{nth}");
        let request = post("/v1/intake", &event(&id));
        let mut taken = false;
        for _ in 0..3 {
            let answered = side.call(&request);
            taken |= matches!(answered, Ok((202, _)));
            let cause = answered.map_or_else(|cause| cause, |(code, _)| code.to_string());
            *codes.entry(cause).or_default() += 1;
            std::thread::sleep(RETRY);
        }
        if !taken {
            held.push(id);
        }
    }
    let repeat = side.call(&post("/v1/intake", &event(&range_id(0))));
    println!(
        "range: 20 new ids, each posted 3 times: {codes:?}; a repeat of the first id read {:?}",
        repeat.map(|(code, body)| (code, body.len()))
    );
    let document = side.call(&get("/v1/health"));
    let document = document.map(|(code, body)| (code, String::from_utf8_lossy(&body).into_owned()));
    println!("range: the health document at the end: {document:?}");
    let said = word_through(side, "status", None);
    println!("range: a status through the endpoint at the end: {said:?}");
    for word in ["pause", "status", "resume"] {
        let said = word_through(side, word, None);
        println!("range: the word {word} through the endpoint at the end: {said:?}");
    }
    println!(
        "range: the binary beside the service at the end: {}",
        binary(root, &["status"])
    );
    held
}

fn rests(side: &Side, limit: Duration) -> bool {
    let (from, mark) = (Instant::now(), now_ms());
    while from.elapsed() < limit {
        let read = health_through(side).ok();
        let level = read.is_some_and(|read| read.pending == Some(0) && read.leases == 0);
        if level && side.rested_behind(mark) {
            return true;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    false
}

fn spool_told(root: &Path, label: &str) -> (u64, u64, bool) {
    let spool = tod_intake_spool::IntakeSpool::open(&data(root).join("spool"));
    let spool = spool.expect("the stopped root's spool opens");
    let source = support::source();
    let left = spool.left(&source).expect("the spool's left");
    let last = spool
        .last(&source)
        .expect("the spool's last position")
        .get();
    let acked = spool
        .acked(&source)
        .expect("the spool's acknowledged position")
        .get();
    println!(
        "{label}: the spool reads left={left} last={last} (high_bits={} low_20_bits={}) acked={acked} \
         drained={}",
        last >> 20,
        last % RANGE,
        acked == last
    );
    (left, last - acked, acked == last)
}

fn kept_copy(root: &Path, keep: &Path, held: &[String]) {
    let mut copy = Command::new("cp");
    copy.args(["-a", "--reflink=auto"]);
    copy.arg(root.join("var")).arg(keep.join("var"));
    let copied = copy.stdin(Stdio::null()).status();
    assert!(
        copied.is_ok_and(|status| status.success()),
        "the copy of the stopped root"
    );
    fs::write(keep.join("held.txt"), held.join("\n")).expect("the held ids are kept");
}

#[test]
fn the_range_ends_through_the_listener_and_no_read_ahead_of_it_names_the_end() {
    if !range_cases() {
        return;
    }
    let whole = std::env::var_os("TOD_RANGE_WHOLE").is_some();
    let senders = knob("TOD_RANGE_SENDERS", if whole { 16 } else { 4 });
    let bound = if whole {
        u64::MAX
    } else {
        knob("TOD_RANGE_POSTS", 640)
    };
    let behind_ms = knob("TOD_RANGE_BEHIND_S", 60) * 1_000;
    let (case, side_case) = (Case::new("range-root"), Case::new("range-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let keep = std::env::var_os("TOD_RANGE_KEEP").map(PathBuf::from);
    let kept = keep
        .clone()
        .unwrap_or_else(|| side_case.root().to_path_buf());
    build(root, &side);
    let process = start(root, &side);
    let posts = Posts::new(bound, new_each());
    let began = now_ms();
    let (sent, docs, said, mut held) = std::thread::scope(|scope| {
        let running: Vec<_> = (0..senders)
            .map(|_| scope.spawn(|| range_sender(&side, &posts)))
            .collect();
        let (docs, said) = watch_the_range(&side, &posts, &kept, (senders, behind_ms));
        let held = if whole {
            end_reads(root, &side)
        } else {
            Vec::new()
        };
        posts.halt.store(true, Ordering::SeqCst);
        let ended = running
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        (ended.collect::<Vec<Sent>>(), docs, said, held)
    });
    let first = posts.first_refusal.load(Ordering::SeqCst);
    let taken: u64 = sent.iter().map(|sent| sent.taken).sum();
    let high = sent.iter().map(|sent| sent.high).max().unwrap_or(0);
    let mut causes: BTreeMap<(bool, &str), u64> = BTreeMap::new();
    for (at, _, cause) in sent.iter().flat_map(|sent| &sent.refused) {
        *causes
            .entry((*at >= first + 1_000, cause.as_str()))
            .or_default() += 1;
    }
    let mut kept_posts: Vec<u64> = sent.iter().flat_map(|sent| sent.held.clone()).collect();
    kept_posts.sort_unstable();
    println!(
        "range: whole={whole} senders={senders} taken={taken} highest_taken_post={high} \
         seconds_to_the_first_refusal={:?} slowest_post_ms={:?} refusals by (a second or more \
         behind the first, cause)={causes:?} posts held at the halt={kept_posts:?}",
        (first != 0).then(|| (first - began) / 1_000),
        sent.iter().map(|sent| sent.slowest).max()
    );
    if first != 0 {
        told_around(&docs, &said, first);
    }
    let rested = rests(&side, Duration::from_secs(knob("TOD_RANGE_REST_S", 600)));
    let last = health_through(&side);
    println!(
        "range: the service rests={rested}; the document reads {:?}",
        last.as_ref().map(Document::line)
    );
    ended_by_term(process);
    println!(
        "range: the binary on the stopped root: {}",
        binary(root, &["status"])
    );
    let (left, _, drained) = spool_told(root, "range");
    let end = if high >= RANGE {
        RANGE + 1
    } else {
        taken.min(RANGE)
    };
    let ids: Vec<String> = (0..end)
        .step_by(new_each() as usize)
        .map(range_id)
        .collect();
    if whole && high < RANGE {
        held.insert(0, range_id(RANGE));
    }
    let rows = rows(root, &ids);
    println!(
        "range: ids={} held={held:?} rows {}",
        ids.len(),
        rows.line()
    );
    if let Some(keep) = &keep {
        kept_copy(root, keep, &held);
    }
    let accepted = last.ok().and_then(|read| read.accepted);
    assert!(
        rested && drained,
        "the service came to rest with its spool drained"
    );
    assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
    if whole {
        assert_eq!(
            (taken, left, accepted),
            (RANGE, 0, Some(RANGE)),
            "the whole range"
        );
    } else {
        assert_eq!(
            (taken, left, accepted),
            (bound, RANGE - bound, Some(bound)),
            "the posts"
        );
        assert_eq!(first, 0, "no post is refused inside the range");
    }
    case.finish();
    side_case.finish();
}

struct Stood {
    held: Vec<String>,
    old: Vec<String>,
    at_its_end: bool,
}

fn posted(side: &Side, ids: &[String]) -> BTreeMap<String, u64> {
    let mut codes: BTreeMap<String, u64> = BTreeMap::new();
    for id in ids {
        let answered = side.call(&post("/v1/intake", &event(id)));
        let cause = answered.map_or_else(|cause| cause, |(code, _)| code.to_string());
        *codes.entry(cause).or_default() += 1;
    }
    codes
}

fn stood_root(root: &Path, side: &Side, label: &str) -> Stood {
    let old: Vec<String> = (0..32).map(|nth| range_id(nth * new_each())).collect();
    if let Some(kept) = std::env::var_os("TOD_RANGE_ROOT").map(PathBuf::from) {
        let mut copy = Command::new("cp");
        copy.args(["-a", "--reflink=auto"]);
        copy.arg(kept.join("var")).arg(root.join("var"));
        let copied = copy.stdin(Stdio::null()).status();
        assert!(
            copied.is_ok_and(|status| status.success()),
            "the copy of the kept root"
        );
        let held = fs::read_to_string(kept.join("held.txt")).expect("the kept held ids");
        let held = held.lines().map(str::to_owned).collect();
        println!("{label}: the root is a copy of the kept root at its range's end");
        return Stood {
            held,
            old,
            at_its_end: true,
        };
    }
    build(root, side);
    let process = start(root, side);
    let twice: Vec<String> = old.iter().chain(&old).cloned().collect();
    let codes = posted(side, &twice);
    assert!(
        rests(side, Duration::from_secs(120)),
        "the young root rests"
    );
    ended_by_term(process);
    println!("{label}: a young root; each of 32 ids posted twice read {codes:?}");
    Stood {
        held: (0..5).map(|nth| format!("held-{nth}")).collect(),
        old,
        at_its_end: false,
    }
}

fn binary_at(data: &Path, label: &str) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("status").arg(data).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let lines = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes).into_owned();
        text.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    println!(
        "{label}: code={:?} out={:?} err={:?}",
        output.status.code(),
        lines(&output.stdout),
        lines(&output.stderr)
    );
}

fn replaced(root: &Path, label: &str) {
    let (place, next) = (data(root).join("spool"), data(root).join("spool-next"));
    let old = tod_intake_spool::IntakeSpool::open(&place).expect("the old spool opens");
    let now = tod_core::records::Timestamp::from_millis(now_ms());
    let made = old.replacement(&next, now);
    println!(
        "{label}: replacement at now_ms={} answered {:?}",
        now.as_millis(),
        made.as_ref().map(|_| "a handle")
    );
    drop((made.expect("the replacement is made"), old));
    fs::rename(&place, root.join("spool-old")).expect("the old spool is kept aside");
    fs::rename(&next, &place).expect("the replacement takes the spool's place");
}

fn road_reads(side: &Side, label: &str) {
    let document = health_through(side);
    println!(
        "{label}: the document reads {:?}",
        document.as_ref().map(Document::line)
    );
    let said = word_through(side, "status", None);
    println!(
        "{label}: a status through the endpoint reads {:?}",
        said.map(|said| said.out)
    );
}

#[test]
fn a_root_set_up_from_empty_takes_the_held_arrivals_and_handles_an_old_id_a_second_time() {
    if !range_cases() {
        return;
    }
    let (case, side_case) = (Case::new("road-a-root"), Case::new("road-a-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let stood = stood_root(root, &side, "road A");
    let before = rows(root, &stood.old);
    println!("road A: the stopped root's rows {}", before.line());
    binary_at(&data(root), "road A: the binary on the stopped root");
    let aside = root.join("var-aside");
    fs::rename(root.join("var"), &aside).expect("the root's var is kept aside");
    binary_at(
        &aside.join("tod/data"),
        "road A: the binary on the root kept aside",
    );
    let from = now_ms();
    let process = start(root, &side);
    println!(
        "road A: a start on the root with no var printed its line in {} ms; the health file \
         reads {}",
        now_ms() - from,
        health_of(root)
    );
    road_reads(&side, "road A behind the start");
    let held = posted(&side, &stood.held);
    let old = posted(&side, &stood.old);
    println!(
        "road A: the {} held ids posted again read {held:?}; {} ids that the old root handled \
         read {old:?}",
        stood.held.len(),
        stood.old.len()
    );
    let rested = rests(&side, Duration::from_secs(120));
    road_reads(&side, "road A at rest");
    ended_by_term(process);
    let all: Vec<String> = stood.held.iter().chain(&stood.old).cloned().collect();
    let new = rows(root, &all);
    println!("road A: the new root's rows {}", new.line());
    let kept = fs::rename(root.join("var"), root.join("var-new"));
    let kept = kept.and_then(|()| fs::rename(&aside, root.join("var")));
    kept.expect("the old root takes its place again for the read");
    let after = rows(root, &stood.old);
    println!(
        "road A: the old root's rows behind the road {}; so each of the {} old ids is one \
         event in each root, two in all",
        after.line(),
        stood.old.len()
    );
    assert!(rested, "the new root rests");
    assert_eq!(held.get("202"), Some(&(stood.held.len() as u64)), "held");
    assert_eq!(old.get("202"), Some(&(stood.old.len() as u64)), "old");
    assert!(new.whole(all.len()), "the new root's rows: {}", new.line());
    assert_eq!(
        (after.events, after.tasks, after.done),
        (before.events, before.tasks, before.done),
        "the old root keeps its rows"
    );
    assert_eq!(after.faults[4], 0, "the old root holds each old id");
    println!("road A: at_its_end={}", stood.at_its_end);
    case.finish();
    side_case.finish();
}

#[test]
fn a_replacement_spool_under_the_same_root_takes_the_held_arrivals_and_drops_an_old_id() {
    if !range_cases() {
        return;
    }
    let (case, side_case) = (Case::new("road-b-root"), Case::new("road-b-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let stood = stood_root(root, &side, "road B");
    let before = rows(root, &stood.old);
    println!("road B: the stopped root's rows {}", before.line());
    binary_at(&data(root), "road B: the binary on the stopped root");
    let (left, _, drained) = spool_told(root, "road B: ahead of the replacement");
    replaced(root, "road B");
    spool_told(root, "road B: behind the replacement");
    binary_at(
        &data(root),
        "road B: the binary on the stopped root behind the replacement",
    );
    let from = now_ms();
    let process = start(root, &side);
    println!(
        "road B: the start printed its line in {} ms; the health file reads {}",
        now_ms() - from,
        health_of(root)
    );
    road_reads(&side, "road B behind the start");
    let held = posted(&side, &stood.held);
    let again = posted(&side, &stood.old);
    println!(
        "road B: the {} held ids posted again read {held:?}; {} ids that the root handled \
         read {again:?}",
        stood.held.len(),
        stood.old.len()
    );
    let rested = rests(&side, Duration::from_secs(120));
    road_reads(&side, "road B at rest");
    ended_by_term(process);
    binary_at(
        &data(root),
        "road B: the binary on the stopped root behind the road",
    );
    let (left_behind, _, drained_behind) = spool_told(root, "road B: behind the road");
    let after = rows(root, &stood.held);
    println!("road B: the root's rows behind the road {}", after.line());
    let posts = (stood.held.len() + stood.old.len()) as u64;
    assert!(
        rested && drained_behind,
        "the root rests with its new spool drained"
    );
    assert_eq!(
        left_behind,
        RANGE - posts,
        "each post took a position of the new spool"
    );
    assert_eq!(held.get("202"), Some(&(stood.held.len() as u64)), "held");
    assert_eq!(again.get("202"), Some(&(stood.old.len() as u64)), "old");
    assert!(
        after.whole(before.events + stood.held.len()),
        "one event more for each held id and none for an old id: {}",
        after.line()
    );
    println!(
        "road B: at_its_end={} left_ahead={left} drained_ahead={drained}",
        stood.at_its_end
    );
    case.finish();
    side_case.finish();
}

#[test]
fn a_start_at_the_ranges_end_reads_well_until_the_first_post_is_refused() {
    if std::env::var_os("TOD_RANGE_ROOT").is_none() {
        return;
    }
    let (case, side_case) = (Case::new("again-root"), Case::new("again-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let stood = stood_root(root, &side, "again");
    binary_at(&data(root), "again: the binary on the stopped root");
    let from = now_ms();
    let process = start(root, &side);
    println!(
        "again: the start printed its line in {} ms; the health file reads {}",
        now_ms() - from,
        health_of(root)
    );
    road_reads(&side, "again: behind the start, ahead of any post");
    let held = posted(&side, &stood.held);
    let old = posted(&side, &stood.old);
    println!(
        "again: the {} held ids read {held:?}; {} old ids read {old:?}",
        stood.held.len(),
        stood.old.len()
    );
    std::thread::sleep(Duration::from_secs(6));
    road_reads(&side, "again: behind the refused posts");
    println!("again: the health file reads {}", health_of(root));
    ended_by_term(process);
    binary_at(
        &data(root),
        "again: the binary on the stopped root behind the posts",
    );
    let (left, _, drained) = spool_told(root, "again");
    assert_eq!((left, drained), (0, true), "the spool stands at its end");
    assert_eq!(held.get("503"), Some(&(stood.held.len() as u64)), "held");
    assert_eq!(old.get("503"), Some(&(stood.old.len() as u64)), "old");
    case.finish();
    side_case.finish();
}

fn drain_read(side: &Side, label: &str) {
    let accepted = health_through(side).ok().and_then(|read| read.accepted);
    let said = word_through(side, "status", None);
    let source = source_line(&said.map(|said| said.out).unwrap_or_default());
    let words = source.split_whitespace();
    let position = words
        .filter_map(|word| word.strip_prefix("position="))
        .next();
    let position = position.and_then(|position| position.parse::<u64>().ok());
    println!(
        "{label}: the document's accepted={accepted:?} and the low 20 bits of the status's \
         position={:?}",
        position.map(|position| position % RANGE)
    );
}

fn carried(root: &Path) -> u64 {
    use tod_core::ports::intake::Intake;
    let old = tod_intake_spool::IntakeSpool::open(&root.join("spool-old"));
    let old = old.expect("the old spool opens where it was kept");
    let new = tod_intake_spool::IntakeSpool::open(&data(root).join("spool"));
    let new = new.expect("the new spool opens");
    let source = support::source();
    let mut after = old
        .acked(&source)
        .expect("the old spool's acknowledged position");
    let mut count = 0;
    loop {
        let batch = old
            .read(&source, after, 256)
            .expect("a read of the old spool");
        if batch.arrivals().is_empty() {
            return count;
        }
        for arrival in batch.arrivals() {
            new.append(&source, arrival)
                .expect("an append to the new spool");
            count += 1;
        }
        after = batch.position();
    }
}

fn early_round(round: u64, senders: u64, feed_ms: u64) -> (u64, u64) {
    let quiet = std::env::var_os("TOD_EARLY_QUIET").is_some();
    let (case, side_case) = (Case::new("early-root"), Case::new("early-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    build(root, &side);
    let mut process = Some(start(root, &side));
    let mut posts = Posts::new(u64::MAX, 1);
    posts.pace_ms = knob("TOD_EARLY_PACE_MS", 0);
    posts.stagger_ms = posts.pace_ms / senders.max(1);
    let posts = posts;
    let sent: Vec<Sent> = std::thread::scope(|scope| {
        let running: Vec<_> = (0..senders)
            .map(|_| scope.spawn(|| range_sender(&side, &posts)))
            .collect();
        std::thread::sleep(Duration::from_millis(feed_ms));
        if !quiet {
            ended_by_term(process.take().expect("the service runs"));
        }
        posts.halt.store(true, Ordering::SeqCst);
        let ended = running
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        ended.collect()
    });
    if let Some(process) = process {
        drain_read(&side, "early: the feed has stopped");
        assert!(rests(&side, Duration::from_secs(120)), "the service rests");
        drain_read(&side, "early: the service rests");
        ended_by_term(process);
    }
    let id = |nth: &u64| format!("range-{nth}");
    let took: Vec<String> = sent.iter().flat_map(|sent| &sent.took).map(id).collect();
    let held: Vec<String> = sent.iter().flat_map(|sent| &sent.held).map(id).collect();
    let (_, unread, _) = spool_told(root, "early: at the stop");
    binary_at(&data(root), "early: the binary on the stopped root");
    replaced(root, "early");
    if std::env::var_os("TOD_EARLY_CARRY").is_some() {
        println!(
            "early: {} deliveries read from the old spool and appended to the new one",
            carried(root)
        );
    }
    let process = start(root, &side);
    let codes = posted(&side, &held);
    let rested = rests(&side, Duration::from_secs(120));
    ended_by_term(process);
    let ids: Vec<String> = took.iter().chain(&held).cloned().collect();
    let rows = rows(root, &ids);
    println!(
        "early: round={round} taken={} held_and_sent_again={} {codes:?} \
         unread_in_the_old_spool={unread} rows {}",
        took.len(),
        held.len(),
        rows.line()
    );
    assert!(rested, "the root rests behind the replacement");
    case.finish();
    side_case.finish();
    (unread, rows.faults[4] as u64)
}

#[test]
fn a_replacement_spool_at_the_ranges_end_under_the_unit_takes_new_keys_and_repeats() {
    let label = "end";
    let Some(kept) = std::env::var_os("TOD_END_ROOT").map(PathBuf::from) else {
        return;
    };
    if !manager() {
        return;
    }
    let (case, held) = (Case::new("end-root"), Case::new("end-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let by_reference = format!(
        "cp -a --reflink=always {}/var {}/",
        kept.display(),
        root.display()
    );
    assert!(
        shell(&by_reference),
        "{label}: the kept root is copied by reference"
    );
    binary_at(
        &data(root),
        "end: a: the binary on the copy of the kept root",
    );
    let settings: Vec<String> = [
        "Restart=always",
        "RestartSec=5s",
        "StartLimitIntervalSec=0",
        "UMask=0077",
    ]
    .iter()
    .map(|setting| (*setting).to_owned())
    .collect();
    let range_lines = || -> Vec<String> {
        let said = word_through(&side, "status", None);
        let lines = said.map(|said| said.out).unwrap_or_default();
        let named = |line: &String| line.contains("range=") || line.starts_with("alert ");
        lines.into_iter().filter(named).collect()
    };
    let names_the_end = || {
        let by_status = range_lines()
            .iter()
            .any(|line| line.contains("range=ended"));
        let accepted = health_through(&side).ok().and_then(|read| read.accepted);
        (by_status, accepted == Some(RANGE))
    };
    let up = |hint: &str| {
        let (lines, from) = (side.lines(), now_ms());
        let unit = Unit::service(hint, &settings, root, &side);
        let came = comes_inside(Duration::from_secs(60), || {
            side.lines() > lines && health_through(&side).is_ok()
        });
        println!(
            "{label}: the unit {hint}: up={came} {} ms behind its start; the unit {}; the health file \
             {}; the status's range and alert lines: {:?}; the rule that names the end (by the \
             status, by the document): {:?}; the document: {}",
            now_ms() - from,
            state_of(&unit.show()),
            health_of(root),
            range_lines(),
            names_the_end(),
            document_line(&side)
        );
        unit
    };
    let unit = up("end");
    let (began, each_ms) = (now_ms(), knob("TOD_END_EACH_MS", 1_000));
    let (mut ids, mut answers) = (Vec::new(), Vec::new());
    for nth in 0..knob("TOD_END_POSTS", 16) {
        wait_until(began + nth * each_ms);
        let id = format!("b37-end-{nth}");
        let answered = side.call(&post("/v1/intake", &event(&id)));
        let code = answered.map_or_else(
            |cause| cause,
            |(code, body)| format!("{code}/{}", body.len()),
        );
        if code.starts_with("202") {
            ids.push(id.clone());
        }
        std::thread::sleep(Duration::from_millis(300));
        answers.push(format!(
            "t={:.1} s {id}: {code}; 0.3 s on the rule (status, document): {:?}",
            (now_ms() as f64 - began as f64) / 1_000.0,
            names_the_end()
        ));
    }
    let rested = rests(&side, Duration::from_secs(60));
    println!(
        "{label}: b: the posts to the end: {answers:#?}; at rest {rested}; the status's range and \
         alert lines: {:?}; the document: {}",
        range_lines(),
        document_line(&side)
    );
    let took = unit.stop();
    drop(unit);
    println!("{label}: c: the unit's stop at the end: {took} ms");
    binary_at(
        &data(root),
        "end: c: the binary on the stopped root at the end",
    );
    let before = rows(root, &ids);
    println!(
        "{label}: c: the keys answered 202 to the end, {}: rows {}",
        ids.len(),
        before.line()
    );
    spool_told(root, "end: d: ahead of the replacement");
    let from = now_ms();
    replaced(root, "end: d");
    println!(
        "{label}: d: the replacement made and laid in {} ms",
        now_ms() - from
    );
    spool_told(root, "end: d: behind the replacement");
    binary_at(
        &data(root),
        "end: d: the binary on the stopped root behind the replacement",
    );
    let unit = up("end-again");
    let mut new_ids = Vec::new();
    let mut new_answers: BTreeMap<String, u64> = BTreeMap::new();
    for nth in 0..knob("TOD_END_NEW", 8) {
        let id = format!("b37-new-{nth}");
        let answered = side.call(&post("/v1/intake", &event(&id)));
        let code = answered.map_or_else(|cause| cause, |(code, _)| code.to_string());
        if code == "202" {
            new_ids.push(id);
        }
        *new_answers.entry(code).or_default() += 1;
    }
    let repeats = posted(&side, &ids[..ids.len().min(4)]);
    let rested = rests(&side, Duration::from_secs(60));
    println!(
        "{label}: e: behind the replacement: new keys answered {new_answers:?}; repeats of keys handled \
         ahead of it answered {repeats:?}; at rest {rested}; the status's range and alert lines: {:?}; \
         the rule that names the end (status, document): {:?}; the document: {}",
        range_lines(),
        names_the_end(),
        document_line(&side)
    );
    let took = unit.stop();
    let state = state_of(&unit.show());
    drop(unit);
    binary_at(
        &data(root),
        "end: f: the binary on the stopped root at rest",
    );
    spool_told(root, "end: f: at rest");
    let all: Vec<String> = ids.iter().chain(&new_ids).cloned().collect();
    let rows = rows(root, &all);
    println!(
        "{label}: f: the last stop {took} ms; the unit {state}; the keys answered 202, {} ahead of the \
         replacement and {} behind it: rows {}",
        ids.len(),
        new_ids.len(),
        rows.line()
    );
    assert!(
        rows.faults.iter().all(|count| *count == 0) && rows.events >= all.len(),
        "{label}: the rows: {}",
        rows.line()
    );
    case.finish();
    held.finish();
}

fn word_said(data: &Path, stop_at: Option<&str>) -> (Option<i32>, Vec<String>, Vec<String>, u128) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("replace-spool").arg(data).stdin(Stdio::null());
    if let Some(point) = stop_at {
        command.env("TOD_SCRATCH_REPLACE_KILL", point);
    }
    let from = Instant::now();
    let output = command.output().expect("the built binary runs");
    let lines = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes).into_owned();
        text.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let (out, err) = (lines(&output.stdout), lines(&output.stderr));
    let code = output.status.code();
    (code, out, err, from.elapsed().as_millis())
}

fn word_filtered(data: &Path) -> (Option<i32>, Vec<String>, Vec<String>, u128) {
    let mut command = Command::new("systemd-run");
    command.args(["--user", "--quiet", "--wait", "--pipe", "--collect"]);
    command.args(["-p", "SystemCallFilter=~renameat2"]);
    command.args(["-p", "SystemCallErrorNumber=EINVAL"]);
    command.arg(env!("CARGO_BIN_EXE_tod"));
    command.arg("replace-spool").arg(data).stdin(Stdio::null());
    let from = Instant::now();
    let output = command.output().expect("the manager runs the built binary");
    let lines = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes).into_owned();
        text.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let (out, err) = (lines(&output.stdout), lines(&output.stderr));
    (output.status.code(), out, err, from.elapsed().as_millis())
}

fn names_under(dir: &Path) -> Vec<String> {
    let listed = fs::read_dir(dir).expect("the directory lists");
    let mut names: Vec<String> = listed
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

struct WordRoot {
    case: Case,
    held: Case,
    side: Side,
    settings: Vec<String>,
    served: Option<Served>,
}

impl WordRoot {
    fn copied(name: &str, from: &Path) -> Self {
        let (case, held) = (
            Case::new(&format!("{name}-root")),
            Case::new(&format!("{name}-side")),
        );
        let mut side = Side::new(held.root(), case.root());
        side.port = free_port();
        let by_reference = format!(
            "cp -a --reflink=always {}/var {}/",
            from.display(),
            case.root().display()
        );
        assert!(
            shell(&by_reference),
            "{name}: the root is copied by reference"
        );
        let settings = [
            "Restart=always",
            "RestartSec=5s",
            "StartLimitIntervalSec=0",
            "UMask=0077",
        ];
        let served = std::env::var_os("TOD_WORD_SERVE").map(|_| Served::new(&side, 60));
        Self {
            case,
            held,
            side,
            settings: settings
                .iter()
                .map(|setting| (*setting).to_owned())
                .collect(),
            served,
        }
    }

    fn at_rest(&self, limit: Duration) -> bool {
        if self.served.is_none() {
            return rests(&self.side, limit);
        }
        let level = || {
            let read = health_through(&self.side).ok();
            read.is_some_and(|read| read.pending == Some(0) && read.leases == 0)
                && unread_now(&self.side, CALL) == Some(0)
        };
        comes_inside(limit, || {
            level() && {
                std::thread::sleep(Duration::from_secs(1));
                level()
            }
        })
    }

    fn root(&self) -> &Path {
        self.case.root()
    }

    fn spool_line(&self) -> Vec<String> {
        let said = word_through(&self.side, "status", None);
        let lines = said.map(|said| said.out).unwrap_or_default();
        let named = |line: &String| line.starts_with("spool ");
        lines.into_iter().filter(named).collect()
    }

    fn up(&self, label: &str, hint: &str) -> (Unit, bool) {
        let (lines, from) = (self.side.lines(), now_ms());
        let unit = match &self.served {
            Some(served) => served.unit(hint, self.root(), &self.side),
            None => Unit::service(hint, &self.settings, self.root(), &self.side),
        };
        let came = comes_inside(Duration::from_secs(20), || {
            self.side.lines() > lines && health_through(&self.side).is_ok()
        });
        println!(
            "{label}: the unit {hint}: up={came} {} ms behind its start; the unit {}; the health file {}; \
             the status's spool line: {:?}; the document: {}",
            now_ms() - from,
            state_of(&unit.show()),
            health_of(self.root()),
            if came { self.spool_line() } else { Vec::new() },
            if came {
                document_line(&self.side)
            } else {
                "none".to_owned()
            }
        );
        (unit, came)
    }

    fn posts(&self, prefix: &str, count: u64) -> (Vec<String>, BTreeMap<String, u64>) {
        let (mut ids, mut answers) = (Vec::new(), BTreeMap::new());
        for nth in 0..count {
            let id = format!("{prefix}-{nth}");
            let answered = self.side.call(&post("/v1/intake", &event(&id)));
            let code = answered.map_or_else(|cause| cause, |(code, _)| code.to_string());
            if code == "202" {
                ids.push(id);
            }
            *answers.entry(code).or_default() += 1;
        }
        (ids, answers)
    }

    fn to_its_end(&self, label: &str) -> Vec<String> {
        let (unit, came) = self.up(label, "word-fill");
        assert!(came, "{label}: the unit comes up over the kept root");
        let (ids, answers) = self.posts(&format!("{label}-end"), 14);
        let rested = self.at_rest(Duration::from_secs(60));
        println!(
            "{label}: 14 posts to the range's end answered {answers:?}; at rest {rested}; the status's \
             spool line: {:?}",
            self.spool_line()
        );
        let took = unit.stop();
        drop(unit);
        println!(
            "{label}: the unit's stop at the end: {took} ms; the files under data behind it: {:?}",
            sizes_under(&data(self.root()))
        );
        ids
    }

    fn told(&self, label: &str, said: &(Option<i32>, Vec<String>, Vec<String>, u128)) {
        println!(
            "{label}: the word: code={:?} out={:?} err={:?} in {} ms; under data: {:?}",
            said.0,
            said.1,
            said.2,
            said.3,
            names_under(&data(self.root()))
        );
    }

    fn finish(self) {
        self.case.finish();
        self.held.finish();
    }
}

fn word_row(kept: &Path, row: &str) {
    let label = format!("word-{row}");
    let at = WordRoot::copied(&label, kept);
    let (root, d) = (at.root(), data(at.root()));
    let mut all: Vec<String> = Vec::new();
    match row {
        "drained" | "twice" => {
            all.extend(at.to_its_end(&label));
            binary_at(
                &d,
                &format!("{label}: the binary's status ahead of the word"),
            );
            spool_told(root, &format!("{label}: ahead of the word"));
            let said = word_said(&d, None);
            at.told(&label, &said);
            assert_eq!(said.0, Some(0), "{label}: the word on a drained root");
            if row == "twice" {
                let again = word_said(&d, None);
                at.told(&format!("{label}: a second time"), &again);
            }
            spool_told(root, &format!("{label}: behind the word"));
            binary_at(&d, &format!("{label}: the binary's status behind the word"));
        }
        "unread" => {
            let source = support::source();
            let spool = tod_intake_spool::IntakeSpool::open(&d.join("spool"));
            let spool = spool.expect("the stopped root's spool opens");
            for nth in 0..3 {
                let id = format!("{label}-appended-{nth}");
                let appended = spool.append(&source, &support::arrival(&id));
                assert!(appended.is_ok(), "{label}: an append by the library");
                all.push(id);
            }
            drop(spool);
            let ahead = spool_told(
                root,
                &format!("{label}: three deliveries appended by the library"),
            );
            let said = word_said(&d, None);
            at.told(&label, &said);
            let behind = spool_told(root, &format!("{label}: behind the refused word"));
            assert_eq!(
                said.0,
                Some(1),
                "{label}: the word on a root with deliveries unread"
            );
            assert_eq!(
                ahead, behind,
                "{label}: a refused word leaves the spool as it stood"
            );
            let (unit, came) = at.up(&label, "word-drain");
            let rested = came && rests(&at.side, Duration::from_secs(60));
            let took = unit.stop();
            drop(unit);
            println!(
                "{label}: the unit took the deliveries in: rested={rested}; its stop {took} ms"
            );
            let said = word_said(&d, None);
            at.told(&format!("{label}: behind the drain"), &said);
            assert_eq!(said.0, Some(0), "{label}: the word on the drained root");
        }
        "beside" => {
            let (unit, came) = at.up(&label, "word-beside");
            assert!(came, "{label}: the unit comes up");
            let ahead = names_under(&d);
            let said = word_said(&d, None);
            at.told(&format!("{label}: beside the running service"), &said);
            assert_eq!(
                said.0,
                Some(3),
                "{label}: the word beside a running service"
            );
            assert_eq!(
                ahead,
                names_under(&d),
                "{label}: the held word changes no name"
            );
            let (ids, answers) = at.posts(&format!("{label}-end"), 14);
            all.extend(ids);
            let rested = rests(&at.side, Duration::from_secs(60));
            let said = word_said(&d, None);
            at.told(
                &format!("{label}: beside the service at its range's end"),
                &said,
            );
            println!(
                "{label}: 14 posts answered {answers:?}; at rest {rested}; the spool line {:?}; the \
                 document: {}",
                at.spool_line(),
                document_line(&at.side)
            );
            assert_eq!(
                said.0,
                Some(3),
                "{label}: the word beside a service at its end"
            );
            let took = unit.stop();
            drop(unit);
            let said = word_said(&d, None);
            at.told(&format!("{label}: behind the stop of {took} ms"), &said);
            assert_eq!(said.0, Some(0), "{label}: the word on the stopped root");
        }
        "refused" => {
            all.extend(at.to_its_end(&label));
            let ahead = names_under(&d);
            let said = word_filtered(&d);
            at.told(
                &format!("{label}: under a filter that answers renameat2 with EINVAL"),
                &said,
            );
            assert_eq!(
                said.0,
                Some(1),
                "{label}: the word where the exchange is refused"
            );
            println!(
                "{label}: the names under data ahead of the refused word: {ahead:?}; the spool directory \
                 holds: {:?}",
                names_under(&d.join("spool"))
            );
            spool_told(root, &format!("{label}: behind the refused word"));
            let (unit, came) = at.up(&label, "word-refused");
            assert!(came, "{label}: the start behind the refused word");
            let (_, answers) = at.posts(&format!("{label}-old"), 2);
            let took = unit.stop();
            drop(unit);
            println!(
                "{label}: the start behind the refused word took two new keys as {answers:?}; its stop \
                 {took} ms"
            );
            let said = word_said(&d, None);
            at.told(&format!("{label}: the word again with no filter"), &said);
            assert_eq!(said.0, Some(0), "{label}: the word on the stopped root");
        }
        _ => panic!("{label}: no such row"),
    }
    let (unit, came) = at.up(&label, "word-again");
    assert!(came, "{label}: the start behind the word");
    let (new_ids, new_answers) = at.posts(&format!("{label}-new"), 8);
    let repeats = posted(&at.side, &all[..all.len().min(4)]);
    let rested = at.at_rest(Duration::from_secs(60));
    println!(
        "{label}: behind the word: new keys answered {new_answers:?}; repeats of keys handled ahead of it \
         answered {repeats:?}; at rest {rested}; the spool line {:?}; the document: {}",
        at.spool_line(),
        document_line(&at.side)
    );
    let took = unit.stop();
    drop(unit);
    all.extend(new_ids);
    spool_told(root, &format!("{label}: at rest"));
    let rows = rows(root, &all);
    println!(
        "{label}: the last stop {took} ms; under data: {:?}; the {} keys answered 202 or appended: rows {}",
        names_under(&d),
        all.len(),
        rows.line()
    );
    assert!(
        rows.faults.iter().all(|count| *count == 0) && rows.events >= all.len(),
        "{label}: the rows: {}",
        rows.line()
    );
    at.finish();
}

fn word_kills(kept: &Path) {
    let label = "word-kill";
    let base = WordRoot::copied("word-kill-base", kept);
    let ids = base.to_its_end(label);
    let points = std::env::var("TOD_WORD_KILL_AT");
    let points =
        points.unwrap_or_else(|_| "leased,judged,made,closed,exchanged,retired".to_owned());
    let delays = std::env::var("TOD_WORD_KILL_MS").unwrap_or_default();
    let delays = delays.split(',').filter_map(|ms| ms.parse::<u64>().ok());
    let aims = points.split(',').map(|point| (Some(point.to_owned()), 0));
    let aims: Vec<(Option<String>, u64)> = aims.chain(delays.map(|ms| (None, ms))).collect();
    let mut tally: BTreeMap<String, u64> = BTreeMap::new();
    for (nth, (point, ms)) in aims.iter().enumerate() {
        let at = WordRoot::copied(&format!("word-kill-{nth}"), base.root());
        let (root, d) = (at.root(), data(at.root()));
        let aim = point.clone().unwrap_or_else(|| format!("{ms} ms"));
        let ended = match point {
            Some(point) => format!("{:?}", word_said(&d, Some(point.as_str()))),
            None => {
                let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
                command.arg("replace-spool").arg(&d).stdin(Stdio::null());
                command.stdout(Stdio::null()).stderr(Stdio::null());
                let mut child = command.spawn().expect("the built binary runs");
                std::thread::sleep(Duration::from_millis(*ms));
                let _ = child.kill();
                format!(
                    "{:?}",
                    child.wait().map(|status| (status.code(), status.signal()))
                )
            }
        };
        let names = names_under(&d);
        binary_at(
            &d,
            &format!("{label}: {aim}: the binary's status behind the killed word"),
        );
        let (unit, came) = at.up(&format!("{label}: {aim}"), "word-killed");
        let (taken, answers) = at.posts(&format!("{label}-{nth}"), 2);
        let rested = came && rests(&at.side, Duration::from_secs(30));
        let document = if came {
            document_line(&at.side)
        } else {
            "none".to_owned()
        };
        let took = unit.stop();
        drop(unit);
        let stands = match (came, taken.len()) {
            (false, _) => "the start did not come up",
            (true, 2) => "the start came up over the new spool",
            (true, 0) => "the start came up over the old spool at its end",
            (true, _) => "the start came up and took a part of the posts",
        };
        *tally.entry(stands.to_owned()).or_default() += 1;
        let again = word_said(&d, None);
        let (unit, came_again) = at.up(
            &format!("{label}: {aim}: behind the word said again"),
            "word-mended",
        );
        let (more, more_answers) = at.posts(&format!("{label}-{nth}-more"), 2);
        let rested_again = came_again && rests(&at.side, Duration::from_secs(30));
        let document_again = document_line(&at.side);
        let _ = unit.stop();
        drop(unit);
        println!(
            "{label}: aim={aim}: the killed word ended {ended}; under data: {names:?}; {stands}; two new \
             keys answered {answers:?}; rested={rested}; the document: {document}; the stop {took} ms; the \
             word said again: code={:?} out={:?} err={:?}; under data: {:?}; the start behind it \
             came={came_again}; two more keys answered {more_answers:?}; rested={rested_again}; the \
             document: {document_again}; keys answered 202 in all: {}",
            again.0,
            again.1,
            again.2,
            names_under(&d),
            ids.len() + taken.len() + more.len()
        );
        if nth == 0 || std::env::var_os("TOD_WORD_KILL_ROWS").is_some() {
            let all: Vec<String> = ids.iter().chain(&taken).chain(&more).cloned().collect();
            let rows = rows(root, &all);
            println!(
                "{label}: aim={aim}: the {} keys: rows {}",
                all.len(),
                rows.line()
            );
            assert!(
                rows.faults.iter().all(|count| *count == 0) && rows.events >= all.len(),
                "{label}: the rows: {}",
                rows.line()
            );
        }
        at.finish();
    }
    println!("{label}: {} kills: {tally:?}", aims.len());
    base.finish();
}

#[test]
fn the_binarys_word_replaces_a_drained_spool_on_a_stopped_root_alone() {
    let Some(kept) = std::env::var_os("TOD_WORD_ROOT").map(PathBuf::from) else {
        return;
    };
    if !manager() {
        return;
    }
    let rows = std::env::var("TOD_WORD_ROWS");
    let rows = rows.unwrap_or_else(|_| "drained,unread,beside,twice,kill".to_owned());
    for row in rows.split(',') {
        match row {
            "kill" => word_kills(&kept),
            row => word_row(&kept, row),
        }
    }
}

#[test]
fn a_replacement_made_inside_a_feed_leaves_what_the_old_spool_held_unread() {
    if !range_cases() {
        return;
    }
    let rounds = knob("TOD_EARLY_ROUNDS", 1);
    let senders = knob("TOD_EARLY_SENDERS", 8);
    let feed_ms = knob("TOD_EARLY_FEED_MS", 1_500);
    let (mut with_unread, mut lost) = (0_u64, 0_u64);
    for round in 0..rounds {
        let (unread, missing) = early_round(round, senders, feed_ms + (round * 37) % 100);
        assert!(
            missing <= unread,
            "an arrival with a 202 and no event is one that the old spool held unread"
        );
        with_unread += u64::from(unread > 0);
        lost += missing;
    }
    println!(
        "early: rounds={rounds} rounds_with_an_unread_delivery={with_unread} \
         arrivals_with_a_202_and_no_event={lost}"
    );
}

fn rest_reads(side: &Side, kept: &Path, began: u64, shown: &mut String) {
    let at = now_ms();
    let said = word_through(side, "status", None);
    let unread = |cause: String| vec![format!("unread {cause}")];
    let lines = said.map_or_else(unread, |said| said.out);
    let _ = writeln!(kept_file(kept, "status.log"), "{at} {}", lines.join(" | "));
    let source = source_line(&lines);
    let field = |name: &str| {
        let words = source.split_whitespace();
        let found = words.filter_map(|word| word.strip_prefix(name)).next();
        found.unwrap_or("-").to_owned()
    };
    let alerts: Vec<&String> = lines
        .iter()
        .filter(|line| line.starts_with("alert "))
        .collect();
    let now = format!(
        "state={} pending={} alerts={alerts:?}",
        field("state="),
        field("pending=")
    );
    if now != *shown {
        println!(
            "rest: at_s={} a status through the endpoint now reads {now} oldest_pending_age_ms={}",
            (at - began) / 1_000,
            field("oldest_pending_age_ms=")
        );
        *shown = now;
    }
}

fn rest_watch(side: &Side, kept: &Path, began: u64, lives: usize) -> (Vec<u64>, Vec<u64>) {
    let limit = knob("TOD_REST_LIMIT_S", 480) * 1_000;
    let second_at = knob("TOD_REST_SECOND_S", 60) * 1_000;
    let (from, mut next_status, mut shown) = (now_ms(), 0_u64, String::new());
    let (mut posted_second, mut told, mut over) = (false, (0, 0), None::<u64>);
    loop {
        let at = now_ms();
        let found = side.lives();
        let life = found.get(lives).cloned().unwrap_or_default();
        if (life.claims.len(), life.ends.len()) != told {
            told = (life.claims.len(), life.ends.len());
            println!(
                "rest: at_s={} the service's notes read claims={} ends={}",
                (at - began) / 1_000,
                told.0,
                told.1
            );
            next_status = 0;
        }
        if told.1 >= 2 && over.is_none() {
            over = Some(at + 12_000);
        }
        if over.is_some_and(|over| at > over) || at - from > limit {
            return (life.claims, life.ends);
        }
        let read = health_through(side);
        let line = read.as_ref().map_or_else(Clone::clone, Document::line);
        let _ = writeln!(kept_file(kept, "health.log"), "{at} {line}");
        if at >= next_status {
            next_status = at + 10_000;
            rest_reads(side, kept, began, &mut shown);
            println!(
                "rest: at_s={} the document reads {line}",
                (at - began) / 1_000
            );
        }
        if !posted_second && at - from >= second_at {
            posted_second = true;
            let codes = posted(side, &["rest-two".to_owned()]);
            println!(
                "rest: at_s={} a second arrival posted inside the rest read {codes:?}",
                (at - began) / 1_000
            );
        }
        std::thread::sleep(Duration::from_millis(1_000 - now_ms() % 1_000));
    }
}

#[test]
fn a_rest_at_the_restart_bound_ends_by_time_and_a_worker_that_lives_ends_the_task() {
    if std::env::var_os("TOD_REST_WALK").is_none() {
        return;
    }
    let (case, side_case) = (Case::new("rest-root"), Case::new("rest-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let keep = std::env::var_os("TOD_RANGE_KEEP").map(PathBuf::from);
    let kept = keep.unwrap_or_else(|| side_case.root().to_path_buf());
    build(root, &side);
    let began = now_ms();
    let deaths = u32::try_from(knob("TOD_REST_DEATHS", 8)).expect("a count of deaths");
    side.put(DIES, "");
    for grant in 1..=deaths {
        let mut process = start(root, &side);
        if grant == 1 {
            let codes = posted(&side, &["rest-one".to_owned()]);
            println!("rest: the one post read {codes:?}");
        }
        let status = process.wait().expect("the child that dies at its claim");
        println!(
            "rest: grant={grant} at_ms={} the service left with {status}",
            now_ms() - began
        );
        assert_eq!(status.code(), Some(DIED), "the child died at a claim");
    }
    fs::remove_file(side.dir.join(DIES)).expect("the mark goes");
    let dead = side.lives();
    let eighth = dead.last().and_then(|life| life.claims.last().copied());
    let eighth = eighth.expect("the last dying grant's note");
    let expiry = eighth + tod_core::verbs::LEASE_TERM_MS;
    let rest = tod_core::verbs::rest_ms(deaths);
    println!(
        "rest: grant {deaths} at_ms={} its lease ends at_ms={} the rest of {rest} ms ends \
         at_ms={}; the binary on the stopped root: {}",
        eighth - began,
        expiry - began,
        expiry + rest - began,
        binary(root, &["status"])
    );
    let process = start(root, &side);
    let (claims, ends) = rest_watch(&side, &kept, began, dead.len());
    let told = |times: &[u64]| times.iter().map(|at| at - began).collect::<Vec<_>>();
    let behind = |times: &[u64]| {
        let late = times.iter().map(|at| *at as i64 - (expiry + rest) as i64);
        late.collect::<Vec<_>>()
    };
    println!(
        "rest: the living service claimed at_ms={:?} and ended a run at_ms={:?}; against the \
         rest's end its claims came at {:?} ms",
        told(&claims),
        told(&ends),
        behind(&claims)
    );
    road_reads(&side, "rest: behind the last end");
    ended_by_term(process);
    let ids = ["rest-one".to_owned(), "rest-two".to_owned()];
    let rows = rows(root, &ids);
    println!(
        "rest: rows {} the binary on the stopped root: {}",
        rows.line(),
        binary(root, &["status"])
    );
    let ninth = claims.last().copied().unwrap_or(0);
    assert_eq!(
        (claims.len(), ends.len()),
        (2, 2),
        "two claims and two ended runs"
    );
    assert!(
        ninth > expiry + rest && ninth < expiry + rest + 15_000,
        "the next grant comes behind the rest: {} ms",
        ninth as i64 - (expiry + rest) as i64
    );
    assert!(rows.whole(2), "the root's rows: {}", rows.line());
    case.finish();
    side_case.finish();
}

mod counted {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use tod_core::port_error::PortError;
    use tod_core::ports::record_store::{
        CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
        Transaction, Versioned,
    };
    use tod_core::records::{CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, Timestamp};

    pub const CALLS: [&str; 10] = [
        "now",
        "get",
        "scan",
        "event_by_delivery",
        "pending_event_summary",
        "pending_events_by_correlation",
        "open_waits_of_task",
        "records_with",
        "records_due",
        "commit",
    ];

    /// `Tally` tracks call count, total elapsed nanoseconds, and returned row count for each method in `CALLS`
    /// order.
    #[derive(Default)]
    pub struct Tally {
        calls: [AtomicU64; 10],
        nanos: [AtomicU64; 10],
        rows: [AtomicU64; 10],
        gets: [AtomicU64; 13],
        lists: Mutex<BTreeMap<String, (u64, u64)>>,
    }

    /// The array counts `get` calls in `RecordKind::ALL` order. The map stores `(calls, rows)` totals by listing
    /// method and index variant.
    pub type Parts = ([u64; 13], BTreeMap<String, (u64, u64)>);

    impl Tally {
        pub fn parts(&self) -> Parts {
            let gets = std::array::from_fn(|nth| self.gets[nth].load(Ordering::Relaxed));
            (gets, self.lists.lock().expect("the listings").clone())
        }

        fn listed(&self, index: String, rows: usize) {
            let mut lists = self.lists.lock().expect("the listings");
            let entry = lists.entry(index).or_default();
            *entry = (entry.0 + 1, entry.1 + rows as u64);
        }
        pub fn read(&self) -> [(u64, u64, u64); 10] {
            std::array::from_fn(|nth| {
                (
                    self.calls[nth].load(Ordering::Relaxed),
                    self.nanos[nth].load(Ordering::Relaxed),
                    self.rows[nth].load(Ordering::Relaxed),
                )
            })
        }
    }

    pub struct Counting {
        pub inner: Arc<dyn RecordStore>,
        pub tally: Arc<Tally>,
    }

    impl Counting {
        fn timed<T>(&self, nth: usize, rows: impl Fn(&T) -> usize, call: impl FnOnce() -> T) -> T {
            let from = Instant::now();
            let answer = call();
            let nanos = u64::try_from(from.elapsed().as_nanos()).unwrap_or(u64::MAX);
            self.tally.calls[nth].fetch_add(1, Ordering::Relaxed);
            self.tally.nanos[nth].fetch_add(nanos, Ordering::Relaxed);
            self.tally.rows[nth].fetch_add(rows(&answer) as u64, Ordering::Relaxed);
            answer
        }
    }

    fn one<T>(read: &Result<Option<T>, PortError>) -> usize {
        usize::from(matches!(read, Ok(Some(_))))
    }

    fn page(read: &Result<Vec<Versioned>, PortError>) -> usize {
        read.as_ref().map_or(0, Vec::len)
    }

    type Page = Result<Vec<Versioned>, PortError>;
    impl RecordStore for Counting {
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.timed(0, |_| 0, || self.inner.now())
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            let kind = key.kind();
            if let Some(nth) = RecordKind::ALL.iter().position(|each| *each == kind) {
                self.tally.gets[nth].fetch_add(1, Ordering::Relaxed);
            }
            self.timed(1, one, || self.inner.get(key))
        }

        fn scan(&self, kind: RecordKind) -> Page {
            self.timed(2, page, || self.inner.scan(kind))
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.timed(3, one, || self.inner.event_by_delivery(delivery))
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            let rows = |read: &Result<PendingSummary, PortError>| {
                read.as_ref().map_or(0, |summary| summary.count())
            };
            self.timed(4, rows, || self.inner.pending_event_summary(source))
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Page {
            let inner = &self.inner;
            self.timed(5, page, || {
                inner.pending_events_by_correlation(correlation, after, limit)
            })
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Page {
            self.timed(6, page, || {
                self.inner.open_waits_of_task(task, after, limit)
            })
        }

        fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Page {
            let read = self.timed(7, page, || self.inner.records_with(entry, after, limit));
            let name = format!("{entry:?}");
            let name = name.split(['(', ' ', '{']).next().unwrap_or_default();
            self.tally
                .listed(format!("records_with {name}"), page(&read));
            read
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Page {
            let read = self.timed(8, page, || {
                self.inner.records_due(index, through, after, limit)
            });
            self.tally
                .listed(format!("records_due {index:?}"), page(&read));
            read
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.timed(9, |_| 0, || self.inner.commit(transaction))
        }
    }
}

const POSITIONS: u64 = 1 << 20;

fn figure(line: &str, name: &str) -> Option<u64> {
    let words = line.split_whitespace();
    let found = words.filter_map(|word| word.strip_prefix(name)).next();
    found.and_then(|value| value.parse().ok())
}

fn told(counts: &[(u64, u64, u64); 10], before: &[(u64, u64, u64); 10], tasks: u64) -> String {
    let mut parts = Vec::new();
    let tasks = tasks.max(1) as f64;
    for (nth, name) in counted::CALLS.iter().enumerate() {
        let calls = counts[nth].0 - before[nth].0;
        let nanos = counts[nth].1 - before[nth].1;
        let rows = counts[nth].2 - before[nth].2;
        if calls == 0 {
            continue;
        }
        parts.push(format!(
            "{name}: calls={:.2} rows={:.1} ms={:.3}",
            calls as f64 / tasks,
            rows as f64 / tasks,
            nanos as f64 / 1e6 / tasks
        ));
    }
    parts.join("; ")
}
use std::ffi::OsString;

use tod::serve::run::{GateCounts, Stepper};
use tod::serve::{setup, wire};
use tod_core::ports::record_store::{RecordKind, RecordStore};
use tod_host_os::{OsClock, OsEntropy};

const SUMMARY: &str = "SELECT count(*), min(CASE WHEN pending_since >= 0 THEN pending_since END), \
    min(pending_since) FROM main.record INDEXED BY record_pending_source \
    WHERE pending_source = ?1 AND kind = ?2 \
    HAVING count(*) = count(CASE WHEN typeof(pending_since) = 'integer' THEN 1 END)";

fn kind_of(stepped: &Stepped) -> usize {
    match stepped {
        Stepped::Passed(pass) => match pass.did {
            PassKind::Idle => 0,
            PassKind::Claimed => 1,
            PassKind::Started => 2,
            PassKind::Quiet => 3,
            PassKind::Relayed(_) => 4,
            PassKind::Ended(_) => 5,
        },
        Stepped::Paused(_) | Stepped::Unread => 6,
    }
}

struct TimedIntake {
    inner: Arc<dyn tod_core::ports::intake::Intake>,
    spent: Arc<[std::sync::atomic::AtomicU64; 4]>,
}

impl TimedIntake {
    fn timed<T>(&self, nth: usize, call: impl FnOnce() -> T) -> T {
        let from = Instant::now();
        let answer = call();
        let nanos = u64::try_from(from.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.spent[nth].fetch_add(1, Ordering::Relaxed);
        self.spent[nth + 1].fetch_add(nanos, Ordering::Relaxed);
        answer
    }
}

impl tod_core::ports::intake::Intake for TimedIntake {
    fn read(
        &self,
        source: &tod_core::records::SourceId,
        after: tod_core::records::Position,
        max: usize,
    ) -> Result<tod_core::ports::intake::Batch, tod_core::port_error::PortError> {
        self.timed(0, || self.inner.read(source, after, max))
    }

    fn ack(
        &self,
        source: &tod_core::records::SourceId,
        through: tod_core::records::Position,
    ) -> Result<(), tod_core::port_error::PortError> {
        self.timed(2, || self.inner.ack(source, through))
    }
}

const APPENDERS: u64 = 16;

fn appended(producer: &tod_intake_spool::IntakeSpool, a_second: u64, halt: &AtomicBool) -> u64 {
    let (began, source) = (now_ms(), support::source());
    let arrival = support::arrival("pace-repeat");
    let append = |sender: u64| {
        let mut made = 0_u64;
        for nth in (sender..).step_by(APPENDERS as usize) {
            let due = began + nth * 1_000 / a_second.max(1);
            std::thread::sleep(Duration::from_millis(due.saturating_sub(now_ms())));
            if halt.load(Ordering::SeqCst) {
                break;
            }
            made += u64::from(producer.append(&source, &arrival).is_ok());
        }
        made
    };
    std::thread::scope(|scope| {
        let senders: Vec<_> = (0..APPENDERS)
            .map(|sender| scope.spawn(move || append(sender)))
            .collect();
        let made = senders
            .into_iter()
            .map(|sender| sender.join().expect("an appender ends"));
        made.sum()
    })
}

/// `replay` measures record-store calls for the step loop and `status` with a shared `Tally`.
fn replay(root: &Path, tasks: u64, label: &str, appends: u64) {
    let opened = tod::load::set_up(root, &tod::load::host_clock());
    let opened = opened.unwrap_or_else(|word| panic!("{label}: the stores open: {word:?}"));
    let spool = data(root).join(tod::serve::layout::SPOOL);
    let producer = tod_intake_spool::IntakeSpool::open(&spool).expect("a producer's handle");
    let fixed = wire::Fixed::default();
    let entropy = OsEntropy::system().expect("the random device opens");
    let clock = Arc::new(OsClock::system());
    let mut ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
    let spent: Arc<[std::sync::atomic::AtomicU64; 4]> = Arc::default();
    ports.intake = Arc::new(TimedIntake {
        inner: ports.intake.clone(),
        spent: Arc::clone(&spent),
    });
    let tally = Arc::new(counted::Tally::default());
    let store: Arc<dyn RecordStore> = Arc::new(counted::Counting {
        inner: ports.record_store.clone(),
        tally: Arc::clone(&tally),
    });
    ports.record_store = Arc::clone(&store);
    let status_ports = ports.clone();
    let mut stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
    let figures = |stepper: &Stepper| stepper.figures(&opened.spool, GateCounts::default());
    let first = figures(&stepper).pending;
    let before = tally.read();
    let (from, mut ended, mut kinds) = (Instant::now(), 0_u64, [0_u64; 7]);
    let (mut in_step, mut in_figures) = (Duration::ZERO, Duration::ZERO);
    let (mut in_faults, halt) = (Duration::ZERO, AtomicBool::new(false));
    let (made, took) = std::thread::scope(|scope| {
        let feed = (appends > 0).then(|| scope.spawn(|| appended(&producer, appends, &halt)));
        while ended < tasks && kinds[0] < 64 {
            let _ = setup::intake_root(&*store);
            let began = Instant::now();
            let stepped = stepper.step();
            in_step += began.elapsed();
            let _ = store.now();
            let began = Instant::now();
            let _ = figures(&stepper);
            in_figures += began.elapsed();
            let began = Instant::now();
            let _ = opened.spool.is_dead() || producer.is_dead();
            in_faults += began.elapsed();
            let kind = kind_of(&stepped);
            kinds[kind] += 1;
            ended += u64::from(kind == 5);
            if stepped.idle() {
                let _ = setup::intake_root(&*store);
            }
        }
        let took = from.elapsed();
        halt.store(true, Ordering::SeqCst);
        let made = feed.map_or(0, |feed| feed.join().expect("the appenders end"));
        (made, took)
    });
    let [idle, claimed, started, quiet, relayed, ends, other] = kinds;
    let each = |time: Duration| time.as_secs_f64() * 1e3 / ended.max(1) as f64;
    let spool_ms =
        |nth: usize| spent[nth].load(Ordering::Relaxed) as f64 / 1e6 / ended.max(1) as f64;
    let spool_calls = |nth: usize| spent[nth].load(Ordering::Relaxed) as f64 / ended.max(1) as f64;
    println!(
        "{label}: replay beside {appends} appends a second asked ({made} made, {:.0} a second): \
         ms a task: in_faults={:.2} spool_read={:.2} ({:.2} calls) spool_ack={:.2} ({:.2} calls)",
        made as f64 / took.as_secs_f64(),
        each(in_faults),
        spool_ms(1),
        spool_calls(0),
        spool_ms(3),
        spool_calls(2)
    );
    println!(
        "{label}: replay pending_at_start={first:?} pending_at_end={:?} tasks={ended} \
         a_second={:.1} ms_a_task={:.2} in_step_ms={:.2} in_figures_ms={:.2} passes: idle={idle} \
         claimed={claimed} started={started} quiet={quiet} relayed={relayed} ended={ends} \
         other={other}",
        figures(&stepper).pending,
        ended as f64 / took.as_secs_f64(),
        each(took),
        each(in_step),
        each(in_figures),
    );
    println!(
        "{label}: replay port calls a task: {}",
        told(&tally.read(), &before, ended)
    );
    let words = vec![OsString::from("status"), data(root).into_os_string()];
    let command = tod::cli::parse(words).expect("the status command parses");
    for round in 0..3 {
        let before = tally.read();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let began = Instant::now();
        let exit = tod::operator::run(&command, &status_ports, &mut out, &mut err);
        let took = began.elapsed().as_millis();
        println!(
            "{label}: a status in process, round {round}: exit={} ms={took} lines={} {}",
            exit as u8,
            String::from_utf8_lossy(&out).lines().count(),
            told(&tally.read(), &before, 1)
        );
    }
}
fn engine_steps(root: &Path, label: &str) {
    let file = data(root).join(tod::stores::RECORDS);
    let file = file.join(tod_store_sqlite::FILE_NAME);
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let db = rusqlite::Connection::open_with_flags(file, flags);
    let db = db.expect("the record store opens for a read");
    let source = support::source();
    let name = source.as_str().as_bytes();
    let mut summary = db.prepare(SUMMARY).expect("the summary statement");
    let began = Instant::now();
    let bound = rusqlite::params![name, RecordKind::Event.code()];
    let count: i64 = summary.query_row(bound, |row| row.get(0)).unwrap_or(-1);
    let micros = began.elapsed().as_micros();
    let steps = summary.get_status(rusqlite::StatementStatus::VmStep);
    let mut plan = db.prepare(&format!("EXPLAIN QUERY PLAN {SUMMARY}"));
    let plan = plan.as_mut().map(|plan| {
        let bound = rusqlite::params![name, RecordKind::Event.code()];
        let rows = plan.query_map(bound, |row| row.get::<_, String>(3));
        rows.map(|rows| rows.filter_map(Result::ok).collect::<Vec<_>>())
    });
    println!(
        "{label}: the summary statement on a connection of the test: count={count} \
         vm_steps={steps} micros={micros} plan={plan:?}"
    );
}

struct Tick {
    at: u64,
    took: u64,
    read: Option<Document>,
    rss_kb: Option<u64>,
    root_bytes: Option<u64>,
}

fn bytes_under(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut bytes = 0;
    for entry in entries.flatten() {
        let Ok(kind) = entry.metadata() else {
            continue;
        };
        bytes += if kind.is_dir() {
            bytes_under(&entry.path())
        } else {
            kind.len()
        };
    }
    bytes
}

fn rss_kb_of(pid: u64) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let rss = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    rss.split_whitespace().next()?.parse().ok()
}

struct Word {
    at: u64,
    took: u64,
    lines: Result<Vec<String>, String>,
}

#[derive(Default)]
struct Reads {
    ticks: Vec<Tick>,
    words: Vec<Word>,
}

fn watch(side: &Side, keep: &Path, status_ms: u64, limit: Duration, halt: &AtomicBool) -> Reads {
    let mut health = kept_file(keep, "health.log");
    let mut status = kept_file(keep, "status.log");
    let mut reads = Reads::default();
    let mut next_status = now_ms();
    let marked = side.text("cell");
    let root = marked
        .trim_end()
        .split_once(' ')
        .map(|(_, root)| PathBuf::from(root));
    let mut seen = 0_u64;
    while !halt.load(Ordering::SeqCst) {
        let at = now_ms();
        let read = health_through(side);
        let took = now_ms() - at;
        let line = read.as_ref().map_or_else(Clone::clone, Document::line);
        let _ = writeln!(health, "{at} {took} {line}");
        let read = read.ok();
        let rss_kb = read.as_ref().and_then(|read| rss_kb_of(read.pid));
        let root_bytes = root
            .as_deref()
            .filter(|_| seen.is_multiple_of(60))
            .map(bytes_under);
        seen += 1;
        reads.ticks.push(Tick {
            at,
            took,
            read,
            rss_kb,
            root_bytes,
        });
        if status_ms > 0 && at >= next_status {
            let from = now_ms();
            let said = word_within(side, "status", None, limit).map(|said| said.out);
            let took = now_ms() - from;
            next_status = now_ms() + status_ms;
            let shown = said
                .as_ref()
                .map_or_else(|cause| format!("unread {cause}"), |lines| lines.join(" | "));
            let _ = writeln!(status, "{from} {took} {shown}");
            let (at, lines) = (from, said);
            reads.words.push(Word { at, took, lines });
        }
        std::thread::sleep(Duration::from_millis(1_000 - now_ms() % 1_000));
    }
    reads
}

impl Reads {
    fn tick_at(&self, at: u64) -> Option<&Document> {
        let before = self.ticks.iter().rev().filter(|tick| tick.at <= at);
        before.filter_map(|tick| tick.read.as_ref()).next()
    }

    fn unread(&self) -> Vec<(u64, u64)> {
        let mut found = Vec::new();
        for word in &self.words {
            let Ok(lines) = &word.lines else {
                continue;
            };
            let position = figure(&source_line(lines), "position=");
            let accepted = self.tick_at(word.at).and_then(|read| read.accepted);
            if let (Some(position), Some(accepted)) = (position, accepted) {
                found.push((word.at, accepted.saturating_sub(position % POSITIONS)));
            }
        }
        found
    }
}
#[derive(Default)]
struct Paced {
    taken: u64,
    keys: HashSet<String>,
    refused: Vec<(u64, String)>,
    slowest: u64,
    late: u64,
}

fn paced(side: &Side, a_second: u64, each: u64, seconds: u64, halt: &AtomicBool) -> Paced {
    let (began, senders) = (now_ms(), a_second.div_ceil(SENDER_A_SECOND).max(1));
    let send = |sender: u64| {
        let mut sent = Paced::default();
        for nth in (sender..a_second * seconds).step_by(senders as usize) {
            let due = began + nth * 1_000 / a_second;
            std::thread::sleep(Duration::from_millis(due.saturating_sub(now_ms())));
            let id = format!("pace-{}", nth - nth % each);
            let request = post("/v1/intake", &event(&id));
            loop {
                if halt.load(Ordering::SeqCst) {
                    return sent;
                }
                let from = now_ms();
                match side.call(&request) {
                    Ok((202, _)) => {
                        sent.slowest = sent.slowest.max(now_ms() - from);
                        break;
                    }
                    Ok((code, _)) => sent.refused.push((from, code.to_string())),
                    Err(cause) => sent.refused.push((from, cause)),
                }
                std::thread::sleep(RETRY);
            }
            sent.taken += 1;
            sent.late += u64::from(now_ms() > due + 1_000);
            sent.keys.insert(id);
        }
        sent
    };
    let parts: Vec<Paced> = std::thread::scope(|scope| {
        let senders: Vec<_> = (0..senders)
            .map(|sender| scope.spawn(move || send(sender)))
            .collect();
        let ended = senders
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        ended.collect()
    });
    let mut fed = Paced::default();
    for part in parts {
        fed.taken += part.taken;
        fed.keys.extend(part.keys);
        fed.refused.extend(part.refused);
        fed.slowest = fed.slowest.max(part.slowest);
        fed.late += part.late;
    }
    fed
}

type Ended = (u64, [u64; 7], [u64; 7]);

fn ends(side: &Side) -> Vec<Ended> {
    let mut found = Vec::new();
    for line in side.text("notes").lines() {
        let mut words = line.split(' ');
        let at = words.next().and_then(|at| at.parse::<u64>().ok());
        if words.next() != Some("ended") {
            continue;
        }
        let behind = |name: &'static str| {
            let words = line.split(' ').skip_while(move |word| *word != name);
            let counts: Vec<u64> = words
                .skip(1)
                .take(7)
                .map_while(|word| word.parse().ok())
                .collect();
            <[u64; 7]>::try_from(counts).ok()
        };
        if let (Some(at), Some(kinds), Some(micros)) = (at, behind("passes"), behind("micros")) {
            found.push((at, kinds, micros));
        }
    }
    found
}

fn turns_told(label: &str, low: &Ended, high: &Ended, tasks: f64) {
    let each = |nth: usize| high.1[nth].saturating_sub(low.1[nth]) as f64 / tasks;
    let spent = |nth: usize| high.2[nth].saturating_sub(low.2[nth]) as f64 / 1e3 / tasks;
    println!(
        "{label}: turns of the loop a task, by the pass each made: idle={:.2} claimed={:.2} \
         started={:.2} quiet={:.2} relayed={:.2} ended={:.2} other={:.2}; milliseconds a task in \
         those turns, waits left out: idle={:.2} claimed={:.2} started={:.2} quiet={:.2} \
         relayed={:.2} ended={:.2} other={:.2}",
        each(0),
        each(1),
        each(2),
        each(3),
        each(4),
        each(5),
        each(6),
        spent(0),
        spent(1),
        spent(2),
        spent(3),
        spent(4),
        spent(5),
        spent(6)
    );
}

fn unread_now(side: &Side, limit: Duration) -> Option<u64> {
    let accepted = health_through(side).ok()?.accepted?;
    let said = word_within(side, "status", None, limit).ok()?;
    let position = figure(&source_line(&said.out), "position=")?;
    Some(accepted.saturating_sub(position % POSITIONS))
}

fn level_within(side: &Side, limit: Duration) -> Option<u64> {
    let from = Instant::now();
    while from.elapsed() < limit {
        let read = health_through(side).ok();
        let empty = read.is_some_and(|read| read.pending == Some(0) && read.leases == 0);
        if empty && unread_now(side, CALL) == Some(0) {
            let again = health_through(side).ok();
            if again.is_some_and(|read| read.pending == Some(0)) {
                return Some(from.elapsed().as_millis() as u64);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    None
}
fn minutes_told(label: &str, span: (u64, u64), reads: &Reads, side: &Side) {
    let (began, fed_end) = span;
    if fed_end < began + 120_000 {
        return;
    }
    let unread = reads.unread();
    let ended: Vec<u64> = ends(side).iter().map(|(at, _, _)| *at).collect();
    let (mut first_old, mut lost) = (None, Vec::new());
    let mut before = (0_u64, 0_u64);
    for minute in 0..(fed_end - began).div_ceil(60_000) {
        let (from, to) = (
            began + minute * 60_000,
            (began + (minute + 1) * 60_000).min(fed_end),
        );
        let inside = reads
            .ticks
            .iter()
            .filter(|tick| (from..to).contains(&tick.at));
        let ticks: Vec<&Tick> = inside.collect();
        let docs = || ticks.iter().filter_map(|tick| tick.read.as_ref());
        let accepted = reads
            .tick_at(to)
            .and_then(|read| read.accepted)
            .unwrap_or(0);
        let tasks = ended.iter().filter(|at| (from..to).contains(*at)).count();
        let max_pending = docs().filter_map(|read| read.pending).max().unwrap_or(0);
        let last_pending = docs()
            .filter_map(|read| read.pending)
            .next_back()
            .unwrap_or(0);
        let max_age = docs().filter_map(|read| read.oldest_ms).max().unwrap_or(0);
        let seen = unread.iter().filter(|(at, _)| (from..to).contains(at));
        let max_unread = seen.map(|(_, count)| *count).max().unwrap_or(0);
        let slowest = ticks.iter().map(|tick| tick.took).max().unwrap_or(0);
        let rss = ticks
            .iter()
            .filter_map(|tick| tick.rss_kb)
            .next_back()
            .unwrap_or(0);
        let root = ticks
            .iter()
            .filter_map(|tick| tick.root_bytes)
            .next_back()
            .unwrap_or(0);
        if max_age >= 35_000 && first_old.is_none() {
            first_old = Some(minute + 1);
        }
        if last_pending > before.0 + 64 || max_unread > before.1 + 256 {
            lost.push(minute + 1);
        }
        println!(
            "{label}: minute {}: posts_accepted={} tasks_ended={tasks} max_pending={max_pending} \
             pending_at_end={last_pending} max_oldest_pending_age_ms={max_age} \
             max_unread={max_unread} slowest_health_ms={slowest} rss_kb={rss} root_bytes={root}",
            minute + 1,
            accepted.saturating_sub(minutes_accepted(reads, from)),
        );
        before = (last_pending, max_unread);
    }
    println!(
        "{label}: first minute whose oldest pending age reached 35 s: {first_old:?}; minutes in \
         which the pending count ended more than 64 above the minute before, or the unread count \
         stood more than 256 above it: {lost:?}"
    );
}

fn minutes_accepted(reads: &Reads, at: u64) -> u64 {
    reads
        .tick_at(at)
        .and_then(|read| read.accepted)
        .unwrap_or(0)
}

fn cell_told(label: &str, span: (u64, u64), reads: &Reads, side: &Side) -> bool {
    let (began, fed_end) = span;
    let of = |at: u64| {
        let read = reads.tick_at(at);
        let pending = read.and_then(|read| read.pending);
        let age = read.and_then(|read| read.oldest_ms);
        (pending, age, read.and_then(|read| read.accepted))
    };
    let unread = reads.unread();
    let unread_at = |at: u64| {
        let before = unread.iter().rev().find(|(seen, _)| *seen <= at);
        before.map(|(_, count)| *count)
    };
    let part = |share: u64| began + (fed_end - began) * share / 8;
    for share in [1, 2, 4, 6, 8] {
        let (pending, age, accepted) = of(part(share));
        println!(
            "{label}: {} s into the feed: pending={pending:?} oldest_pending_age_ms={age:?} \
             accepted={accepted:?} unread={:?}",
            (part(share) - began) / 1_000,
            unread_at(part(share))
        );
    }
    let fed = reads
        .ticks
        .iter()
        .filter(|tick| (began..=fed_end).contains(&tick.at));
    let docs: Vec<(u64, &Document)> = fed
        .filter_map(|tick| tick.read.as_ref().map(|read| (tick.at, read)))
        .collect();
    let old = |read: &Document| read.oldest_ms.is_some_and(|age| age >= 35_000);
    let max_pending = docs.iter().filter_map(|(_, read)| read.pending).max();
    let max_age = docs.iter().filter_map(|(_, read)| read.oldest_ms).max();
    let first_old = docs.iter().find(|(_, read)| old(read));
    let first_old = first_old.map(|(at, _)| (at - began) / 1_000);
    let seconds_old = docs.iter().filter(|(_, read)| old(read)).count();
    let mut states: BTreeMap<String, u64> = BTreeMap::new();
    for (_, read) in &docs {
        let state = format!("{}/{}/paused={:?}", read.status, read.state, read.paused);
        *states.entry(state).or_default() += 1;
    }
    let (mut kinds, mut unanswered) = (BTreeMap::<String, u64>::new(), 0_u64);
    for word in &reads.words {
        match &word.lines {
            Ok(lines) => {
                for kind in alert_kinds(lines) {
                    *kinds.entry(kind).or_default() += 1;
                }
            }
            Err(_) => unanswered += 1,
        }
    }
    let mut status_ms: Vec<u64> = reads.words.iter().map(|word| word.took).collect();
    let mut health_ms: Vec<u64> = reads.ticks.iter().map(|tick| tick.took).collect();
    let ended = ends(side);
    let inside: Vec<&Ended> = ended
        .iter()
        .filter(|(at, _, _)| (began..=fed_end).contains(at))
        .collect();
    if let (Some(low), Some(high)) = (inside.first(), inside.last()) {
        turns_told(label, low, high, (inside.len() as f64 - 1.0).max(1.0));
    }
    let inside = inside.len();
    let rising = |mid: Option<u64>, last: Option<u64>, slack: u64| {
        last.unwrap_or(0) > mid.unwrap_or(0) + slack
    };
    let behind = rising(of(part(4)).0, of(fed_end).0, 64)
        || rising(unread_at(part(4)), unread_at(fed_end), 256)
        || seconds_old > 0;
    println!(
        "{label}: max_pending={max_pending:?} max_oldest_pending_age_ms={max_age:?} \
         first_second_at_35s={first_old:?} seconds_at_35s={seconds_old} documents={} \
         states={states:?}",
        docs.len()
    );
    println!(
        "{label}: statuses={} unanswered={unanswered} alert_lines_by_kind={kinds:?} status_ms {} \
         health_ms {}",
        reads.words.len(),
        spread(&mut status_ms),
        spread(&mut health_ms)
    );
    let lives = side.lives();
    if let Some(life) = lives.last() {
        let fed = |at: &u64| (began..=fed_end).contains(at);
        let runs = life.claims.iter().zip(&life.ends);
        let runs = runs.filter(|(_, end)| fed(end));
        let mut run: Vec<u64> = runs.map(|(claim, end)| end - claim).collect();
        let seeks = life.ends.iter().zip(life.claims.iter().skip(1));
        let seeks = seeks.filter(|(end, _)| fed(end));
        let mut seek: Vec<u64> = seeks
            .map(|(end, claim)| claim.saturating_sub(*end))
            .collect();
        println!(
            "{label}: from a claim to its run's end ms {}; from an end to the next claim ms {}",
            spread(&mut run),
            spread(&mut seek)
        );
    }
    let last = reads.words.iter().rev().find(|word| word.at <= fed_end);
    println!(
        "{label}: the last status inside the feed read {:?}",
        last.map(|word| &word.lines)
    );
    println!(
        "{label}: tasks ended inside the feed={inside} ({:.1} a second) verdict={}",
        inside as f64 * 1e3 / (fed_end - began).max(1) as f64,
        if behind { "behind" } else { "level" }
    );
    behind
}
fn paused_inside(side: &Side, label: &str, began: u64, (at_ms, for_ms): (u64, u64)) {
    if for_ms == 0 {
        return;
    }
    let said = |word: &str| {
        let from = now_ms();
        let said = word_through(side, word, None);
        println!(
            "{label}: {word} through the endpoint {} ms into the feed: took {} ms, read {:?}",
            from - began,
            now_ms() - from,
            said.map(|said| (said.exit, said.out))
        );
    };
    std::thread::sleep(Duration::from_millis(
        (began + at_ms).saturating_sub(now_ms()),
    ));
    said("pause");
    std::thread::sleep(Duration::from_millis(for_ms));
    said("resume");
}

#[test]
fn a_feed_by_the_clock_reads_level_or_behind_and_the_service_comes_level_once_it_stops() {
    let a_second = knob("TOD_PACE_RATE", 40).max(1);
    let each = knob("TOD_PACE_EACH", 4).max(1);
    let seconds = knob("TOD_PACE_SECONDS", 6);
    let drain = Duration::from_secs(knob("TOD_PACE_DRAIN_S", 120));
    let status_ms = knob("TOD_PACE_STATUS_MS", 2_000);
    let limit = Duration::from_secs(knob("TOD_PACE_STATUS_LIMIT_S", 5));
    let pause = (
        knob("TOD_PACE_PAUSE_AT_MS", 0),
        knob("TOD_PACE_PAUSE_MS", 0),
    );
    let label = format!("cell rate={a_second} new_one_in={each} seconds={seconds}");
    let (case, side_case) = (Case::new("pace-root"), Case::new("pace-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let keep = std::env::var_os("TOD_PACE_KEEP").map(PathBuf::from);
    let keep = keep.unwrap_or_else(|| side.dir.clone());
    fs::create_dir_all(&keep).expect("the kept directory");
    let process = plain(root, &side);
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let (halt, watched) = (AtomicBool::new(false), AtomicBool::new(false));
    let began = now_ms();
    let (fed, fed_end, level, reads) = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| watch(&side, &keep, status_ms, limit, &watched));
        let pauser = scope.spawn(|| paused_inside(&side, &label, began, pause));
        let fed = paced(&side, a_second, each, seconds, &halt);
        let fed_end = now_ms();
        pauser.join().expect("the pause and its resume end");
        let level = level_within(&side, drain);
        watched.store(true, Ordering::SeqCst);
        let reads = watcher.join().expect("the watcher ends");
        (fed, fed_end, level, reads)
    });
    println!(
        "{label}: posts_taken={} keys={} in_ms={} a_second={:.1} refusals={} slowest_ms={} \
         late_by_1s={}",
        fed.taken,
        fed.keys.len(),
        fed_end - began,
        fed.taken as f64 * 1e3 / (fed_end - began).max(1) as f64,
        fed.refused.len(),
        fed.slowest,
        fed.late
    );
    let behind = cell_told(&label, (began, fed_end), &reads, &side);
    minutes_told(&label, (began, fed_end), &reads, &side);
    println!("{label}: level {level:?} ms behind the feed's end (limit {drain:?})");
    let file = health_of(root);
    ended_by_term(process);
    println!(
        "{label}: the health file ahead of the stop read {file}; the binary on the stopped \
         root: {}",
        binary(root, &["status"])
    );
    let (_, unread, _) = spool_told(root, &label);
    let keys: Vec<String> = fed.keys.iter().cloned().collect();
    let rows = rows(root, &keys);
    println!("{label}: rows {}", rows.line());
    assert_eq!(
        fed.taken,
        a_second * seconds,
        "every post is taken: {:?}",
        fed.refused.first()
    );
    assert_eq!(rows.faults[3], 0, "no key is two events");
    if level.is_some() {
        assert_eq!(unread, 0, "a level service has read its spool");
        assert!(rows.whole(keys.len()), "the root's rows: {}", rows.line());
    }
    println!("{label}: read as behind: {behind}");
    case.finish();
    side_case.finish();
}
fn built_to(side: &Side, posts: &Posts, depth: u64) -> Vec<u64> {
    posts.halt.store(false, Ordering::SeqCst);
    let from = Instant::now();
    std::thread::scope(|scope| {
        let senders: Vec<_> = (0..16)
            .map(|_| scope.spawn(|| range_sender(side, posts)))
            .collect();
        loop {
            let read = health_through(side).ok();
            let pending = read.and_then(|read| read.pending);
            if pending.is_some_and(|pending| pending >= depth) {
                break;
            }
            let inside = from.elapsed() < Duration::from_secs(1_800);
            assert!(inside, "the depth {depth} is not reached: {pending:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
        posts.halt.store(true, Ordering::SeqCst);
        let sent = senders
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        sent.flat_map(|sent| sent.took).collect()
    })
}

fn settled_at(side: &Side, depth: u64, label: &str) -> u64 {
    let (mut last, mut flat) = (0_u64, 0_u32);
    let from = Instant::now();
    let pending = || health_through(side).ok().and_then(|read| read.pending);
    let shallow = depth <= 2_000;
    loop {
        let inside = from.elapsed() < Duration::from_secs(1_800);
        assert!(inside, "{label}: the spool is not read");
        if shallow {
            if unread_now(side, CALL) == Some(0) {
                return pending().unwrap_or(0);
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        std::thread::sleep(Duration::from_secs(1));
        let read = health_through(side).ok();
        let Some(pending) = read.and_then(|read| read.pending) else {
            continue;
        };
        flat = if pending <= last { flat + 1 } else { 0 };
        last = pending;
        if flat >= 3 {
            if unread_now(side, Duration::from_secs(300)) == Some(0) {
                return pending;
            }
            flat = 0;
        }
    }
}

struct Window {
    tasks: u64,
    ms: u64,
    turns: Option<(Ended, Ended)>,
    pending: (Option<u64>, Option<u64>),
}

fn window(side: &Side, tasks: u64) -> Window {
    let pending = || health_through(side).ok().and_then(|read| read.pending);
    let (first, before, from) = (ends(side).len(), pending(), Instant::now());
    let tasks = tasks.min(before.unwrap_or(0) / 2);
    if tasks == 0 {
        let (ms, turns, pending) = (0, None, (before, before));
        return Window {
            tasks,
            ms,
            turns,
            pending,
        };
    }
    let ended = loop {
        let ended = ends(side);
        if ended.len() as u64 > first as u64 + tasks {
            break ended;
        }
        let inside = from.elapsed() < Duration::from_secs(1_800);
        assert!(inside, "the window of {tasks} tasks does not end");
        std::thread::sleep(Duration::from_millis(200));
    };
    let (low, high) = (ended[first], ended[first + tasks as usize]);
    Window {
        tasks,
        ms: high.0 - low.0,
        turns: Some((low, high)),
        pending: (before, pending()),
    }
}

fn window_told(label: &str, seen: &Window) {
    println!(
        "{label}: the service ended {} tasks in {} ms: a_second={:.1} ms_a_task={:.2} \
         pending {:?} to {:?}",
        seen.tasks,
        seen.ms,
        seen.tasks as f64 * 1e3 / seen.ms.max(1) as f64,
        seen.ms as f64 / seen.tasks.max(1) as f64,
        seen.pending.0,
        seen.pending.1,
    );
    if let Some((low, high)) = &seen.turns {
        turns_told(label, low, high, seen.tasks.max(1) as f64);
    }
}

fn status_cost(side: &Side, count: u64, label: &str) {
    let limit = Duration::from_secs(300);
    let (mut took, mut shown) = (Vec::new(), String::new());
    let (first, began) = (ends(side).len(), now_ms());
    for _ in 0..count {
        let from = now_ms();
        let said = word_within(side, "status", None, limit);
        took.push(now_ms() - from);
        shown = said.map_or_else(
            |cause| format!("unread {cause}"),
            |said| {
                let alerts = alert_kinds(&said.out);
                let source = source_line(&said.out);
                format!("exit={} alerts={alerts:?} {source}", said.exit)
            },
        );
    }
    let (ended, lasted) = (ends(side).len() - first, now_ms() - began);
    let mut health = Vec::new();
    for _ in 0..count {
        let from = now_ms();
        let _ = health_through(side);
        health.push(now_ms() - from);
    }
    println!(
        "{label}: a status through the endpoint took ms {took:?}; {ended} tasks ended in the \
         {lasted} ms of these statuses; the last read {shown}; the health document ms {}",
        spread(&mut health)
    );
}
fn copied(root: &Path, to: &Path) {
    let mut copy = Command::new("cp");
    copy.args(["-a", "--reflink=auto"]);
    copy.arg(root.join("var")).arg(to.join("var"));
    let copied = copy.stdin(Stdio::null()).status();
    let copied = copied.is_ok_and(|status| status.success());
    assert!(copied, "the copy of the stopped root");
}

fn drained(side: &Side, limit: Duration, keep: Option<&Path>, label: &str) -> Option<u64> {
    let from = Instant::now();
    let pending = || health_through(side).ok().and_then(|read| read.pending);
    let (first, mut quarters) = (pending().unwrap_or(0), 3);
    let mut log = keep.map(|keep| kept_file(keep, "drain.log"));
    while from.elapsed() < limit {
        let read = health_through(side).ok();
        let left = read.as_ref().and_then(|read| read.pending);
        if let Some(log) = log.as_mut() {
            let line = read.as_ref().map(Document::line);
            let _ = writeln!(log, "{} {}", now_ms(), line.unwrap_or_default());
        }
        let left = left.unwrap_or(u64::MAX);
        while quarters > 0 && left <= first * quarters / 4 {
            println!(
                "{label}: pending={left} of {first} at {} s into the drain",
                from.elapsed().as_secs()
            );
            quarters -= 1;
        }
        let rests = read.is_some_and(|read| read.leases == 0);
        if left == 0 && rests && unread_now(side, CALL) == Some(0) {
            return Some(from.elapsed().as_millis() as u64);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    None
}

#[test]
fn the_pace_at_a_depth_and_the_length_of_a_status_follow_the_pending_count() {
    let depths = std::env::var("TOD_PACE_DEPTHS").unwrap_or_else(|_| "100,600".to_owned());
    let depths = depths
        .split(',')
        .filter_map(|depth| depth.trim().parse().ok());
    let depths: Vec<u64> = depths.collect();
    let (tasks, statuses) = (knob("TOD_PACE_WINDOW", 100), knob("TOD_PACE_STATUSES", 3));
    let replayed = knob("TOD_PACE_REPLAY", 30);
    let drain = Duration::from_secs(knob("TOD_PACE_DRAIN_S", 120));
    let keep = std::env::var_os("TOD_PACE_KEEP").map(PathBuf::from);
    let (case, side_case) = (Case::new("depth-root"), Case::new("depth-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let mut process = plain(root, &side);
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let posts = Posts::new(u64::MAX, 1);
    let mut taken = Vec::new();
    for depth in depths {
        let (label, from) = (format!("depth {depth}"), Instant::now());
        taken.extend(built_to(&side, &posts, depth));
        let built = from.elapsed();
        let pending = settled_at(&side, depth, &label);
        println!(
            "{label}: built in {built:?} and read whole {:?} on, pending={pending} posts={}",
            from.elapsed(),
            taken.len()
        );
        window_told(&label, &window(&side, tasks));
        let wait = knob("TOD_PACE_BOUND_S", 0);
        if wait > 0 {
            std::thread::sleep(Duration::from_secs(wait));
            window_told(&format!("{label}, {wait} s on"), &window(&side, tasks));
        }
        status_cost(&side, statuses, &label);
        if replayed > 0 {
            let lines = side.lines();
            ended_by_term(process);
            let copy = Case::new("depth-copy");
            copied(root, copy.root());
            let rates = std::env::var("TOD_PACE_APPENDS").unwrap_or_else(|_| "0,200".to_owned());
            for appends in rates.split(',').filter_map(|rate| rate.trim().parse().ok()) {
                replay(copy.root(), replayed, &label, appends);
            }
            engine_steps(copy.root(), &label);
            copy.finish();
            process = plain(root, &side);
            until("the next start line", Duration::from_secs(60), || {
                side.lines() > lines
            });
        }
        let fed = knob("TOD_PACE_FED_STATUSES", 0);
        if fed > 0 {
            posts.halt.store(false, Ordering::SeqCst);
            let sent: Vec<u64> = std::thread::scope(|scope| {
                let senders: Vec<_> = (0..16)
                    .map(|_| scope.spawn(|| range_sender(&side, &posts)))
                    .collect();
                std::thread::sleep(Duration::from_secs(2));
                status_cost(&side, fed, &format!("{label}, beside 16 senders"));
                posts.halt.store(true, Ordering::SeqCst);
                let sent = senders
                    .into_iter()
                    .map(|sender| sender.join().expect("a sender ends"));
                sent.flat_map(|sent| sent.took).collect()
            });
            taken.extend(sent);
        }
    }
    let level = drained(&side, drain, keep.as_deref(), "drain");
    println!("drain: level {level:?} ms behind the last depth (limit {drain:?})");
    ended_by_term(process);
    let ids: Vec<String> = taken.iter().map(|nth| format!("range-{nth}")).collect();
    let rows = rows(root, &ids);
    println!("drain: rows {}", rows.line());
    assert_eq!(rows.faults[3], 0, "no key is two events");
    if level.is_some() {
        assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
    }
    case.finish();
    side_case.finish();
}

// Each case builds a root to a depth, binds and keeps the root, then reads from a copy.

/// `bound_of` returns independent row counts for non-NULL `pending_source` and non-NULL `pending_event_task`,
/// in that order. A failed query yields `-1` for its count.
fn bound_of(root: &Path) -> (i64, i64) {
    let file = data(root).join(tod::stores::RECORDS);
    let file = file.join(tod_store_sqlite::FILE_NAME);
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let db = rusqlite::Connection::open_with_flags(file, flags);
    let db = db.expect("the record store opens for a read");
    let count = |sql: &str| {
        db.query_row(sql, [], |row| row.get::<_, i64>(0))
            .unwrap_or(-1)
    };
    (
        count("SELECT count(*) FROM main.record WHERE pending_source IS NOT NULL"),
        count("SELECT count(*) FROM main.record WHERE pending_event_task IS NOT NULL"),
    )
}

fn bind_whole(root: &Path, label: &str) -> (usize, u64) {
    let opened = tod::load::set_up(root, &tod::load::host_clock());
    let opened = opened.unwrap_or_else(|word| panic!("{label}: the stores open: {word:?}"));
    let fixed = wire::Fixed::default();
    let entropy = OsEntropy::system().expect("the random device opens");
    let clock = Arc::new(OsClock::system());
    let ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
    let summary = ports.record_store.pending_event_summary(&support::source());
    let pending = summary.map_or(0, |summary| summary.count()) as u64;
    let limits = tod::serve::run::LIMITS;
    let sources = vec![support::source()];
    let worker = tod_kernel::Worker::new(ports, fixed.runner.clone(), sources, limits);
    let mut worker = worker.expect("a worker");
    let (mut bound, mut calls, mut flat) = (0_usize, 0_u64, 0_u64);
    let walk = pending / limits.page.get() as u64 + 2;
    while flat < walk {
        let took = worker.take_in();
        calls += 1;
        bound += took.bound;
        flat = if took.bound == 0 { flat + 1 } else { 0 };
        assert!(calls < 40 * walk + 64, "{label}: the binding does not end");
    }
    (bound, calls)
}

fn posted_from(side: &Side, from: u64, count: u64) -> Vec<u64> {
    let posts = Posts {
        next: std::sync::atomic::AtomicU64::new(from),
        ..Posts::new(from + count, 1)
    };
    std::thread::scope(|scope| {
        let senders: Vec<_> = (0..16)
            .map(|_| scope.spawn(|| range_sender(side, &posts)))
            .collect();
        let sent = senders
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        sent.flat_map(|sent| sent.took).collect()
    })
}

fn read_whole(side: &Side, label: &str) -> u64 {
    let from = Instant::now();
    loop {
        let inside = from.elapsed() < Duration::from_secs(3_600);
        assert!(inside, "{label}: the spool is not read");
        if unread_now(side, Duration::from_secs(300)) == Some(0) {
            let read = health_through(side).ok();
            return read.and_then(|read| read.pending).unwrap_or(0);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

type Kept = (PathBuf, Vec<u64>);

fn kept_roots(depths: &[u64], keep: &Path) -> Vec<Kept> {
    let (case, side_case) = (Case::new("made-root"), Case::new("made-side"));
    let (root, side) = (case.root(), Side::new(side_case.root(), case.root()));
    let mut process = plain(root, &side);
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let (mut taken, mut made) = (Vec::new(), Vec::new());
    let mut next = 0_u64;
    for &depth in depths {
        let (label, from) = (format!("root {depth}"), Instant::now());
        let have = health_through(&side).ok().and_then(|read| read.pending);
        let more = depth.saturating_sub(have.unwrap_or(0));
        taken.extend(posted_from(&side, next, more));
        next += more;
        let posted = from.elapsed();
        let pending = read_whole(&side, &label);
        let (lines, read) = (side.lines(), from.elapsed());
        ended_by_term(process);
        let to = keep.join(format!("root-{depth}"));
        fs::create_dir(&to).expect("a kept root's directory");
        copied(root, &to);
        let (bound, calls) = bind_whole(&to, &label);
        let (events, tasks) = bound_of(&to);
        println!(
            "{label}: posted {more} in {posted:?}, read whole {read:?} on at pending={pending}, \
             bound {bound} events in {calls} take-ins, kept {:?} on at {} with pending events={events} \
             of which bound={tasks}",
            from.elapsed(),
            to.display()
        );
        assert_eq!(events, tasks, "{label}: each pending event holds a task");
        made.push((to, taken.clone()));
        process = plain(root, &side);
        until("the next start line", Duration::from_secs(60), || {
            side.lines() > lines
        });
    }
    ended_by_term(process);
    case.finish();
    side_case.finish();
    made
}

#[test]
fn a_root_is_built_to_each_depth_bound_and_kept() {
    let depths = std::env::var("TOD_PACE_DEPTHS").unwrap_or_else(|_| "100".to_owned());
    let depths: Vec<u64> = depths
        .split(',')
        .filter_map(|depth| depth.trim().parse().ok())
        .collect();
    let given = std::env::var_os("TOD_PACE_ROOTS").map(PathBuf::from);
    let scratch = Case::new("kept-roots");
    let keep = given.as_deref().unwrap_or(scratch.root());
    let made = kept_roots(&depths, keep);
    assert_eq!(made.len(), depths.len(), "one kept root for each depth");
    scratch.finish();
}

#[test]
fn a_kept_root_replays_and_serves_at_its_depth() {
    let given = std::env::var_os("TOD_PACE_ROOT").map(PathBuf::from);
    let scratch = Case::new("kept-one");
    let (kept, ids) = match given {
        Some(kept) => (kept, None),
        None => {
            let depth = knob("TOD_PACE_DEPTH", 100);
            let (kept, taken) = kept_roots(&[depth], scratch.root()).remove(0);
            let ids: Vec<String> = taken.iter().map(|nth| format!("range-{nth}")).collect();
            (kept, Some(ids))
        }
    };
    let form = std::env::var("TOD_FORM").unwrap_or_else(|_| "tip".to_owned());
    let (events, tasks) = bound_of(&kept);
    let label = format!("kept {events} form {form}");
    println!("{label}: pending events={events} of which bound={tasks}");
    let replayed = knob("TOD_PACE_REPLAY", 30);
    if replayed > 0 {
        let copy = Case::new("kept-replay");
        copied(&kept, copy.root());
        let rates = std::env::var("TOD_PACE_APPENDS").unwrap_or_else(|_| "0".to_owned());
        for appends in rates.split(',').filter_map(|rate| rate.trim().parse().ok()) {
            replay(copy.root(), replayed, &label, appends);
        }
        engine_steps(copy.root(), &label);
        status_alone(copy.root(), 3, &label);
        copy.finish();
    }
    let window_tasks = knob("TOD_PACE_WINDOW", 30);
    if window_tasks > 0 {
        let (copy, side_case) = (Case::new("kept-serve"), Case::new("kept-side"));
        copied(&kept, copy.root());
        let side = Side::new(side_case.root(), copy.root());
        let process = plain(copy.root(), &side);
        until("the start line", Duration::from_secs(60), || {
            side.lines() > 0
        });
        window_told(&label, &window(&side, window_tasks));
        status_cost(&side, knob("TOD_PACE_STATUSES", 3), &label);
        let drain = knob("TOD_PACE_DRAIN_S", 120);
        let level = (drain > 0)
            .then(|| drained(&side, Duration::from_secs(drain), None, &label))
            .flatten();
        println!("{label}: level {level:?} ms into the drain (limit {drain} s)");
        ended_by_term(process);
        let rows = rows(copy.root(), ids.as_deref().unwrap_or(&[]));
        println!("{label}: rows {}", rows.line());
        assert_eq!(rows.faults[3], 0, "no key is two events");
        if let (Some(ids), Some(_)) = (&ids, level) {
            assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
        }
        copy.finish();
        side_case.finish();
    }
    scratch.finish();
}

fn pending_counted(store: &dyn RecordStore) -> (usize, Option<u64>) {
    use tod_core::ports::record_store::{IndexEntry, PageLimit, Record};
    let entry = IndexEntry::PendingSource(support::source());
    let (mut count, mut oldest, mut after) = (0_usize, None::<u64>, None);
    loop {
        let page = store.records_with(&entry, after.as_ref(), PageLimit::MAX);
        let page = page.expect("a page of the pending events");
        let short = page.len() < PageLimit::MAX.get();
        for row in &page {
            if let Record::Event(event) = row.record() {
                let at = event.created_at.as_millis();
                oldest = Some(oldest.map_or(at, |least| least.min(at)));
                count += 1;
            }
        }
        after = page.last().map(|row| row.record().key()).or(after);
        if short {
            return (count, oldest);
        }
    }
}

fn agree(label: &str, stores: &[&dyn RecordStore]) -> usize {
    let counted = pending_counted(stores[0]);
    for (nth, store) in stores.iter().enumerate() {
        let summary = store.pending_event_summary(&support::source());
        let summary = summary.expect("the pending summary");
        let said = (summary.count(), summary.oldest().map(|at| at.as_millis()));
        assert_eq!(said, counted, "{label}: the summary of handle {nth}");
    }
    counted.0
}

#[test]
fn the_pending_summary_equals_a_count_of_the_pending_events_behind_each_commit() {
    use tod_core::ports::record_store::{
        CommitError, Expect, IndexEntry, PageLimit, Record, Transaction, Versioned,
    };
    use tod_core::records::{DeliveryId, DeliveryKey, EventId, TaskId, Timestamp};
    let scratch = Case::new("summary-root");
    let depth = knob("TOD_PACE_DEPTH", 600);
    let (kept, _) = kept_roots(&[depth], scratch.root()).remove(0);
    let opened = tod::load::set_up(&kept, &tod::load::host_clock());
    let opened = opened.unwrap_or_else(|word| panic!("the stores open: {word:?}"));
    let dir = data(&kept).join(tod::stores::RECORDS);
    let second = tod_store_sqlite::SqliteStore::open(&dir, tod::load::host_clock());
    let second = second.expect("a second handle of the record store");
    let first: &dyn RecordStore = &*opened.records;
    let both: [&dyn RecordStore; 2] = [first, &second];
    let entry = IndexEntry::PendingSource(support::source());
    let page = |store: &dyn RecordStore| -> Vec<Versioned> {
        let page = store.records_with(&entry, None, PageLimit::MAX);
        page.expect("a page of the pending events")
    };
    let handled = |store: &dyn RecordStore, row: Versioned| {
        let version = row.version();
        let Record::Event(mut event) = row.into_record() else {
            panic!("a pending row is an event");
        };
        event.status = EventStatus::Handled;
        let put = Transaction::new().put(Record::Event(event), Expect::Version(version));
        store.commit(put)
    };
    let start = agree("at the start", &both);
    assert!(start >= 10, "the root holds pending events: {start}");
    for row in page(first).into_iter().take(5) {
        handled(first, row).expect("a handling commits");
        agree("a handling by the first handle", &both);
    }
    let Some(Record::Event(template)) = page(&second).pop().map(Versioned::into_record) else {
        panic!("a pending event to copy");
    };
    for nth in 0..5_u64 {
        let mut event = template.clone();
        let at = Timestamp::from_millis(now_ms());
        event.id = EventId::mint(at, u128::from(nth) + 1).expect("an event id");
        let key = DeliveryKey::new(&format!("made-{nth}")).expect("a delivery key");
        event.delivery_id = DeliveryId::new(support::source(), key);
        event.task = None;
        event.created_at = Timestamp::from_millis(1_000 + nth);
        let put = Transaction::new().put(Record::Event(event), Expect::Absent);
        second.commit(put).expect("a new pending event commits");
        agree("a new pending event by the second handle", &both);
    }
    assert_eq!(agree("five handled and five new", &both), start);
    let row = page(first).pop().expect("a pending event to bind again");
    let version = row.version();
    let Record::Event(mut event) = row.into_record() else {
        panic!("a pending row is an event");
    };
    event.task = TaskId::mint(Timestamp::from_millis(now_ms()), 7);
    let key = Record::Event(event.clone()).key();
    let put = Transaction::new().put(Record::Event(event.clone()), Expect::Version(version));
    first
        .commit(put)
        .expect("a put that keeps the event pending commits");
    assert_eq!(agree("a put that keeps an event pending", &both), start);
    let stale = Transaction::new().put(Record::Event(event), Expect::Version(version));
    let refused = first.commit(stale);
    assert_eq!(refused, Err(CommitError::Conflict(key)), "a stale put");
    assert_eq!(agree("a refused commit", &both), start);
    let mut left = start;
    while left > 0 {
        let rows = page(first);
        for (nth, row) in rows.into_iter().enumerate() {
            let store = both[nth % 2];
            handled(store, row).expect("a handling commits");
            left -= 1;
            if nth % 7 == 0 || left < 3 {
                assert_eq!(agree("a handling by either handle", &both), left);
            }
        }
    }
    assert_eq!(agree("each event handled", &both), 0);
    drop(second);
    drop(opened);
    scratch.finish();
}

#[test]
fn a_take_in_stops_at_64_deliveries_with_nothing_claimable_and_a_claim_follows_its_chunks() {
    let expected_of_the_take_in = std::env::var("TOD_FORM_TAKEIN").unwrap_or_default();
    let (behind, claimable) = match expected_of_the_take_in.as_str() {
        "one" => ((3, 64), (1, 30)),
        "before" => ((3, 64), (3, 64)),
        _ => ((2, 60), (1, 30)),
    };
    let scratch = Case::new("take-in-root");
    let (kept, _) = kept_roots(&[0], scratch.root()).remove(0);
    let opened = tod::load::set_up(&kept, &tod::load::host_clock());
    let opened = opened.unwrap_or_else(|word| panic!("the stores open: {word:?}"));
    let spool = data(&kept).join(tod::serve::layout::SPOOL);
    let producer = tod_intake_spool::IntakeSpool::open(&spool).expect("a producer's handle");
    let fixed = wire::Fixed::default();
    let entropy = OsEntropy::system().expect("the random device opens");
    let clock = Arc::new(OsClock::system());
    let mut ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
    let spent: Arc<[std::sync::atomic::AtomicU64; 4]> = Arc::default();
    ports.intake = Arc::new(TimedIntake {
        inner: ports.intake.clone(),
        spent: Arc::clone(&spent),
    });
    let store = ports.record_store.clone();
    let mut stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
    let append = |id: &str, count: usize| {
        for _ in 0..count {
            let appended = producer.append(&support::source(), &support::arrival(id));
            appended.expect("the append returns");
        }
    };
    let position = || {
        let root = setup::intake_root(&*store).expect("the intake's root reads");
        root.0.position.get()
    };
    let reads = || spent[0].load(Ordering::Relaxed);
    let mut seek = |label: &str| {
        let (read, stood) = (reads(), position());
        let kind = kind_of(&stepper.step());
        let seen = (reads() - read, position() - stood, kind);
        println!(
            "{label}: spool reads={} deliveries={} pass={}",
            seen.0, seen.1, seen.2
        );
        seen
    };
    let rest = |seek: &mut dyn FnMut(&str) -> (u64, u64, usize)| {
        for _ in 0..64 {
            if seek("toward rest") == (1, 0, 0) {
                return;
            }
        }
        panic!("the loop does not come to rest");
    };
    append("take-in-old", 1);
    assert_eq!(seek("the first key").2, 1, "the first key is claimed");
    rest(&mut seek);
    append("take-in-old", 100);
    let level = seek("100 repeats with nothing claimable");
    assert_eq!(level, (3, 64, 0), "a take-in with nothing claimable");
    rest(&mut seek);
    append("take-in-old", 40);
    append("take-in-new", 1);
    append("take-in-old", 60);
    let found = seek("a new key behind 40 repeats");
    assert_eq!(found, (behind.0, behind.1, 1), "a new key behind repeats");
    rest(&mut seek);
    append("take-in-a", 1);
    append("take-in-b", 1);
    assert_eq!(
        seek("two new keys").2,
        1,
        "the first of two keys is claimed"
    );
    for _ in 0..3 {
        seek("the first of two keys runs");
    }
    append("take-in-old", 100);
    let held = seek("100 repeats with a task claimable");
    assert_eq!(
        held,
        (claimable.0, claimable.1, 1),
        "a take-in with a task claimable"
    );
    rest(&mut seek);
    drop(stepper);
    drop(producer);
    drop(opened);
    scratch.finish();
}

fn restart_subjects(lines: &str) -> Vec<String> {
    let alerts = lines
        .lines()
        .filter(|line| line.starts_with("alert kind=restarts "));
    let subjects = alerts.filter_map(|line| {
        let words = line.split_whitespace();
        words
            .filter_map(|word| word.strip_prefix("subject="))
            .next()
    });
    let mut subjects: Vec<String> = subjects.map(str::to_owned).collect();
    subjects.sort();
    subjects
}

fn status_alone(root: &Path, rounds: u64, label: &str) -> Vec<String> {
    let opened = tod::load::set_up(root, &tod::load::host_clock());
    let opened = opened.unwrap_or_else(|word| panic!("{label}: the stores open: {word:?}"));
    let fixed = wire::Fixed::default();
    let entropy = OsEntropy::system().expect("the random device opens");
    let clock = Arc::new(OsClock::system());
    let ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
    let words = vec![OsString::from("status"), data(root).into_os_string()];
    let command = tod::cli::parse(words).expect("the status command parses");
    let mut subjects = Vec::new();
    for round in 0..rounds {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let began = Instant::now();
        let exit = tod::operator::run(&command, &ports, &mut out, &mut err);
        let took = began.elapsed().as_micros();
        let out = String::from_utf8_lossy(&out).into_owned();
        subjects = restart_subjects(&out);
        println!(
            "{label}: a status alone on the store's own handle, round {round}: exit={} micros={took} \
             lines={} restart alerts={}",
            exit as u8,
            out.lines().count(),
            subjects.len()
        );
    }
    subjects
}

#[test]
fn a_status_names_each_task_at_the_restart_bound_among_the_claimable_tasks() {
    use tod_core::ports::record_store::{DueIndex, PageLimit, Record};
    use tod_core::records::WorkerId;
    let scratch = Case::new("bound-root");
    let depth = knob("TOD_PACE_DEPTH", 600);
    let (kept, _) = kept_roots(&[depth], scratch.root()).remove(0);
    let opened = tod::load::set_up(&kept, &tod::load::host_clock());
    let opened = opened.unwrap_or_else(|word| panic!("the stores open: {word:?}"));
    let fixed = wire::Fixed::default();
    let entropy = OsEntropy::system().expect("the random device opens");
    let clock = Arc::new(OsClock::system());
    let ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
    let store = ports.record_store.clone();
    let now = store.now().expect("the store's time");
    let listed = store.records_due(DueIndex::ClaimableFrom, now, None, PageLimit::MAX);
    let listed = listed.expect("a page of the claimable tasks");
    assert!(
        listed.len() >= 3,
        "the root holds claimable tasks: {}",
        listed.len()
    );
    let picked = [0, listed.len() / 2, listed.len() - 1].map(|nth| match listed[nth].record() {
        Record::Task(task) => task.id,
        other => panic!("a claimable row is a task: {:?}", other.key()),
    });
    let worker = WorkerId::mint(now, 17).expect("a worker id");
    let kernel = tod_kernel::Kernel::new(ports.clone(), worker);
    let mut expiry = now;
    for task in picked {
        let mut grants = 0;
        let refused = loop {
            match kernel.claim(task) {
                Ok(lease) => {
                    grants += 1;
                    expiry = expiry.max(lease.expires_at);
                    assert!(grants <= 8, "the ninth grant of {task} is refused");
                }
                Err(refused) => break refused,
            }
        };
        assert_eq!(refused, tod_kernel::KernelError::RestartBound, "{task}");
    }
    drop(kernel);
    drop(store);
    drop(ports);
    drop(opened);
    let wait = expiry.as_millis().saturating_sub(now.as_millis()) + 1_000;
    std::thread::sleep(Duration::from_millis(wait));
    let mut wanted: Vec<String> = picked.iter().map(ToString::to_string).collect();
    wanted.sort();
    let named = status_alone(&kept, 2, "three tasks at the bound");
    assert_eq!(
        named, wanted,
        "the restart alerts name the tasks at the bound"
    );
    scratch.finish();
}

struct SlowPeer {
    run: Duration,
}

impl tod_core::ports::runner::ScriptedPeer for SlowPeer {
    fn next(
        &mut self,
        reply: Option<&tod_core::run::RunReply>,
    ) -> tod_core::ports::runner::PeerMove {
        use tod_core::ports::runner::PeerMove;
        use tod_core::run::{RunReply, RunRequest};
        use tod_core::verbs::{Step, StepEnd};
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => {
                std::thread::sleep(self.run);
                let handled = context.pending_events.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

fn slow_feed(
    producer: &tod_intake_spool::IntakeSpool,
    (a_second, each, seconds): (u64, u64, u64),
    made: &std::sync::atomic::AtomicU64,
) -> HashSet<String> {
    let (began, source) = (now_ms(), support::source());
    let send = |sender: u64| {
        let mut keys = HashSet::new();
        for nth in (sender..a_second * seconds).step_by(APPENDERS as usize) {
            let due = began + nth * 1_000 / a_second;
            std::thread::sleep(Duration::from_millis(due.saturating_sub(now_ms())));
            let id = format!("slow-{}", nth - nth % each);
            let appended = producer.append(&source, &support::arrival(&id));
            appended.expect("the append returns");
            made.fetch_add(1, Ordering::SeqCst);
            keys.insert(id);
        }
        keys
    };
    std::thread::scope(|scope| {
        let senders: Vec<_> = (0..APPENDERS)
            .map(|sender| scope.spawn(move || send(sender)))
            .collect();
        let keys = senders
            .into_iter()
            .flat_map(|sender| sender.join().expect("an appender ends"));
        keys.collect()
    })
}

#[test]
fn a_peer_that_takes_its_time_bounds_each_take_in_ahead_of_a_claim_and_every_delivery_is_bound() {
    let run_ms = knob("TOD_SLOW_PEER_MS", 300);
    let a_second = knob("TOD_SLOW_RATE", 300).max(1);
    let each = knob("TOD_SLOW_EACH", 30).max(1);
    let seconds = knob("TOD_SLOW_SECONDS", 2);
    let limit = Duration::from_secs(knob("TOD_SLOW_DRAIN_S", 120));
    let form = std::env::var("TOD_FORM_TAKEIN").unwrap_or_default();
    let held = if matches!(form.as_str(), "one" | "claim") {
        30
    } else {
        64
    };
    let label =
        format!("slow peer run_ms={run_ms} rate={a_second} new_one_in={each} seconds={seconds}");
    let scratch = Case::new("slow-peer-root");
    let (kept, _) = kept_roots(&[0], scratch.root()).remove(0);
    let opened = tod::load::set_up(&kept, &tod::load::host_clock());
    let opened = opened.unwrap_or_else(|word| panic!("the stores open: {word:?}"));
    let spool = data(&kept).join(tod::serve::layout::SPOOL);
    let producer = tod_intake_spool::IntakeSpool::open(&spool).expect("a producer's handle");
    let runner = tod_core::ports::runner::InMemoryRunner::dropping_ended_logs();
    let run = Duration::from_millis(run_ms);
    runner.on_submit(Box::new(move |_| Box::new(SlowPeer { run })));
    let fixed = wire::Fixed {
        runner: Arc::new(runner),
        ..wire::Fixed::default()
    };
    let entropy = OsEntropy::system().expect("the random device opens");
    let clock = Arc::new(OsClock::system());
    let ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
    let store = ports.record_store.clone();
    let mut stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
    let position = || {
        let root = setup::intake_root(&*store).expect("the intake's root reads");
        root.0.position.get()
    };
    let pending = |stepper: &Stepper| {
        let figures = stepper.figures(&opened.spool, GateCounts::default());
        figures.pending.unwrap_or(0)
    };
    let first = producer.append(&support::source(), &support::arrival("slow-first"));
    first.expect("the append returns");
    for _ in 0..64 {
        let stood = position();
        if kind_of(&stepper.step()) == 0 && position() == stood {
            break;
        }
    }
    let base = position();
    let made = std::sync::atomic::AtomicU64::new(0);
    let fed_all = AtomicBool::new(false);
    let (mut claims, mut kinds) = (Vec::<(bool, u64, u64)>::new(), [0_u64; 7]);
    let (mut max_unread, mut at_end, mut dry) = (0_u64, None, 0_u8);
    let began = Instant::now();
    let keys = std::thread::scope(|scope| {
        let feed = scope.spawn(|| {
            let keys = slow_feed(&producer, (a_second, each, seconds), &made);
            fed_all.store(true, Ordering::SeqCst);
            keys
        });
        loop {
            let done = fed_all.load(Ordering::SeqCst);
            let (stood, waiting) = (position(), pending(&stepper));
            let unread = made.load(Ordering::SeqCst).saturating_sub(stood - base);
            let kind = kind_of(&stepper.step());
            let took = position() - stood;
            kinds[kind] += 1;
            max_unread = max_unread.max(unread);
            if kind == 1 {
                claims.push((waiting > 0, unread, took));
            }
            if done && at_end.is_none() {
                at_end = Some((Instant::now(), unread, waiting, kinds[5]));
            }
            dry = if kind == 0 && took == 0 { dry + 1 } else { 0 };
            let late = at_end.is_some_and(|(at, ..)| at.elapsed() > limit);
            if (done && dry >= 3) || late {
                break;
            }
            if dry > 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        feed.join().expect("the feed ends")
    });
    let (ended_at, unread_at_end, pending_at_end, ended_in_feed) =
        at_end.expect("the feed's end is seen");
    let ahead_of = |claimable: bool| {
        let took = claims.iter().filter(|(could, _, _)| *could == claimable);
        let mut took: Vec<u64> = took.map(|(_, _, took)| *took).collect();
        spread(&mut took)
    };
    let [idle, claimed, started, quiet, relayed, ends, other] = kinds;
    println!(
        "{label}: passes: idle={idle} claimed={claimed} started={started} quiet={quiet} \
         relayed={relayed} ended={ends} other={other}"
    );
    println!(
        "{label}: deliveries a claiming pass took ahead of its claim: with a task claimable at \
         its start {}; with none {}",
        ahead_of(true),
        ahead_of(false)
    );
    println!(
        "{label}: max_unread={max_unread}; at the feed's end unread={unread_at_end} \
         pending={pending_at_end} tasks_ended={ended_in_feed}; at rest {:?} behind the feed's \
         end (limit {limit:?}); the whole took {:?}",
        ended_at.elapsed(),
        began.elapsed()
    );
    drop(stepper);
    drop(producer);
    drop(opened);
    let (_, unread, _) = spool_told(&kept, &label);
    let mut keys: Vec<String> = keys.into_iter().collect();
    keys.push("slow-first".to_owned());
    let rows = rows(&kept, &keys);
    println!("{label}: rows {}", rows.line());
    assert_eq!(
        made.load(Ordering::SeqCst),
        a_second * seconds,
        "every append is made"
    );
    for (claimable, unread, took) in &claims {
        let bound = if *claimable { held } else { 64 };
        assert!(
            *took <= bound,
            "a claiming pass takes at most {bound} deliveries ahead of its claim: {took}"
        );
        if *claimable && *unread >= 64 {
            assert_eq!(
                *took, held,
                "a claiming pass over 64 unread deliveries or more, with a task claimable"
            );
        }
    }
    assert_eq!(unread, 0, "the spool is read whole at rest");
    assert_eq!(rows.faults[3], 0, "no key is two events");
    assert!(rows.whole(keys.len()), "the root's rows: {}", rows.line());
    scratch.finish();
}

fn calls_between(
    before: &[(u64, u64, u64); 10],
    after: &[(u64, u64, u64); 10],
) -> [(u64, u64); 10] {
    std::array::from_fn(|nth| (after[nth].0 - before[nth].0, after[nth].2 - before[nth].2))
}

fn calls_told(calls: &[(u64, u64); 10]) -> String {
    let named = counted::CALLS.iter().zip(calls);
    let made = named.filter(|(_, (calls, _))| *calls > 0);
    let parts: Vec<String> = made
        .map(|(name, (calls, rows))| format!("{name}: calls={calls} rows={rows}"))
        .collect();
    parts.join("; ")
}

fn times_told(before: &[(u64, u64, u64); 10], after: &[(u64, u64, u64); 10]) -> String {
    let named = counted::CALLS.iter().zip(before.iter().zip(after));
    let made = named.filter(|(_, (before, after))| after.0 > before.0);
    let parts: Vec<String> = made
        .map(|(name, (before, after))| {
            let (calls, micros) = (after.0 - before.0, (after.1 - before.1) / 1_000);
            format!("{name}: calls={calls} micros={micros}")
        })
        .collect();
    parts.join("; ")
}

fn parts_told(before: &counted::Parts, after: &counted::Parts) -> String {
    let kinds = RecordKind::ALL.iter().zip(after.0.iter().zip(before.0));
    let mut parts: Vec<String> = kinds
        .filter(|(_, (after, before))| **after > *before)
        .map(|(kind, (after, before))| format!("get {kind:?}={}", after - before))
        .collect();
    for (index, (calls, rows)) in &after.1 {
        let (calls_before, rows_before) = before.1.get(index).copied().unwrap_or_default();
        if *calls > calls_before {
            let (calls, rows) = (calls - calls_before, rows - rows_before);
            parts.push(format!("{index}: calls={calls} rows={rows}"));
        }
    }
    parts.join("; ")
}

#[test]
fn the_port_calls_of_a_seeking_pass_follow_the_bound_pending_events_of_its_page() {
    let depths = std::env::var("TOD_PASS_DEPTHS").unwrap_or_else(|_| "0,64,400".to_owned());
    let depths = depths
        .split(',')
        .filter_map(|depth| depth.parse::<u64>().ok());
    let seeks = knob("TOD_PASS_SEEKS", 8) as usize;
    for depth in depths {
        let label = format!("seeking pass at {depth} bound pending events");
        let scratch = Case::new("pass-root");
        let (kept, _) = kept_roots(&[0], scratch.root()).remove(0);
        let spool = data(&kept).join(tod::serve::layout::SPOOL);
        let producer = tod_intake_spool::IntakeSpool::open(&spool).expect("a producer's handle");
        for nth in 0..depth {
            let arrival = support::arrival(&format!("pass-{nth}"));
            let appended = producer.append(&support::source(), &arrival);
            appended.expect("the append returns");
        }
        drop(producer);
        let wanted = i64::try_from(depth).expect("a depth");
        for _ in 0..64 {
            if bound_of(&kept) == (wanted, wanted) {
                break;
            }
            bind_whole(&kept, &label);
        }
        assert_eq!(
            bound_of(&kept),
            (wanted, wanted),
            "{label}: the pending rows"
        );
        let opened = tod::load::set_up(&kept, &tod::load::host_clock());
        let opened = opened.unwrap_or_else(|word| panic!("{label}: the stores open: {word:?}"));
        let fixed = wire::Fixed::default();
        let entropy = OsEntropy::system().expect("the random device opens");
        let clock = Arc::new(OsClock::system());
        let mut ports = wire::service_ports(&opened, &fixed, clock, Arc::new(entropy));
        let tally = Arc::new(counted::Tally::default());
        ports.record_store = Arc::new(counted::Counting {
            inner: ports.record_store.clone(),
            tally: Arc::clone(&tally),
        });
        let mut stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let page = usize::try_from(depth.min(64)).expect("a page");
        let (mut seen, mut passes, mut others) = (0_usize, 0_usize, [(0_u64, 0_u64); 10]);
        while seen < seeks && passes < 8 * seeks {
            let before = tally.read();
            let parts_before = tally.parts();
            let from = Instant::now();
            let kind = kind_of(&stepper.step());
            let whole = from.elapsed().as_micros();
            let after = tally.read();
            let made = calls_between(&before, &after);
            let parts = parts_told(&parts_before, &tally.parts());
            passes += 1;
            if kind > 1 {
                for (sum, (calls, rows)) in others.iter_mut().zip(made) {
                    *sum = (sum.0 + calls, sum.1 + rows);
                }
                continue;
            }
            seen += 1;
            println!(
                "{label}: seeking pass {seen} ({}): {}",
                if kind == 1 { "claimed" } else { "idle" },
                calls_told(&made)
            );
            println!("{label}: seeking pass {seen} by kind and index: {parts}");
            println!(
                "{label}: seeking pass {seen} took {whole} micros, of them in the record store: {}",
                times_told(&before, &after)
            );
            let (gets, listed) = (made[1].0, made[7].1);
            if seen == 1 {
                let listed = usize::try_from(listed).expect("a count of rows");
                assert!(
                    listed >= page,
                    "{label}: the first pass lists its page: {listed}"
                );
                let read = usize::try_from(gets).expect("a count of reads");
                assert!(
                    read >= 2 * page,
                    "{label}: two reads for each bound event: {read}"
                );
            }
            if depth == 0 {
                assert_eq!(listed, 0, "{label}: an empty page lists no row");
                assert!(gets <= 4, "{label}: an empty page reads no event: {gets}");
            }
        }
        println!(
            "{label}: the passes between the seeking passes, summed over {} passes: {}",
            passes - seen,
            calls_told(&others)
        );
        drop(stepper);
        drop(opened);
        scratch.finish();
    }
}

const NAMES: [&str; 3] = ["TOD_FRONT_FOR", "TOD_FRONT", "TOD_FRONT_REGION"];

const CELL_DATA: &str = "/srv/root/var/tod/data";

const CELL_SCRIPT: &str = "#!/bin/sh\nset -eu\ncell=$1; root=$2; side=$3; binary=$4; client=$5; at=$6\n\
    shift 6\nmount --rbind /usr \"$cell/usr\"\nmount --rbind /dev \"$cell/dev\"\nmount --rbind /proc \"$cell/proc\"\n\
    mount --bind \"$root\" \"$cell/srv/root\"\nmount --bind \"$side\" \"$cell/srv/side\"\n\
    mount --bind \"$binary\" \"$cell/srv/tod\"\nmount --bind \"$client\" \"$cell/usr/bin/aws\"\n\
    grep -q made-client \"$cell/usr/bin/aws\" || exit 97\n\
    exec chroot \"$cell\" /bin/sh -c 'cd \"$1\" && shift && exec \"$@\"' sh \"$at\" /srv/tod \"$@\"\n";

const MADE_CLIENT: &str = "#!/bin/sh\n# made-client\ndir=/srv/side\nfor arg; do last=$arg; done\nn=$$\n\
    printf '%s\\n' \"$*\" >> \"$dir/front-calls\"\nprintf '%s\\n' \"$HOME\" >> \"$dir/front-homes\"\n\
    if [ -f \"$dir/client-exit\" ]; then read code < \"$dir/client-exit\"; exit \"$code\"; fi\n\
    if [ -f \"$dir/client-gate\" ]; then\n  : > \"$dir/client-at-gate\"\n\
    while [ ! -f \"$dir/client-go\" ]; do /bin/sleep 0.01; done\nfi\n\
    if [ -f \"$dir/client-hangs\" ]; then exec /bin/sleep 120; fi\n\
    if [ -f \"$dir/front-refuses-connection\" ]; then exit 255; fi\n\
    if [ -f \"$dir/front-drops\" ]; then /bin/sleep 2; exit 255; fi\n\
    printf '%s' \"$last\" > \"$dir/front-request-$n.new\"\n\
    /bin/mv \"$dir/front-request-$n.new\" \"$dir/front-request-$n\"\ni=0\n\
    while [ ! -f \"$dir/front-answer-$n\" ] && [ $i -lt 600 ]; do /bin/sleep 0.05; i=$((i+1)); done\n\
    [ -f \"$dir/front-answer-$n\" ] || exit 255\nread code < \"$dir/front-code-$n\"\n\
    /bin/cat \"$dir/front-answer-$n\"\nexit \"$code\"\n";

/// Inside `Cell`'s private mount namespace, the built binary finds the test client at `/usr/bin/aws`.
struct Cell {
    dir: PathBuf,
    script: PathBuf,
    client: PathBuf,
    absent: PathBuf,
}

struct Heard {
    code: Option<i32>,
    ms: u128,
    out: Vec<String>,
    err: Vec<String>,
}

impl Heard {
    fn line(&self) -> String {
        let Self { code, ms, out, err } = self;
        format!("code={code:?} ms={ms} out={out:?} err={err:?}")
    }

    fn ends(&self, code: i32, word: &str, line: &str) -> bool {
        let said = format!("tod {word}: {line}");
        self.code == Some(code) && self.out.is_empty() && self.err == [said]
    }
}

impl Cell {
    fn new(dir: &Path, side: &Side) -> Option<Self> {
        let mut probe = Command::new("unshare");
        probe.args(["--user", "--map-root-user", "--mount", "/bin/true"]);
        let quiet = probe.stdin(Stdio::null()).stdout(Stdio::null());
        if !quiet
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            return None;
        }
        for name in ["usr", "dev", "proc", "var/tmp", "srv/root", "srv/side"] {
            fs::create_dir_all(dir.join(name)).expect("a directory of the cell");
        }
        fs::write(dir.join("srv/tod"), "").expect("the binary's place");
        let links = [
            ("bin", "usr/bin"),
            ("lib", "usr/lib"),
            ("lib64", "usr/lib64"),
            ("sbin", "usr/sbin"),
        ];
        for (link, to) in links {
            std::os::unix::fs::symlink(to, dir.join(link)).expect("a link of the cell");
        }
        let mode = |path: &Path, mode: u32| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .expect("a mode of the cell");
        };
        for (name, bits) in [("var", 0o755), ("srv", 0o755), ("var/tmp", 0o1777)] {
            mode(&dir.join(name), bits);
        }
        mode(dir, 0o755);
        let put = |name: &str, text: &str, bits: u32| {
            let path = side.dir.join(name);
            fs::write(&path, text).expect("a file of the cell");
            mode(&path, bits);
            path
        };
        Some(Self {
            dir: dir.to_path_buf(),
            script: put("cell.sh", CELL_SCRIPT, 0o700),
            client: put("front-client", MADE_CLIENT, 0o700),
            absent: put("front-absent", "made-client\n", 0o600),
        })
    }

    fn command(
        &self,
        (root, side): (&Path, &Side),
        client: &Path,
        at: &str,
        names: &[(&str, String)],
        words: &[&str],
    ) -> Command {
        let mut command = Command::new("unshare");
        command.args(["--user", "--map-root-user", "--mount", "/bin/sh"]);
        command
            .arg(&self.script)
            .arg(&self.dir)
            .arg(root)
            .arg(&side.dir);
        command
            .arg(env!("CARGO_BIN_EXE_tod"))
            .arg(client)
            .arg(at)
            .args(words);
        for name in NAMES {
            command.env_remove(name);
        }
        for (name, value) in names {
            command.env(name, value);
        }
        command.stdin(Stdio::null());
        command
    }

    fn word(
        &self,
        place: (&Path, &Side),
        client: &Path,
        at: &str,
        names: &[(&str, String)],
        words: &[&str],
    ) -> Heard {
        let mut command = self.command(place, client, at, names, words);
        let from = Instant::now();
        let output = command.output().expect("the cell runs");
        let lines = |bytes: &[u8]| {
            let text = String::from_utf8_lossy(bytes).into_owned();
            text.lines().map(str::to_owned).collect::<Vec<_>>()
        };
        let heard = Heard {
            code: output.status.code(),
            ms: from.elapsed().as_millis(),
            out: lines(&output.stdout),
            err: lines(&output.stderr),
        };
        let stands = !matches!(heard.code, Some(32 | 97 | 125..=127) | None);
        assert!(stands, "the cell stands: {}", heard.line());
        heard
    }

    fn left(&self) -> usize {
        fs::read_dir(self.dir.join("var/tmp")).map_or(0, Iterator::count)
    }
}

fn front_names(served: &str) -> Vec<(&'static str, String)> {
    vec![
        (NAMES[0], served.to_owned()),
        (NAMES[1], "https://front.made/stage".to_owned()),
        (NAMES[2], "made-region-1".to_owned()),
    ]
}

fn mark(side: &Side, name: &str, text: Option<&str>) {
    match text {
        Some(text) => side.put(name, text),
        None => _ = fs::remove_file(side.dir.join(name)),
    }
}

fn made_front(side: &Side, halt: &AtomicBool) -> u64 {
    let stands = |name: &str| side.dir.join(name).exists();
    let mut served = 0_u64;
    while !halt.load(Ordering::SeqCst) {
        let entries = fs::read_dir(&side.dir).expect("the side lists");
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(call) = name.strip_prefix("front-request-") else {
                continue;
            };
            if call.ends_with(".new") || stands(&format!("front-seen-{call}")) {
                continue;
            }
            side.put(&format!("front-seen-{call}"), "");
            served += 1;
            let request = fs::read(entry.path()).unwrap_or_default();
            let carries = !stands("front-refuses") && !stands("front-mute");
            let limit = Duration::from_secs(29);
            let carried = carries.then(|| side.call_within(&post("/v1/operator", &request), limit));
            let told = match &carried {
                None => "not carried".to_owned(),
                Some(Ok((code, _))) => format!("carried and answered {code}"),
                Some(Err(cause)) => format!("carried and failed: {cause}"),
            };
            note(
                &mut file(side, "front-log"),
                &format!("front {call} {told}"),
            );
            if stands("front-waits") {
                side.put("front-at-wait", "");
                while !stands("front-release") && !halt.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            if stands("front-mute") || stands("front-silent") {
                continue;
            }
            let (code, body) = match carried {
                Some(Ok((200, _))) if stands("front-garbles") => ("0", b"no answer".to_vec()),
                Some(Ok((200, body))) if !stands("front-loses-answer") => ("0", body),
                _ => ("254", Vec::new()),
            };
            side.put(&format!("front-code-{call}"), code);
            side.put(
                &format!("front-answer-{call}"),
                &String::from_utf8_lossy(&body),
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    served
}

fn long_walk() -> bool {
    std::env::var_os("TOD_FWD_LONG").is_some()
}

fn rests_at(side: &Side, accepted: u64, limit: Duration) -> Option<u64> {
    let from = Instant::now();
    while from.elapsed() < limit {
        let rests = |read: Document| {
            read.accepted == Some(accepted) && read.pending == Some(0) && read.leases == 0
        };
        if health_through(side).is_ok_and(rests) && unread_now(side, CALL) == Some(0) {
            return Some(from.elapsed().as_millis() as u64);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

fn heard_told(heard: &[(String, Heard)]) {
    let mut labels: Vec<&String> = heard.iter().map(|(label, _)| label).collect();
    labels.dedup();
    labels.sort();
    labels.dedup();
    for label in labels {
        let of = heard.iter().filter(|(each, _)| each == label);
        let of: Vec<&Heard> = of.map(|(_, said)| said).collect();
        let codes: std::collections::BTreeSet<Option<i32>> =
            of.iter().map(|said| said.code).collect();
        let mut took: Vec<u64> = of.iter().map(|said| said.ms as u64).collect();
        println!(
            "forward: tod {label}: said={} codes={codes:?} ms {}",
            of.len(),
            spread(&mut took)
        );
    }
}

#[test]
fn the_binarys_word_on_a_held_root_goes_through_the_named_front_beside_a_feed() {
    let (case, held, celled) = (
        Case::new("fwd-root"),
        Case::new("fwd-side"),
        Case::new("fwd-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("forward: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    let (rate, seconds) = (knob("TOD_FWD_RATE", 40), knob("TOD_FWD_SECONDS", 12));
    let process = Lives(Some(plain(root, &side)));
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let names = front_names(CELL_DATA);
    let say = |words: &[&str]| cell.word((root, &side), &cell.client, "/", &names, words);
    let (halt, fed_halt) = (AtomicBool::new(false), AtomicBool::new(false));
    let unknown = "0123456789abcdef0123456789abcdef";
    let (fed, served, heard) = std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        let feed = scope.spawn(|| feed_by_the_clock(&side, rate, seconds, &fed_halt));
        let (mut heard, mut round, began) = (Vec::new(), 0_u64, Instant::now());
        while began.elapsed() + Duration::from_secs(7) < Duration::from_secs(seconds) {
            round += 1;
            let rounds = [
                ("status", vec!["status", CELL_DATA], 0),
                ("pause", vec!["pause", CELL_DATA], 0),
                ("status under the pause", vec!["status", CELL_DATA], 2_000),
                ("resume", vec!["resume", CELL_DATA], 0),
                ("status behind the resume", vec!["status", CELL_DATA], 1_000),
                (
                    "cancel of an id that names no task",
                    vec!["cancel", CELL_DATA, unknown],
                    0,
                ),
            ];
            for (label, words, ahead) in rounds {
                std::thread::sleep(Duration::from_millis(ahead));
                let said = say(&words);
                if round == 1 {
                    println!("forward: round 1: tod {label}: {}", said.line());
                }
                heard.push((label.to_owned(), said));
            }
            if round == 1 {
                let direct = word_through(&side, "status", None);
                let direct = direct.map(|said| (said.exit, said.out, said.err));
                println!("forward: a status through the endpoint beside them: {direct:?}");
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let fed = feed.join().expect("the feed ends");
        let level = rests_at(&side, fed.ids.len() as u64, Duration::from_secs(60));
        println!("forward: {round} rounds; level {level:?} ms behind the feed's end");
        halt.store(true, Ordering::SeqCst);
        (fed, front.join().expect("the front ends"), heard)
    });
    heard_told(&heard);
    let calls = side.text("front-calls");
    println!(
        "forward: posts taken={} refused={} gave_up={}; the front served {served} calls; the client's \
         words: {:?}; left under the cell's scratch: {}",
        fed.ids.len(),
        fed.refused.len(),
        fed.gave_up,
        calls.lines().next(),
        cell.left()
    );
    for (label, said) in &heard {
        let fits = match label.as_str() {
            "pause" | "status under the pause" => {
                said.code == Some(0)
                    && said
                        .out
                        .first()
                        .is_some_and(|line| line.contains("paused=yes"))
            }
            "cancel of an id that names no task" => {
                let line = format!("{unknown}: no task stands at the id");
                said.ends(1, "cancel", &line)
            }
            _ => {
                said.code == Some(0)
                    && said
                        .out
                        .first()
                        .is_some_and(|line| line.contains("paused=no"))
            }
        };
        assert!(fits, "tod {label}: {}", said.line());
    }
    assert_eq!(
        served as usize,
        heard.len(),
        "each word is one call of the front"
    );
    assert_eq!(cell.left(), 0, "a call leaves nothing under its scratch");
    process.end();
    let rows = rows(root, &fed.ids);
    println!("forward: rows {}", rows.line());
    assert!(
        rows.whole(fed.ids.len()),
        "the root's rows: {}",
        rows.line()
    );
    case.finish();
    held.finish();
    celled.finish();
}

struct Halts<'a>(&'a AtomicBool);

impl Drop for Halts<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// During panic unwinding, `Lives` attempts to send SIGTERM to any service it still owns, then waits for the child.
struct Lives(Option<std::process::Child>);

impl Lives {
    fn end(mut self) {
        if let Some(process) = self.0.take() {
            ended_by_term(process);
        }
    }
}

impl Drop for Lives {
    fn drop(&mut self) {
        if let Some(mut process) = self.0.take() {
            let _ = support::signal(process.id(), support::SIGTERM);
            let _ = process.wait();
        }
    }
}

#[test]
fn a_service_that_a_failed_case_left_ends_at_its_next_claim() {
    let (root, side) = ("TOD_LEFT_ROOT", "TOD_LEFT_SIDE");
    let (Some(root), Some(side)) = (std::env::var_os(root), std::env::var_os(side)) else {
        return;
    };
    let (root, side) = (PathBuf::from(root), PathBuf::from(side));
    fs::write(side.join(DIES), "").expect("the mark of a claim that ends the service");
    let spool = data(&root).join(tod::serve::layout::SPOOL);
    let producer = tod_intake_spool::IntakeSpool::open(&spool).expect("a producer's handle");
    let appended = producer.append(&support::source(), &support::arrival("left-service"));
    appended.expect("the append returns");
    println!(
        "left: one arrival appended beside the service of {}",
        root.display()
    );
}

fn sleepers() -> usize {
    let entries = fs::read_dir("/proc").expect("the process table lists");
    let lines = entries
        .flatten()
        .map(|entry| fs::read(entry.path().join("cmdline")));
    let hangs = |line: &Vec<u8>| line.as_slice() == b"/bin/sleep\x00120\x00";
    lines.filter(|line| line.as_ref().is_ok_and(hangs)).count()
}

#[test]
fn the_binarys_word_prints_the_line_of_what_it_met_where_the_front_or_the_client_fails() {
    use tod::forward::{REFUSAL, UNREAD, UNSENT};
    let (case, held, celled) = (
        Case::new("down-root"),
        Case::new("down-side"),
        Case::new("down-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("down: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    let process = Lives(Some(plain(root, &side)));
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let ids: Vec<String> = (0..5).map(|nth| format!("down-{nth}")).collect();
    let level = (
        posted(&side, &ids),
        rests_at(&side, 5, Duration::from_secs(30)),
    );
    println!("down: posts and level {level:?}");
    let names = front_names(CELL_DATA);
    let halt = AtomicBool::new(false);
    let served = std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        let row = |label: &str,
                   marks: &[&str],
                   client: &Path,
                   word: &str,
                   ends: (i32, &str),
                   stands: bool| {
            for name in marks {
                let (name, text) = name.split_once('=').unwrap_or((name, ""));
                mark(&side, name, Some(text));
            }
            let said = cell.word((root, &side), client, "/", &names, &[word, CELL_DATA]);
            for name in marks {
                mark(&side, name.split('=').next().unwrap_or(name), None);
            }
            std::thread::sleep(Duration::from_millis(100));
            let state = health_through(&side).ok().and_then(|read| read.paused);
            println!(
                "down: {label}: tod {word}: {}; the document reads paused={state:?}; left under the \
                 scratch: {}; clients that outlived their word: {}",
                said.line(),
                cell.left(),
                sleepers()
            );
            assert!(said.ends(ends.0, word, ends.1), "{label}: {}", said.line());
            assert_eq!(state, Some(stands), "{label}: what stands");
            if stands {
                let back = cell.word(
                    (root, &side),
                    &cell.client,
                    "/",
                    &names,
                    &["resume", CELL_DATA],
                );
                assert_eq!(back.code, Some(0), "{label}: the resume: {}", back.line());
            }
            said.ms
        };
        let client = cell.client.as_path();
        row(
            "the front refuses the connection",
            &["front-refuses-connection"],
            client,
            "pause",
            (1, UNREAD),
            false,
        );
        row(
            "the front takes no connection for 2 s",
            &["front-drops"],
            client,
            "pause",
            (1, UNREAD),
            false,
        );
        row(
            "the front answers a refusal and carries nothing",
            &["front-refuses"],
            client,
            "pause",
            (1, REFUSAL),
            false,
        );
        let late = "the front carries the command and answers for a host that was late";
        row(
            late,
            &["front-loses-answer"],
            client,
            "pause",
            (1, REFUSAL),
            true,
        );
        row(
            "the front's answer is no answer",
            &["front-garbles"],
            client,
            "pause",
            (1, UNREAD),
            true,
        );
        row(
            "the client ends at 252",
            &["client-exit=252"],
            client,
            "pause",
            (1, UNREAD),
            false,
        );
        row(
            "the client ends at 253",
            &["client-exit=253"],
            client,
            "pause",
            (1, UNREAD),
            false,
        );
        row(
            "the client is a file that does not run",
            &[],
            &cell.absent,
            "pause",
            (3, UNSENT),
            false,
        );
        let (scratch, away) = (cell.dir.join("var/tmp"), cell.dir.join("var/tmp-away"));
        fs::rename(&scratch, &away).expect("the scratch directory moves away");
        row(
            "the scratch directory is absent",
            &[],
            client,
            "pause",
            (3, UNSENT),
            false,
        );
        fs::rename(&away, &scratch).expect("the scratch directory comes back");
        let bits = |bits: u32| fs::set_permissions(&scratch, fs::Permissions::from_mode(bits));
        bits(0o777).expect("the scratch directory opens to others");
        let open = "the scratch directory is open to others with no sticky bit";
        row(open, &[], client, "pause", (3, UNSENT), false);
        bits(0o1777).expect("the scratch directory takes its mode back");
        if long_walk() {
            let mute = "the front takes the request, carries nothing and answers nothing";
            row(mute, &["front-mute"], client, "pause", (1, UNREAD), false);
            let silent = "the front carries the command and answers nothing";
            row(
                silent,
                &["front-silent"],
                client,
                "pause",
                (1, UNREAD),
                true,
            );
            let took = row(
                "the client outlives the deadline",
                &["client-hangs"],
                client,
                "status",
                (1, UNREAD),
                false,
            );
            assert!(
                took < 41_500,
                "the word ends by the deadline and the reap: {took} ms"
            );
        }
        let full = File::options().write(true).open("/dev/full");
        let full = full.expect("the full device opens");
        let words = ["pause", CELL_DATA];
        let mut command = cell.command((root, &side), client, "/", &names, &words);
        let output = command.stdout(full).output().expect("the cell runs");
        std::thread::sleep(Duration::from_millis(100));
        let state = health_through(&side).ok().and_then(|read| read.paused);
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        println!(
            "down: standard output is a full device: tod pause: code={:?} err={said:?}; the document \
             reads paused={state:?}",
            output.status.code()
        );
        let failed = "tod pause: standard output failed\n";
        assert_eq!(
            (output.status.code(), said.as_str(), state),
            (Some(1), failed, Some(true)),
            "a word whose print fails"
        );
        let back = cell.word((root, &side), client, "/", &names, &["resume", CELL_DATA]);
        assert_eq!(back.code, Some(0), "the resume: {}", back.line());
        let abreast: Vec<Heard> = std::thread::scope(|inner| {
            let said = |_| cell.word((root, &side), client, "/", &names, &["status", CELL_DATA]);
            let words: Vec<_> = (0..8)
                .map(|nth: usize| inner.spawn(move || said(nth)))
                .collect();
            let ended = words
                .into_iter()
                .map(|word| word.join().expect("a word ends"));
            ended.collect()
        });
        let mut took: Vec<u64> = abreast.iter().map(|said| said.ms as u64).collect();
        let whole = abreast
            .iter()
            .filter(|said| said.code == Some(0) && said.out.len() >= 2);
        println!(
            "down: eight statuses at once: {} of 8 at status 0 with their lines; ms {}",
            whole.count(),
            spread(&mut took)
        );
        assert!(
            abreast.iter().all(|said| said.code == Some(0)),
            "eight words at once"
        );
        let last = cell.word((root, &side), client, "/", &names, &["status", CELL_DATA]);
        println!(
            "down: a status through the front at the end: {}",
            last.line()
        );
        assert_eq!(last.code, Some(0), "the last status: {}", last.line());
        halt.store(true, Ordering::SeqCst);
        front.join().expect("the front ends")
    });
    println!(
        "down: the front saw {served} requests; the client was started {} times; the front's notes: {:?}",
        side.text("front-calls").lines().count(),
        side.text("front-log").lines().collect::<Vec<_>>()
    );
    process.end();
    let rows = rows(root, &ids);
    println!("down: rows {}", rows.line());
    assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
    assert_eq!(cell.left(), 0, "a call leaves nothing under its scratch");
    case.finish();
    held.finish();
    celled.finish();
}

#[test]
fn the_three_names_send_a_word_only_where_they_name_the_words_own_root() {
    use tod::forward::UNNAMED;
    let (case, held, celled) = (
        Case::new("named-root"),
        Case::new("named-side"),
        Case::new("named-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("named: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    let process = Lives(Some(plain(root, &side)));
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let ids: Vec<String> = (0..5).map(|nth| format!("named-{nth}")).collect();
    let level = (
        posted(&side, &ids),
        rests_at(&side, 5, Duration::from_secs(30)),
    );
    println!("named: posts and level {level:?}");
    let link = "/srv/side/data-link";
    std::os::unix::fs::symlink(CELL_DATA, side.dir.join("data-link"))
        .expect("a link to the data directory");
    let (front, region) = ("https://front.made/stage", "made-region-1");
    let name = |served: &str, front: &str, region: &str| {
        let values = [served, front, region].map(str::to_owned);
        NAMES.into_iter().zip(values).collect::<Vec<_>>()
    };
    let whole = name(CELL_DATA, front, region);
    let with_user = ["https://user", "front.made/stage"].join("@");
    let cells = [
        ("no name set", Vec::new(), "/", CELL_DATA, false),
        (
            "the root's name alone",
            whole[..1].to_vec(),
            "/",
            CELL_DATA,
            false,
        ),
        ("no region", whole[..2].to_vec(), "/", CELL_DATA, false),
        ("no root named", whole[1..].to_vec(), "/", CELL_DATA, false),
        (
            "a front named for another directory",
            name("/srv/side", front, region),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "a front named for the service's root",
            name("/srv/root", front, region),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "the root named with a trailing slash",
            name("/srv/root/var/tod/data/", front, region),
            "/",
            CELL_DATA,
            true,
        ),
        (
            "the root named through a dot",
            name("/srv/root/var/tod/./data", front, region),
            "/",
            CELL_DATA,
            true,
        ),
        (
            "the root named by a relative path",
            name("var/tod/data", front, region),
            "/srv/root",
            CELL_DATA,
            true,
        ),
        (
            "the word's root given by a relative path",
            whole.clone(),
            "/srv/root",
            "var/tod/data",
            true,
        ),
        (
            "the root named through two dots",
            name("/srv/root/var/tod/../tod/data", front, region),
            "/",
            CELL_DATA,
            true,
        ),
        (
            "the root named through a link",
            name(link, front, region),
            "/",
            CELL_DATA,
            true,
        ),
        (
            "the word and the name both through the link",
            name(link, front, region),
            "/",
            link,
            true,
        ),
        (
            "an address that is no https address",
            name(CELL_DATA, "http://front.made/stage", region),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "an address with a user part",
            name(CELL_DATA, &with_user, region),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "an address with a space",
            name(CELL_DATA, "https://front.made/a b", region),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "an empty address",
            name(CELL_DATA, "", region),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "a region that opens with a dash",
            name(CELL_DATA, front, "-made"),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "an empty region",
            name(CELL_DATA, front, ""),
            "/",
            CELL_DATA,
            false,
        ),
        (
            "a region with a space",
            name(CELL_DATA, front, "made region"),
            "/",
            CELL_DATA,
            false,
        ),
    ];
    let halt = AtomicBool::new(false);
    let sent = std::thread::scope(|scope| {
        let served = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        let mut sent = 0_usize;
        for (label, names, at, path, forwarded) in &cells {
            let say = |word: &str| cell.word((root, &side), &cell.client, at, names, &[word, path]);
            let (status, pause) = (say("status"), say("pause"));
            std::thread::sleep(Duration::from_millis(100));
            let state = health_through(&side).ok().and_then(|read| read.paused);
            println!(
                "named: {label}: tod status: {}; tod pause: {}; the document reads paused={state:?}",
                status.line(),
                pause.line()
            );
            if *forwarded {
                sent += 3;
                let fits = status.code == Some(0) && pause.code == Some(0) && state == Some(true);
                assert!(fits, "{label}: the words go through the front");
                assert_eq!(say("resume").code, Some(0), "{label}: the resume");
            } else {
                let fits = status.ends(3, "status", UNNAMED) && pause.ends(3, "pause", UNNAMED);
                assert!(
                    fits && state == Some(false),
                    "{label}: the words send nothing"
                );
            }
        }
        let other = cell.word(
            (root, &side),
            &cell.client,
            "/",
            &whole,
            &["status", "/srv/root"],
        );
        println!(
            "named: tod status on the service's root, the names set for its data: {}",
            other.line()
        );
        let mut plain = Command::new(env!("CARGO_BIN_EXE_tod"));
        plain.arg("status").arg(root).stdin(Stdio::null());
        for name in NAMES {
            plain.env_remove(name);
        }
        let plain = plain.output().expect("the built binary runs");
        println!(
            "named: the same word outside the cell, no name set: code={:?} err={:?}",
            plain.status.code(),
            String::from_utf8_lossy(&plain.stderr).replace(&root.display().to_string(), "<root>")
        );
        halt.store(true, Ordering::SeqCst);
        assert_eq!(
            served.join().expect("the front ends") as usize,
            sent,
            "the front's requests"
        );
        sent
    });
    let started = side.text("front-calls").lines().count();
    println!("named: {sent} words went through the front; the client was started {started} times");
    assert_eq!(started, sent, "the client starts for a named front alone");
    process.end();
    let rows = rows(root, &ids);
    println!("named: rows {}", rows.line());
    assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
    assert_eq!(cell.left(), 0, "a call leaves nothing under its scratch");
    case.finish();
    held.finish();
    celled.finish();
}

#[test]
fn a_service_that_ends_between_the_words_refused_lock_and_its_send_leaves_a_line_that_reads_true() {
    use tod::forward::REFUSAL;
    let (case, held, celled) = (
        Case::new("ends-root"),
        Case::new("ends-side"),
        Case::new("ends-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("ends: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    let names = front_names(CELL_DATA);
    let say = |word: &str| cell.word((root, &side), &cell.client, "/", &names, &[word, CELL_DATA]);
    let ids = |from: u64, to: u64| {
        (from..to)
            .map(|nth| format!("ends-{nth}"))
            .collect::<Vec<_>>()
    };
    let stands = |name: &str| side.dir.join(name).exists();
    let gate = |on: bool| {
        mark(&side, "client-at-gate", None);
        mark(&side, "client-go", None);
        mark(&side, "client-gate", on.then_some(""));
    };
    let up = |nth: usize| {
        let process = Lives(Some(plain(root, &side)));
        until("the start line", Duration::from_secs(60), || {
            side.lines() >= nth
        });
        process
    };
    let reads = |label: &str| {
        let read = health_through(&side).map(|read| read.line());
        println!("ends: {label}: the document {read:?}");
    };
    let paused = |said: &Heard, word: &str| {
        said.code == Some(0) && said.out.first().is_some_and(|line| line.contains(word))
    };
    let halt = AtomicBool::new(false);
    let first = up(1);
    std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        println!(
            "ends: posts {:?} level {:?}",
            posted(&side, &ids(0, 10)),
            rests_at(&side, 10, CALL * 6)
        );

        gate(true);
        let word = scope.spawn(|| say("pause"));
        until("the client stands at its gate", CALL * 6, || {
            stands("client-at-gate")
        });
        first.end();
        mark(&side, "client-go", Some(""));
        let said = word.join().expect("the word ends");
        gate(false);
        println!(
            "ends: A, the service ended ahead of the send and stayed down: tod pause: {}",
            said.line()
        );
        assert!(said.ends(1, "pause", REFUSAL), "A: {}", said.line());
        let (status, again) = (say("status"), say("pause"));
        println!(
            "ends: A, the next words on the root, now free: tod status: {}",
            status.line()
        );
        println!("ends: A, tod pause again: {}", again.line());
        assert!(
            paused(&status, "paused=no") && paused(&again, "paused=yes"),
            "A: the next words"
        );
        let second = up(2);
        let shown = shown_within(&side, CALL * 2, |read| read.paused == Some(true));
        println!("ends: A, the next service read paused {shown:?} ms behind its start line");
        println!(
            "ends: A, posts under the pause {:?}",
            posted(&side, &ids(10, 15))
        );
        let resumed = say("resume");
        println!(
            "ends: A, tod resume through the front: {}; level {:?}",
            resumed.line(),
            rests_at(&side, 15, CALL * 6)
        );
        assert!(paused(&resumed, "paused=no"), "A: the resume");

        gate(true);
        let word = scope.spawn(|| say("pause"));
        until("the client stands at its gate", CALL * 6, || {
            stands("client-at-gate")
        });
        second.end();
        let third = up(3);
        mark(&side, "client-go", Some(""));
        let said = word.join().expect("the word ends");
        gate(false);
        println!(
            "ends: B, a new service stood ahead of the send: tod pause: {}",
            said.line()
        );
        reads("B");
        assert!(paused(&said, "paused=yes"), "B: {}", said.line());
        assert!(paused(&say("resume"), "paused=no"), "B: the resume");
        println!(
            "ends: B, posts {:?} level {:?}",
            posted(&side, &ids(15, 20)),
            rests_at(&side, 20, CALL * 6)
        );

        mark(&side, "front-waits", Some(""));
        mark(&side, "front-loses-answer", Some(""));
        let word = scope.spawn(|| say("pause"));
        until("the front holds the answer", CALL * 6, || {
            stands("front-at-wait")
        });
        third.end();
        mark(&side, "front-release", Some(""));
        let said = word.join().expect("the word ends");
        for name in [
            "front-waits",
            "front-loses-answer",
            "front-at-wait",
            "front-release",
        ] {
            mark(&side, name, None);
        }
        println!(
            "ends: C, the service ended behind the command and ahead of the answer: tod pause: {}",
            said.line()
        );
        assert!(said.ends(1, "pause", REFUSAL), "C: {}", said.line());
        let status = say("status");
        println!(
            "ends: C, the next word on the root, now free: tod status: {}",
            status.line()
        );
        assert!(paused(&status, "paused=yes"), "C: the pause stands");

        let other = File::open(data(root)).expect("the data directory opens");
        other
            .try_lock()
            .expect("the case holds the root as a second command would");
        let said = say("status");
        drop(other);
        println!(
            "ends: D, another command holds the stopped root: tod status: {}",
            said.line()
        );
        assert!(said.ends(1, "status", REFUSAL), "D: {}", said.line());
        let resumed = say("resume");
        println!("ends: D, tod resume on the free root: {}", resumed.line());
        assert!(paused(&resumed, "paused=no"), "D: the resume");
        let fourth = up(4);
        println!(
            "ends: posts {:?} level {:?}",
            posted(&side, &ids(20, 25)),
            rests_at(&side, 25, CALL * 6)
        );
        reads("at the end");
        halt.store(true, Ordering::SeqCst);
        let served = front.join().expect("the front ends");
        println!(
            "ends: the front saw {served} requests: {:?}",
            side.text("front-log").lines().collect::<Vec<_>>()
        );
        fourth.end();
    });
    let keys = ids(0, 25);
    let rows = rows(root, &keys);
    println!(
        "ends: rows {}; left under the cell's scratch: {}",
        rows.line(),
        cell.left()
    );
    assert!(rows.whole(keys.len()), "the root's rows: {}", rows.line());
    assert_eq!(cell.left(), 0, "a call leaves nothing under its scratch");
    case.finish();
    held.finish();
    celled.finish();
}

#[test]
fn a_front_named_for_the_root_of_one_service_that_reaches_another_answers_as_that_root() {
    let (case, held, celled) = (
        Case::new("mix-root"),
        Case::new("mix-side"),
        Case::new("mix-cell"),
    );
    let (other_case, other_held) = (Case::new("mix-other-root"), Case::new("mix-other-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let (other_root, other) = (
        other_case.root(),
        Side::new(other_held.root(), other_case.root()),
    );
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("mix: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    let first = Lives(Some(plain(root, &side)));
    let second = Lives(Some(plain(other_root, &other)));
    until("the start lines", Duration::from_secs(60), || {
        side.lines() > 0 && other.lines() > 0
    });
    let ids = |name: &str| {
        (0..3)
            .map(|nth| format!("mix-{name}-{nth}"))
            .collect::<Vec<_>>()
    };
    let (here, there) = (ids("here"), ids("there"));
    println!(
        "mix: posts {:?} and {:?}",
        posted(&side, &here),
        posted(&other, &there)
    );
    let level = (rests_at(&side, 3, CALL * 6), rests_at(&other, 3, CALL * 6));
    println!("mix: level {level:?}");
    let names = front_names(CELL_DATA);
    let halt = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&other, &halt));
        let _halts = Halts(&halt);
        let say = |word: &str| {
            cell.word(
                (root, &other),
                &cell.client,
                "/",
                &names,
                &[word, CELL_DATA],
            )
        };
        let paused = |side: &Side| health_through(side).ok().and_then(|read| read.paused);
        let (status, pause) = (say("status"), say("pause"));
        std::thread::sleep(Duration::from_millis(100));
        let stands = (paused(&side), paused(&other));
        let direct = word_through(&side, "status", None).map(|said| said.out);
        println!("mix: tod status on the first root: {}", status.line());
        println!("mix: tod pause on the first root: {}", pause.line());
        println!(
            "mix: the documents read paused: the first service {:?}, the other {:?}",
            stands.0, stands.1
        );
        println!("mix: a status of the first service through its own endpoint: {direct:?}");
        assert_eq!(pause.code, Some(0), "the pause: {}", pause.line());
        assert_eq!(
            stands,
            (Some(false), Some(true)),
            "the pause stands at the other service"
        );
        assert_eq!(say("resume").code, Some(0), "the resume");
        halt.store(true, Ordering::SeqCst);
        front.join().expect("the front ends");
    });
    first.end();
    second.end();
    let (rows_here, rows_there) = (rows(root, &here), rows(other_root, &there));
    println!("mix: rows {} and {}", rows_here.line(), rows_there.line());
    assert!(rows_here.whole(3) && rows_there.whole(3), "the roots' rows");
    for case in [case, held, celled, other_case, other_held] {
        case.finish();
    }
}

fn files_under(dir: &Path, base: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, base, found);
        } else if let Ok(below) = path.strip_prefix(base) {
            let name = below.display().to_string();
            let call = name.split('/').next().unwrap_or_default().len();
            found.push(format!("<call>{}", &name[call..]));
        }
    }
}

#[test]
fn a_word_that_a_signal_ends_while_its_client_runs_can_still_send_its_command() {
    let (case, held, celled) = (
        Case::new("cut-root"),
        Case::new("cut-side"),
        Case::new("cut-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("cut: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    let process = Lives(Some(plain(root, &side)));
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let ids: Vec<String> = (0..5).map(|nth| format!("cut-{nth}")).collect();
    let level = (posted(&side, &ids), rests_at(&side, 5, CALL * 6));
    println!("cut: posts and level {level:?}");
    let names = front_names(CELL_DATA);
    let halt = AtomicBool::new(false);
    let paused = || health_through(&side).ok().and_then(|read| read.paused);
    let gate = |on: bool| {
        mark(&side, "client-at-gate", None);
        mark(&side, "client-go", None);
        mark(&side, "client-gate", on.then_some(""));
    };
    std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        let mut ended = 0_usize;
        for (name, signal) in [("SIGTERM", support::SIGTERM), ("SIGINT", 2), ("SIGKILL", 9)] {
            gate(true);
            let words = ["pause", CELL_DATA];
            let mut command = cell.command((root, &side), &cell.client, "/", &names, &words);
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut word = command.spawn().expect("the word starts");
            until("the client stands at its gate", CALL * 6, || {
                side.dir.join("client-at-gate").exists()
            });
            assert!(support::signal(word.id(), signal), "the signal is sent");
            let cut = (0..50).any(|_| {
                std::thread::sleep(Duration::from_millis(10));
                word.try_wait().is_ok_and(|status| status.is_some())
            });
            if !cut {
                mark(&side, "client-go", Some(""));
                let output = word.wait_with_output().expect("the word is reaped");
                println!(
                    "cut: {name} to the word while its client stood at the gate: the word took no notice, \
                     as a child of a parent that ignores the signal, and ended at status {:?} with {:?}",
                    output.status.code(),
                    String::from_utf8_lossy(&output.stdout)
                );
                assert_eq!(output.status.code(), Some(0), "the word runs to its end");
                gate(false);
                let back = cell.word(
                    (root, &side),
                    &cell.client,
                    "/",
                    &names,
                    &["resume", CELL_DATA],
                );
                assert_eq!(back.code, Some(0), "the resume: {}", back.line());
                continue;
            }
            ended += 1;
            let output = word.wait_with_output().expect("the word is reaped");
            let (at_once, left) = (paused(), cell.left());
            std::thread::sleep(Duration::from_millis(500));
            let later = paused();
            mark(&side, "client-go", Some(""));
            let shown = shown_within(&side, CALL * 2, |read| read.paused == Some(true));
            println!(
                "cut: {name} to the word while its client stood at the gate: the word ended by signal \
                 {:?} and printed {} bytes; the document read paused={at_once:?} at once and {later:?} \
                 500 ms on; entries under the scratch: {left}; behind the client's go the document read \
                 paused {shown:?} ms on",
                output.status.signal(),
                output.stdout.len() + output.stderr.len()
            );
            assert_eq!(
                output.status.signal(),
                Some(signal),
                "the word ends by its signal"
            );
            assert_eq!(
                (at_once, later),
                (Some(false), Some(false)),
                "nothing is sent yet"
            );
            assert!(shown.is_some(), "the ended word's client sends the command");
            gate(false);
            let back = cell.word(
                (root, &side),
                &cell.client,
                "/",
                &names,
                &["resume", CELL_DATA],
            );
            assert_eq!(back.code, Some(0), "the resume: {}", back.line());
        }
        let (scratch, mut found) = (cell.dir.join("var/tmp"), Vec::new());
        files_under(&scratch, &scratch, &mut found);
        println!("cut: what the {ended} ended words left under the scratch: {found:?}");
        assert_eq!(
            cell.left(),
            ended,
            "each ended word leaves its call's directory"
        );
        if std::env::var_os("TOD_CUT_TERMINAL").is_some() {
            gate(true);
            let words = ["pause", CELL_DATA];
            let plain_word = cell.command((root, &side), &cell.client, "/", &names, &words);
            let mut line = vec![plain_word.get_program().to_string_lossy().into_owned()];
            line.extend(
                plain_word
                    .get_args()
                    .map(|arg| arg.to_string_lossy().into_owned()),
            );
            let mut command = Command::new("env");
            command.args(["--default-signal=INT", "script", "-qfec"]);
            command.arg(line.join(" ")).arg("/dev/null");
            for name in NAMES {
                command.env_remove(name);
            }
            for (name, value) in &names {
                command.env(name, value);
            }
            command.stdin(Stdio::piped());
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut word = command.spawn().expect("the word starts under a terminal");
            until("the client stands at its gate", CALL * 6, || {
                side.dir.join("client-at-gate").exists()
            });
            let clients = || {
                let entries = fs::read_dir("/proc").expect("the process table lists");
                let lines = entries
                    .flatten()
                    .filter_map(|entry| fs::read(entry.path().join("cmdline")).ok());
                let named = |line: &Vec<u8>| line.windows(12).any(|part| part == b"/usr/bin/aws");
                lines.filter(named).count()
            };
            let sleepers_ahead = clients();
            let mut keys = word.stdin.take().expect("the terminal's keys");
            let typed = keys.write_all(b"\x03").and_then(|()| keys.flush());
            let cut = (0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(10));
                word.try_wait().is_ok_and(|status| status.is_some())
            });
            drop(keys);
            let clients_behind = clients();
            let (at_once, left) = (paused(), cell.left());
            std::thread::sleep(Duration::from_millis(500));
            let later = paused();
            mark(&side, "client-go", Some(""));
            let shown = shown_within(&side, CALL * 2, |read| read.paused == Some(true));
            let output = word.wait_with_output().expect("the word is reaped");
            println!(
                "cut: the interrupt character typed at the word's terminal while its client stood at \
                 the gate: typed={} the word ended inside 1 s={cut} with {} and printed {:?}; the \
                 document read paused={at_once:?} at once and {later:?} 500 ms on; entries under the \
                 scratch: {left} (ahead of this word: {ended}); behind the client's go the document \
                 read paused {shown:?} ms on; processes of the made client ahead of the key: \
                 {sleepers_ahead}, behind it: {}",
                typed.is_ok(),
                output.status,
                String::from_utf8_lossy(&output.stdout),
                clients_behind
            );
            gate(false);
            if shown.is_some() {
                let words = ["resume", CELL_DATA];
                let back = cell.word((root, &side), &cell.client, "/", &names, &words);
                println!("cut: the resume behind it: {}", back.line());
            }
        }
        halt.store(true, Ordering::SeqCst);
        front.join().expect("the front ends");
    });
    process.end();
    let rows = rows(root, &ids);
    println!("cut: rows {}", rows.line());
    assert!(rows.whole(ids.len()), "the root's rows: {}", rows.line());
    case.finish();
    held.finish();
    celled.finish();
}

#[test]
fn a_word_said_while_the_service_starts_ends_at_a_documented_line_until_the_listener_stands() {
    let (case, held, celled) = (
        Case::new("rise-root"),
        Case::new("rise-side"),
        Case::new("rise-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("rise: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    build(root, &side);
    let late = knob("TOD_FWD_LATE_S", 2);
    for name in [KEY, CHAIN, ANCHOR] {
        let plan = format!("/bin/sleep {late}\nexec /bin/cat \"$dir/answer-$name\"\n");
        side.put(&format!("plan-{name}"), &plan);
    }
    let names = front_names(CELL_DATA);
    let halt = AtomicBool::new(false);
    let (lines, began) = (side.lines(), Instant::now());
    let process = Lives(Some(plain(root, &side)));
    std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        std::thread::sleep(Duration::from_millis(knob("TOD_FWD_FIRST_MS", 400)));
        let (mut last, mut up_at) = (String::new(), None);
        loop {
            let at = began.elapsed().as_millis();
            let said = cell.word(
                (root, &side),
                &cell.client,
                "/",
                &names,
                &["status", CELL_DATA],
            );
            let first = said.err.first().or(said.out.last()).cloned();
            let told = format!("code={:?} {:?}", said.code, first.unwrap_or_default());
            let shape: String = told.chars().filter(|each| !each.is_ascii_digit()).collect();
            if shape != last {
                println!("rise: {at} ms behind the spawn: tod status: {told}");
                last = shape;
            }
            if side.lines() > lines && up_at.is_none() {
                up_at = Some(began.elapsed());
                println!("rise: the start line stood {at} ms behind the spawn or earlier");
            }
            let settled = up_at.is_some_and(|up| began.elapsed() > up + Duration::from_secs(1));
            if settled || began.elapsed() > Duration::from_secs(60) {
                assert_eq!(
                    said.code,
                    Some(0),
                    "a status behind the start: {}",
                    said.line()
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        halt.store(true, Ordering::SeqCst);
        front.join().expect("the front ends");
    });
    process.end();
    let rows = rows(root, &[]);
    println!(
        "rise: rows {}; left under the cell's scratch: {}",
        rows.line(),
        cell.left()
    );
    assert_eq!(cell.left(), 0, "a call leaves nothing under its scratch");
    case.finish();
    held.finish();
    celled.finish();
}

#[test]
fn a_task_at_the_restart_bound_is_cancelled_by_the_binarys_word_through_the_front() {
    if !long_walk() {
        return;
    }
    let (case, held, celled) = (
        Case::new("stand-root"),
        Case::new("stand-side"),
        Case::new("stand-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("stand: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    build(root, &side);
    let began = now_ms();
    side.put(DIES, "");
    for grant in 1..=tod_core::verbs::RESTART_BOUND {
        let mut process = start(root, &side);
        if grant == 1 {
            let posted = side.call(&post("/v1/intake", &event("stand-one")));
            println!(
                "stand: the one post read {:?}",
                posted.map(|(code, _)| code)
            );
        }
        let status = process.wait().expect("the child that dies at its claim");
        println!(
            "stand: grant={grant} at_ms={} the service left with {status}",
            now_ms() - began
        );
        assert_eq!(status.code(), Some(DIED), "the child died at a claim");
    }
    fs::remove_file(side.dir.join(DIES)).expect("the mark goes");
    let process = Lives(Some(start(root, &side)));
    let names = front_names(CELL_DATA);
    let say = |words: &[&str]| cell.word((root, &side), &cell.client, "/", &names, words);
    let halt = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        let hex =
            |word: &str| word.len() == 32 && word.bytes().all(|byte| byte.is_ascii_hexdigit());
        let mut id = None;
        for read in 0..knob("TOD_BOUND_READS", 14) {
            let said = say(&["status", CELL_DATA]);
            let alert = said.out.iter().find(|line| line.contains("kind=restarts"));
            let words = alert.map(|line| line.split(['=', ' ']).filter(|word| hex(word)));
            id = words.and_then(|mut words| words.next().map(str::to_owned));
            println!(
                "stand: read {read} at_ms={}: tod status: {}",
                now_ms() - began,
                said.line()
            );
            if id.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
        let id = id.expect("the restart alert names the task");
        let cancelled = say(&["cancel", CELL_DATA, &id]);
        println!("stand: tod cancel by the alert's id: {}", cancelled.line());
        assert_eq!(cancelled.code, Some(0), "the cancel through the front");
        println!(
            "stand: tod cancel again: {}",
            say(&["cancel", CELL_DATA, &id]).line()
        );
        println!(
            "stand: tod status behind the cancel: {}",
            say(&["status", CELL_DATA]).line()
        );
        let posted = side.call(&post("/v1/intake", &event("stand-two")));
        let level = rests_at(&side, 2, CALL * 6);
        println!(
            "stand: a post behind the cancel read {:?}; level {level:?}",
            posted.map(|(code, _)| code)
        );
        println!(
            "stand: tod status at rest: {}",
            say(&["status", CELL_DATA]).line()
        );
        halt.store(true, Ordering::SeqCst);
        front.join().expect("the front ends");
    });
    process.end();
    let rows = rows(root, &["stand-one".to_owned(), "stand-two".to_owned()]);
    println!(
        "stand: rows {}; left under the cell's scratch: {}",
        rows.line(),
        cell.left()
    );
    assert_eq!(
        (rows.events, rows.tasks, rows.done),
        (2, 2, 1),
        "{}",
        rows.line()
    );
    assert_eq!(rows.faults, [0, 1, 0, 0, 0], "{}", rows.line());
    case.finish();
    held.finish();
    celled.finish();
}

const KILL: i32 = 9;

const UNKNOWN_TASK: &str = "0123456789abcdef0123456789abcdef";

fn unit_walks() -> bool {
    std::env::var_os("TOD_UNIT_WALK").is_some()
}

fn free_port() -> u16 {
    let held = TcpListener::bind("127.0.0.1:0").expect("a free port");
    held.local_addr().expect("the port's address").port()
}

/// `calls` counts the `front-calls` entries added during one command invocation, and `expect` is the pause
/// state that the speaker's earlier commands left.
struct Spoken {
    at: u64,
    label: &'static str,
    word: &'static str,
    calls: usize,
    expect: Option<bool>,
    heard: Heard,
}

fn paused_of(heard: &Heard) -> Option<bool> {
    let line = heard.out.first()?;
    let (yes, no) = (line.contains("paused=yes"), line.contains("paused=no"));
    (yes != no).then_some(yes)
}

/// `speak` finishes each round, then polls until `gap_ms` elapses, a `bursts` window is active, or `hush` is
/// set. After `hush`, `speak` attempts `resume` up to 40 times and stops once `gone` is set or an attempt leaves
/// `paused == Some(false)`.
fn speak(
    cell: &Cell,
    place: (&Path, &Side),
    bursts: &[(u64, u64)],
    gap_ms: u64,
    (hush, gone): (&AtomicBool, &AtomicBool),
) -> Vec<Spoken> {
    let (root, side) = place;
    let names = front_names(CELL_DATA);
    let calls = || side.text("front-calls").lines().count();
    let round = [
        ("status", "status"),
        ("pause", "pause"),
        ("status under the pause", "status"),
        ("resume", "resume"),
        ("status behind the resume", "status"),
        ("cancel", "cancel"),
    ];
    let (mut spoken, mut paused) = (Vec::new(), Some(false));
    let mut say = |label: &'static str, word: &'static str, paused: &mut Option<bool>| {
        let plain = [word, CELL_DATA];
        let named = [word, CELL_DATA, UNKNOWN_TASK];
        let words: &[&str] = if word == "cancel" { &named } else { &plain };
        let (at, before) = (now_ms(), calls());
        let heard = cell.word((root, side), &cell.client, "/", &names, words);
        let expect = *paused;
        *paused = match (word, heard.code) {
            ("pause", Some(0)) => Some(true),
            ("resume", Some(0)) => Some(false),
            ("pause" | "resume", Some(3)) => expect,
            ("pause" | "resume", _) => None,
            ("status", Some(0)) => paused_of(&heard).or(expect),
            _ => expect,
        };
        spoken.push(Spoken {
            at,
            label,
            word,
            calls: calls().saturating_sub(before),
            expect,
            heard,
        });
    };
    while !hush.load(Ordering::SeqCst) {
        for (label, word) in round {
            say(label, word, &mut paused);
        }
        let from = now_ms();
        loop {
            let at = now_ms();
            let burst = bursts.iter().any(|(low, high)| (*low..*high).contains(&at));
            if burst || hush.load(Ordering::SeqCst) || at >= from + gap_ms {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    for _ in 0..40 {
        if gone.load(Ordering::SeqCst) {
            break;
        }
        say("resume at the end", "resume", &mut paused);
        if paused == Some(false) {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    spoken
}

/// `kills_at` sends SIGKILL only when the latest noted PID is nonzero and matches the manager's `MainPID`.
fn kills_at(
    unit: &Unit,
    side: &Side,
    began: u64,
    at_s: &[u64],
    halt: &AtomicBool,
) -> Vec<(u64, u32)> {
    let mut sent = Vec::new();
    for at in at_s {
        let due = began + at * 1_000;
        while now_ms() < due && !halt.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if halt.load(Ordering::SeqCst) {
            break;
        }
        let noted = side.lives().last().map_or(0, |life| life.pid);
        let shown = unit.show().get("MainPID").cloned().unwrap_or_default();
        let at_ms = now_ms();
        if noted != 0 && shown == noted.to_string() && support::signal(noted, KILL) {
            sent.push((at_ms, noted));
        } else {
            println!("unit: no kill {at} s in: the notes name {noted}, the manager {shown:?}");
        }
    }
    sent
}

struct Stall {
    kind: String,
    life: usize,
    stop: u64,
    down_ms: u64,
    level_ms: Option<u64>,
}

fn stalls_told(label: &str, ran: &Ran, found: &Mapped, kills: &[(u64, u32)]) -> Vec<Stall> {
    let lives = &ran.lives[ran.first..ran.after];
    let (mut ends, mut nth) = (Vec::new(), 0_usize);
    while nth + 1 < lives.len() {
        let mut next = nth + 1;
        while next + 1 < lives.len() && lives[next].left.is_some() {
            next += 1;
        }
        let a = &lives[nth];
        let kill = kills.iter().find(|(_, pid)| *pid == a.pid);
        let (kind, stop) = match (kill, &a.left) {
            (Some((at, _)), _) => ("kill".to_owned(), *at),
            (None, Some(status)) => (format!("left-{status}"), a.last),
            (None, None) => {
                let stop = ran.watched.stop_of(a, &ran.journal).unwrap_or(a.last);
                ("timer".to_owned(), stop.min(lives[nth + 1].began))
            }
        };
        ends.push((nth, next, kind, stop));
        nth = next;
    }
    let mut stalls = Vec::new();
    for (at, (nth, next, kind, stop)) in ends.iter().enumerate() {
        let (nth, stop, b) = (*nth, *stop, &lives[*next]);
        let refused_starts = next - nth - 1;
        let next_stop = ends.get(at + 1).map_or(u64::MAX, |(_, _, _, stop)| *stop);
        let until = (stop + WINDOW_MS).min(next_stop.saturating_sub(1_500));
        let near = stop.saturating_sub(500)..(b.began + 10_000).min(next_stop.saturating_sub(500));
        let refused = ran.fed.refused.iter().map(|(at, _)| *at);
        let refused: Vec<u64> = refused.filter(|at| near.contains(at)).collect();
        let reopened = refused.last().and_then(|last| {
            let behind = ran.fed.taken.iter().filter(|taken| *taken > last);
            behind.min().copied()
        });
        let shut_ms = refused
            .first()
            .zip(reopened)
            .map(|(shut, open)| open - shut);
        let sent = ran.fed.at.iter().zip(&ran.fed.taken);
        let held =
            sent.filter(|(due, taken)| (stop..until).contains(*due) && **taken > **due + 1_000);
        let held: Vec<u64> = held.map(|(_, taken)| *taken).collect();
        let caught = held.iter().max().copied();
        let reads = ran.watched.health.iter();
        let docs = reads.filter_map(|(at, _, read)| Some((*at, read.as_ref().ok()?)));
        let docs: Vec<(u64, &Document)> =
            docs.filter(|(at, _)| (stop..until).contains(at)).collect();
        let most_pending = docs.iter().filter_map(|(_, read)| read.pending).max();
        let most_age = docs.iter().filter_map(|(_, read)| read.oldest_ms).max();
        let floor = caught.unwrap_or(b.began).max(b.began);
        let few = |read: &Document| read.pending.is_some_and(|pending| pending <= 4);
        let low = docs.iter().find(|(at, read)| *at >= floor && few(read));
        let low = low.map(|(at, _)| at - stop);
        let stood = found
            .stood
            .iter()
            .find(|(life, _, _)| *life == ran.first + nth);
        let stood = stood.map(|(_, arrival, _)| *arrival);
        let around = ran.fed.at.iter().zip(&found.end).enumerate();
        let around = around.filter(|(index, (due, _))| {
            (stop.saturating_sub(1_000)..until).contains(*due) && Some(*index) != stood
        });
        let ended =
            around.filter_map(|(_, (due, end))| end.map(|end| (end.saturating_sub(*due), end)));
        let ended: Vec<(u64, u64)> = ended.collect();
        let longest = ended.iter().map(|(wait, _)| *wait).max().unwrap_or(0);
        let late = ended.iter().filter(|(wait, _)| *wait > 1_000);
        let late: Vec<u64> = late.map(|(_, end)| end.saturating_sub(stop)).collect();
        let late_until = late.iter().max().copied();
        let stood_wait = stood.and_then(|arrival| {
            let end = found.end.get(arrival).copied().flatten()?;
            Some(end.saturating_sub(*ran.fed.at.get(arrival)?))
        });
        let caught_ms = caught.map(|caught| caught.saturating_sub(stop));
        let level_ms = low.map(|low| low.max(late_until.unwrap_or(0)).max(caught_ms.unwrap_or(0)));
        let since = |at: Option<&u64>| at.map(|at| at.saturating_sub(b.began));
        println!(
            "{label}: stall nth={nth} kind={kind} at_s={} down_ms={} refused_starts={refused_starts} \
             intake_shut_ms={shut_ms:?} \
             refused_tries={} held_over_1s={} caught_ms={caught_ms:?} most_pending={most_pending:?} \
             most_oldest_pending_age_ms={most_age:?} pending_4_or_fewer_ms={low:?} waits_over_1s={} \
             longest_wait_ms={longest} late_until_ms={late_until:?} stood={stood:?} \
             stood_wait_ms={stood_wait:?} level_ms={level_ms:?} first_claim_ms={:?} unit [{}]",
            stop.saturating_sub(ran.began) / 1_000,
            b.began.saturating_sub(stop),
            refused.len(),
            held.len(),
            late.len(),
            since(b.claims.first()),
            ran.watched.states(stop, b.began + 500),
        );
        stalls.push(Stall {
            kind: kind.clone(),
            life: nth,
            stop,
            down_ms: b.began.saturating_sub(stop),
            level_ms,
        });
    }
    for kind in ["kill", "timer", "left"] {
        let of = stalls.iter().filter(|stall| stall.kind.starts_with(kind));
        let of: Vec<&Stall> = of.collect();
        let mut down: Vec<u64> = of.iter().map(|stall| stall.down_ms).collect();
        let mut level: Vec<u64> = of.iter().filter_map(|stall| stall.level_ms).collect();
        let unlevel = of.len() - level.len();
        println!(
            "{label}: stalls kind={kind} down_ms {} level_ms {} not_level_inside_60s={unlevel}",
            spread(&mut down),
            spread(&mut level)
        );
    }
    stalls
}

type Span = (u64, Option<u64>, u64, bool);

fn phase_of(spans: &[Span], from: u64, to: u64) -> &'static str {
    let inside = |at: u64| (from..=to).contains(&at);
    let refused = spans.iter().filter(|span| span.3);
    if refused
        .into_iter()
        .any(|(entry, _, stop, _)| *entry <= to + 50 && stop + 50 >= from)
    {
        return "beside a start that ended by itself";
    }
    if spans.iter().any(|(_, _, stop, _)| inside(*stop)) {
        return "across the stop";
    }
    if spans
        .iter()
        .any(|(entry, line, _, _)| inside(*entry) || line.is_some_and(inside))
    {
        return "across the start";
    }
    for (entry, line, stop, _) in spans {
        if (*entry..*stop).contains(&from) {
            let up = line.is_some_and(|line| from >= line);
            return if up { "up" } else { "starting" };
        }
    }
    "down"
}

fn words_told(label: &str, began: u64, spoken: &[Spoken], spans: &[Span]) -> usize {
    use tod::forward::{REFUSAL, UNNAMED, UNREAD, UNSENT};
    let mut tally: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut faults = 0_usize;
    let no_task = format!("tod cancel: {UNKNOWN_TASK}: no task stands at the id");
    for said in spoken {
        let Spoken {
            at,
            label: name,
            word,
            calls,
            expect,
            heard,
        } = said;
        let phase = phase_of(spans, *at, at + heard.ms as u64);
        let line = |text: &str| format!("tod {word}: {text}");
        let first = heard.err.first().cloned().unwrap_or_default();
        let read = paused_of(heard);
        let shape = match heard.code {
            Some(0) => {
                let service = heard.out.iter().any(|line| line.starts_with("service "));
                let paused = read.map_or("no pause read", |paused| {
                    if paused { "paused=yes" } else { "paused=no" }
                });
                format!(
                    "{paused}{}",
                    if service { " and a service line" } else { "" }
                )
            }
            _ => first.clone(),
        };
        let alone = heard.out.is_empty() && heard.err.len() == 1;
        let fault = match (*word, heard.code) {
            ("pause", Some(0)) if read != Some(true) => Some("a pause at 0 without paused=yes"),
            ("resume", Some(0)) if read != Some(false) => Some("a resume at 0 without paused=no"),
            ("status", Some(0)) if read.is_none() => Some("a status at 0 that prints no pause"),
            ("status", Some(0)) if expect.is_some_and(|left| Some(left) != read) => {
                Some("a status at 0 whose pause the words before it did not leave")
            }
            ("pause" | "resume" | "status", Some(0)) => None,
            ("cancel", Some(1)) if alone && first == no_task => None,
            (_, Some(1)) if alone && (first == line(REFUSAL) || first == line(UNREAD)) => None,
            (_, Some(3)) if alone && (first == line(UNSENT) || first == line(UNNAMED)) => None,
            _ => Some("a status or a line that no decision file gives"),
        };
        let fault = fault.or((heard.ms > 40_500).then_some("a word that outlived 40 s"));
        if let Some(what) = fault {
            faults += 1;
            if faults <= 40 {
                println!(
                    "{label}: FAULT {what}: at_ms={} phase={phase} tod {name} calls={calls} \
                     expect={expect:?} {}",
                    at.saturating_sub(began),
                    heard.line()
                );
            }
        }
        let key = format!(
            "{phase} | tod {name} | client_calls={calls} | code={:?} | {shape}",
            heard.code
        );
        tally.entry(key).or_default().push(heard.ms as u64);
    }
    for (key, took) in &mut tally {
        println!(
            "{label}: words {key} | said={} ms {}",
            took.len(),
            spread(took)
        );
    }
    println!("{label}: words said={} faults={faults}", spoken.len());
    faults
}

fn timeline(label: &str, what: &str, at: u64, spoken: &[Spoken], spans: &[Span]) {
    let near = spoken
        .iter()
        .filter(|said| (at.saturating_sub(700)..at + 8_000).contains(&said.at));
    for said in near {
        let heard = &said.heard;
        let phase = phase_of(spans, said.at, said.at + heard.ms as u64);
        let first = heard.err.first().or(heard.out.first());
        let service = heard.out.iter().find(|line| line.starts_with("service "));
        println!(
            "{label}: {what} {:+} ms: tod {} calls={} code={:?} ms={} phase={phase} {:?} {:?}",
            i128::from(said.at) - i128::from(at),
            said.label,
            said.calls,
            heard.code,
            heard.ms,
            first.map_or("", String::as_str),
            service.map_or("", String::as_str),
        );
    }
}

fn unit_walk(label: &'static str, with_words: bool) {
    if !unit_walks() || !manager() {
        return;
    }
    let (rate, seconds) = (knob("TOD_UNIT_RATE", 40), knob("TOD_UNIT_SECONDS", 150));
    let (interval_s, gap_ms) = (
        knob("TOD_UNIT_INTERVAL_S", 60).max(1),
        knob("TOD_UNIT_GAP_MS", 3_000),
    );
    let kills = std::env::var("TOD_UNIT_KILLS").unwrap_or_else(|_| "30,90".to_owned());
    let kills: Vec<u64> = kills
        .split(',')
        .filter_map(|at| at.trim().parse().ok())
        .collect();
    let (case, held, celled) = (
        Case::new("unit-root"),
        Case::new("unit-side"),
        Case::new("unit-cell"),
    );
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let cell = with_words.then(|| Cell::new(celled.root(), &side));
    let Some(cell) = cell.map_or(Some(None), |cell| cell.map(Some)) else {
        println!("{label}: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    build(root, &side);
    let late = knob("TOD_UNIT_LATE_S", 0);
    for name in [KEY, CHAIN, ANCHOR].iter().filter(|_| late > 0) {
        let plan = format!("/bin/sleep {late}\nexec /bin/cat \"$dir/answer-$name\"\n");
        side.put(&format!("plan-{name}"), &plan);
    }
    let first = side.lives().len();
    let arm = Arm {
        label,
        form: "timer",
        a_second: rate,
        seconds,
        interval_s,
        bound_mb: knob("TOD_UNIT_BOUND_MB", 128),
    };
    let settings = arm.settings();
    println!(
        "{label}: a_second={rate} seconds={seconds} interval_s={interval_s} kills_at_s={kills:?} \
         words={with_words} gap_ms={gap_ms} late_s={late} settings={settings:?}"
    );
    let mut unit = Unit::service(label, &settings, root, &side);
    until("the unit's first wait", Duration::from_secs(60), || {
        side.lives().len() > first && side.settled(0)
    });
    unit.planned(interval_s);
    let began = now_ms();
    let at_ms = |at_s: u64| began + at_s * 1_000;
    let mut bursts: Vec<(u64, u64)> = kills
        .iter()
        .map(|at| (at_ms(*at) - 1_000, at_ms(*at) + 8_000))
        .collect();
    let plans = (1..=seconds / interval_s).map(|nth| at_ms(nth * interval_s));
    bursts.extend(plans.map(|at| (at - 1_500, at + 2_500)));
    let flags = [(); 4].map(|()| AtomicBool::new(false));
    let [halt, hush, gone, lined] = &flags;
    let mut watched = Watched::default();
    let mut files: Vec<(u64, String)> = Vec::new();
    let sample = |watched: &mut Watched, files: &mut Vec<(u64, String)>| {
        let (at, file) = (now_ms(), health_of(root));
        if files.last().is_none_or(|(_, last)| *last != file) {
            files.push((at, file));
        }
        let due = |(last, _, _): &(u64, u64, Result<Document, String>)| at >= last + 250;
        if watched.health.last().is_none_or(due) {
            let read = health_through(&side);
            watched.health.push((at, now_ms() - at, read));
        }
    };
    let (fed, spoken, sent, lines_at) = std::thread::scope(|scope| {
        let _halts = flags.each_ref().map(Halts);
        let front = cell
            .as_ref()
            .map(|_| scope.spawn(|| made_front(&side, gone)));
        let speaker = cell
            .as_ref()
            .map(|cell| scope.spawn(|| speak(cell, (root, &side), &bursts, gap_ms, (hush, gone))));
        let killer = scope.spawn(|| kills_at(&unit, &side, began, &kills, halt));
        let liner = scope.spawn(|| {
            let (mut seen, mut at) = (side.lines(), Vec::new());
            while !lined.load(Ordering::SeqCst) {
                let lines = side.lines();
                at.extend((seen..lines).map(|_| now_ms()));
                seen = seen.max(lines);
                std::thread::sleep(Duration::from_millis(5));
            }
            at
        });
        let feeder = scope.spawn(|| feed_by_the_clock(&side, rate, seconds, halt));
        while !feeder.is_finished() {
            if watched.look(&unit).starts_with("failed") {
                halt.store(true, Ordering::SeqCst);
            }
            sample(&mut watched, &mut files);
            std::thread::sleep(POLL);
        }
        let fed = feeder.join().expect("the feeder ends");
        halt.store(true, Ordering::SeqCst);
        hush.store(true, Ordering::SeqCst);
        let spoken = speaker.map(|speaker| speaker.join().expect("the speaker ends"));
        gone.store(true, Ordering::SeqCst);
        let served = front.map(|front| front.join().expect("the front ends"));
        lined.store(true, Ordering::SeqCst);
        let sent = killer.join().expect("the killer ends");
        let lines_at = liner.join().expect("the liner ends");
        println!("{label}: the front served {served:?} calls; kills sent {sent:?}");
        (fed, spoken.unwrap_or_default(), sent, lines_at)
    });
    unit.unplanned();
    let (settling, mut judged, mut level) = (Instant::now(), Instant::now(), false);
    while !level && settling.elapsed() < Duration::from_millis(LEASE_MS * 3) {
        let state = watched.look(&unit);
        sample(&mut watched, &mut files);
        if judged.elapsed() > Duration::from_secs(1) {
            level = side.settled(fed.ids.len()) || !state.starts_with("activ");
            judged = Instant::now();
        }
        std::thread::sleep(POLL);
    }
    let state = watched.look(&unit);
    let (health, lines, stopped) = (health_of(root), side.lines(), unit.stop());
    let (journal, lives) = (unit.journal(), side.lives());
    println!(
        "{label}: fed={} gave_up={} refused_tries={} slowest_post_ms={} settle_ms={} level={level} \
         unit={state} health={health} lives={} lines={lines} stop_ms={stopped}",
        fed.ids.len(),
        fed.gave_up,
        fed.refused.len(),
        fed.slowest,
        settling.elapsed().as_millis(),
        lives.len(),
    );
    drop(unit);
    let mut ran = Ran {
        after: lives.len(),
        lives,
        first,
        fed,
        began,
        watched,
        journal,
    };
    let walked = Walked {
        sent,
        spoken,
        lines_at,
        files,
        err: side.text("err"),
        state,
        left: cell.as_ref().map(Cell::left),
    };
    let rows = finish(root, &side, &ran.fed.ids, label);
    ran.lives = side.lives();
    unit_told(&arm, &ran, &rows, &walked);
    case.finish();
    held.finish();
    celled.finish();
}

struct Walked {
    sent: Vec<(u64, u32)>,
    spoken: Vec<Spoken>,
    lines_at: Vec<u64>,
    files: Vec<(u64, String)>,
    err: String,
    state: String,
    left: Option<usize>,
}

fn unit_kept(arm: &Arm, ran: &Ran, walked: &Walked, spans: &[Span]) {
    let Some(dir) = std::env::var_os("TOD_UNIT_KEEP") else {
        return;
    };
    let mut text = format!("began {}\n", ran.began);
    for (at, pid) in &walked.sent {
        text.push_str(&format!("kill {at} {pid}\n"));
    }
    for (entry, line, stop, alone) in spans {
        text.push_str(&format!("life {entry} {line:?} {stop} {alone}\n"));
    }
    for said in &walked.spoken {
        let heard = &said.heard;
        let phase = phase_of(spans, said.at, said.at + heard.ms as u64);
        text.push_str(&format!(
            "word {} {phase} | calls={} expect={:?} tod {} | {}\n",
            said.at,
            said.calls,
            said.expect,
            said.label,
            heard.line()
        ));
    }
    for (at, took, read) in &ran.watched.health {
        let read = read
            .as_ref()
            .map_or_else(|cause| format!("failed {cause}"), Document::line);
        text.push_str(&format!("health {at} {took} {read}\n"));
    }
    for (at, read) in &walked.files {
        text.push_str(&format!("file {at} {read}\n"));
    }
    for (due, taken) in ran.fed.at.iter().zip(&ran.fed.taken) {
        text.push_str(&format!("post {due} {taken}\n"));
    }
    for (at, cause) in &ran.fed.refused {
        text.push_str(&format!("refused {at} {cause}\n"));
    }
    for (at, said) in &ran.journal {
        text.push_str(&format!("journal {at} {said}\n"));
    }
    let named = Path::new(&dir).join(format!("{}.kept", arm.label));
    fs::write(named, text).expect("the kept readings");
}

fn unit_told(arm: &Arm, ran: &Ran, rows: &Rows, walked: &Walked) {
    let label = arm.label;
    let found = mapped(&ran.lives, ran.fed.at.len(), &rows.again);
    lives_told(arm, ran, &found, (u64::MAX / 2, u64::MAX / 2));
    let stalls = stalls_told(label, ran, &found, &walked.sent);
    watch_told(arm, ran);
    let lives = &ran.lives[ran.first..ran.after];
    let span = |(nth, life): (usize, &Life)| {
        let next = lives.get(nth + 1).map_or(u64::MAX, |next| next.began);
        let lines = walked.lines_at.iter();
        let line = lines.copied().find(|at| (life.began..next).contains(at));
        let line = line.or((nth == 0).then_some(life.began));
        let stall = stalls.iter().find(|stall| stall.life == nth);
        let alone = life.left.is_some();
        let ended = if alone { life.last } else { u64::MAX };
        (
            life.began,
            line,
            stall.map_or(ended, |stall| stall.stop),
            alone,
        )
    };
    let spans: Vec<Span> = lives.iter().enumerate().map(span).collect();
    let faults = words_told(label, ran.began, &walked.spoken, &spans);
    let reads = ran.watched.health.iter();
    let docs = reads.filter_map(|(at, _, read)| Some((*at, read.as_ref().ok()?.pending?)));
    let docs: Vec<(u64, u64)> = docs.collect();
    let mut gaps = Vec::new();
    for said in walked.spoken.iter().filter(|said| said.calls == 1) {
        let (heard, from) = (&said.heard, said.at.saturating_sub(500));
        let to = said.at + heard.ms as u64 + 500;
        let near = docs.iter().filter(|(at, _)| (from..=to).contains(at));
        let near: Vec<u64> = near.map(|(_, pending)| *pending).collect();
        let pending = figure(&source_line(&heard.out), "pending=");
        let (low, high) = (near.iter().min(), near.iter().max());
        if let ("status", Some(0), Some(pending), Some(low), Some(high)) =
            (said.word, heard.code, pending, low, high)
        {
            gaps.push(low.saturating_sub(pending) + pending.saturating_sub(*high));
        }
    }
    println!(
        "{label}: the pending count of each forwarded status at 0 against the documents read inside \
         500 ms of it, as its distance from their range: {}",
        spread(&mut gaps)
    );
    unit_kept(arm, ran, walked, &spans);
    let mut errs: BTreeMap<&str, usize> = BTreeMap::new();
    for line in walked.err.lines() {
        *errs.entry(line).or_default() += 1;
    }
    println!("{label}: the unit's standard error, by line: {errs:?}");
    let files = walked.files.iter().take(80);
    let files: Vec<String> = files
        .map(|(at, read)| format!("{read}@{:+}", i128::from(*at) - i128::from(ran.began)))
        .collect();
    println!(
        "{label}: the health file, each change of its reading ({} changes): {files:?}",
        walked.files.len()
    );
    let shown = knob("TOD_UNIT_TIMELINES", 1) as usize;
    for (nth, (at, _)) in walked.sent.iter().enumerate().take(shown) {
        timeline(label, &format!("kill {nth}"), *at, &walked.spoken, &spans);
    }
    let timers = stalls.iter().filter(|stall| stall.kind == "timer");
    for (nth, stall) in timers.enumerate().take(shown) {
        let what = format!("timer restart {nth}");
        timeline(label, &what, stall.stop, &walked.spoken, &spans);
    }
    let alone: Vec<&Life> = lives.iter().filter(|life| life.left.is_some()).collect();
    let beside = |life: &&&Life| {
        walked.spoken.iter().any(|said| {
            let to = said.at + said.heard.ms as u64;
            said.calls == 0 && said.at <= life.last + 50 && to + 50 >= life.began
        })
    };
    let met = alone.iter().filter(beside).count();
    let meant = stalls
        .iter()
        .filter(|stall| !stall.kind.starts_with("left"));
    let late = meant.filter(|stall| stall.level_ms.is_none_or(|ms| ms > WINDOW_MS));
    let mut waits = ran.waits(&found, 0, u64::MAX);
    let unended = found.end.iter().filter(|end| end.is_none()).count();
    println!(
        "{label}: summary stalls={} kills_sent={} starts_that_ended_by_themselves={} \
         of_which_beside_a_word_on_the_free_root={met} stalls_not_level_inside_60s={} all_waits_ms {} \
         unended={unended} stood by_the_store={} placed={} left_under_the_scratch={:?} \
         word_faults={faults} unit={} rows {}",
        stalls.len(),
        walked.sent.len(),
        alone.len(),
        late.count(),
        spread(&mut waits),
        rows.regranted,
        found.stood.len(),
        walked.left,
        walked.state,
        rows.line()
    );
    assert!(
        walked.state.starts_with("active/running"),
        "{label}: the unit at the end: {}",
        walked.state
    );
    assert!(
        rows.whole(ran.fed.ids.len()),
        "{label}: the root's rows: {}",
        rows.line()
    );
    assert_eq!(faults, 0, "{label}: a word read false of what it met");
    assert_eq!(
        alone.len(),
        met,
        "{label}: a start ended by itself with no word on its root"
    );
    assert!(
        walked.left.is_none_or(|left| left == 0),
        "{label}: a call left its directory"
    );
}

#[test]
fn a_unit_of_the_conditions_comes_level_under_a_feed_behind_its_timers_restart_and_behind_a_kill() {
    unit_walk("unit-cells", false);
}

#[test]
fn the_binarys_words_across_a_units_restart_and_a_kill_read_true_of_what_they_met() {
    unit_walk("unit-words", true);
}

const MARGIN: u64 = 15 * 1024 * 1024;

const SHARE_LEFT: u64 = RANGE / 8;

const AGE_MS: u64 = 35_000;

const START_MS: u64 = 15_000;

const APART_MS: u64 = 6_000;

#[derive(Clone, Default)]
struct Look {
    at: u64,
    doc: Option<serde_json::Value>,
    doc_said: String,
    doc_ms: u64,
    file: String,
    unit: BTreeMap<String, String>,
    memory: Option<Memory>,
    bad_lines: usize,
    last_bad: String,
    scheduled: usize,
    alerts: Option<usize>,
    kinds: String,
    source: String,
    spool: String,
    bound: u64,
    modes: String,
}

fn mode_of(path: &Path) -> String {
    let mode = fs::metadata(path).map(|found| found.permissions().mode() & 0o7777);
    mode.map_or_else(|_| "-".to_owned(), |mode| format!("{mode:o}"))
}

impl Look {
    fn number(&self, path: &[&str]) -> Option<u64> {
        let mut value = self.doc.as_ref()?;
        for name in path {
            value = match name.parse::<usize>() {
                Ok(index) => &value[index],
                Err(_) => &value[*name],
            };
        }
        value.as_u64()
    }

    fn word(&self, path: &[&str]) -> String {
        let Some(mut value) = self.doc.as_ref() else {
            return "-".to_owned();
        };
        for name in path {
            value = match name.parse::<usize>() {
                Ok(index) => &value[index],
                Err(_) => &value[*name],
            };
        }
        value.as_str().unwrap_or("-").to_owned()
    }

    fn paused(&self) -> Option<bool> {
        self.doc.as_ref()?["paused"].as_bool()
    }

    fn pending(&self) -> Option<u64> {
        self.number(&["sources", "0", "pending"])
    }

    fn oldest(&self) -> Option<u64> {
        self.number(&["sources", "0", "oldest_pending_age_ms"])
    }

    fn accepted(&self) -> Option<u64> {
        self.number(&["sources", "0", "accepted"])
    }

    fn process(&self) -> (Option<u64>, Option<u64>) {
        (self.number(&["pid"]), self.number(&["started_at_ms"]))
    }

    fn main_pid(&self) -> u64 {
        let pid = self.unit.get("MainPID").and_then(|pid| pid.parse().ok());
        pid.unwrap_or(0)
    }

    fn restarts(&self) -> u64 {
        let count = self.unit.get("NRestarts");
        count.and_then(|count| count.parse().ok()).unwrap_or(0)
    }

    fn line(&self, began: u64) -> String {
        let memory = self.memory.unwrap_or_default();
        format!(
            "look at_ms={} unit={} main_pid={} file={} doc={} doc_ms={} pid={:?} passes={:?} \
             status={} state={} paused={:?} accepted={:?} pending={:?} oldest_ms={:?} \
             refused={:?}/{:?} anon={} at_max={} oom_kills={} bad_lines={} last_bad={:?} scheduled={} alerts={:?} \
             kinds={:?} source={:?} modes={} spool={:?} doc_unread={:?} failure={}",
            self.at.saturating_sub(began),
            state_of(&self.unit),
            self.main_pid(),
            self.file,
            if self.doc.is_some() {
                "read"
            } else {
                self.doc_said.as_str()
            },
            self.doc_ms,
            self.number(&["pid"]),
            self.number(&["passes"]),
            self.word(&["status"]),
            self.word(&["sources", "0", "state"]),
            self.paused(),
            self.accepted(),
            self.pending(),
            self.oldest(),
            self.number(&["gate", "refused_direct"]),
            self.number(&["gate", "refused_verified"]),
            memory.anon,
            memory.at_max,
            memory.kills,
            self.bad_lines,
            self.last_bad,
            self.scheduled,
            self.alerts,
            self.kinds,
            self.source,
            self.modes,
            self.spool,
            self.doc_unread(),
            self.word(&["sources", "0", "append_failure_kind"])
        )
    }

    fn passes(&self) -> Option<u64> {
        self.number(&["passes"])
    }

    fn refused(&self) -> (Option<u64>, Option<u64>) {
        let direct = self.number(&["gate", "refused_direct"]);
        (direct, self.number(&["gate", "refused_verified"]))
    }

    fn unread(&self) -> Option<u64> {
        let words = self.spool.split_whitespace();
        let mut counts = words.filter_map(|word| word.strip_prefix("unread="));
        counts.next().and_then(|count| count.parse().ok())
    }

    fn doc_unread(&self) -> Option<u64> {
        self.number(&["sources", "0", "unread"])
    }

    fn file_gone(&self) -> bool {
        self.file.ends_with("alive=false") || self.file == "absent" || self.file == "unread"
    }

    fn file_word_off(&self) -> bool {
        !self.file.starts_with("healthy/")
    }

    fn unit_off(&self) -> bool {
        !state_of(&self.unit).starts_with("active/running/")
    }
}

fn looked(root: &Path, side: &Side, unit: &Unit, earlier: Option<&Look>) -> Look {
    let at = now_ms();
    let read = side.call_within(&get("/v1/health"), Duration::from_secs(2));
    let doc_ms = now_ms() - at;
    let (doc, doc_said) = match read {
        Ok((200, body)) => match serde_json::from_slice::<serde_json::Value>(&body) {
            Ok(doc) => (Some(doc), String::new()),
            Err(_) => (None, "unparsed".to_owned()),
        },
        Ok((code, _)) => (None, format!("code-{code}")),
        Err(cause) => (None, cause.replace(' ', "-")),
    };
    let shown = unit.show();
    let group = shown.get("ControlGroup").cloned().unwrap_or_default();
    let pid = shown.get("MainPID").cloned().unwrap_or_default();
    let memory = memory_in(&group, &pid);
    let bound = fs::read_to_string(format!("/sys/fs/cgroup{group}/memory.max"));
    let bound = bound.ok().and_then(|bound| bound.trim().parse().ok());
    let journal = unit.journal();
    let bad = |said: &&(u64, String)| {
        said.1.contains("Main process exited") || said.1.contains("Failed with result")
    };
    let bad: Vec<&(u64, String)> = journal.iter().filter(bad).collect();
    let last_bad = bad.last().map(|(_, said)| said.clone()).unwrap_or_default();
    let scheduled = journal.iter();
    let scheduled = scheduled.filter(|(_, said)| said.contains("Scheduled restart job"));
    let scheduled = scheduled.count();
    let due = earlier.is_none_or(|earlier| at / 10_000 != earlier.at / 10_000);
    let (mut alerts, mut kinds, mut source) = (None, String::new(), String::new());
    let mut spool = String::new();
    if let Some(earlier) = earlier.filter(|_| !due) {
        (alerts, source) = (earlier.alerts, earlier.source.clone());
        kinds.clone_from(&earlier.kinds);
        spool.clone_from(&earlier.spool);
    } else if let Ok(said) = word_within(side, "status", None, Duration::from_secs(3)) {
        let lines = said.out.join("\n");
        alerts = Some(restart_subjects(&lines).len());
        kinds = alert_kinds(&said.out).join(",");
        source = source_line(&said.out);
        let found = said.out.iter().find(|line| line.starts_with("spool "));
        spool = found.cloned().unwrap_or_default();
    }
    Look {
        at,
        doc,
        doc_said,
        doc_ms,
        file: health_of(root),
        unit: shown,
        memory,
        bad_lines: bad.len(),
        last_bad,
        scheduled,
        alerts,
        kinds,
        source,
        spool,
        bound: bound.unwrap_or(u64::MAX),
        modes: format!(
            "{}/{}",
            mode_of(&root.join("var")),
            mode_of(&root.join("var/tod"))
        ),
    }
}

#[derive(Clone, Copy)]
struct Terms {
    silent_ms: u64,
    held_ms: u64,
    over: u64,
}

const RULES: [&str; 39] = [
    "document-no-answer-twice",
    "document-status",
    "document-state",
    "passes-stand",
    "file-process-gone-twice",
    "file-word-twice",
    "unit-state-twice",
    "count-rose",
    "journal-scheduled-restart",
    "journal-line",
    "start-not-good-15s-on",
    "age-past-35s",
    "pending-over-alerts-35s",
    "pending-rose-ten-reads",
    "pending-over-ten-seconds-of-feed",
    "accepted-rose-pending-0-passes-slow",
    "accepted-stood",
    "gate-refused-rose-inside-a-minute",
    "modes-not-700",
    "accepted-over-291-a-second",
    "repeats",
    "range-an-eighth-left",
    "anon-near-the-bound",
    "memory-max-rose",
    "oom-kill",
    "status-alert-line",
    "one-look:file-process-gone",
    "one-look:file-word",
    "one-look:unit-state",
    "a-minute-apart:gate-refused-rose",
    "observe:unread-above-0-at-two-status-reads",
    "observe:unread-above-0-until-a-read-of-0",
    "one-look:unread-above-0",
    "observe:document-unread-above-0-at-two-reads",
    "observe:document-unread-above-0-until-a-read-of-0",
    "one-look:document-unread-above-0",
    "one-look:document-unread-differs-from-the-status",
    "observe:document-unread-above-0-at-two-reads-passes-slow",
    "accepted-rose-pending-not-rising-passes-slow",
];

const WINDOW_MUTES: [&str; 3] = [
    "document-no-answer-twice",
    "file-process-gone-twice",
    "unit-state-twice",
];

/// `stated_window_told` prints one line per parsed `TOD_WINDOW_STATED_S` duration for each `window:` mark with a
/// successor.
fn stated_window_told(
    label: &str,
    looks: &[Look],
    on: &[Vec<&'static str>],
    marks: &[(&str, u64)],
) {
    let stated = std::env::var("TOD_WINDOW_STATED_S").unwrap_or_else(|_| "60,30,3".to_owned());
    for (nth, (name, opens)) in marks.iter().enumerate() {
        let Some(named) = name.strip_prefix("window:") else {
            continue;
        };
        let Some((_, check)) = marks.get(nth + 1) else {
            continue;
        };
        for length in stated
            .split(',')
            .filter_map(|text| text.parse::<u64>().ok())
        {
            let end = opens + length * 1_000;
            let close = end.min(*check);
            let (mut muted, mut inside, mut behind) = (0_usize, BTreeMap::new(), BTreeMap::new());
            let mut first_behind = None;
            for (look, on) in looks.iter().zip(on) {
                if look.at < *opens || look.at >= *check {
                    continue;
                }
                let rules: Vec<&'static str> = on
                    .iter()
                    .copied()
                    .filter(|rule| !rule.contains(':'))
                    .collect();
                if look.at < close {
                    muted += usize::from(rules.iter().any(|rule| WINDOW_MUTES.contains(rule)));
                    for rule in rules.iter().filter(|rule| !WINDOW_MUTES.contains(*rule)) {
                        *inside.entry(*rule).or_insert(0_usize) += 1;
                    }
                } else {
                    for rule in &rules {
                        first_behind.get_or_insert((look.at - opens) as f64 / 1_000.0);
                        *behind.entry(*rule).or_insert(0_usize) += 1;
                    }
                }
            }
            println!(
                "{label}: window: {named}: stated {length} s; the check stood {:.1} s behind the stop; \
                 past the stated end: {}; looks inside with a muted rule on: {muted}; other rules on \
                 inside, by looks: {inside:?}; rules on from the stated end to the check, by looks: \
                 {behind:?}, the first {first_behind:?} s behind the stop",
                (*check - opens) as f64 / 1_000.0,
                *check > end
            );
        }
    }
}

fn shown_of(path: &Path) -> String {
    path.display().to_string()
}

const RULED_MUTES: [&str; 5] = [
    "document-no-answer-twice",
    "file-process-gone-twice",
    "unit-state-twice",
    "start-not-good-15s-on",
    "pending-over-ten-seconds-of-feed",
];

fn ruled_window_told(
    label: &str,
    looks: &[Look],
    on: &[Vec<&'static str>],
    windows: &[(&str, u64, u64, u64)],
) {
    let stated = std::env::var("TOD_WINDOW_STATED_S").unwrap_or_else(|_| "60,30,3".to_owned());
    for (name, opens, check, horizon) in windows {
        for length in stated
            .split(',')
            .filter_map(|text| text.parse::<u64>().ok())
        {
            let end = opens + length * 1_000;
            let mut muted: BTreeMap<&str, usize> = BTreeMap::new();
            let mut inside: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
            let mut behind: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
            for (look, on) in looks.iter().zip(on) {
                if look.at < *opens || look.at >= *horizon {
                    continue;
                }
                let at_s = (look.at - opens) as f64 / 1_000.0;
                for rule in on.iter().copied().filter(|rule| !rule.contains(':')) {
                    if look.at < end && RULED_MUTES.contains(&rule) {
                        *muted.entry(rule).or_default() += 1;
                    } else if look.at < end {
                        inside.entry(rule).or_insert((0, at_s)).0 += 1;
                    } else {
                        behind.entry(rule).or_insert((0, at_s)).0 += 1;
                    }
                }
            }
            println!(
                "{label}: ruled window: {name}: stated {length} s from the unit's stop; the check stood \
                 {:.1} s behind the stop; muted rules on inside, by looks: {muted:?}; other rules on \
                 inside, by (looks, first second): {inside:?}; rules on from the stated end to {:.1} s \
                 behind the stop, by (looks, first second): {behind:?}",
                (*check - opens) as f64 / 1_000.0,
                (*horizon - opens) as f64 / 1_000.0
            );
        }
    }
}

fn shows(looks: &[Look], at: usize, terms: Terms) -> Vec<&'static str> {
    let look = &looks[at];
    let before = at.checked_sub(1).map(|at| &looks[at]);
    let back = |ms: u64| {
        let earlier = looks[..at].iter().rev();
        let mut earlier = earlier.skip_while(|earlier| earlier.at + ms > look.at);
        earlier.next()
    };
    let twice = |off: fn(&Look) -> bool| off(look) && before.is_some_and(off);
    let mut on = Vec::new();
    if look.doc.is_none() && before.is_some_and(|before| before.doc.is_none()) {
        on.push("document-no-answer-twice");
    }
    if look.doc.is_some() && look.word(&["status"]) != "healthy" {
        on.push("document-status");
    }
    let state = look.word(&["sources", "0", "state"]);
    if look.doc.is_some() && state != "quiet" && state != "busy" {
        on.push("document-state");
    }
    let stood = |apart: &&Look| {
        let read = apart.doc.is_some() && look.doc.is_some();
        read && apart.process() == look.process() && apart.passes() == look.passes()
    };
    if back(APART_MS).filter(stood).is_some() {
        on.push("passes-stand");
    }
    if twice(Look::file_gone) {
        on.push("file-process-gone-twice");
    }
    if twice(Look::file_word_off) {
        on.push("file-word-twice");
    }
    if twice(Look::unit_off) {
        on.push("unit-state-twice");
    }
    if before.is_some_and(|before| look.restarts() > before.restarts()) {
        on.push("count-rose");
    }
    if before.is_some_and(|before| look.scheduled > before.scheduled) {
        on.push("journal-scheduled-restart");
    }
    if before.is_some_and(|before| look.bad_lines > before.bad_lines) {
        on.push("journal-line");
    }
    if let Some(began) = back(START_MS) {
        let index = looks[..at].iter().position(|look| look.at == began.at);
        let ahead = index
            .and_then(|index| index.checked_sub(1))
            .map(|index| &looks[index]);
        let new = began.main_pid() != 0
            && ahead.is_some_and(|ahead| ahead.main_pid() != began.main_pid());
        let recent = looks[..=at].iter().rev();
        let mut recent = recent.take_while(|earlier| earlier.at + START_MS >= look.at);
        let down = recent.all(|look| look.main_pid() == 0);
        let good = look.main_pid() == began.main_pid() && look.file == "healthy/-/alive=true";
        if (new && !good) || down {
            on.push("start-not-good-15s-on");
        }
    }
    let alerts = look.alerts.unwrap_or(0) as u64;
    let old = look.oldest().is_some_and(|age| age > AGE_MS);
    if old && look.paused() == Some(false) && alerts == 0 {
        on.push("age-past-35s");
    }
    let over = |look: &Look| {
        let alerts = look.alerts.unwrap_or(0) as u64;
        alerts > 0 && look.pending().is_some_and(|pending| pending > alerts)
    };
    let span = looks[..=at].iter().rev();
    let span: Vec<&Look> = span
        .take_while(|earlier| earlier.at + AGE_MS >= look.at)
        .collect();
    let whole = looks[0].at + AGE_MS <= look.at;
    if whole && span.iter().all(|look| over(look)) {
        on.push("pending-over-alerts-35s");
    }
    let rose = |pair: &[Look]| {
        let higher = pair[0].pending().is_some() && pair[1].pending() > pair[0].pending();
        higher && pair[1].paused() == Some(false)
    };
    if at >= 9 && looks[at - 9..=at].windows(2).all(rose) {
        on.push("pending-rose-ten-reads");
    }
    let many = look.pending().is_some_and(|pending| pending > terms.over);
    if many && look.paused() == Some(false) {
        on.push("pending-over-ten-seconds-of-feed");
    }
    if let Some(apart) = back(terms.held_ms).filter(|apart| apart.process() == look.process()) {
        let took = look.accepted().is_some() && look.accepted() > apart.accepted();
        let none = apart.pending() == Some(0) && look.pending() == Some(0);
        let passes = look.passes().unwrap_or(0);
        let passes = passes.saturating_sub(apart.passes().unwrap_or(0));
        if took && none && passes * 1_000 < look.at - apart.at {
            on.push("accepted-rose-pending-0-passes-slow");
        }
    }
    let silent = |apart: &Look| look.accepted().is_some() && look.accepted() == apart.accepted();
    if back(terms.silent_ms).is_some_and(silent) {
        on.push("accepted-stood");
    }
    let refused_rose = |apart: &Look| {
        let (direct, verified) = look.refused();
        let (direct_then, verified_then) = apart.refused();
        let same = look.doc.is_some() && apart.process() == look.process();
        same && (direct > direct_then || verified > verified_then)
    };
    if back(60_000).is_some_and(refused_rose) {
        on.push("a-minute-apart:gate-refused-rose");
    }
    let inside = looks[..at].iter().rev();
    let mut inside = inside.take_while(|earlier| earlier.at + 60_000 >= look.at);
    if inside.any(refused_rose) {
        on.push("gate-refused-rose-inside-a-minute");
    }
    if look.modes != "700/700" {
        on.push("modes-not-700");
    }
    if let Some(apart) = back(5_000) {
        let rate = match (apart.accepted(), look.accepted()) {
            (Some(from), Some(to)) => to.saturating_sub(from) * 1_000 / (look.at - apart.at).max(1),
            _ => 0,
        };
        if rate > 291 {
            on.push("accepted-over-291-a-second");
        }
        if rate > 200 && look.oldest() > apart.oldest() {
            on.push("repeats");
        }
    }
    if look
        .accepted()
        .is_some_and(|accepted| accepted + SHARE_LEFT >= RANGE)
    {
        on.push("range-an-eighth-left");
    }
    let by_document = look.accepted() == Some(RANGE);
    let by_status = look.spool.contains("range=ended");
    if by_document || by_status {
        on.push("range-ended");
    }
    if by_document {
        on.push("by-the-document:range-ended");
    }
    if by_status {
        on.push("by-the-status-line:range-ended");
    }
    if let Some(memory) = look.memory {
        let earlier = before.and_then(|before| before.memory);
        if memory.anon.saturating_add(MARGIN) >= look.bound {
            on.push("anon-near-the-bound");
        }
        if earlier.is_some_and(|earlier| memory.at_max > earlier.at_max) {
            on.push("memory-max-rose");
        }
        if earlier.is_some_and(|earlier| memory.kills > earlier.kills) {
            on.push("oom-kill");
        }
    }
    if !look.kinds.is_empty() {
        on.push("status-alert-line");
    }
    if look.file_gone() {
        on.push("one-look:file-process-gone");
    }
    if look.file_word_off() {
        on.push("one-look:file-word");
    }
    if look.unit_off() {
        on.push("one-look:unit-state");
    }
    let unread = |look: &Look| look.unread().is_some_and(|count| count > 0);
    if unread(look) {
        on.push("one-look:unread-above-0");
        if back(10_000).is_some_and(unread) {
            on.push("observe:unread-above-0-at-two-status-reads");
        }
    }
    let twice_above = |index: usize| {
        let one = &looks[index];
        let earlier = looks[..index].iter().rev();
        let mut earlier = earlier.skip_while(|earlier| earlier.at + 10_000 > one.at);
        unread(one) && earlier.next().is_some_and(unread)
    };
    let mut since_zero = (0..=at)
        .rev()
        .take_while(|index| looks[*index].unread() != Some(0));
    if since_zero.any(twice_above) {
        on.push("observe:unread-above-0-until-a-read-of-0");
    }
    let counted = |look: &Look| look.doc_unread().is_some_and(|count| count > 0);
    if counted(look) {
        on.push("one-look:document-unread-above-0");
        if back(10_000).is_some_and(counted) {
            on.push("observe:document-unread-above-0-at-two-reads");
        }
    }
    let counted_twice = |index: usize| {
        let one = &looks[index];
        let earlier = looks[..index].iter().rev();
        let mut earlier = earlier.skip_while(|earlier| earlier.at + 10_000 > one.at);
        counted(one) && earlier.next().is_some_and(counted)
    };
    let mut since_counted_zero = (0..=at)
        .rev()
        .take_while(|index| looks[*index].doc_unread() != Some(0));
    if since_counted_zero.any(counted_twice) {
        on.push("observe:document-unread-above-0-until-a-read-of-0");
    }
    if let (Some(by_status), Some(by_document)) = (look.unread(), look.doc_unread())
        && by_status != by_document
    {
        on.push("one-look:document-unread-differs-from-the-status");
    }
    if let Some(apart) = back(10_000).filter(|apart| apart.process() == look.process()) {
        let passes = look.passes().unwrap_or(0);
        let passes = passes.saturating_sub(apart.passes().unwrap_or(0));
        if counted(look) && counted(apart) && passes * 1_000 < look.at - apart.at {
            on.push("observe:document-unread-above-0-at-two-reads-passes-slow");
        }
    }
    if let Some(apart) = back(terms.held_ms).filter(|apart| apart.process() == look.process()) {
        let took = look.accepted().is_some() && look.accepted() > apart.accepted();
        let level = apart.pending().is_some() && look.pending().is_some();
        let level = level && look.pending() <= apart.pending();
        let passes = look.passes().unwrap_or(0);
        let passes = passes.saturating_sub(apart.passes().unwrap_or(0));
        if took && level && passes * 1_000 < look.at - apart.at {
            on.push("accepted-rose-pending-not-rising-passes-slow");
        }
    }
    debug_assert!(on.iter().all(|rule| RULES.contains(rule)));
    on
}

const SUSPEND: i32 = 19;

const CONTINUE: i32 = 18;

struct Laid {
    said: String,
    pid: u32,
}

fn signalled(unit: &Unit, side: &Side, number: i32) -> Laid {
    let noted = side.lives().last().map_or(0, |life| life.pid);
    let shown = unit.show().get("MainPID").cloned().unwrap_or_default();
    if noted != 0 && shown == noted.to_string() && support::signal(noted, number) {
        return Laid {
            said: format!("signal {number} to the main process {noted}"),
            pid: noted,
        };
    }
    Laid {
        said: format!("no signal: the notes name {noted}, the manager {shown:?}"),
        pid: 0,
    }
}

fn repeated(side: &Side, each: Duration, halt: &AtomicBool) -> (u64, u64) {
    let request = post("/v1/intake", &event("clock-0"));
    let (mut taken, mut refused) = (0, 0);
    while !halt.load(Ordering::SeqCst) {
        let from = Instant::now();
        match side.call(&request) {
            Ok((202, _)) => taken += 1,
            _ => refused += 1,
        }
        std::thread::sleep(each.saturating_sub(from.elapsed()));
    }
    (taken, refused)
}

fn unnamed(side: &Side, a_second: u64, halt: &AtomicBool) -> BTreeMap<String, u64> {
    let mut answers: BTreeMap<String, u64> = BTreeMap::new();
    let each = Duration::from_millis(1_000 / a_second.max(1));
    let mut nth = 0_u64;
    while !halt.load(Ordering::SeqCst) {
        let from = Instant::now();
        nth += 1;
        let body = event(&format!("unnamed-{nth}"));
        let head = format!(
            "POST /v1/intake HTTP/1.1\r\nHost: localhost\r\n\
             Content-Length: {}\r\n\r\n",
            body.len()
        );
        let answer = match side.call(&[head.as_bytes(), &body].concat()) {
            Ok((code, _)) => code.to_string(),
            Err(cause) => cause.split(' ').next().unwrap_or("-").to_owned(),
        };
        *answers.entry(answer).or_default() += 1;
        std::thread::sleep(each.saturating_sub(from.elapsed()));
    }
    answers
}

fn synced(path: &Path, halt: &AtomicBool) -> u64 {
    use std::io::Seek;

    let mut file = File::create(path).expect("a writer's file");
    let (block, mut count) = ([7_u8; 4096], 0_u64);
    while !halt.load(Ordering::SeqCst) {
        let fresh = if count.is_multiple_of(256) {
            file.set_len(0).and_then(|()| file.rewind())
        } else {
            Ok(())
        };
        let written = fresh.and_then(|()| file.write_all(&block));
        if written.and_then(|()| file.sync_data()).is_err() {
            break;
        }
        count += 1;
    }
    let _ = fs::remove_file(path);
    count
}

fn feed_spaced(side: &Side, each_ms: u64, seconds: u64, halt: &AtomicBool) -> Fed {
    let (began, mut fed) = (now_ms(), Fed::default());
    for nth in 0..seconds * 1_000 / each_ms.max(1) {
        let due = began + nth * each_ms;
        while now_ms() < due && !halt.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let id = format!("clock-{nth}");
        if halt.load(Ordering::SeqCst) || !fed.offer(side, &id, due, halt) {
            fed.gave_up = true;
            break;
        }
        fed.ids.push(id);
        fed.at.push(due);
        fed.taken.push(now_ms());
    }
    fed
}

fn feed_paced(side: &Side, tag: &str, each_ms: u64, seconds: u64, halt: &AtomicBool) -> Fed {
    let (began, mut fed) = (now_ms(), Fed::default());
    let mut key = 0_u64;
    for nth in 0..seconds * 1_000 / each_ms.max(1) {
        let due = began + nth * each_ms;
        while now_ms() < due && !halt.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if halt.load(Ordering::SeqCst) {
            break;
        }
        let id = format!("{tag}-{key}");
        let from = now_ms();
        match side.call(&post("/v1/intake", &event(&id))) {
            Ok((202, _)) => {
                fed.ids.push(id);
                fed.at.push(due);
                fed.taken.push(now_ms());
                key += 1;
            }
            Ok((code, _)) => fed.refused.push((from, code.to_string())),
            Err(cause) => fed.refused.push((from, cause)),
        }
    }
    fed
}

fn wait_until(at: u64) {
    while now_ms() < at {
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn told_now(side: &Side, what: &str, fault_at: u64) {
    let at = now_ms();
    let said = word_through(side, "status", None);
    let doc = document_line(side);
    println!(
        "watch: fault=held t={:.1} s {what}: the status through the endpoint: {:?}; the document: {doc}",
        (at as f64 - fault_at as f64) / 1_000.0,
        said.map(|said| (said.exit, said.out, said.err))
    );
}

fn alert_named(side: &Side, limit_ms: u64) -> Option<String> {
    let from = now_ms();
    while now_ms() < from + limit_ms {
        if let Ok(said) = word_through(side, "status", None)
            && let Some(subject) = restart_subjects(&said.out.join("\n")).into_iter().next()
        {
            return Some(subject);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    None
}

fn idle_told(side: &Side, label: &str, from: u64, to: u64) {
    let mut waits: Vec<(u64, Vec<u64>)> = Vec::new();
    for line in side.text("notes").lines() {
        let Some((at, rest)) = line.split_once(' ') else {
            continue;
        };
        let (Ok(at), Some(calls)) = (at.parse::<u64>(), rest.strip_prefix("calls ")) else {
            continue;
        };
        let calls = calls.trim_matches(|sign| sign == '[' || sign == ']');
        let calls: Vec<u64> = calls
            .split(',')
            .filter_map(|word| word.trim().parse().ok())
            .collect();
        waits.push((at, calls));
    }
    let mut seen: BTreeMap<String, u64> = BTreeMap::new();
    for pair in waits.windows(2) {
        let (earlier, later) = (&pair[0], &pair[1]);
        if earlier.0 < from || later.0 > to {
            continue;
        }
        let gap = later.0 - earlier.0;
        let calls: Vec<u64> = later
            .1
            .iter()
            .zip(&earlier.1)
            .map(|(later, earlier)| later.saturating_sub(*earlier))
            .collect();
        let kind = if (4_900..=5_300).contains(&gap) {
            "a whole idle period"
        } else {
            "a shorter wait"
        };
        *seen.entry(format!("{kind}: {calls:?}")).or_default() += 1;
    }
    println!(
        "watch: fault=held the record store's calls between two idle waits {label}, as [now, get, \
         scan, event_by_delivery, pending_event_summary, pending_events_by_correlation, \
         open_waits_of_task, pending_of, records_with, records_due, commit]: {seen:#?}"
    );
}

fn bound_walk(side: &Side, unit: &Unit, fault_at: u64) {
    let Ok(mode) = std::env::var("TOD_WATCH_BOUND") else {
        return;
    };
    let t = |at: u64| (at as f64 - fault_at as f64) / 1_000.0;
    let always = std::env::var_os("TOD_SCRATCH_HOLD_ALWAYS").map(PathBuf::from);
    let last_restart = now_ms();
    let subject = if mode == "deadline" {
        let limit = knob("TOD_WATCH_DEADLINE_S", 800) * 1_000;
        let mut told = last_restart;
        told_now(side, "behind the last restart", fault_at);
        loop {
            std::thread::sleep(Duration::from_millis(1_000));
            let now = now_ms();
            if now >= told + 30_000 {
                told_now(side, "behind the last restart, no act since", fault_at);
                told = now;
            }
            let named = word_through(side, "status", None)
                .ok()
                .and_then(|said| restart_subjects(&said.out.join("\n")).into_iter().next());
            if named.is_some() || now > last_restart + limit {
                break named;
            }
        }
    } else {
        alert_named(side, 150_000)
    };
    let alert_at = now_ms();
    println!(
        "watch: fault=held the restart alert's subject: {subject:?} at t={:.1} s, {} ms behind \
         the last restart's return",
        t(alert_at),
        alert_at - last_restart
    );
    told_now(side, "at the restart alert", fault_at);
    let cancel = |subject: &Option<String>, what: &str| {
        let from = now_ms();
        let said = word_through(side, "cancel", subject.as_deref());
        println!(
            "watch: fault=held t={:.1} s {what}: a cancel by the alert's subject through the \
             endpoint in {} ms: {:?}",
            t(from),
            now_ms() - from,
            said.map(|said| (said.exit, said.out, said.err))
        );
        let level = || health_through(side).is_ok_and(|read| read.pending == Some(0));
        let fell = comes_inside(Duration::from_secs(60), level);
        println!(
            "watch: fault=held pending read 0 behind the cancel: {fell}, {} ms behind it",
            now_ms() - from
        );
        told_now(side, "behind the cancel", fault_at);
        std::thread::sleep(Duration::from_secs(45));
        told_now(side, "45 s behind the cancel", fault_at);
    };
    if mode == "lone" {
        let gone = always
            .as_ref()
            .is_some_and(|always| fs::remove_file(always).is_ok());
        println!(
            "watch: fault=held t={:.1} s the file that hangs every run removed: {gone}",
            t(now_ms())
        );
        let runs = std::env::var_os("TOD_SCRATCH_RUNS").map(PathBuf::from);
        let starts = || -> Vec<u64> {
            let text = runs.as_ref().and_then(|runs| fs::read_to_string(runs).ok());
            let text = text.unwrap_or_default();
            text.lines().filter_map(|line| line.parse().ok()).collect()
        };
        let subjects_now = || {
            word_through(side, "status", None)
                .map(|said| restart_subjects(&said.out.join("\n")))
                .unwrap_or_default()
        };
        if knob("TOD_WATCH_HELD_TWO", 0) > 0 {
            let both = comes_inside(Duration::from_secs(150), || subjects_now().len() >= 2);
            println!(
                "watch: fault=held t={:.1} s the status names two tasks at the restart bound: {both}: \
                 {:?}",
                t(now_ms()),
                subjects_now()
            );
            told_now(side, "with two tasks at the restart bound", fault_at);
        }
        let each_s = knob("TOD_WATCH_LONE_EACH_S", 15);
        let first = now_ms() + each_s * 1_000;
        for nth in 0..knob("TOD_WATCH_LONE", 5) {
            wait_until(first + nth * each_s * 1_000);
            let before = health_through(side).ok().and_then(|read| read.pending);
            let id = format!("lone-{nth}");
            let posted = now_ms();
            let answered = side.call(&post("/v1/intake", &event(&id)));
            let answered_ms = now_ms() - posted;
            let started = || starts().into_iter().find(|at| *at >= posted);
            let came = comes_inside(Duration::from_secs(90), || started().is_some());
            let start = started();
            let level = || {
                health_through(side).is_ok_and(|read| read.pending == before && read.leases == 0)
            };
            let ended = comes_inside(Duration::from_secs(60), level);
            let handled = now_ms();
            println!(
                "watch: fault=held t={:.1} s a lone arrival {id} beside the task at the restart \
                 bound: answered {:?} in {answered_ms} ms; pending ahead of it {before:?}; its run \
                 began {:?} ms behind the post (noted {came}); the document read pending back at \
                 {before:?} with no held lease by {} ms behind the post ({ended})",
                t(posted),
                answered.map(|(code, _)| code),
                start.map(|at| at.saturating_sub(posted)),
                handled - posted
            );
        }
        told_now(side, "behind the lone arrivals", fault_at);
        std::thread::sleep(Duration::from_secs(knob("TOD_WATCH_LONE_CANCEL_LAG_S", 0)));
        let cancel_at = now_ms();
        idle_told(
            side,
            "beside the task at the restart bound",
            alert_at,
            cancel_at,
        );
        for other in subjects_now()
            .into_iter()
            .filter(|other| Some(other) != subject.as_ref())
        {
            let from = now_ms();
            let said = word_through(side, "cancel", Some(other.as_str()));
            println!(
                "watch: fault=held t={:.1} s a cancel of the second task through the endpoint in {} \
                 ms: {:?}",
                t(from),
                now_ms() - from,
                said.map(|said| (said.exit, said.out, said.err))
            );
        }
        let (on, lone) = (knob("TOD_WATCH_LONE_ON", 0), knob("TOD_WATCH_LONE", 5));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for nth in 0..on {
                    wait_until(first + (lone + nth) * each_s * 1_000);
                    let id = format!("lone-on-{nth}");
                    let answered = side.call(&post("/v1/intake", &event(&id)));
                    println!(
                        "watch: fault=held t={:.1} s a post of the feed beside the cancel: {:?}",
                        (now_ms() as f64 - fault_at as f64) / 1_000.0,
                        answered.map(|(code, _)| code)
                    );
                }
            });
            cancel(&subject, "behind the lone arrivals");
        });
        idle_told(side, "behind the cancel", cancel_at + 1_000, now_ms());
        return;
    }
    if mode == "deadline" {
        for nth in 1..=knob("TOD_WATCH_DEADLINE_READS", 2) {
            std::thread::sleep(Duration::from_secs(20));
            told_now(side, &format!("{} s behind the alert", nth * 20), fault_at);
        }
        cancel(&subject, "behind the eighth run's end");
        return;
    }
    if mode == "cancel" {
        wait_until(alert_at + 60_000);
        told_now(side, "60 s into the rest", fault_at);
        cancel(&subject, "inside the rest");
        return;
    }
    let (mut lifted, mut told) = (false, alert_at);
    let granted = loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = now_ms();
        if mode == "mended" && !lifted && now >= alert_at + 120_000 {
            lifted = true;
            let gone = always
                .as_ref()
                .is_some_and(|always| fs::remove_file(always).is_ok());
            println!(
                "watch: fault=held t={:.1} s the file that hangs every run removed, the peer \
                 mended: {gone}",
                t(now)
            );
        }
        if now >= told + 60_000 {
            told_now(side, "inside the rest", fault_at);
            told = now;
        }
        let read = health_through(side);
        if read.is_ok_and(|read| read.leases > 0 || read.pending == Some(0)) {
            break Some(now);
        }
        if now > alert_at + 420_000 {
            break None;
        }
    };
    println!(
        "watch: fault=held the document read a held lease or no pending event behind the rest: {:?} \
         s, {:?} ms behind the alert's first read",
        granted.map(t),
        granted.map(|at| at - alert_at)
    );
    told_now(side, "at the ninth grant", fault_at);
    if mode == "mended" {
        let level = || health_through(side).is_ok_and(|read| read.pending == Some(0));
        let from = now_ms();
        let fell = comes_inside(Duration::from_secs(60), level);
        println!(
            "watch: fault=held pending read 0 behind the ninth grant: {fell}, {} ms behind the \
             read of the grant",
            now_ms() - from
        );
        std::thread::sleep(Duration::from_secs(5));
        told_now(side, "behind the task's end", fault_at);
        return;
    }
    std::thread::sleep(Duration::from_secs(20));
    told_now(side, "20 s into the ninth hold", fault_at);
    let from = now_ms();
    let (restarted, _) = ctl(&["restart", &unit.name]);
    println!(
        "watch: fault=held t={:.1} s a restart inside the ninth hold: {restarted}, in {} ms",
        t(from),
        now_ms() - from
    );
    let again = alert_named(side, 90_000);
    println!(
        "watch: fault=held the restart alert's subject behind the ninth hold: {again:?} at t={:.1} \
         s, {} ms behind that restart",
        t(now_ms()),
        now_ms() - from
    );
    told_now(side, "at the alert's return", fault_at);
    cancel(&again, "behind the ninth hold");
}

struct Played {
    fed: Fed,
    more: Vec<String>,
    looks: Vec<Look>,
    laid: Laid,
    notes: Vec<String>,
}

fn play(
    fault: &str,
    (root, side, unit): (&Path, &Side, &Unit),
    (began, rate, at_s, for_s): (u64, u64, u64, u64),
) -> Played {
    let seconds = at_s + for_s;
    let again = knob("TOD_WATCH_HELD_AGAIN", 0);
    let fed_s = if matches!(fault, "silent" | "unnamed") {
        at_s
    } else if fault == "range" {
        knob("TOD_WATCH_RANGE_FEED_S", 3_600)
    } else if fault == "held" && again > 0 {
        at_s.saturating_sub(5)
    } else {
        seconds
    };
    let fault_at = began + at_s * 1_000;
    let flags = [(); 3].map(|()| AtomicBool::new(false));
    let [halt, done, extra] = &flags;
    std::thread::scope(|scope| {
        let _halts = flags.each_ref().map(Halts);
        let each_ms = knob("TOD_WATCH_FEED_EACH_MS", 0);
        let paced = std::env::var("TOD_WATCH_FEED_PACED").ok();
        let feeder = scope.spawn(move || match (each_ms, paced) {
            (0, _) if fault == "range" => feed_tagged(side, "end", rate, fed_s, halt),
            (0, _) => feed_by_the_clock(side, rate, fed_s, halt),
            (each_ms, Some(tag)) => feed_paced(side, &tag, each_ms, fed_s, halt),
            (each_ms, None) => feed_spaced(side, each_ms, fed_s, halt),
        });
        let watcher = scope.spawn(|| {
            let mut looks: Vec<Look> = Vec::new();
            while !done.load(Ordering::SeqCst) {
                let from = Instant::now();
                let look = looked(root, side, unit, looks.last());
                looks.push(look);
                std::thread::sleep(Duration::from_secs(1).saturating_sub(from.elapsed()));
            }
            looks
        });
        let mut notes = Vec::new();
        let with_repeats = knob("TOD_WATCH_WITH_REPEATS", 0);
        let mut early = Vec::new();
        for _ in 0..with_repeats.div_ceil(SENDER_A_SECOND) {
            let each = Duration::from_millis(1_000 / SENDER_A_SECOND);
            early.push(scope.spawn(move || repeated(side, each, extra)));
        }
        if with_repeats > 0 {
            notes.push(format!(
                "{with_repeats} repeats of one key a second beside the feed from the first second"
            ));
        }
        let plan_s = knob("TOD_WATCH_PLAN_S", at_s / 2);
        if plan_s > 0 {
            wait_until(began + plan_s * 1_000);
            let (restarted, _) = ctl(&["restart", &unit.name]);
            notes.push(format!("a planned restart {plan_s} s in: {restarted}"));
        }
        wait_until(fault_at);
        let (mut flood, mut repeaters, mut strange) = (None, Vec::new(), None);
        repeaters.append(&mut early);
        let mut writers = Vec::new();
        let mut lock = None;
        let plain = |said: String| Laid { said, pid: 0 };
        let mut laid = match fault {
            "kill" => signalled(unit, side, KILL),
            "term" => signalled(unit, side, support::SIGTERM),
            "suspend" => signalled(unit, side, SUSPEND),
            "stop" => plain(format!("systemctl stop: {}", ctl(&["stop", &unit.name]).0)),
            "pause" => {
                let said = word_through(side, "pause", None);
                plain(format!(
                    "pause through the endpoint: {:?}",
                    said.map(|said| said.exit)
                ))
            }
            "flood" => {
                let a_second = knob("TOD_WATCH_FLOOD", 150);
                flood =
                    Some(scope.spawn(move || feed_tagged(side, "flood", a_second, for_s, extra)));
                plain(format!("{a_second} more new keys a second"))
            }
            "repeats" => {
                let a_second = knob("TOD_WATCH_REPEATS", 600);
                let each = Duration::from_millis(1_000 / SENDER_A_SECOND);
                for _ in 0..a_second.div_ceil(SENDER_A_SECOND) {
                    repeaters.push(scope.spawn(move || repeated(side, each, extra)));
                }
                plain(format!("{a_second} repeats of one key a second"))
            }
            "dies" => {
                let made = fs::write(side.dir.join(DIES), "");
                plain(format!("each claim ends the process: {}", made.is_ok()))
            }
            "stood" => {
                let lives = side.lives().len();
                let made = fs::write(side.dir.join(DIES), "");
                while side.lives().len() == lives && now_ms() < began + seconds * 1_000 {
                    std::thread::sleep(Duration::from_millis(20));
                }
                let next = now_ms().saturating_sub(fault_at);
                let gone = fs::remove_file(side.dir.join(DIES));
                plain(format!(
                    "one claim ends the process: made={} the next life began {next} ms behind the \
                     act, removed={}",
                    made.is_ok(),
                    gone.is_ok()
                ))
            }
            "modes" => {
                let open = fs::Permissions::from_mode(0o750);
                let set = fs::set_permissions(root.join("var/tod"), open);
                plain(format!("var/tod at mode 0750: {}", set.is_ok()))
            }
            "bound" => {
                let shown = unit.show();
                let group = shown.get("ControlGroup").cloned().unwrap_or_default();
                let pid = shown.get("MainPID").cloned().unwrap_or_default();
                let anon = memory_in(&group, &pid).map_or(0, |memory| memory.anon);
                let bound = anon + knob("TOD_WATCH_ROOM_KB", 1_024) * 1_024;
                let setting = format!("MemoryMax={bound}");
                let (set, _) = ctl(&["set-property", "--runtime", &unit.name, &setting]);
                plain(format!("anon {anon}, {setting}: {set}"))
            }
            "silent" => plain("the feed ended".to_owned()),
            "range" => {
                let refused = || health_through(side).is_ok_and(|read| read.failed.is_some());
                let came = comes_inside(Duration::from_secs(fed_s), refused);
                let end = now_ms();
                let answer = |id: &str| match side.call(&post("/v1/intake", &event(id))) {
                    Ok((code, body)) => format!(
                        "{code} with {} bytes {:?}",
                        body.len(),
                        String::from_utf8_lossy(&body)
                    ),
                    Err(cause) => cause,
                };
                let (new, repeat) = (answer("end-probe-new"), answer("end-0"));
                let status = word_through(side, "status", None);
                let said = format!(
                    "the document named a failed append: {came}, {} ms behind the feed's start; \
                     a post of a new key then answered {new}; a repeat of the feed's first key \
                     answered {repeat}; the health file {}; the document: {}; the status through \
                     the endpoint: {:?}",
                    end.saturating_sub(began),
                    health_of(root),
                    document_line(side),
                    status.map(|said| (said.exit, said.out, said.err))
                );
                wait_until(end + for_s * 1_000);
                let status = word_through(side, "status", None);
                plain(format!(
                    "{said}; {for_s} s on: a post of a new key answered {}; the health file {}; the \
                     document: {}; the status through the endpoint: {:?}",
                    answer("end-probe-late"),
                    health_of(root),
                    document_line(side),
                    status.map(|said| (said.exit, said.out, said.err))
                ))
            }
            "locked" => {
                let opened = rusqlite::Connection::open(data(root).join("records/store.db"));
                let began = opened.and_then(|other| {
                    other.busy_timeout(Duration::from_secs(5))?;
                    other.execute_batch("BEGIN IMMEDIATE")?;
                    Ok(other)
                });
                let said = began
                    .as_ref()
                    .map_or_else(ToString::to_string, |_| "held".to_owned());
                lock = began.ok();
                plain(format!(
                    "a write transaction of another connection on records/store.db: {said}"
                ))
            }
            "volume" => {
                let count = knob("TOD_WATCH_WRITERS", 32);
                for nth in 0..count {
                    let path = side.dir.join(format!("noise-{nth}"));
                    writers.push(scope.spawn(move || synced(&path, extra)));
                }
                plain(format!(
                    "{count} writers that sync each 4 KiB beside the root"
                ))
            }
            "unnamed" => {
                strange = Some(scope.spawn(move || unnamed(side, rate, extra)));
                plain(format!(
                    "the feed ended; {rate} posts a second with no principal header"
                ))
            }
            "word" => {
                let killed = signalled(unit, side, KILL);
                let stand = standing_word(root);
                let (named, tries) = (now_ms(), stand.tries);
                wait_until(fault_at + knob("TOD_WATCH_WORD_MS", 8_000));
                let read = now_ms();
                let exit = released(stand);
                plain(format!(
                    "{}; `tod status` stood on the free root from {} ms to {} ms behind the kill and \
                     had ended {} ms behind it, tries={tries} exit={exit:?}",
                    killed.said,
                    named.saturating_sub(fault_at),
                    read.saturating_sub(fault_at),
                    now_ms().saturating_sub(fault_at)
                ))
            }
            "opened" => {
                let other = File::open(data(root).join("spool/spool.db"));
                let (restarted, _) = ctl(&["restart", &unit.name]);
                let hold = knob("TOD_WATCH_OPEN_MS", knob("TOD_WATCH_OPEN_S", 20) * 1_000);
                wait_until(fault_at + hold);
                let was = other.is_ok();
                drop(other);
                plain(format!(
                    "another open of spool/spool.db: {was}; a restart by the manager: {restarted}; \
                     the open closed {hold} ms on"
                ))
            }
            "held" => {
                let mark = std::env::var_os("TOD_SCRATCH_HOLD").map(PathBuf::from);
                let made = mark
                    .as_ref()
                    .is_some_and(|mark| fs::write(mark, "").is_ok());
                if again > 0 {
                    let answered = side.call(&post("/v1/intake", &event("held-again")));
                    println!("watch: fault=held the one arrival behind the mark: {answered:?}");
                    if knob("TOD_WATCH_HELD_TWO", 0) > 0 {
                        let second = side.call(&post("/v1/intake", &event("held-again-2")));
                        println!("watch: fault=held a second arrival behind the mark: {second:?}");
                    }
                }
                let limit = Duration::from_secs(60);
                let taken = mark
                    .as_ref()
                    .is_some_and(|mark| comes_inside(limit, || !mark.exists()));
                let taken_ms = now_ms().saturating_sub(fault_at);
                if again > 0 {
                    let always = std::env::var_os("TOD_SCRATCH_HOLD_ALWAYS").map(PathBuf::from);
                    let laid = always.is_some_and(|always| fs::write(always, "").is_ok());
                    println!("watch: fault=held the file that hangs every run laid: {laid}");
                    let each_s = knob("TOD_WATCH_HELD_AGAIN_EACH_S", 45);
                    for nth in 1..=again {
                        wait_until(fault_at + nth * each_s * 1_000);
                        if std::env::var_os("TOD_WATCH_BOUND").is_some() {
                            told_now(side, &format!("ahead of restart {nth}"), fault_at);
                        }
                        let from = now_ms();
                        let (restarted, _) = ctl(&["restart", &unit.name]);
                        println!(
                            "watch: fault=held restart {nth} by the manager {} ms behind the act: \
                             {restarted}, in {} ms",
                            from.saturating_sub(fault_at),
                            now_ms().saturating_sub(from)
                        );
                    }
                    bound_walk(side, unit, fault_at);
                }
                let restart_s = knob("TOD_WATCH_HELD_RESTART_S", 0);
                let restarted = (restart_s > 0).then(|| {
                    wait_until(fault_at + restart_s * 1_000);
                    let from = now_ms();
                    let (restarted, _) = ctl(&["restart", &unit.name]);
                    format!(
                        "a restart by the manager {} ms behind the act: {restarted}, in {} ms",
                        from.saturating_sub(fault_at),
                        now_ms().saturating_sub(from)
                    )
                });
                plain(format!(
                    "the mark of a held run laid: {made}; a run took it: {taken}, {taken_ms} ms \
                     behind the act; {restarted:?}"
                ))
            }
            _ => plain("no fault".to_owned()),
        };
        let then_s = knob("TOD_WATCH_THEN_S", 30);
        if fault == "modes" {
            wait_until(fault_at + then_s * 1_000);
            let killed = signalled(unit, side, KILL);
            laid.said = format!("{}; {then_s} s on: {}", laid.said, killed.said);
        }
        let lock_s = knob("TOD_WATCH_LOCK_S", 0);
        if lock_s > 0
            && let Some(held) = lock.take()
        {
            wait_until(fault_at + lock_s * 1_000);
            let ended = held.execute_batch("ROLLBACK");
            notes.push(format!(
                "the other connection's transaction ended {} ms behind the act: {}",
                now_ms().saturating_sub(fault_at),
                ended.is_ok()
            ));
        }
        wait_until(began + seconds * 1_000);
        if let Some(lock) = lock {
            let ended = lock.execute_batch("ROLLBACK");
            notes.push(format!(
                "the other connection's transaction ended: {}",
                ended.is_ok()
            ));
        }
        extra.store(true, Ordering::SeqCst);
        halt.store(true, Ordering::SeqCst);
        let fed = feeder.join().expect("the feeder ends");
        let mut more = Vec::new();
        if let Some(flood) = flood {
            let flood = flood.join().expect("the flood ends");
            notes.push(format!(
                "the flood: taken={} gave_up={} refused_tries={}",
                flood.ids.len(),
                flood.gave_up,
                flood.refused.len()
            ));
            more = flood.ids;
        }
        let repeats = repeaters
            .into_iter()
            .map(|sender| sender.join().expect("a sender ends"));
        let repeats: Vec<(u64, u64)> = repeats.collect();
        if !repeats.is_empty() {
            let taken: u64 = repeats.iter().map(|(taken, _)| taken).sum();
            let refused: u64 = repeats.iter().map(|(_, refused)| refused).sum();
            notes.push(format!("the repeats: taken={taken} refused={refused}"));
        }
        let synced: u64 = writers
            .into_iter()
            .map(|writer| writer.join().expect("a writer ends"))
            .sum();
        if fault == "volume" {
            notes.push(format!("the writers synced {synced} times"));
        }
        if let Some(strange) = strange {
            notes.push(format!(
                "the answers to the posts with no principal: {:?}",
                strange.join().expect("it ends")
            ));
        }
        done.store(true, Ordering::SeqCst);
        let looks = watcher.join().expect("the watch ends");
        Played {
            fed,
            more,
            looks,
            laid,
            notes,
        }
    })
}

fn rules_told(
    label: &str,
    fault: &str,
    looks: &[Look],
    (began, fault_at): (u64, u64),
    terms: Terms,
) {
    let on: Vec<Vec<&'static str>> = (0..looks.len()).map(|at| shows(looks, at, terms)).collect();
    let seconds = |at: u64, from: u64| format!("{:.1}", (at as f64 - from as f64) / 1_000.0);
    let warm = began + 20_000;
    let moved =
        |pair: &&[Look]| pair[1].main_pid() != pair[0].main_pid() && pair[1].main_pid() != 0;
    let moves: Vec<u64> = looks
        .windows(2)
        .filter(moved)
        .map(|pair| pair[1].at)
        .collect();
    let near = |at: u64| {
        moves
            .iter()
            .any(|moved| at + 2_000 >= *moved && at <= *moved + 5_000)
    };
    println!(
        "{label}: fault={fault} looks={} new_main_processes={} at_s={:?}",
        looks.len(),
        moves.len(),
        moves
            .iter()
            .map(|at| seconds(*at, began))
            .collect::<Vec<_>>()
    );
    let behind = looks.iter().filter(|look| look.at >= fault_at);
    if let Some(peak) = behind.max_by_key(|look| look.oldest().unwrap_or(0)) {
        let ahead = looks.iter().filter(|look| look.at < fault_at);
        println!(
            "{label}: fault={fault} the highest oldest pending age behind the fault: {:?} ms at t={} s; \
             ahead of it: {:?} ms",
            peak.oldest(),
            seconds(peak.at, fault_at),
            ahead.filter_map(Look::oldest).max()
        );
    }
    for rule in RULES {
        let shown = looks.iter().zip(&on).filter(|(_, on)| on.contains(&rule));
        let shown: Vec<u64> = shown.map(|(look, _)| look.at).collect();
        let behind: Vec<u64> = shown.iter().copied().filter(|at| *at >= fault_at).collect();
        let ahead = shown.iter().filter(|at| (warm..fault_at).contains(*at));
        let ahead: Vec<u64> = ahead.copied().collect();
        let beside = ahead.iter().filter(|at| near(**at)).count();
        let ahead: Vec<String> = ahead.iter().map(|at| seconds(*at, began)).collect();
        let first = behind
            .first()
            .map_or_else(|| "never".to_owned(), |at| seconds(*at, fault_at));
        let last = behind
            .last()
            .map_or_else(|| "-".to_owned(), |at| seconds(*at, fault_at));
        let all = looks.iter().filter(|look| look.at >= fault_at).count();
        println!(
            "{label}: fault={fault} rule={rule} first_s={first} last_s={last} looks_on={} of {all} \
             ahead_of_the_fault={} beside_a_new_main_process={beside} ahead_at_s={ahead:?}",
            behind.len(),
            ahead.len()
        );
    }
    let mut last: Option<&Vec<&'static str>> = None;
    for (look, on) in looks.iter().zip(&on) {
        let changed = last.is_none_or(|last| last != on);
        let near = look.at + 3_000 >= fault_at && look.at <= fault_at + 12_000;
        let fifth = (look.at / 1_000).is_multiple_of(10);
        if changed || near || fifth {
            println!(
                "{label}: t={} s on={on:?} {}",
                seconds(look.at, fault_at),
                look.line(began)
            );
        }
        last = Some(on);
    }
    if let Some(dir) = std::env::var_os("TOD_WATCH_KEEP") {
        let lines = looks.iter().zip(&on);
        let lines = lines.map(|(look, on)| format!("{} on={on:?}\n", look.line(began)));
        let text: String = lines.collect();
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(Path::new(&dir).join(format!("looks-{fault}.txt")), text);
    }
}

#[test]
fn the_watch_of_the_conditions_shows_one_fault_of_the_unit_inside_its_rules_seconds() {
    let label = "watch";
    if !unit_walks() || !manager() {
        return;
    }
    let fault = std::env::var("TOD_WATCH_FAULT").unwrap_or_else(|_| "none".to_owned());
    let fault = fault.as_str();
    let (rate, at_s, for_s) = (
        knob("TOD_UNIT_RATE", 30),
        knob("TOD_WATCH_AT_S", 60),
        knob("TOD_WATCH_FOR_S", 120),
    );
    let (case, held) = (Case::new("watch-root"), Case::new("watch-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    if let Some(kept) = std::env::var_os("TOD_WATCH_ROOT").map(PathBuf::from) {
        let shown = root.display().to_string();
        let by_reference = format!("cp -a --reflink=always {}/var {shown}/", kept.display());
        let copied = timed_line(&by_reference);
        let store = data(root).join("records/store.db");
        let read = timed_line(&format!("cat {} > /dev/null", store.display()));
        let from = Instant::now();
        let said = binary(root, &["status"]);
        println!(
            "{label}: the kept root copied by reference: {copied:?}; the store's file read once: \
             {read:?}; this build's `tod status <data>` by hand in {} ms: {said}",
            from.elapsed().as_millis()
        );
    } else {
        build(root, &side);
    }
    let first = side.lives().len();
    let arm = Arm {
        label,
        form: "timer",
        a_second: rate,
        seconds: at_s + for_s,
        interval_s: knob("TOD_UNIT_INTERVAL_S", 86_400),
        bound_mb: knob("TOD_UNIT_BOUND_MB", 128),
    };
    let mut settings = arm.settings();
    if let Some(mark) = std::env::var_os("TOD_SCRATCH_HOLD") {
        let mark = PathBuf::from(mark);
        settings.push(format!("Environment=TOD_SCRATCH_HOLD={}", mark.display()));
    }
    if let Some(runs) = std::env::var_os("TOD_SCRATCH_RUNS") {
        let runs = PathBuf::from(runs);
        settings.push(format!("Environment=TOD_SCRATCH_RUNS={}", runs.display()));
    }
    if let Some(always) = std::env::var_os("TOD_SCRATCH_HOLD_ALWAYS") {
        let always = PathBuf::from(always);
        settings.push(format!(
            "Environment=TOD_SCRATCH_HOLD_ALWAYS={}",
            always.display()
        ));
    }
    let terms = Terms {
        silent_ms: knob("TOD_WATCH_SILENT_S", 10) * 1_000,
        held_ms: knob("TOD_WATCH_HELD_S", 2) * 1_000,
        over: knob("TOD_WATCH_OVER", rate * 10),
    };
    println!(
        "{label}: fault={fault} a_second={rate} each_ms={} at_s={at_s} for_s={for_s} interval_s={} \
         silent_ms={} held_ms={} over={} settings={settings:?}",
        knob("TOD_WATCH_FEED_EACH_MS", 0),
        arm.interval_s,
        terms.silent_ms,
        terms.held_ms,
        terms.over
    );
    let mut unit = Unit::service(label, &settings, root, &side);
    until("the unit's first wait", Duration::from_secs(60), || {
        side.lives().len() > first && side.settled(0)
    });
    unit.planned(arm.interval_s);
    let began = now_ms();
    let played = play(fault, (root, &side, &unit), (began, rate, at_s, for_s));
    println!("{label}: fault={fault} laid: {}", played.laid.said);
    for note in &played.notes {
        println!("{label}: fault={fault} {note}");
    }
    let undone = match fault {
        "suspend" if played.laid.pid != 0 => support::signal(played.laid.pid, CONTINUE),
        "dies" => fs::remove_file(side.dir.join(DIES)).is_ok(),
        "modes" => {
            let closed = fs::Permissions::from_mode(0o700);
            fs::set_permissions(root.join("var/tod"), closed).is_ok()
        }
        "pause" => word_through(&side, "resume", None).is_ok_and(|said| said.exit == 0),
        _ => true,
    };
    unit.unplanned();
    let mut ids = played.fed.ids.clone();
    ids.extend(played.more.iter().cloned());
    let limit = Duration::from_secs(knob("TOD_WATCH_SETTLE_S", 300));
    let (settling, mut level) = (Instant::now(), false);
    while !level && settling.elapsed() < limit {
        std::thread::sleep(Duration::from_secs(1));
        let active = state_of(&unit.show()).starts_with("activ");
        level = side.settled(ids.len()) || !active;
    }
    let state = state_of(&unit.show());
    let (health, stopped) = (health_of(root), unit.stop());
    let journal = unit.journal();
    println!(
        "{label}: fault={fault} undone={undone} fed={} more={} gave_up={} refused_tries={} \
         settle_ms={} level={level} unit={state} health={health} stop_ms={stopped}",
        played.fed.ids.len(),
        played.more.len(),
        played.fed.gave_up,
        played.fed.refused.len(),
        settling.elapsed().as_millis()
    );
    let fault_at = began + at_s * 1_000;
    let fault_at = if fault == "range" {
        let fed = &played.fed;
        let end = fed.refused.first().map_or(fault_at, |(at, _)| *at);
        let last = fed.taken.iter().copied().max().unwrap_or(0);
        let mut causes: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new();
        for (at, cause) in &fed.refused {
            let seen = causes.entry(cause.as_str()).or_insert((0, *at, *at));
            *seen = (seen.0 + 1, seen.1.min(*at), seen.2.max(*at));
        }
        let causes: Vec<String> = causes
            .iter()
            .map(|(cause, (count, from, to))| {
                format!(
                    "{cause}: {count} from {} ms to {} ms behind the first",
                    from - end,
                    to - end
                )
            })
            .collect();
        println!(
            "{label}: fault={fault} the feed: answered_202={} the last 202 came {} ms behind the \
             feed's start; the first refused try {} ms behind the feed's start and {} ms behind the \
             last 202; refused tries by answer: {causes:?}; the slowest 202 took {} ms",
            fed.ids.len(),
            last.saturating_sub(began),
            end.saturating_sub(began),
            end as i64 - last as i64,
            fed.slowest
        );
        end
    } else {
        fault_at
    };
    if matches!(fault, "word" | "opened") {
        let behind = |at: u64| at as i64 - fault_at as i64;
        let lives = side.lives();
        for life in lives.iter().filter(|life| life.began + 1_000 >= fault_at) {
            println!(
                "{label}: fault={fault} a start {} ms behind the act: first_wait_ms={:?} left={:?} \
                 last_note_ms={}",
                behind(life.began),
                life.waits.first().map(|wait| wait - life.began),
                life.left,
                life.last - life.began
            );
        }
        let shut = played.fed.refused.iter().map(|(at, _)| *at);
        let shut: Vec<u64> = shut.filter(|at| *at + 1_000 >= fault_at).collect();
        println!(
            "{label}: fault={fault} refused tries behind the act: {} from {:?} ms to {:?} ms",
            shut.len(),
            shut.first().map(|at| behind(*at)),
            shut.last().map(|at| behind(*at))
        );
    }
    for (at, said) in journal
        .iter()
        .filter(|(at, _)| *at + 2_000 >= fault_at)
        .take(14)
    {
        let at = (*at as f64 - fault_at as f64) / 1_000.0;
        println!("{label}: fault={fault} journal t={at:.1} s {said}");
    }
    drop(unit);
    rules_told(label, fault, &played.looks, (began, fault_at), terms);
    let said = side.text("err");
    let mut said: Vec<&str> = said.lines().collect();
    said.dedup();
    for line in said.iter().rev().take(4).rev() {
        let line = line.replace(&root.display().to_string(), "<root>");
        println!("{label}: fault={fault} standard error: {line}");
    }
    let again = knob("TOD_WATCH_HELD_AGAIN", 0);
    if again > 0 {
        let read = || {
            let opened = stores::open_on(&data(root), tod::load::host_clock()).ok()?;
            let tasks = support::tasks(&opened.records);
            let many = tasks.iter().filter(|task| task.fencing_token.get() > 1);
            let told: Vec<String> = many
                .map(|task| {
                    format!(
                        "state={:?} fencing_token={} grants_since_step={}",
                        task.state,
                        task.fencing_token.get(),
                        task.grants_since_step
                    )
                })
                .collect();
            Some(told)
        };
        println!(
            "{label}: fault={fault} behind the unit's stop, the tasks granted more than once: {:?}",
            read()
        );
        let always = std::env::var_os("TOD_SCRATCH_HOLD_ALWAYS").map(PathBuf::from);
        let lifted = always.is_some_and(|always| fs::remove_file(always).is_ok());
        println!("{label}: fault={fault} the file that hangs every run removed: {lifted}");
    }
    let rows = finish(root, &side, &ids, label);
    println!(
        "{label}: fault={fault} answered_202={} events_beyond_them={}",
        ids.len(),
        rows.events.saturating_sub(ids.len())
    );
    let sound = rows.faults.iter().all(|count| *count == 0);
    assert!(
        again > 0 || (sound && rows.events >= ids.len() && rows.events == rows.done),
        "{label}: the rows: {}",
        rows.line()
    );
    if let Some(keep) = std::env::var_os("TOD_WATCH_KEEP_ROOT") {
        println!(
            "{label}: the stopped root: {}; the spool: {:?}",
            binary(root, &["status"]),
            spool_told(root, label)
        );
        let text = format!("{}\n{}\n", root.display(), held.root().display());
        fs::write(keep, text).expect("the kept root is named");
        return;
    }
    case.finish();
    held.finish();
}

#[test]
fn a_pause_through_the_endpoint_over_a_store_compartment_with_a_second_name_names_no_cause() {
    let label = "linked";
    if !unit_walks() {
        return;
    }
    let (case, held) = (Case::new("linked-root"), Case::new("linked-side"));
    let root = case.root();
    let side = Side::new(held.root(), root);
    build(root, &side);
    println!(
        "{label}: a first pause on the stopped root: {}",
        binary(root, &["pause"])
    );
    println!("{label}: its resume: {}", binary(root, &["resume"]));
    let file = data(root).join("blobs/ffffffffffffffffffffffffffffffff.db");
    let names =
        || fs::metadata(&file).map_or(0, |read| std::os::unix::fs::MetadataExt::nlink(&read));
    let said = |word: &str| match word_through(&side, word, None) {
        Ok(said) => format!(
            "exit={} out={:?} err={:?}",
            said.exit,
            said.out.first(),
            said.err
        ),
        Err(cause) => format!("no answer: {cause}"),
    };
    let document = || health_through(&side).map_or_else(|cause| cause, |read| read.line());
    let orders = [
        "the link ahead of the start",
        "the link behind the start",
        "the link behind a pause of this service",
    ];
    for order in orders {
        let second = held.root().join("copy.db");
        let ahead = order.ends_with("ahead of the start");
        if ahead {
            fs::hard_link(&file, &second).expect("a second name");
        }
        let lines = side.lines();
        let process = Lives(Some(plain(root, &side)));
        until("the start line", Duration::from_secs(60), || {
            side.lines() > lines
        });
        if order.ends_with("of this service") {
            println!(
                "{label}: {order}: a pause ahead of the link: {}",
                said("pause")
            );
            println!("{label}: {order}: its resume: {}", said("resume"));
        }
        if !ahead {
            fs::hard_link(&file, &second).expect("a second name");
        }
        println!(
            "{label}: {order}: names={} status: {}",
            names(),
            said("status")
        );
        println!(
            "{label}: {order}: names={} pause: {}",
            names(),
            said("pause")
        );
        println!("{label}: {order}: the document: {}", document());
        println!("{label}: {order}: the health file: {}", health_of(root));
        println!("{label}: {order}: a second pause: {}", said("pause"));
        fs::remove_file(&second).expect("the second name is removed");
        println!(
            "{label}: {order}: names={} pause again: {}",
            names(),
            said("pause")
        );
        println!("{label}: {order}: resume: {}", said("resume"));
        println!("{label}: {order}: the document: {}", document());
        process.end();
    }
    case.finish();
    held.finish();
}

fn lease_named(dir: &Path, pid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Ok(meta) = fs::metadata(dir) else {
        return false;
    };
    let dev = meta.dev();
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
    let named = format!("{major:02x}:{minor:02x}:{}", meta.ino());
    let table = fs::read_to_string("/proc/locks").unwrap_or_default();
    table.lines().any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let holder = fields.get(4).and_then(|holder| holder.parse::<u32>().ok());
        fields.get(5) == Some(&named.as_str()) && holder == Some(pid)
    })
}

struct Standing {
    word: std::process::Child,
    reader: std::io::PipeReader,
    tries: u32,
}

fn standing_word(root: &Path) -> Standing {
    for tries in 1..=400 {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        support::fill(&writer);
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg("status").arg(data(root));
        command
            .stdin(Stdio::null())
            .stdout(writer)
            .stderr(Stdio::null());
        let mut word = command.spawn().expect("the word runs");
        drop(command);
        let from = Instant::now();
        while from.elapsed() < Duration::from_secs(2) {
            if lease_named(&data(root), word.id()) {
                return Standing {
                    word,
                    reader,
                    tries,
                };
            }
            if word.try_wait().expect("the word's state").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let _ = word.kill();
        let _ = word.wait();
    }
    panic!("a word stands on the root inside 400 tries");
}

fn released(standing: Standing) -> Option<i32> {
    let Standing {
        mut word,
        mut reader,
        ..
    } = standing;
    let mut sink = Vec::new();
    let _ = reader.read_to_end(&mut sink);
    word.wait().ok().and_then(|status| status.code())
}

#[test]
fn a_start_beside_a_word_that_holds_the_lease_waits_for_it_up_to_a_bound() {
    let label = "lease";
    if std::env::var_os("TOD_LEASE_WALK").is_none() {
        return;
    }
    let holds = std::env::var("TOD_LEASE_HOLDS_MS");
    let holds = holds.unwrap_or_else(|_| "0,100,500,1000,1500,1900,2100,2300,3000,5000".to_owned());
    let holds: Vec<u128> = holds
        .split(',')
        .filter_map(|hold| hold.parse().ok())
        .collect();
    let rounds = knob("TOD_LEASE_ROUNDS", 3);
    let (case, held) = (Case::new("lease-root"), Case::new("lease-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    build(root, &side);
    let shown = root.display().to_string();
    let mut ids = Vec::new();
    let mut arrival = |process: std::process::Child, id: String| {
        let answered = side.call(&post("/v1/intake", &event(&id)));
        let taken = matches!(answered, Ok((202, _)));
        std::thread::sleep(Duration::from_millis(300));
        let rested = (0..400).any(|_| {
            std::thread::sleep(POLL);
            at_rest(&side)
        });
        ended_by_term(process);
        if taken {
            ids.push(id);
        }
        (taken, rested)
    };
    for hold in &holds {
        for round in 0..rounds {
            let mut standing = (*hold > 0).then(|| standing_word(root));
            let tries = standing.as_ref().map_or(0, |standing| standing.tries);
            let (lines, lives, said) = (side.lines(), side.lives().len(), side.text("err").len());
            let from = Instant::now();
            let mut process = plain(root, &side);
            let mut files: Vec<(u128, String)> = Vec::new();
            let (mut freed, mut exit, mut up, mut end) = (None, None, None, None);
            while up.is_none() && end.is_none() {
                let at = from.elapsed().as_millis();
                assert!(at < 30_000, "{label}: the start came up or ended");
                if at >= *hold
                    && let Some(word) = standing.take()
                {
                    exit = released(word);
                    freed = Some((at, from.elapsed().as_millis()));
                }
                let file = health_of(root);
                if files.last().is_none_or(|(_, last)| *last != file) {
                    files.push((at, file));
                }
                if side.lines() > lines {
                    up = Some(from.elapsed().as_millis());
                } else if support::process_state(process.id()) == 'Z' {
                    end = Some(from.elapsed().as_millis());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            if let Some(word) = standing.take() {
                let wait = Duration::from_millis(u64::try_from(*hold).unwrap_or(0));
                std::thread::sleep(wait.saturating_sub(from.elapsed()));
                let at = from.elapsed().as_millis();
                exit = released(word);
                freed = Some((at, from.elapsed().as_millis()));
            }
            let life = side.lives().into_iter().nth(lives);
            let noted = life.map(|life| {
                let first = life.waits.first().map(|wait| wait - life.began);
                (first, life.left, life.last - life.began)
            });
            let err = side.text("err");
            let err = err
                .get(said..)
                .unwrap_or("")
                .trim_end()
                .replace(&shown, "<root>");
            let file = health_of(root);
            let id = format!("lease-{hold}-{round}");
            let (code, next_ms, (taken, rested)) = if up.is_some() {
                (None, None, arrival(process, id))
            } else {
                let status = process.wait().expect("the ended start is reaped");
                let again = Instant::now();
                let process = start(root, &side);
                let next = again.elapsed().as_millis();
                (status.code(), Some(next), arrival(process, id))
            };
            println!(
                "{label}: hold_ms={hold} round={round} word_tries={tries} word_exit={exit:?} \
                 freed_ms={freed:?} up_ms={up:?} end_ms={end:?} end_code={code:?} notes={noted:?} \
                 file_at_end={file} files={files:?} err={err:?} next_start_ms={next_ms:?} \
                 arrival_202={taken} rested={rested}"
            );
            assert!(
                end.is_none() || code == Some(1),
                "{label}: a start that ends does so at status 1: {code:?}"
            );
        }
    }
    let rows = finish(root, &side, &ids, label);
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
}

fn stopped_status(root: &Path) -> (Option<i32>, Vec<String>) {
    let (code, lines, _) = stopped_word(root);
    (code, lines)
}

fn stopped_word(root: &Path) -> (Option<i32>, Vec<String>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("status").arg(data(root)).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let lines = text.lines().map(str::to_owned).collect();
    let err = String::from_utf8_lossy(&output.stderr);
    let err = err
        .trim_end()
        .replace(&root.display().to_string(), "<root>");
    (output.status.code(), lines, err)
}

#[test]
fn a_start_beside_another_open_of_a_store_file_ends_with_a_line_that_names_the_file() {
    let label = "opened";
    if std::env::var_os("TOD_OPENED_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("opened-root"), Case::new("opened-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    build(root, &side);
    let shown = root.display().to_string();
    let mut ids: Vec<String> = Vec::new();
    let mut taken = |id: String| {
        let process = start(root, &side);
        let answered = side.call(&post("/v1/intake", &event(&id)));
        let good = matches!(answered, Ok((202, _)));
        std::thread::sleep(Duration::from_millis(300));
        let rested = (0..400).any(|_| {
            std::thread::sleep(POLL);
            at_rest(&side)
        });
        ended_by_term(process);
        if good {
            ids.push(id);
        }
        good && rested
    };
    assert!(
        taken("opened-first".to_owned()),
        "{label}: the first arrival"
    );
    let mut found = Vec::new();
    support::files_under(&data(root), &mut found);
    found.sort();
    for (nth, path) in found.iter().enumerate() {
        let name = path.strip_prefix(data(root)).unwrap_or(path);
        let name = name.display().to_string();
        let size = fs::metadata(path).map_or(0, |meta| meta.len());
        let other = File::open(path).expect("another open of the file");
        let (word, out, word_err) = stopped_word(root);
        let (lines, said) = (side.lines(), side.text("err").len());
        let from = Instant::now();
        let mut process = plain(root, &side);
        let (mut up, mut end) = (None, None);
        while up.is_none() && end.is_none() {
            let at = from.elapsed().as_millis();
            assert!(at < 30_000, "{label}: the start came up or ended");
            if side.lines() > lines {
                up = Some(at);
            } else if support::process_state(process.id()) == 'Z' {
                end = Some(at);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let file = health_of(root);
        let code = if up.is_some() {
            ended_by_term(process);
            None
        } else {
            let status = process.wait().expect("the ended start is reaped");
            status.code()
        };
        let err = side.text("err");
        let err = err.get(said..).unwrap_or("").trim_end();
        let err = err.replace(&shown, "<root>");
        drop(other);
        let (after, _, after_err) = stopped_word(root);
        let good = taken(format!("opened-{nth}"));
        println!(
            "{label}: file={name} bytes={size} beside the open: status code={word:?} lines={} \
             err={word_err:?}; a start up_ms={up:?} end_ms={end:?} code={code:?} health={file} \
             err={err:?}; behind the close: status code={after:?} err={after_err:?}, a start with \
             one arrival good={good}",
            out.len()
        );
    }
    let rows = finish(root, &side, &ids, label);
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
}

fn number_in(lines: &[String], line: &str, name: &str) -> Option<u64> {
    let found = lines.iter().find(|one| one.starts_with(line))?;
    let mut words = found.split_whitespace();
    let word = words.find_map(|word| word.strip_prefix(name))?;
    word.parse().ok()
}

fn stored_counts(root: &Path) -> (u64, u64, u64, u64) {
    let spool = tod_intake_spool::IntakeSpool::open(&data(root).join("spool"));
    let spool = spool.expect("the stopped root's spool opens");
    let source = support::source();
    let last = spool.last(&source).expect("the spool's last position");
    let acked = spool.acked(&source).expect("the spool's acknowledged");
    drop(spool);
    let opened = stores::open_on(&data(root), tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records).len() as u64;
    (last.get() % RANGE, last.get(), acked.get(), events)
}

fn burst_of(
    side: &Side,
    tag: &str,
    count: u64,
    taken: &std::sync::atomic::AtomicU64,
) -> Vec<String> {
    let next = std::sync::atomic::AtomicU64::new(0);
    let send = || {
        let mut ids = Vec::new();
        loop {
            let nth = next.fetch_add(1, Ordering::SeqCst);
            if nth >= count {
                break;
            }
            let id = format!("{tag}-{nth}");
            let answered = side.call(&post("/v1/intake", &event(&id)));
            if matches!(answered, Ok((202, _))) {
                taken.fetch_add(1, Ordering::SeqCst);
                ids.push(id);
            }
        }
        ids
    };
    std::thread::scope(|scope| {
        let senders: Vec<_> = (0..8).map(|_| scope.spawn(send)).collect();
        let ended = senders
            .into_iter()
            .flat_map(|sender| sender.join().expect("a sender ends"));
        ended.collect()
    })
}

#[test]
fn the_unread_count_of_a_stopped_root_is_the_deliveries_that_the_loop_has_yet_to_take_in() {
    let label = "unread";
    if std::env::var_os("TOD_UNREAD_WALK").is_none() {
        return;
    }
    let burst = knob("TOD_UNREAD_BURST", 400);
    let (case, held) = (Case::new("unread-root"), Case::new("unread-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    build(root, &side);
    let zero = || std::sync::atomic::AtomicU64::new(0);
    let (mut ids, mut wrong): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let spool_line = |lines: &[String]| {
        let found = lines.iter().find(|line| line.starts_with("spool "));
        found.cloned().unwrap_or_default()
    };
    for (nth, row) in ["rest", "locked", "burst", "paused", "locked"]
        .into_iter()
        .enumerate()
    {
        let mut process = start(root, &side);
        let warm = burst_of(&side, &format!("warm-{nth}"), 20, &zero());
        assert_eq!(warm.len(), 20, "{label}: the warm arrivals are taken");
        ids.extend(warm);
        until("the warm arrivals end", Duration::from_secs(120), || {
            side.settled(ids.len()) && at_rest(&side)
        });
        let lock = (row == "locked").then(|| {
            let path = data(root).join("records/store.db");
            let other = rusqlite::Connection::open(path).expect("another connection");
            other
                .busy_timeout(Duration::from_secs(5))
                .expect("its timeout");
            other
                .execute_batch("BEGIN IMMEDIATE")
                .expect("its write transaction");
            other
        });
        if row == "paused" {
            let said = word_through(&side, "pause", None);
            assert!(said.is_ok_and(|said| said.exit == 0), "{label}: the pause");
        }
        let posted = if row == "rest" { 0 } else { burst };
        let (got, tag) = (zero(), format!("{row}-{nth}"));
        let taken = std::thread::scope(|scope| {
            let sender = scope.spawn(|| burst_of(&side, &tag, posted, &got));
            if row == "burst" {
                while got.load(Ordering::SeqCst) < posted / 2 && !sender.is_finished() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                process.kill().expect("the kill inside the burst");
            }
            sender.join().expect("the senders end")
        });
        match row {
            "rest" => ended_by_term(process),
            "paused" => {
                let stored = |_| {
                    std::thread::sleep(POLL);
                    let read = health_through(&side).ok();
                    read.is_some_and(|read| read.pending == Some(posted))
                };
                let all = (0..600).any(stored);
                println!("{label}: row={row} the document read pending={posted}: {all}");
                ended_by_term(process);
            }
            _ => {
                if row == "locked" {
                    std::thread::sleep(Duration::from_secs(1));
                    process.kill().expect("the kill behind the burst");
                }
                let _ = process.wait();
            }
        }
        if let Some(lock) = lock {
            let ended = lock.execute_batch("ROLLBACK");
            println!(
                "{label}: row={row} the other connection's transaction ended: {}",
                ended.is_ok()
            );
        }
        let (code, lines) = stopped_status(root);
        let unread = number_in(&lines, "spool ", "unread=");
        let position = number_in(&lines, "source=", "position=");
        let pending = number_in(&lines, "source=", "pending=");
        let (appended, last, acked, events) = stored_counts(root);
        let truth = appended.saturating_sub(events);
        println!(
            "{label}: row={row} nth={nth} posted={posted} answered_202={} status_code={code:?} \
             unread={unread:?} position={position:?} pending={pending:?}; the stores: \
             appended={appended} last={last} acked={acked} events={events} \
             appended_less_events={truth}; {}",
            taken.len(),
            spool_line(&lines)
        );
        if nth < 2 {
            println!("{label}: row={row} the word's lines: {lines:?}");
        }
        if unread != Some(truth) {
            wrong.push(format!("{row}-{nth}: unread={unread:?} against {truth}"));
        }
        ids.extend(taken);
        let process = start(root, &side);
        let said = word_through(&side, "status", None);
        let said = said.map(|said| spool_line(&said.out));
        println!("{label}: row={row} behind the next start the endpoint's status reads {said:?}");
        if row == "paused" {
            let said = word_through(&side, "resume", None);
            assert!(said.is_ok_and(|said| said.exit == 0), "{label}: the resume");
        }
        let drained = until("the root drains", Duration::from_secs(240), || {
            side.settled(ids.len()) && at_rest(&side)
        });
        ended_by_term(process);
        let (code, lines) = stopped_status(root);
        let unread = number_in(&lines, "spool ", "unread=");
        let (appended, _, _, events) = stored_counts(root);
        println!(
            "{label}: row={row} nth={nth} drained_ms={drained} status_code={code:?} unread={unread:?} \
             appended={appended} events={events}; {}",
            spool_line(&lines)
        );
        if unread != Some(0) {
            wrong.push(format!("{row}-{nth}: unread={unread:?} behind the drain"));
        }
    }
    let rows = rows(root, &ids);
    println!(
        "{label}: answered_202={} rows {} wrong={wrong:?}",
        ids.len(),
        rows.line()
    );
    let sound = rows.faults.iter().all(|count| *count == 0);
    assert!(
        sound && rows.events >= ids.len() && rows.events == rows.done,
        "{label}: the rows: {}",
        rows.line()
    );
    assert!(wrong.is_empty(), "{label}: {wrong:?}");
    case.finish();
    held.finish();
}

fn ended_by_the_notes(side: &Side) -> u64 {
    use std::io::{Seek, SeekFrom};

    let Ok(mut notes) = File::open(side.dir.join("notes")) else {
        return 0;
    };
    let length = notes.metadata().map_or(0, |meta| meta.len());
    let _ = notes.seek(SeekFrom::Start(length.saturating_sub(16_384)));
    let mut tail = Vec::new();
    let _ = notes.read_to_end(&mut tail);
    let tail = String::from_utf8_lossy(&tail);
    let ended = |line: &str| {
        let mut fields = line.split(' ').skip(1);
        let named = fields.next() == Some("ended");
        let count = fields.next().and_then(|count| count.parse::<u64>().ok());
        count.filter(|_| named)
    };
    tail.lines().rev().find_map(ended).unwrap_or(0)
}

#[test]
fn a_root_grows_to_a_count_of_arrivals_through_the_listener_and_is_kept() {
    let label = "grown";
    let Some(kept) = std::env::var_os("TOD_GROWN_KEEP").map(PathBuf::from) else {
        return;
    };
    let count = knob("TOD_GROWN_COUNT", 524_288);
    let (ahead, chunk) = (knob("TOD_GROWN_AHEAD", 384), knob("TOD_GROWN_CHUNK", 128));
    let (case, held) = (Case::new("grown-root"), Case::new("grown-side"));
    let root = case.root();
    let tag = std::env::var("TOD_GROWN_TAG").unwrap_or_else(|_| "g".to_owned());
    let from_kept = std::env::var_os("TOD_GROWN_ROOT").map(PathBuf::from);
    if let Some(from) = &from_kept {
        let by_reference = format!(
            "cp -a --reflink=always {}/var {}/",
            from.display(),
            root.display()
        );
        assert!(
            shell(&by_reference),
            "{label}: the kept root is copied by reference"
        );
        let opened = Instant::now();
        let said = binary(root, &["status"]);
        println!(
            "{label}: the kept root copied by reference; this build's status on the stopped root \
             in {} ms: {said}",
            opened.elapsed().as_millis()
        );
    }
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let process = start(root, &side);
    let taken = std::sync::atomic::AtomicU64::new(0);
    let (began, mut asked, mut marked) = (Instant::now(), 0_u64, 0_u64);
    let mut ids: Vec<String> = Vec::new();
    while asked < count {
        let now = chunk.min(count - asked);
        ids.extend(burst_of(&side, &format!("{tag}{asked}"), now, &taken));
        asked += now;
        let from = Instant::now();
        while (ids.len() as u64).saturating_sub(ended_by_the_notes(&side)) > ahead {
            assert!(
                from.elapsed() < Duration::from_secs(600),
                "{label}: the service ends tasks behind {asked} posts"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        if asked / 8_192 > marked {
            marked = asked / 8_192;
            println!(
                "{label}: asked={asked} taken={} ended={} at_s={}",
                ids.len(),
                ended_by_the_notes(&side),
                began.elapsed().as_secs()
            );
        }
    }
    let all = ids.len() as u64;
    until("each arrival ends", Duration::from_secs(900), || {
        ended_by_the_notes(&side) >= all
    });
    until("the service rests", Duration::from_secs(120), || {
        at_rest(&side)
    });
    let document = health_through(&side).map(|read| read.line());
    println!(
        "{label}: asked={asked} taken={all} in {} s; the document: {document:?}",
        began.elapsed().as_secs()
    );
    ended_by_term(process);
    let text = format!("{}\n{}\n{all}\n", root.display(), held.root().display());
    fs::write(&kept, text).expect("the kept root is named");
    let mut found = Vec::new();
    support::files_under(&data(root), &mut found);
    found.sort();
    for path in &found {
        let name = path.strip_prefix(data(root)).unwrap_or(path);
        let size = fs::metadata(path).map_or(0, |meta| meta.len());
        println!("{label}: file={} bytes={size}", name.display());
    }
    println!("{label}: status {}", status_of(root));
    let rows = rows(root, &ids);
    println!("{label}: rows {}", rows.line());
    let sound = rows.faults.iter().all(|count| *count == 0) && rows.events >= ids.len();
    let whole = if from_kept.is_some() {
        sound
    } else {
        rows.whole(ids.len())
    };
    assert!(whole, "{label}: the rows: {}", rows.line());
}

struct Tried {
    up: Option<u128>,
    end: Option<u128>,
    code: Option<i32>,
    err: String,
    health: String,
    process: Option<std::process::Child>,
}

impl Tried {
    fn line(&self) -> String {
        format!(
            "up_ms={:?} end_ms={:?} code={:?} health={} err={:?}",
            self.up, self.end, self.code, self.health, self.err
        )
    }

    fn stop(self) {
        if let Some(process) = self.process {
            ended_by_term(process);
        }
    }
}

fn tried(root: &Path, side: &Side) -> Tried {
    tried_within(root, side, 60_000)
}

static START_TRACED: AtomicBool = AtomicBool::new(false);

fn tried_within(root: &Path, side: &Side, limit_ms: u128) -> Tried {
    let shown = root.display().to_string();
    let (lines, said) = (side.lines(), side.text("err").len());
    let from = Instant::now();
    let mut process = plain(root, side);
    if let Some(dir) =
        std::env::var_os("TOD_START_TRACE").filter(|_| START_TRACED.load(Ordering::SeqCst))
    {
        let _ = fs::create_dir_all(&dir);
        let to = Path::new(&dir).join(format!("start-{}.strace", now_ms()));
        let mut trace = Command::new("strace");
        trace.args(["-f", "-ttt", "-T", "-o"]).arg(to);
        trace.arg("-p").arg(process.id().to_string());
        trace
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = trace.spawn();
    }
    let (mut up, mut end) = (None, None);
    while up.is_none() && end.is_none() {
        let at = from.elapsed().as_millis();
        assert!(at < limit_ms, "the start came up or ended");
        if side.lines() > lines {
            up = Some(at);
        } else if support::process_state(process.id()) == 'Z' {
            end = Some(at);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if up.is_some() {
        std::thread::sleep(Duration::from_millis(300));
        if support::process_state(process.id()) == 'Z' {
            end = Some(from.elapsed().as_millis());
        }
    }
    let health = health_of(root);
    let (code, process) = if end.is_some() {
        let status = process.wait().expect("the ended start is reaped");
        (status.code(), None)
    } else {
        (None, Some(process))
    };
    let err = side.text("err");
    let err = err.get(said..).unwrap_or("").trim_end();
    Tried {
        up,
        end,
        code,
        err: err.replace(&shown, "<root>"),
        health,
        process,
    }
}

fn word_on(root: &Path, word: &str, task: Option<&str>) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg(word).arg(data(root)).stdin(Stdio::null());
    if let Some(task) = task {
        command.arg(task);
    }
    for name in ["TOD_FRONT_FOR", "TOD_FRONT", "TOD_FRONT_REGION"] {
        command.env_remove(name);
    }
    let output = command.output().expect("the built binary runs");
    let out = String::from_utf8_lossy(&output.stdout);
    let err = String::from_utf8_lossy(&output.stderr);
    let err = err
        .trim_end()
        .replace(&root.display().to_string(), "<root>");
    format!(
        "{word}: code={:?} lines={} err={err:?}",
        output.status.code(),
        out.lines().count()
    )
}

const NO_TASK: &str = "00000000000000000000000000000001";

fn four_words(root: &Path) -> String {
    let words = [
        word_on(root, "status", None),
        word_on(root, "pause", None),
        word_on(root, "resume", None),
        word_on(root, "cancel", Some(NO_TASK)),
    ];
    words.join("; ")
}

fn prints(dir: &Path) -> Vec<(String, u64, u64)> {
    use std::hash::{Hash, Hasher};

    let mut found = Vec::new();
    if dir.is_dir() {
        support::files_under(dir, &mut found);
    }
    found.sort();
    let print = |path: &PathBuf| {
        let bytes = fs::read(path).unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        let name = path.strip_prefix(dir).unwrap_or(path);
        (
            name.display().to_string(),
            bytes.len() as u64,
            hasher.finish(),
        )
    };
    found.iter().map(print).collect()
}

fn names_in(dir: &Path) -> Vec<String> {
    let listed = support::listing(dir).into_iter();
    listed.map(|(name, _)| name).collect()
}

fn events_in(root: &Path) -> Option<usize> {
    let read = || {
        let opened = stores::open_on(&data(root), tod::load::host_clock()).ok()?;
        Some(support::events(&opened.records).len())
    };
    std::panic::catch_unwind(read).ok().flatten()
}

fn shell(line: &str) -> bool {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(line).stdin(Stdio::null());
    command.status().is_ok_and(|status| status.success())
}

fn one_arrival(root: &Path, side: &Side, id: &str, ids: &mut Vec<String>) -> bool {
    let process = start(root, side);
    let answered = side.call(&post("/v1/intake", &event(id)));
    let good = matches!(answered, Ok((202, _)));
    std::thread::sleep(Duration::from_millis(300));
    let rested = (0..400).any(|_| {
        std::thread::sleep(POLL);
        at_rest(side)
    });
    ended_by_term(process);
    if good {
        ids.push(id.to_owned());
    }
    good && rested
}

fn laid(entry: &Path, kind: &str) {
    match kind {
        "file" => fs::write(entry, "").expect("the entry is laid"),
        "text" => fs::write(entry, "a put-back by hand\n").expect("the entry is laid"),
        "directory" => fs::create_dir(entry).expect("the entry is laid"),
        "link-to-nowhere" => {
            std::os::unix::fs::symlink("nowhere", entry).expect("the entry is laid");
        }
        _ => std::os::unix::fs::symlink("data", entry).expect("the entry is laid"),
    }
}

fn lifted(entry: &Path) {
    let kind = fs::symlink_metadata(entry).expect("the entry stands");
    if kind.is_dir() {
        fs::remove_dir(entry).expect("the entry is taken away");
    } else {
        fs::remove_file(entry).expect("the entry is taken away");
    }
}

#[test]
fn a_put_back_by_hand_keeps_each_start_and_word_off_the_root_while_its_entry_stands() {
    let label = "restore";
    if std::env::var_os("TOD_RESTORE_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("restore-root"), Case::new("restore-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    build(root, &side);
    let (tod, entry) = (root.join("var/tod"), root.join("var/tod/restoring"));
    let shown = |path: &Path| path.display().to_string();
    let mut ids: Vec<String> = Vec::new();
    let before = knob("TOD_RESTORE_BEFORE", 400);
    {
        let process = start(root, &side);
        let taken = std::sync::atomic::AtomicU64::new(0);
        ids.extend(burst_of(&side, "copied", before, &taken));
        let all = ids.len() as u64;
        until(
            "the arrivals of the copy end",
            Duration::from_secs(120),
            || ended_by_the_notes(&side) >= all && at_rest(&side),
        );
        ended_by_term(process);
    }
    println!("{label}: a: the root holds {} arrivals, stopped", ids.len());
    let busy = held.root().join("copy-busy");
    let busy_made = shell(&format!("cp -a {} {}", shown(&data(root)), shown(&busy)));
    assert!(busy_made, "{label}: the copy behind the feed");
    let in_busy = ids.clone();
    println!(
        "{label}: a: a copy behind the feed: logs={:?}",
        log_bytes(root)
    );

    for kind in [
        "file",
        "text",
        "directory",
        "link-to-nowhere",
        "link-to-data",
    ] {
        let (files, names) = (prints(&data(root)), names_in(&tod));
        laid(&entry, kind);
        let start = tried(root, &side);
        let words = four_words(root);
        let same = prints(&data(root)) == files;
        let mut listed = names_in(&tod);
        listed.retain(|name| name != "restoring");
        println!(
            "{label}: a: entry={kind}: a start {}; the words: {words}; files_under_data_unchanged={same} \
             names_unchanged={}",
            start.line(),
            listed == names
        );
        start.stop();
        lifted(&entry);
        let word = word_on(root, "status", None);
        let good = one_arrival(root, &side, &format!("behind-{kind}"), &mut ids);
        println!(
            "{label}: a: entry={kind} taken away: {word}; a start with one arrival good={good}"
        );
    }

    {
        let process = start(root, &side);
        let free = word_on(root, "status", None);
        laid(&entry, "file");
        let answered = side.call(&post("/v1/intake", &event("beside-live")));
        let taken = matches!(answered, Ok((202, _)));
        if taken {
            ids.push("beside-live".to_owned());
        }
        std::thread::sleep(Duration::from_millis(300));
        let rested = (0..400).any(|_| {
            std::thread::sleep(POLL);
            at_rest(&side)
        });
        let through = word_through(&side, "status", None).map(|said| said.exit);
        let words = four_words(root);
        println!(
            "{label}: b: beside a running service: with no entry {free}; the entry laid: an arrival \
             202={taken} handled={rested}; status through the endpoint exit={through:?}; the binary: \
             {words}; health={}",
            health_of(root)
        );
        ended_by_term(process);
        let start = tried(root, &side);
        println!(
            "{label}: b: behind the stop, the entry standing: a start {}",
            start.line()
        );
        start.stop();
        lifted(&entry);
        let good = one_arrival(root, &side, "behind-live", &mut ids);
        println!("{label}: b: the entry taken away: a start with one arrival good={good}");
    }

    let copy = held.root().join("copy-data");
    let retired = held.root().join("retired-data");
    let copied = shell(&format!("cp -a {} {}", shown(&data(root)), shown(&copy)));
    assert!(copied, "{label}: the copy of the stopped root");
    let in_copy = ids.clone();
    let last = knob("TOD_RESTORE_LAST", 40);
    {
        let process = start(root, &side);
        let taken = std::sync::atomic::AtomicU64::new(0);
        ids.extend(burst_of(&side, "last", last, &taken));
        until("the last arrivals end", Duration::from_secs(120), || {
            ended_by_the_notes(&side) >= last && at_rest(&side)
        });
        ended_by_term(process);
    }
    let late = held.root().join("copy-late");
    let late_made = shell(&format!("cp -a {} {}", shown(&data(root)), shown(&late)));
    assert!(late_made, "{label}: the copy behind the last start");
    let in_late = ids.clone();
    println!(
        "{label}: c: a copy behind a start that took {last} arrivals: logs={:?}",
        log_bytes(root)
    );
    let mut lost: Vec<String> = Vec::new();
    for nth in 0..3 {
        let id = format!("behind-the-copy-{nth}");
        let good = one_arrival(root, &side, &id, &mut lost);
        assert!(good, "{label}: an arrival behind the copy");
    }
    let step = |name: &str| {
        let start = tried(root, &side);
        let line = start.line();
        start.stop();
        println!(
            "{label}: c: {name}: a start {line}; {}; names={:?}",
            word_on(root, "status", None),
            names_in(&tod)
        );
    };
    laid(&entry, "file");
    step("1 the entry laid");
    fs::rename(data(root), &retired).expect("data is moved away");
    step("2 data moved away");
    let again = shell(&format!("cp -a {} {}", shown(&copy), shown(&data(root))));
    assert!(again, "{label}: the copy is laid");
    step("3 the copy laid");
    lifted(&entry);
    println!(
        "{label}: c: 4 the entry taken away: {}",
        word_on(root, "status", None)
    );
    ids = in_copy.clone();
    let good = one_arrival(root, &side, "behind-the-put-back", &mut ids);
    let held_rows = rows(root, &ids);
    let gone = rows(root, &lost);
    println!(
        "{label}: c: a start with one arrival good={good}; rows {}; of {} arrivals behind the copy \
         missing={}",
        held_rows.line(),
        lost.len(),
        gone.faults[4]
    );
    assert!(held_rows.whole(ids.len()), "{label}: c: the rows");

    let kills = knob("TOD_RESTORE_KILLS", 40);
    let whole = prints(&copy);
    let bytes: u64 = whole.iter().map(|(_, size, _)| size).sum();
    let from = Instant::now();
    let timed = shell(&format!(
        "cp -a {} {}",
        shown(&copy),
        shown(&held.root().join("timed"))
    ));
    let copy_micros = u64::try_from(from.elapsed().as_micros()).unwrap_or(u64::MAX);
    assert!(timed, "{label}: the timed copy");
    let copy_logs: Vec<(&str, u64)> = whole
        .iter()
        .filter(|(name, _, _)| name.ends_with("-wal"))
        .map(|(name, size, _)| (name.as_str(), *size))
        .collect();
    println!(
        "{label}: d: the copy: files={} bytes={bytes} logs={copy_logs:?} a whole cp -a took \
         {copy_micros} us",
        whole.len()
    );
    laid(&entry, "file");
    let aside = held.root().join("aside-data");
    fs::rename(data(root), &aside).expect("data is moved away");
    let mut classes: BTreeMap<String, u64> = BTreeMap::new();
    for round in 0..kills {
        if data(root).exists() {
            fs::remove_dir_all(data(root)).expect("the cut copy is removed");
        }
        let mut cp = Command::new("cp");
        cp.arg("-a").arg(&copy).arg(data(root)).stdin(Stdio::null());
        let mut cp = cp.spawn().expect("cp runs");
        let wait = copy_micros * (round % 20 + 1) / 16;
        std::thread::sleep(Duration::from_micros(wait));
        let _ = cp.kill();
        let ended = cp.wait().expect("cp is reaped");
        let cut = prints(&data(root));
        let full = cut.iter().filter(|file| whole.contains(file)).count();
        let laid_bytes: u64 = cut.iter().map(|(_, size, _)| size).sum();
        let with = tried(root, &side);
        let with_word = word_on(root, "status", None);
        let with_line = with.line();
        let refused_by_entry = with.err.contains("the mark of a root under restore");
        with.stop();
        lifted(&entry);
        let without_word = word_on(root, "status", None);
        let without = tried(root, &side);
        let came = without.up.is_some() && without.end.is_none();
        let without_line = without.line();
        without.stop();
        let events = events_in(root);
        laid(&entry, "file");
        let state = if ended.success() { "whole" } else { "cut" };
        let over = if came {
            format!("came up with events={events:?} of {}", in_copy.len())
        } else {
            let reason = without_line.split("health=").nth(1).unwrap_or("-");
            format!("ended: {}", reason.split(' ').next().unwrap_or("-"))
        };
        let class = format!(
            "cp={state}; the entry standing: refused_by_the_entry={refused_by_entry}; the entry \
             taken away: {over}"
        );
        *classes.entry(class).or_default() += 1;
        println!(
            "{label}: d: round={round} killed {wait} us in: cp {ended}; files whole={full} of {} \
             bytes={laid_bytes}; the entry standing: a start {with_line}; {with_word}; the entry \
             taken away: {without_word}; a start {without_line}; events={events:?}",
            whole.len()
        );
    }
    for (class, count) in &classes {
        println!("{label}: d: {count} of {kills}: {class}");
    }
    if data(root).exists() {
        fs::remove_dir_all(data(root)).expect("the cut copy is removed");
    }

    let sources = [
        ("behind one arrival", &copy, &in_copy),
        ("behind the feed", &busy, &in_busy),
        (
            "behind a start that took the last arrivals",
            &late,
            &in_late,
        ),
    ];
    let variants = [
        "whole",
        "no-log-at-all",
        "no-records-log",
        "no-blobs-log",
        "no-spool-log",
    ];
    let pairs = sources
        .iter()
        .flat_map(|source| variants.iter().map(move |variant| (source, *variant)));
    for ((taken, source, held_ids), variant) in pairs {
        let short = held
            .root()
            .join(format!("copy-{}-{variant}", held_ids.len()));
        let made = shell(&format!("cp -a {} {}", shown(source), shown(&short)));
        assert!(made, "{label}: the copy {variant}");
        let mut found = Vec::new();
        support::files_under(&short, &mut found);
        found.sort();
        let mut left_out = Vec::new();
        for path in found {
            let name = path.strip_prefix(&short).unwrap_or(&path);
            let name = name.display().to_string();
            let beside = name.ends_with("-wal") || name.ends_with("-shm");
            let chosen = match variant {
                "whole" => false,
                "no-records-log" => name.starts_with("records/"),
                "no-blobs-log" => name.starts_with("blobs/"),
                "no-spool-log" => name.starts_with("spool/"),
                _ => true,
            };
            if beside && chosen {
                let size = fs::metadata(&path).map_or(0, |meta| meta.len());
                fs::remove_file(&path).expect("a log or an index is left out");
                left_out.push((name, size));
            }
        }
        let again = shell(&format!("cp -a {} {}", shown(&short), shown(&data(root))));
        assert!(again, "{label}: the copy {variant} is laid");
        lifted(&entry);
        let word = word_on(root, "status", None);
        let start = tried(root, &side);
        let line = start.line();
        let came = start.up.is_some() && start.end.is_none();
        let rested = came
            && (0..200).any(|_| {
                std::thread::sleep(POLL);
                at_rest(&side)
            });
        let document = came.then(|| health_through(&side).map(|read| read.line()));
        start.stop();
        let events = events_in(root);
        let held_rows = events.map(|_| rows(root, held_ids).line());
        println!(
            "{label}: g: a copy taken {taken}, {variant}: left out {left_out:?}; the entry taken \
             away: {word}; a start {line}; rested={rested}; the document: {document:?}; \
             events={events:?} of {}; rows {held_rows:?}",
            held_ids.len()
        );
        laid(&entry, "file");
        fs::remove_dir_all(data(root)).expect("the laid copy is removed");
    }

    lifted(&entry);
    let free = tried(root, &side);
    let free_line = free.line();
    let built = free
        .up
        .is_some()
        .then(|| health_through(&side).map(|read| read.line()));
    free.stop();
    println!(
        "{label}: e: data absent and no entry: a start {free_line}; the document: {built:?}; \
         names={:?}; events={:?}",
        names_in(&tod),
        events_in(root)
    );
    if data(root).exists() {
        fs::remove_dir_all(data(root)).expect("the built root is removed");
    }
    let hex = "0123456789abcdef0123456789abcdef";
    let foreign = [
        ("data.old", true),
        ("data-2026-12-20", true),
        ("lost+found", true),
        ("notes.txt", false),
        ("health.json.bak", false),
        ("restoring.done", false),
        (".restoring.swp", false),
        ("setup-0123456789abcdef0123456789abcde", true),
        ("setup-0123456789ABCDEF0123456789ABCDEF", true),
    ];
    for (name, is_dir) in foreign {
        let path = tod.join(name);
        if is_dir {
            fs::create_dir(&path).expect("the name is made");
        } else {
            fs::write(&path, "").expect("the name is made");
        }
        let names = names_in(&tod);
        let start = tried(root, &side);
        let line = start.line();
        start.stop();
        let mut listed = names_in(&tod);
        listed.retain(|name| name != "health.json.new");
        println!(
            "{label}: e: data absent beside {name}: a start {line}; {}; nothing_built={}",
            word_on(root, "status", None),
            listed == names
        );
        if is_dir {
            fs::remove_dir(&path).expect("the name is removed");
        } else {
            fs::remove_file(&path).expect("the name is removed");
        }
        if data(root).exists() {
            fs::remove_dir_all(data(root)).expect("the built root is removed");
        }
    }
    let staged = tod.join(format!("setup-{hex}"));
    fs::create_dir(&staged).expect("a staging name is made");
    let start = tried(root, &side);
    println!(
        "{label}: e: data absent beside a staging name: a start {}; names={:?}",
        start.line(),
        names_in(&tod)
    );
    start.stop();
    if data(root).exists() {
        fs::remove_dir_all(data(root)).expect("the built root is removed");
    }
    fs::remove_dir(&staged).expect("the staging name is removed");
    for nth in 0..8 {
        fs::write(tod.join(format!("kept-{nth}")), "").expect("a name is made");
    }
    let start = tried(root, &side);
    println!(
        "{label}: e: data absent beside eight names: a start {}; {}",
        start.line(),
        word_on(root, "status", None)
    );
    start.stop();
    laid(&entry, "file");
    let start = tried(root, &side);
    println!(
        "{label}: e: data absent beside eight names and the entry: a start {}; {}",
        start.line(),
        word_on(root, "status", None)
    );
    start.stop();
    lifted(&entry);
    for nth in 0..8 {
        fs::remove_file(tod.join(format!("kept-{nth}"))).expect("a name is removed");
    }
    fs::rename(&aside, data(root)).expect("data is moved back");
    let good = one_arrival(root, &side, "behind-the-names", &mut ids);
    println!("{label}: e: data moved back: a start with one arrival good={good}");
    let rows = finish(root, &side, &ids, label);
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
}

fn timed_status(root: &Path) -> (u128, String) {
    let from = Instant::now();
    let said = word_on(root, "status", None);
    (from.elapsed().as_millis(), said)
}

fn deepened(side: &Side, root: &Path, depth: u64, ids: &mut Vec<String>) {
    let label = "works";
    let taken = std::sync::atomic::AtomicU64::new(0);
    let process = start(root, side);
    let paused = word_through(side, "pause", None).map(|said| said.exit);
    let grown = Instant::now();
    let more = depth.saturating_sub(ids.len() as u64);
    ids.extend(burst_of(side, &format!("deep{depth}"), more, &taken));
    let all = ids.len() as u64;
    until(
        "the take-in under the pause",
        Duration::from_secs(3_600),
        || health_through(side).is_ok_and(|read| read.pending == Some(all)),
    );
    let document = health_through(side).map(|read| read.line());
    ended_by_term(process);
    println!(
        "{label}: depth={depth} pause={paused:?} pending={all} made in {} s; the document: \
         {document:?}",
        grown.elapsed().as_secs()
    );
}

#[test]
fn a_status_over_a_deep_backlog_works_by_itself_and_a_start_beside_it_waits_or_ends() {
    let label = "works";
    if std::env::var_os("TOD_WORKS_WALK").is_none() {
        return;
    }
    let depths = std::env::var("TOD_WORKS_DEPTHS").unwrap_or_else(|_| "20000,60000".to_owned());
    let depths: Vec<u64> = depths
        .split(',')
        .filter_map(|depth| depth.parse().ok())
        .collect();
    let rounds = knob("TOD_WORKS_ROUNDS", 3);
    let kept = std::env::var_os("TOD_WORKS_ROOT").map(PathBuf::from);
    let keep = std::env::var_os("TOD_WORKS_KEEP").map(PathBuf::from);
    let case = kept.is_none().then(|| Case::new("works-root"));
    let held = Case::new("works-side");
    let made = case.as_ref().map(Case::root);
    let root = kept.as_deref().or(made).expect("a root of the case");
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    if kept.is_none() {
        build(root, &side);
    }
    let shown = root.display().to_string();
    let mut ids: Vec<String> = Vec::new();
    for depth in depths {
        if kept.is_none() {
            deepened(&side, root, depth, &mut ids);
        }
        if keep.is_some() {
            continue;
        }
        for nth in 0..3 {
            let (took, said) = timed_status(root);
            println!("{label}: depth={depth} alone nth={nth} took_ms={took} {said}");
        }
        for (word, task) in [("pause", None), ("cancel", Some(NO_TASK))] {
            let from = Instant::now();
            let said = word_on(root, word, task);
            println!(
                "{label}: depth={depth} alone took_ms={} {said}",
                from.elapsed().as_millis()
            );
        }
        let halt = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let writers: Vec<_> = (0..32)
                .map(|nth| {
                    let path = side.dir.join(format!("noise-{nth}"));
                    let halt = &halt;
                    scope.spawn(move || synced(&path, halt))
                })
                .collect();
            std::thread::sleep(Duration::from_millis(500));
            for nth in 0..3 {
                let (took, said) = timed_status(root);
                println!(
                    "{label}: depth={depth} beside 32 syncing writers nth={nth} took_ms={took} {said}"
                );
            }
            halt.store(true, Ordering::SeqCst);
            let synced: u64 = writers
                .into_iter()
                .map(|writer| writer.join().unwrap_or(0))
                .sum();
            println!("{label}: depth={depth} the writers synced {synced} blocks");
        });
        for round in 0..rounds {
            let mut word = Command::new(env!("CARGO_BIN_EXE_tod"));
            word.arg("status").arg(data(root));
            word.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let spoken = Instant::now();
            let mut word = word.spawn().expect("the word runs");
            let mut leased = None;
            while leased.is_none() && word.try_wait().expect("the word's state").is_none() {
                if lease_named(&data(root), word.id()) {
                    leased = Some(spoken.elapsed().as_millis());
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            let (lines, said) = (side.lines(), side.text("err").len());
            let from = Instant::now();
            let mut process = plain(root, &side);
            let mut files: Vec<(u128, String)> = Vec::new();
            let (mut up, mut end, mut word_end) = (None, None, None);
            while up.is_none() && end.is_none() {
                let at = from.elapsed().as_millis();
                assert!(at < 120_000, "{label}: the start came up or ended");
                if word_end.is_none() && word.try_wait().expect("the word's state").is_some() {
                    word_end = Some(at);
                }
                let file = health_of(root);
                if files.last().is_none_or(|(_, last)| *last != file) {
                    files.push((at, file));
                }
                if side.lines() > lines {
                    up = Some(at);
                } else if support::process_state(process.id()) == 'Z' {
                    end = Some(at);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let word_code = word.wait().expect("the word is reaped").code();
            let word_ms = spoken.elapsed().as_millis();
            let err = side.text("err");
            let err = err.get(said..).unwrap_or("").trim_end();
            let err = err.replace(&shown, "<root>");
            let (code, next_ms) = if up.is_some() {
                ended_by_term(process);
                (None, None)
            } else {
                let status = process.wait().expect("the ended start is reaped");
                let again = Instant::now();
                let next = start(root, &side);
                let took = again.elapsed().as_millis();
                ended_by_term(next);
                (status.code(), Some(took))
            };
            println!(
                "{label}: depth={depth} round={round} the word: leased_ms={leased:?} \
                 ended_ms_behind_the_start's_spawn={word_end:?} whole_ms<={word_ms} \
                 code={word_code:?}; the start: up_ms={up:?} end_ms={end:?} code={code:?} \
                 err={err:?} files={files:?} next_start_ms={next_ms:?}"
            );
        }
    }
    let opened = stores::open_on(&data(root), tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let keys: HashSet<&str> = events
        .iter()
        .map(|event| event.delivery_id.key().as_str())
        .collect();
    let held_all = ids.iter().all(|id| keys.contains(id.as_str()));
    let before = knob("TOD_WORKS_HELD", ids.len() as u64);
    println!(
        "{label}: answered_202={} held_before={before} events={} keys={} each_id_an_event={held_all}",
        ids.len(),
        events.len(),
        keys.len()
    );
    assert!(
        held_all && events.len() as u64 == before && keys.len() == events.len(),
        "{label}: each arrival is one event"
    );
    drop(opened);
    if let Some(keep) = keep {
        let text = format!(
            "{}\n{}\n{}\n",
            root.display(),
            held.root().display(),
            ids.len()
        );
        fs::write(keep, text).expect("the kept root is named");
        return;
    }
    if let Some(case) = case {
        case.finish();
    }
    held.finish();
}

fn log_bytes(root: &Path) -> Vec<(String, u64)> {
    let mut found = Vec::new();
    support::files_under(&data(root), &mut found);
    found.sort();
    let logs = found.iter().filter(|path| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.ends_with("-wal"))
    });
    let sized = logs.map(|path| {
        let name = path.strip_prefix(data(root)).unwrap_or(path);
        let size = fs::metadata(path).map_or(0, |meta| meta.len());
        (name.display().to_string(), size)
    });
    sized.collect()
}

fn word_at(path: &Path, word: &str, hidden: &[(String, &str)]) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg(word).arg(path).stdin(Stdio::null());
    if word == "cancel" {
        command.arg(NO_TASK);
    }
    for name in NAMES {
        command.env_remove(name);
    }
    let output = command.output().expect("the built binary runs");
    let out = String::from_utf8_lossy(&output.stdout);
    let mut err = String::from_utf8_lossy(&output.stderr)
        .trim_end()
        .to_owned();
    for (from, to) in hidden {
        err = err.replace(from, to);
    }
    format!(
        "{word}: code={:?} lines={} err={err:?}",
        output.status.code(),
        out.lines().count()
    )
}

#[test]
fn a_word_beside_the_entry_reads_the_same_through_a_link_and_with_a_front_named() {
    let label = "beside";
    if std::env::var_os("TOD_BESIDE_WALK").is_none() {
        return;
    }
    let (case, held, celled) = (
        Case::new("beside-root"),
        Case::new("beside-side"),
        Case::new("beside-cell"),
    );
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    build(root, &side);
    let entry = root.join("var/tod/restoring");
    let mut ids = Vec::new();
    let good = one_arrival(root, &side, "ahead", &mut ids);
    let data_link = held.root().join("data-link");
    std::os::unix::fs::symlink(data(root), &data_link).expect("a link to data");
    let root_link = held.root().join("root-link");
    std::os::unix::fs::symlink(root, &root_link).expect("a link to the root");
    let roots = [
        ("data itself", data(root)),
        ("a link to data", data_link.clone()),
        (
            "data under a link to the root",
            root_link.join("var/tod/data"),
        ),
        ("data through two dots", root.join("var/tod/data/../data")),
    ];
    let hidden = [
        (root.display().to_string(), "<root>"),
        (held.root().display().to_string(), "<side>"),
    ];
    println!("{label}: a: a stopped root with one arrival handled good={good}");
    for state in ["no entry", "the entry standing"] {
        if state != "no entry" {
            laid(&entry, "file");
        }
        for (name, path) in &roots {
            let files = prints(&data(root));
            let words = ["status", "pause", "resume", "cancel"];
            let said: Vec<String> = words
                .iter()
                .map(|word| word_at(path, word, &hidden))
                .collect();
            let same = prints(&data(root)) == files;
            println!(
                "{label}: a: {state}: the word's root is {name}: {}; files_under_data_unchanged={same}",
                said.join("; ")
            );
        }
    }
    lifted(&entry);
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("{label}: b: this host makes no private mount namespace; the part ran nothing");
        return;
    };
    let process = Lives(Some(start(root, &side)));
    let names = front_names(CELL_DATA);
    let halt = AtomicBool::new(false);
    let served = std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        for state in ["no entry", "the entry laid"] {
            if state != "no entry" {
                laid(&entry, "file");
            }
            let rounds = [
                vec!["status", CELL_DATA],
                vec!["pause", CELL_DATA],
                vec!["status", CELL_DATA],
                vec!["resume", CELL_DATA],
                vec!["cancel", CELL_DATA, NO_TASK],
            ];
            for words in rounds {
                let heard = cell.word((root, &side), &cell.client, "/", &names, &words);
                println!(
                    "{label}: b: beside a running service with a front named, {state}: tod {}: {}",
                    words[0],
                    heard.line()
                );
            }
            let direct = word_through(&side, "status", None);
            let direct = direct.map(|said| (said.exit, said.out.first().cloned()));
            println!("{label}: b: {state}: a status through the endpoint: {direct:?}");
        }
        halt.store(true, Ordering::SeqCst);
        front.join().expect("the front ends")
    });
    println!("{label}: b: the made front served {served} calls");
    lifted(&entry);
    process.end();
    let good = one_arrival(root, &side, "behind", &mut ids);
    let rows = rows(root, &ids);
    println!(
        "{label}: c: a last start with one arrival good={good}; rows {}",
        rows.line()
    );
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
    celled.finish();
}

fn said_by(line: &str) -> String {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(line).stdin(Stdio::null());
    let output = command.output().expect("the shell runs");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

fn opens_of(pid: u32) -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(list) = fs::read_dir(format!("/proc/{pid}/fd")) {
        for entry in list.flatten() {
            if let Ok(target) = fs::read_link(entry.path()) {
                found.push(target.display().to_string());
            }
        }
    }
    found.sort();
    found
}

fn stands_at(root: &Path, pid: u32) -> &'static str {
    let dir = data(root).display().to_string();
    let under = format!("{dir}/");
    let opens = opens_of(pid);
    let lease = opens.contains(&dir);
    let stores = opens.iter().any(|target| target.starts_with(&under));
    match (lease, stores) {
        (_, true) => "stores-open",
        (true, false) => "lease-alone",
        (false, false) => "ahead-of-its-lease",
    }
}

fn named_by_the_tools(root: &Path, pid: u32) -> String {
    let shown = root.display().to_string();
    let tod = format!("{shown}/var/tod");
    let reads = [
        ("fuser-data", format!("fuser {tod}/data")),
        ("fuser-var-tod", format!("fuser {tod}")),
        (
            "fuser-each-file",
            format!("find {tod}/data -type f -exec fuser {{}} +"),
        ),
        ("lsof-data", format!("lsof {tod}/data")),
        ("lsof-tree", format!("lsof +D {tod}")),
        (
            "proc-fd-links",
            format!("find /proc/[0-9]*/fd -lname '{tod}*' -printf '%h\\n'"),
        ),
    ];
    let wanted = pid.to_string();
    let names = |text: &str| {
        let text = text.replace(&shown, "");
        text.split(|sign: char| !sign.is_ascii_digit())
            .any(|token| token == wanted)
    };
    let told = reads
        .iter()
        .map(|(name, line)| format!("{name}={}", names(&said_by(line))));
    told.collect::<Vec<_>>().join(" ")
}

fn stamps(dir: &Path) -> Vec<(String, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;

    let mut found = Vec::new();
    if dir.is_dir() {
        support::files_under(dir, &mut found);
    }
    found.sort();
    let stamp = |path: &PathBuf| {
        let meta = fs::symlink_metadata(path).ok()?;
        let name = path.strip_prefix(dir).unwrap_or(path);
        Some((
            name.display().to_string(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
        ))
    };
    found.iter().filter_map(stamp).collect()
}

fn comes_inside(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    while began.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(POLL);
    }
    done()
}

fn group_killed(mut laying: std::process::Child) -> bool {
    let group = format!("-{}", laying.id());
    let mut kill = Command::new("kill");
    kill.args(["-KILL", "--", &group]).stdin(Stdio::null());
    let _ = kill.status();
    let ended = laying.wait().expect("the laying is reaped");
    std::thread::sleep(Duration::from_millis(20));
    ended.success()
}

fn lay_line(tool: &str, copy: &Path, root: &Path) -> Command {
    use std::os::unix::process::CommandExt;

    let tod = root.join("var/tod");
    let mut command = if tool == "tar" {
        let mut command = Command::new("tar");
        command.arg("-C").arg(&tod).arg("-xf").arg(copy);
        command
    } else {
        let mut command = Command::new("rsync");
        let from = format!("{}/", copy.display());
        let to = format!("{}/", data(root).display());
        command.arg("-a").arg(from).arg(to);
        command
    };
    command.stdin(Stdio::null()).process_group(0);
    command
}

#[test]
fn a_put_back_by_the_unit_and_a_hosts_tools_ends_at_the_count_read_ahead_of_the_stop() {
    let label = "tools";
    if std::env::var_os("TOD_TOOLS_WALK").is_none() || !manager() {
        return;
    }
    let (case, held) = (Case::new("tools-root"), Case::new("tools-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let (tod, entry) = (root.join("var/tod"), root.join("var/tod/restoring"));
    let shown = |path: &Path| path.display().to_string();
    let (d, t) = (shown(&data(root)), shown(&tod));
    let settings: Vec<String> = [
        "Restart=always",
        "RestartSec=5s",
        "StartLimitIntervalSec=0",
        "UMask=0077",
    ]
    .iter()
    .map(|setting| (*setting).to_owned())
    .collect();
    let before = knob("TOD_TOOLS_BEFORE", 400);
    let last = knob("TOD_TOOLS_LAST", 40);
    let accepted = || health_through(&side).ok().and_then(|read| read.accepted);
    let rests = || {
        std::thread::sleep(Duration::from_millis(300));
        comes_inside(Duration::from_secs(30), || at_rest(&side))
    };
    let mut ids: Vec<String> = Vec::new();
    let lines = side.lines();
    let mut unit = Unit::service("tools", &settings, root, &side);
    until("the unit's first start", Duration::from_secs(60), || {
        side.lines() > lines
    });
    let taken = std::sync::atomic::AtomicU64::new(0);
    ids.extend(burst_of(&side, "first-life", before, &taken));
    until(
        "the first life's arrivals end",
        Duration::from_secs(120),
        || accepted() == Some(before) && at_rest(&side),
    );
    let _ = rests();
    let first = accepted();
    let stop_ms = unit.stop();
    println!(
        "{label}: a: the first life: answered_202={} accepted={first:?}; systemctl stop took {stop_ms} \
         ms; unit={}; health={}; logs={:?}",
        ids.len(),
        state_of(&unit.show()),
        health_of(root),
        log_bytes(root)
    );
    let lines = side.lines();
    unit = Unit::service("tools", &settings, root, &side);
    until("the unit's second start", Duration::from_secs(60), || {
        side.lines() > lines
    });
    ids.extend(burst_of(&side, "second-life", last, &taken));
    let early = accepted();
    until(
        "the second life's arrivals end",
        Duration::from_secs(120),
        || accepted() == Some(before + last) && at_rest(&side),
    );
    let _ = rests();
    let ahead = accepted();
    let through = word_through(&side, "status", None).map(|said| said.out.join(" | "));
    let stop_ms = unit.stop();
    println!(
        "{label}: a: the second life: answered_202={} in all; accepted at the last answered post: \
         {early:?}; the count ahead of the stop, at rest: \
         accepted={ahead:?}; status through the endpoint: {through:?}; systemctl stop took {stop_ms} \
         ms; unit={}; health={}; logs={:?}",
        ids.len(),
        state_of(&unit.show()),
        health_of(root),
        log_bytes(root)
    );
    let tools = ["tar", "rsync", "db-pattern", "no-log-pattern"];
    let copy_of = |tool: &str, stop: &str| held.root().join(format!("copy-{tool}-{stop}"));
    let copied = |tool: &str, stop: &str| {
        let c = shown(&copy_of(tool, stop));
        let line = match tool {
            "tar" => format!("tar -C {t} -cf {c} data"),
            "rsync" => format!("rsync -a {d}/ {c}/"),
            "db-pattern" => {
                format!("rsync -am --include='*/' --include='*.db' --exclude='*' {d}/ {c}/")
            }
            _ => format!("rsync -a --exclude='*-wal' --exclude='*-shm' {d}/ {c}/"),
        };
        let made = shell(&line);
        let held_files = if tool == "tar" {
            said_by(&format!("tar -tf {c} | grep -c -v '/$'"))
                .trim()
                .to_owned()
        } else {
            prints(&copy_of(tool, stop)).len().to_string()
        };
        println!(
            "{label}: b: a copy by {tool} behind {stop}: made={made} files={held_files}: {line}"
        );
    };
    for tool in tools {
        copied(tool, "the-units-stop");
    }
    let (status_ms, word) = timed_status(root);
    println!(
        "{label}: b: tod status on the stopped root: took_ms={status_ms} {word}; logs={:?}",
        log_bytes(root)
    );
    for tool in tools {
        copied(tool, "a-status");
    }
    let original = held.root().join("original-data");
    let ahead_count = ahead.unwrap_or(0);
    {
        laid(&entry, "file");
        let said = side.text("err").len();
        unit = Unit::service("tools", &settings, root, &side);
        std::thread::sleep(Duration::from_secs(12));
        let err = side.text("err");
        let refused = err.get(said..).unwrap_or("");
        let by_entry = refused.matches("the mark of a root under restore").count();
        let words = four_words(root);
        println!(
            "{label}: c: the unit started beside the entry, 12 s on: unit={}; health={}; starts \
             refused by the entry={by_entry}; the words: {words}",
            state_of(&unit.show()),
            health_of(root)
        );
        let lines = side.lines();
        let from = Instant::now();
        lifted(&entry);
        let came = comes_inside(Duration::from_secs(20), || side.lines() > lines);
        println!(
            "{label}: c: the entry taken away under the unit that tries again: came_up={came} \
             {} ms on; accepted={:?}; unit={}",
            from.elapsed().as_millis(),
            accepted(),
            state_of(&unit.show())
        );
        let _ = rests();
        unit.stop();
    }
    fs::rename(data(root), &original).expect("data is moved out of var/tod");
    for stop in ["the-units-stop", "a-status"] {
        for tool in tools {
            laid(&entry, "file");
            let copy = copy_of(tool, stop);
            let kind = if tool == "tar" { "tar" } else { "rsync" };
            let mut laying = lay_line(kind, &copy, root);
            let laid_whole = laying.status().is_ok_and(|status| status.success());
            let files = prints(&data(root)).len();
            lifted(&entry);
            let (lines, said) = (side.lines(), side.text("err").len());
            unit = Unit::service("tools", &settings, root, &side);
            let came = comes_inside(Duration::from_secs(8), || side.lines() > lines);
            let rested = came && rests();
            let behind = accepted();
            let unit_reads = state_of(&unit.show());
            let health = health_of(root);
            unit.stop();
            let err = side.text("err");
            let err = err
                .get(said..)
                .unwrap_or("")
                .replace(&shown(root), "<root>");
            let err = err.lines().next().unwrap_or("").to_owned();
            let scanned = if came {
                let scan = std::panic::catch_unwind(|| rows(root, &ids).line());
                scan.unwrap_or_else(|_| "the scan did not open the stores".to_owned())
            } else {
                "-".to_owned()
            };
            let equal = behind == Some(ahead_count);
            println!(
                "{label}: d: put-back of the copy by {tool} behind {stop}: laid={laid_whole} \
                 files={files}; the unit's start: came_up={came} rested={rested} unit={unit_reads} \
                 health={health} first_line={err:?}; accepted behind={behind:?} ahead={ahead:?} \
                 equal={equal}; rows {scanned}"
            );
            if data(root).exists() {
                fs::remove_dir_all(data(root)).expect("the laid copy is removed");
            }
        }
    }
    let kills = knob("TOD_TOOLS_KILLS", 40);
    for kind in ["tar", "rsync"] {
        let copy = copy_of(kind, "the-units-stop");
        let from = Instant::now();
        let whole_laid = lay_line(kind, &copy, root).status();
        let lay_micros = u64::try_from(from.elapsed().as_micros()).unwrap_or(u64::MAX);
        let whole = prints(&data(root));
        assert!(
            whole_laid.is_ok_and(|status| status.success()) && !whole.is_empty(),
            "{label}: the timed laying by {kind}"
        );
        println!(
            "{label}: e: a whole laying by {kind}: files={} took {lay_micros} us",
            whole.len()
        );
        laid(&entry, "file");
        let mut classes: BTreeMap<String, u64> = BTreeMap::new();
        for round in 0..kills {
            if data(root).exists() {
                fs::remove_dir_all(data(root)).expect("the cut laying is removed");
            }
            let laying = lay_line(kind, &copy, root)
                .spawn()
                .expect("the laying runs");
            let wait = lay_micros * (round % 20 + 1) / 16;
            std::thread::sleep(Duration::from_micros(wait));
            let ended_whole = group_killed(laying);
            let cut = prints(&data(root));
            let full = cut.iter().filter(|file| whole.contains(file)).count();
            let with = tried(root, &side);
            let with_word = word_on(root, "status", None);
            let with_line = with.line();
            let refused_by_entry = with.err.contains("the mark of a root under restore");
            let with_came = with.up.is_some() && with.end.is_none();
            with.stop();
            lifted(&entry);
            let without_word = word_on(root, "status", None);
            let without = tried(root, &side);
            let came = without.up.is_some() && without.end.is_none();
            let without_line = without.line();
            without.stop();
            let scan = std::panic::catch_unwind(|| {
                came.then(|| {
                    let rows = rows(root, &ids);
                    (rows.events, rows.faults)
                })
            });
            laid(&entry, "file");
            let state = if ended_whole { "whole" } else { "cut" };
            let over = match (came, scan) {
                (true, Ok(Some((events, [_, _, unheld, _, missing])))) => format!(
                    "came up: events={events} of {} missing={missing} with_no_payload={unheld}",
                    ids.len()
                ),
                (true, _) => "came up, and the scan did not open the stores".to_owned(),
                (false, _) => {
                    let reason = without_line.split("health=").nth(1).unwrap_or("-");
                    format!("ended: {}", reason.split(' ').next().unwrap_or("-"))
                }
            };
            let class = format!(
                "{kind}={state}; the entry standing: refused_by_the_entry={refused_by_entry} \
                 came_up={with_came}; the entry taken away: {over}"
            );
            *classes.entry(class).or_default() += 1;
            println!(
                "{label}: e: {kind} round={round} killed {wait} us in; files whole={full} of {} \
                 present={}; the entry standing: a start {with_line}; {with_word}; the entry taken \
                 away: {without_word}; a start {without_line}",
                whole.len(),
                cut.len()
            );
        }
        for (class, count) in &classes {
            println!("{label}: e: {count} of {kills}: {class}");
        }
        if data(root).exists() {
            fs::remove_dir_all(data(root)).expect("the cut laying is removed");
        }
        lifted(&entry);
    }
    fs::rename(&original, data(root)).expect("the original data is laid back");
    {
        let lines = side.lines();
        unit = Unit::service("tools", &settings, root, &side);
        until(
            "the unit's start over the original data",
            Duration::from_secs(60),
            || side.lines() > lines,
        );
        let main = unit.show().get("MainPID").and_then(|pid| pid.parse().ok());
        let main: u32 = main.unwrap_or(0);
        println!(
            "{label}: f: holders: the running service of the unit, {}: {}",
            stands_at(root, main),
            named_by_the_tools(root, main)
        );
        let _ = rests();
        unit.stop();
        let mut follower = Command::new("tail");
        follower.arg("-f").arg(data(root).join("sink.jsonl"));
        follower
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut follower = follower.spawn().expect("the follower runs");
        std::thread::sleep(Duration::from_millis(200));
        println!(
            "{label}: f: holders: a follower of the sink by tail -f, {}: {}",
            stands_at(root, follower.id()),
            named_by_the_tools(root, follower.id())
        );
        let _ = follower.kill();
        let _ = follower.wait();
        let standing = standing_word(root);
        let word_pid = standing.word.id();
        println!(
            "{label}: f: holders: a word that stands at its print, {}: {}",
            stands_at(root, word_pid),
            named_by_the_tools(root, word_pid)
        );
        let lines = side.lines();
        let mut process = plain(root, &side);
        std::thread::sleep(Duration::from_millis(200));
        let at = stands_at(root, process.id());
        let here = shown(root);
        let opens: Vec<String> = opens_of(process.id())
            .into_iter()
            .filter(|target| target.starts_with(&here))
            .map(|target| target.replace(&here, "<root>"))
            .collect();
        let named = named_by_the_tools(root, process.id());
        let exit = released(standing);
        let _ = comes_inside(Duration::from_secs(6), || {
            side.lines() > lines || support::process_state(process.id()) == 'Z'
        });
        let up = side.lines() > lines;
        println!(
            "{label}: f: holders: a start that waits for the lease beside that word, {at}, \
             opens={opens:?}: {named}; the word's exit={exit:?}; the start came_up={up}"
        );
        if up {
            ended_by_term(process);
        } else {
            let _ = process.wait();
        }
    }
    let copy = copy_of("rsync", "the-units-stop");
    let retired = held.root().join("retired-data");
    let step = knob("TOD_TOOLS_STEP_US", 250);
    let stops = knob("TOD_TOOLS_STOPS", 24);
    let mut met: BTreeMap<String, u64> = BTreeMap::new();
    let mut told: HashSet<&'static str> = HashSet::new();
    for word in ["status", "pause"] {
        for point in 1..=4_u64 {
            for nth in 0..stops {
                let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
                command.arg(word).arg(data(root)).stdin(Stdio::null());
                command.stdout(Stdio::piped()).stderr(Stdio::piped());
                for name in ["TOD_FRONT_FOR", "TOD_FRONT", "TOD_FRONT_REGION"] {
                    command.env_remove(name);
                }
                let child = command.spawn().expect("the word runs");
                let pid = child.id();
                std::thread::sleep(Duration::from_micros(nth * step));
                let _ = support::signal(pid, 19);
                let from = Instant::now();
                while !matches!(support::process_state(pid), 'T' | 'Z')
                    && from.elapsed() < Duration::from_millis(200)
                {
                    std::thread::sleep(Duration::from_micros(100));
                }
                let state = if support::process_state(pid) == 'Z' {
                    "ended-ahead-of-the-stop"
                } else {
                    stands_at(root, pid)
                };
                if state != "ended-ahead-of-the-stop" && told.insert(state) {
                    println!(
                        "{label}: f: holders: a word stopped inside its run, {state}: {}",
                        named_by_the_tools(root, pid)
                    );
                }
                laid(&entry, "file");
                if point >= 2 {
                    fs::rename(data(root), &retired).expect("data is moved away");
                }
                if point >= 3 {
                    let again = shell(&format!("cp -a {} {d}", shown(&copy)));
                    assert!(again, "{label}: the copy is laid");
                }
                if point >= 4 {
                    lifted(&entry);
                }
                let data_before = stamps(&data(root));
                let retired_before = stamps(&retired);
                let _ = support::signal(pid, 18);
                let output = child.wait_with_output().expect("the word ends");
                let data_behind = stamps(&data(root));
                let data_same = data_behind == data_before;
                let retired_same = stamps(&retired) == retired_before;
                let mut moved: Vec<String> = Vec::new();
                for stamp in data_before.iter().chain(&data_behind) {
                    let both = data_before.contains(stamp) && data_behind.contains(stamp);
                    if !both && !moved.contains(&stamp.0) {
                        moved.push(stamp.0.clone());
                    }
                }
                moved.sort();
                let over = if point == 3 && state != "ahead-of-its-lease" {
                    lifted(&entry);
                    let read = word_on(root, "status", None);
                    let paused = stopped_status(root).1.first().cloned().unwrap_or_default();
                    let paused = paused.contains("paused=yes");
                    let start = tried(root, &side);
                    let came = start.up.is_some() && start.end.is_none();
                    let line = start.line();
                    start.stop();
                    let scan = std::panic::catch_unwind(|| {
                        came.then(|| {
                            let rows = rows(root, &ids);
                            (rows.events, rows.faults)
                        })
                    });
                    let scan = scan.ok().flatten();
                    format!(
                        "; the laid copy behind the word: {read}; paused={paused}; a start came_up={came}; \
                         events_and_faults={scan:?} of {}; {}",
                        ids.len(),
                        if came { String::new() } else { line }
                    )
                } else {
                    String::new()
                };
                let err = String::from_utf8_lossy(&output.stderr);
                let err = err.trim_end().replace(&shown(root), "<root>");
                let out_lines = String::from_utf8_lossy(&output.stdout).lines().count();
                let key = format!(
                    "word={word} the put-back stood at step {point} stopped={state}: code={:?} \
                     out_lines={out_lines} err={err:?} data_unchanged={data_same} \
                     retired_unchanged={retired_same}",
                    output.status.code()
                );
                if point == 3 && state != "ahead-of-its-lease" {
                    println!(
                        "{label}: g: round word={word} delay_us={} stopped={state}: code={:?} \
                         first_out={:?} changed_under_the_laid_data={moved:?}{over}",
                        nth * step,
                        output.status.code(),
                        String::from_utf8_lossy(&output.stdout).lines().next()
                    );
                }
                *met.entry(key).or_default() += 1;
                if fs::symlink_metadata(&entry).is_ok() {
                    lifted(&entry);
                }
                if point >= 2 {
                    if data(root).exists() {
                        fs::remove_dir_all(data(root)).expect("the laid copy is removed");
                    }
                    fs::rename(&retired, data(root)).expect("the retired data is laid back");
                }
                if word == "pause" {
                    let _ = word_on(root, "resume", None);
                }
            }
        }
    }
    for (key, count) in &met {
        println!("{label}: g: {count}: {key}");
    }
    let good = one_arrival(root, &side, "behind-the-walk", &mut ids);
    let rows = rows(root, &ids);
    println!(
        "{label}: h: a last start with one arrival good={good}; rows {}",
        rows.line()
    );
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    drop(unit);
    case.finish();
    held.finish();
}

#[test]
fn a_start_beside_a_reader_of_a_kept_root_ends_until_the_reader_leaves_the_stores_files() {
    let label = "readers";
    let Some(kept) = std::env::var_os("TOD_READERS_ROOT").map(PathBuf::from) else {
        return;
    };
    let root = kept.as_path();
    let held = Case::new("readers-side");
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let scratch = held.root().join("scratch");
    fs::create_dir(&scratch).expect("the scratch directory");
    let shown = |path: &Path| path.display().to_string();
    let (d, s) = (shown(&data(root)), shown(&scratch));
    let readers = [
        (
            "sha256sum-records",
            format!("sha256sum {d}/records/store.db"),
        ),
        (
            "sha256sum-tree",
            format!("find {d} -type f -exec sha256sum {{}} +"),
        ),
        (
            "cp-bytes",
            format!("cp -a --reflink=never {d} {s}/copy-bytes-$N"),
        ),
        (
            "cp-reflink",
            format!("cp -a --reflink=always {d} {s}/copy-reflink-$N"),
        ),
        (
            "tar",
            format!("tar -C {d}/.. -cf - data | cat > {s}/data-$N.tar"),
        ),
        (
            "tar-gzip",
            format!("tar -C {d}/.. -czf {s}/data-$N.tar.gz data"),
        ),
        ("rsync", format!("rsync -a {d}/ {s}/sync-$N/")),
        (
            "gzip-records",
            format!("gzip -1 -c {d}/records/store.db > {s}/store-$N.db.gz"),
        ),
    ];
    let only = std::env::var("TOD_READERS_ONLY").unwrap_or_default();
    let states = std::env::var("TOD_READERS_STATES").unwrap_or_else(|_| "cold,warm".to_owned());
    let head = Duration::from_millis(knob("TOD_READERS_HEAD_MS", 30));
    let runs = knob("TOD_READERS_RUNS", 1);
    let gap = Duration::from_millis(knob("TOD_READERS_GAP_MS", 10));
    let head_step = knob("TOD_READERS_HEAD_STEP_MS", 0);
    let mut ids: Vec<String> = Vec::new();
    let mut inside = 0_u64;
    for (name, line) in &readers {
        if !only.is_empty() && !only.split(',').any(|one| one == *name) {
            continue;
        }
        let turns = states
            .split(',')
            .flat_map(|state| (0..runs).map(move |run| (state, run)));
        for (state, run) in turns {
            let id = format!("reader-{name}-{state}-{}-{run}", now_ms());
            let good = one_arrival(root, &side, &id, &mut ids);
            let word = (state == "status").then(|| timed_status(root));
            if let Some((took, word)) = word {
                println!(
                    "{label}: reader={name} state={state} ahead of the reader: took_ms={took} {word}"
                );
            }
            let logs = log_bytes(root);
            if state == "cold" {
                let dropped = format!(
                    "sync; find {d} -type f -exec dd if={{}} iflag=nocache count=0 status=none \\;"
                );
                assert!(shell(&dropped), "{label}: the files leave the page cache");
            }
            let mut reader = Command::new("/bin/sh");
            reader
                .arg("-c")
                .arg(line)
                .env("N", format!("{name}-{state}"));
            reader
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let from = Instant::now();
            let mut reader = reader.spawn().expect("the reader runs");
            let ended_ms = std::sync::atomic::AtomicU64::new(0);
            let (mut refused, mut first, mut last) = (0_u64, None, None);
            let mut said: BTreeMap<String, u64> = BTreeMap::new();
            let (came, status) = std::thread::scope(|scope| {
                let waiter = scope.spawn(|| {
                    let status = reader.wait().expect("the reader is reaped");
                    let took = u64::try_from(from.elapsed().as_millis()).unwrap_or(u64::MAX);
                    ended_ms.store(took, Ordering::SeqCst);
                    status
                });
                let ahead = head + Duration::from_millis(head_step * run);
                std::thread::sleep(ahead);
                let came = loop {
                    let spawned = from.elapsed().as_millis();
                    assert!(spawned < 600_000, "{label}: a start came up beside {name}");
                    let start = tried(root, &side);
                    if start.up.is_some() && start.end.is_none() {
                        let up = spawned + start.up.unwrap_or(0);
                        start.stop();
                        break (spawned, up);
                    }
                    refused += 1;
                    first.get_or_insert(spawned);
                    last = Some(spawned);
                    *said.entry(start.err.clone()).or_default() += 1;
                    start.stop();
                    std::thread::sleep(gap);
                };
                (came, waiter.join().expect("the waiter ends"))
            });
            let reader_ms = ended_ms.load(Ordering::SeqCst);
            let stood_inside = u64::try_from(came.1).unwrap_or(u64::MAX) < reader_ms;
            inside += u64::from(stood_inside);
            println!(
                "{label}: reader={name} state={state} run={run} head_ms={} arrival_good={good} \
                 logs={logs:?} \
                 reader_exit={:?} reader_ms={reader_ms} refused_starts={refused} \
                 first_refused_ms={first:?} last_refused_ms={last:?} the_good_start: \
                 spawned_ms={} up_ms={} stood_inside_the_readers_run={stood_inside} lines={said:?}",
                (head + Duration::from_millis(head_step * run)).as_millis(),
                status.code(),
                came.0,
                came.1
            );
        }
    }
    let before = knob("TOD_READERS_HELD", 0);
    let rows = rows(root, &ids);
    println!(
        "{label}: rows {}; arrivals of this case={} held before={before}; starts that stood inside a \
         reader's run={inside}",
        rows.line(),
        ids.len()
    );
    let sound = rows.faults.iter().all(|count| *count == 0);
    let whole = before == 0 || rows.events as u64 == before + ids.len() as u64;
    assert!(
        sound && whole && rows.events == rows.done,
        "{label}: the rows: {}",
        rows.line()
    );
    held.finish();
}

fn group_signal(leader: u32, signal: &str) {
    let group = format!("-{leader}");
    let mut kill = Command::new("kill");
    kill.args([signal, "--", &group]).stdin(Stdio::null());
    let _ = kill.status();
}

fn halted(pid: u32, limit: Duration) -> char {
    let from = Instant::now();
    let mut state = support::process_state(pid);
    while !matches!(state, 'T' | 'Z') && from.elapsed() < limit {
        std::thread::sleep(Duration::from_micros(100));
        state = support::process_state(pid);
    }
    state
}

fn ends_within(pid: u32, limit: Duration) -> bool {
    let from = Instant::now();
    while support::process_state(pid) != 'Z' {
        if from.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_micros(500));
    }
    true
}

const HELD_LAYING: &str = "set -e\numask 077\ntree=$1\ndata=$2\nmkdir \"$data\"\n\
cp -a \"$tree/sink.jsonl\" \"$tree/records\" \"$tree/spool\" \"$data/\"\nmkdir \"$data/blobs\"\n\
for file in \"$tree\"/blobs/*; do\n  case \"$file\" in\n    *-wal|*-shm) ;;\n    *) cp -a \"$file\" \"$data/blobs/\" ;;\n  esac\ndone\n\
for file in \"$tree\"/blobs/*-wal; do\n  exec 3> \"$data/blobs/${file##*/}\"\n\
  if [ -n \"${TOD_LAY_STOP:-}\" ]; then kill -STOP $$; fi\n  cat \"$file\" >&3\n  exec 3>&-\ndone\n\
for file in \"$tree\"/blobs/*-shm; do cp -a \"$file\" \"$data/blobs/\"; done\n";

fn lay_by(tool: &str, tree: &Path, archive: &Path, root: &Path) -> Command {
    use std::os::unix::process::CommandExt;

    let mut command = match tool {
        "cp" => {
            let mut command = Command::new("cp");
            command.arg("-a").arg(tree).arg(data(root));
            command
        }
        "mv" => {
            let mut command = Command::new("mv");
            command.arg(tree).arg(data(root));
            command
        }
        "held" => {
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg(HELD_LAYING).arg("sh");
            command.arg(tree).arg(data(root));
            command
        }
        "tar" => {
            let mut command = Command::new("tar");
            command.arg("-C").arg(root.join("var/tod"));
            command.arg("-xf").arg(archive);
            command
        }
        _ => {
            let mut command = Command::new("rsync");
            let from = format!("{}/", tree.display());
            let to = format!("{}/", data(root).display());
            command.arg("-a").arg(from).arg(to);
            command
        }
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0);
    command
}

fn names_changed(
    before: &[(String, u64, i64, i64)],
    behind: &[(String, u64, i64, i64)],
) -> Vec<String> {
    let mut moved: Vec<String> = Vec::new();
    for stamp in before.iter().chain(behind) {
        let both = before.contains(stamp) && behind.contains(stamp);
        if !both && !moved.contains(&stamp.0) {
            moved.push(stamp.0.clone());
        }
    }
    moved.sort();
    moved
}

struct Against {
    differ: Vec<String>,
    absent: Vec<String>,
    extra: Vec<String>,
}

fn against(reference: &[(String, u64, u64)], found: &[(String, u64, u64)]) -> Against {
    let mut told = Against {
        differ: Vec::new(),
        absent: Vec::new(),
        extra: Vec::new(),
    };
    for file in reference {
        match found.iter().find(|other| other.0 == file.0) {
            Some(other) if other == file => {}
            Some(_) => told.differ.push(file.0.clone()),
            None => told.absent.push(file.0.clone()),
        }
    }
    for file in found {
        if !reference.iter().any(|other| other.0 == file.0) {
            told.extra.push(file.0.clone());
        }
    }
    told
}

struct Rested {
    ids: Vec<String>,
    ahead: u64,
}

fn two_lives(label: &str, root: &Path, side: &Side, before: u64, last: u64) -> Rested {
    let accepted = || health_through(side).ok().and_then(|read| read.accepted);
    let taken = std::sync::atomic::AtomicU64::new(0);
    let (mut ids, mut total, mut ahead) = (Vec::new(), 0, 0);
    for (tag, count) in [("first-life", before), ("second-life", last)] {
        let process = start(root, side);
        ids.extend(burst_of(side, tag, count, &taken));
        total += count;
        until("a life's arrivals end", Duration::from_secs(600), || {
            accepted() == Some(total) && at_rest(side)
        });
        std::thread::sleep(Duration::from_millis(300));
        let _ = comes_inside(Duration::from_secs(30), || at_rest(side));
        let read = accepted();
        ahead = read.unwrap_or(0);
        ended_by_term(process);
        println!(
            "{label}: a: the life {tag}: answered_202={} accepted at rest={read:?}; stopped by \
             SIGTERM; logs={:?}",
            ids.len(),
            log_bytes(root)
        );
    }
    Rested { ids, ahead }
}

struct Behind {
    came: bool,
    line: String,
    accepted: Option<u64>,
    paused: Option<bool>,
    scan: Option<(usize, usize, [usize; 5])>,
}

impl Behind {
    fn told(&self, ahead: u64) -> String {
        format!(
            "start={} start_line={:?} accepted={:?} ahead={ahead} equal={} paused_doc={:?} \
             scan_events_done_faults={:?}",
            if self.came { "up" } else { "ended" },
            self.line,
            self.accepted,
            self.accepted == Some(ahead),
            self.paused,
            self.scan
        )
    }
}

fn start_over(root: &Path, side: &Side, ids: &[String]) -> Behind {
    let start = tried(root, side);
    let came = start.up.is_some() && start.end.is_none();
    let read = if came {
        let _ = comes_inside(Duration::from_secs(5), || at_rest(side));
        health_through(side).ok()
    } else {
        None
    };
    let line = if came {
        String::new()
    } else {
        let first = start.err.lines().next().unwrap_or("");
        format!("health={} {first}", start.health)
    };
    start.stop();
    let scan = std::panic::catch_unwind(|| {
        let rows = rows(root, ids);
        (rows.events, rows.done, rows.faults)
    });
    Behind {
        came,
        line,
        accepted: read.as_ref().and_then(|read| read.accepted),
        paused: read.and_then(|read| read.paused),
        scan: scan.ok(),
    }
}

#[test]
fn a_word_continued_while_a_tool_still_lays_the_copy_is_read_with_a_start_the_count_and_a_scan() {
    let label = "laying";
    if std::env::var_os("TOD_LAYING_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("laying-root"), Case::new("laying-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let (tod, entry) = (root.join("var/tod"), root.join("var/tod/restoring"));
    let shown = |path: &Path| path.display().to_string();
    let (d, t) = (shown(&data(root)), shown(&tod));
    let before = knob("TOD_LAYING_BEFORE", 400);
    let rested = two_lives(label, root, &side, before, knob("TOD_LAYING_LAST", 40));
    let (mut ids, ahead) = (rested.ids, rested.ahead);
    let tree_of = |state: &str| held.root().join(format!("copy-{state}"));
    let archive_of = |state: &str| held.root().join(format!("copy-{state}.tar"));
    let copied = |state: &str| {
        let tree_dir = shown(&tree_of(state));
        let tree = match std::env::var("TOD_LAYING_TREE").as_deref() {
            Ok("blobs-last") => format!(
                "mkdir -m 700 {tree_dir} && cp -a {d}/sink.jsonl {d}/records {d}/spool {d}/blobs {tree_dir}/"
            ),
            _ => format!("rsync -a {d}/ {tree_dir}/"),
        };
        let archive = format!("tar -C {t} -cf {} data", shown(&archive_of(state)));
        assert!(
            shell(&tree) && shell(&archive),
            "{label}: the copies of the {state} root"
        );
        let held_files = prints(&data(root));
        println!(
            "{label}: a: the copies of the {state} root: files={} names={:?}",
            held_files.len(),
            held_files
                .iter()
                .map(|file| format!("{}={}", file.0, file.1))
                .collect::<Vec<_>>()
        );
        held_files
    };
    let unpaused = copied("unpaused");
    let process = start(root, &side);
    let said = word_through(&side, "pause", None).map(|said| said.exit);
    std::thread::sleep(Duration::from_millis(300));
    ended_by_term(process);
    println!("{label}: a: a third life: pause through the endpoint: {said:?}; stopped by SIGTERM");
    let paused = copied("paused");
    println!(
        "{label}: a: the stopped root is resumed for the words: {}",
        word_on(root, "resume", None)
    );
    let retired = held.root().join("retired-data");
    fs::rename(data(root), &retired).expect("data is moved away");
    let mut lay_us: BTreeMap<&str, u64> = BTreeMap::new();
    for tool in ["cp", "tar", "rsync", "held"] {
        for nth in 0..3 {
            let from = Instant::now();
            let whole = lay_by(tool, &tree_of("unpaused"), &archive_of("unpaused"), root).status();
            let micros = u64::try_from(from.elapsed().as_micros()).unwrap_or(u64::MAX);
            let told = against(&unpaused, &prints(&data(root)));
            println!(
                "{label}: b: a whole laying by {tool}, number {nth}: ok={} took {micros} us; \
                 differ={:?} absent={:?} extra={:?}",
                whole.is_ok_and(|status| status.success()),
                told.differ,
                told.absent,
                told.extra
            );
            lay_us.insert(tool, micros);
            fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        }
    }
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    let from_us = knob("TOD_LAYING_FROM_US", 400);
    let step = knob("TOD_LAYING_STEP_US", 250);
    let stops = knob("TOD_LAYING_STOPS", 8);
    let shares = knob("TOD_LAYING_SHARES", 4);
    let free_shares = knob("TOD_LAYING_FREE", 2);
    let only = |name: &str, value: &str| {
        let list = std::env::var(name).ok();
        list.is_none_or(|list| list.split(',').any(|one| one == value))
    };
    let words: [(&str, Option<&str>, &str); 4] = [
        ("status", None, "unpaused"),
        ("pause", None, "unpaused"),
        ("resume", None, "paused"),
        ("cancel", Some(NO_TASK), "unpaused"),
    ];
    let mut round = 0_u64;
    for mode in ["held", "free"] {
        for (word, task, state) in words {
            if !only("TOD_LAYING_WORDS", word) {
                continue;
            }
            let reference = if state == "paused" {
                &paused
            } else {
                &unpaused
            };
            if word == "resume" {
                let _ = word_on(root, "pause", None);
            }
            for tool in ["cp", "tar", "rsync", "held"] {
                if !only("TOD_LAYING_TOOLS", tool) {
                    continue;
                }
                let each = if mode == "held" { shares } else { free_shares };
                for nth in 0..stops * each {
                    round += 1;
                    let share = nth % each;
                    let delay = from_us + (nth / each) * step;
                    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
                    command.arg(word).arg(data(root)).stdin(Stdio::null());
                    if let Some(task) = task {
                        command.arg(task);
                    }
                    command.stdout(Stdio::piped()).stderr(Stdio::piped());
                    for name in NAMES {
                        command.env_remove(name);
                    }
                    if word == "pause" {
                        let _ = word_on(root, "resume", None);
                    }
                    if word == "resume" {
                        let _ = word_on(root, "pause", None);
                    }
                    let mut child = command.spawn().expect("the word runs");
                    let pid = child.id();
                    std::thread::sleep(Duration::from_micros(delay));
                    let _ = support::signal(pid, SUSPEND);
                    if halted(pid, Duration::from_millis(200)) == 'Z' {
                        let _ = child.wait();
                        println!(
                            "{label}: round={round} mode={mode} word={word} tool={tool} \
                             delay_us={delay} stood=ended-ahead-of-the-stop"
                        );
                        continue;
                    }
                    let stood = stands_at(root, pid);
                    laid(&entry, "file");
                    fs::rename(data(root), &retired).expect("data is moved away");
                    let retired_before = stamps(&retired);
                    let (tree, archive) = (tree_of(state), archive_of(state));
                    let mut line = lay_by(tool, &tree, &archive, root);
                    let stops_itself = tool == "held" && mode == "held";
                    if stops_itself {
                        line.env("TOD_LAY_STOP", "1");
                    }
                    let laying = line.spawn().expect("the laying runs");
                    let leader = laying.id();
                    let lay = lay_us.get(tool).copied().unwrap_or(0);
                    if !stops_itself {
                        std::thread::sleep(Duration::from_micros(lay * (share + 1) / (each + 2)));
                    }
                    let (laying_stood, present, touched, hung) = if mode == "held" {
                        if !stops_itself {
                            group_signal(leader, "-STOP");
                        }
                        let limit = if stops_itself { 5_000 } else { 200 };
                        let mark = halted(leader, Duration::from_millis(limit));
                        let present = stamps(&data(root));
                        let _ = support::signal(pid, CONTINUE);
                        let ended = ends_within(pid, Duration::from_secs(20));
                        let behind = stamps(&data(root));
                        group_signal(leader, "-CONT");
                        let at = if mark == 'Z' { "ended" } else { "stopped" };
                        let touched = names_changed(&present, &behind);
                        (at, present, touched, !ended)
                    } else {
                        let _ = support::signal(pid, CONTINUE);
                        let ended = ends_within(pid, Duration::from_secs(20));
                        ("free", Vec::new(), Vec::new(), !ended)
                    };
                    if hung {
                        let _ = child.kill();
                    }
                    let output = child.wait_with_output().expect("the word ends");
                    let laid_out = laying.wait_with_output().expect("the laying ends");
                    let in_part = present.iter().filter(|stamp| {
                        let whole =
                            |file: &(String, u64, u64)| file.0 == stamp.0 && file.1 == stamp.1;
                        !reference.iter().any(whole)
                    });
                    let in_part: Vec<String> = in_part
                        .map(|stamp| format!("{}={}", stamp.0, stamp.1))
                        .collect();
                    let full = present.len() - in_part.len();
                    let first_out = String::from_utf8_lossy(&output.stdout);
                    let first_out: String =
                        first_out.lines().take(2).collect::<Vec<_>>().join(" / ");
                    let told = against(reference, &prints(&data(root)));
                    let retired_same = stamps(&retired) == retired_before;
                    lifted(&entry);
                    let behind = start_over(root, &side, &ids);
                    let err = String::from_utf8_lossy(&output.stderr);
                    let err = err.trim_end().replace(&shown(root), "<root>");
                    let lay_err = String::from_utf8_lossy(&laid_out.stderr);
                    let lay_err = lay_err.lines().next().unwrap_or("");
                    let lay_err = lay_err.replace(&shown(root), "<root>");
                    println!(
                        "{label}: round={round} mode={mode} word={word} tool={tool} delay_us={delay} \
                         stood={stood} share={share} laying={laying_stood} present={} full={full} \
                         of={} hung={hung} code={:?} out_lines={} err={err:?} touched={touched:?} \
                         laying_ok={} laying_err={lay_err:?} differ={:?} absent={:?} extra={:?} \
                         retired_same={retired_same} {} in_part={in_part:?} first_out={first_out:?}",
                        present.len(),
                        reference.len(),
                        output.status.code(),
                        String::from_utf8_lossy(&output.stdout).lines().count(),
                        laid_out.status.success(),
                        told.differ,
                        told.absent,
                        told.extra,
                        behind.told(ahead)
                    );
                    if data(root).exists() {
                        fs::remove_dir_all(data(root)).expect("the laid copy is removed");
                    }
                    fs::rename(&retired, data(root)).expect("the retired data is laid back");
                }
            }
        }
    }
    let _ = word_on(root, "resume", None);
    let good = one_arrival(root, &side, "behind-the-walk", &mut ids);
    let rows = rows(root, &ids);
    println!(
        "{label}: h: rounds={round}; a last start with one arrival good={good}; rows {}",
        rows.line()
    );
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
}

fn members_of(archive: &Path) -> Vec<(String, u64)> {
    let listed = said_by(&format!("tar -tvf {}", archive.display()));
    let mut found = Vec::new();
    for line in listed.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if let (Some(size), Some(name)) = (fields.get(2), fields.get(5)) {
            found.push(((*name).to_owned(), size.parse().unwrap_or(0)));
        }
    }
    found
}

fn next_of(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

struct Beside<'a> {
    label: &'a str,
    root: &'a Path,
    side: &'a Side,
    ids: &'a [String],
    ahead: u64,
    reference: &'a [(String, u64, u64)],
}

impl Beside<'_> {
    fn read(&self, what: &str) {
        let (root, entry) = (self.root, self.root.join("var/tod/restoring"));
        let told = against(self.reference, &prints(&data(root)));
        let with = tried(root, self.side);
        let refused = with.err.contains("the mark of a root under restore");
        let with_came = with.up.is_some() && with.end.is_none();
        with.stop();
        lifted(&entry);
        let behind = start_over(root, self.side, self.ids);
        println!(
            "{}: {what} laid: differ={:?} absent={:?} extra={:?}; the entry standing: \
             refused_by_the_entry={refused} came_up={with_came}; the entry away: {}",
            self.label,
            told.differ,
            told.absent,
            told.extra,
            behind.told(self.ahead)
        );
        if data(root).exists() {
            fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        }
        laid(&entry, "file");
    }
}

#[test]
fn a_copy_kept_on_another_file_system_and_a_cut_archive_are_put_back_by_the_six_lines() {
    let label = "kept";
    if std::env::var_os("TOD_KEPT_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("kept-root"), Case::new("kept-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let (tod, entry) = (root.join("var/tod"), root.join("var/tod/restoring"));
    let shown = |path: &Path| path.display().to_string();
    let (d, t) = (shown(&data(root)), shown(&tod));
    let before = knob("TOD_KEPT_BEFORE", 400);
    let rested = two_lives(label, root, &side, before, knob("TOD_KEPT_LAST", 40));
    let (mut ids, ahead) = (rested.ids, rested.ahead);
    let reference = prints(&data(root));
    let shm = PathBuf::from(format!("/dev/shm/tod-walk-{}", std::process::id()));
    fs::create_dir(&shm).expect("a directory on the other file system");
    let s = shown(&shm);
    println!(
        "{label}: a: file systems: data and the other: {:?}; files of the stopped root={}",
        said_by(&format!("stat -f -c %T {d} {s}")),
        reference.len()
    );
    let kept_lines = [
        ("cp", format!("cp -a {d} {s}/tree-cp")),
        ("rsync", format!("rsync -a {d}/ {s}/tree-rsync/")),
        ("tar", format!("tar -C {t} -cf {s}/copy.tar data")),
        ("mv", format!("cp -a {d} {s}/tree-mv")),
    ];
    for (tool, line) in &kept_lines {
        let made = shell(line);
        let tree = shm.join(format!("tree-{tool}"));
        let same = (*tool != "tar").then(|| against(&reference, &prints(&tree)));
        let same = same.map(|told| (told.differ, told.absent, told.extra));
        println!(
            "{label}: a: a copy kept on the other file system for {tool}: made={made}; against the \
             root, differ, absent, extra={same:?}"
        );
    }
    let retired = held.root().join("retired-data");
    fs::rename(data(root), &retired).expect("data is moved away");
    laid(&entry, "file");
    let beside = Beside {
        label,
        root,
        side: &side,
        ids: &ids,
        ahead,
        reference: &reference,
    };
    let archive = shm.join("copy.tar");
    let mut lay_us: BTreeMap<&str, u64> = BTreeMap::new();
    for (tool, _) in &kept_lines {
        let tool = *tool;
        let tree = shm.join(format!("tree-{tool}"));
        let from = Instant::now();
        let out = lay_by(tool, &tree, &archive, root).output();
        let micros = u64::try_from(from.elapsed().as_micros()).unwrap_or(u64::MAX);
        lay_us.insert(tool, micros);
        let ok = out.is_ok_and(|out| out.status.success());
        let modes = format!("find {d} -printf '%m\\n' | sort | uniq -c | tr '\\n' ' '");
        let modes = said_by(&modes);
        beside.read(&format!(
            "b: a put-back from the other file system by {tool}: ok={ok} took {micros} us; \
             modes={modes:?}; the source stands={};",
            tree.exists()
        ));
    }
    let kills = knob("TOD_KEPT_KILLS", 20);
    for kind in ["cp", "mv"] {
        let lay = lay_us.get(kind).copied().unwrap_or(0);
        for round in 0..kills {
            let tree = shm.join(format!("tree-{kind}"));
            let source = against(&reference, &prints(&tree));
            let sound = source.differ.is_empty() && source.absent.is_empty();
            if !sound {
                if tree.exists() {
                    fs::remove_dir_all(&tree).expect("the kept copy in part is removed");
                }
                assert!(
                    shell(&format!("cp -a {s}/tree-rsync {}", shown(&tree))),
                    "{label}: the kept copy is made again"
                );
            }
            let mut line = lay_by(kind, &tree, &archive, root);
            let laying = line.spawn().expect("the laying runs");
            let wait = lay * (round % 20 + 1) / 16;
            std::thread::sleep(Duration::from_micros(wait));
            let ended_whole = group_killed(laying);
            let source = against(&reference, &prints(&tree));
            beside.read(&format!(
                "c: {kind} from the other file system round={round} killed {wait} us in: \
                 ended_whole={ended_whole}; the kept copy behind the kill: stands={} differ={:?} \
                 absent={};",
                tree.exists(),
                source.differ,
                source.absent.len()
            ));
        }
    }
    let bytes = fs::read(&archive).expect("the archive reads");
    let members = members_of(&archive);
    let mut ends = Vec::new();
    let mut at = 0_u64;
    for (name, size) in &members {
        at += 512 + size.div_ceil(512) * 512;
        ends.push((name.clone(), at));
    }
    println!(
        "{label}: d: the archive: bytes={} members={} the last member ends at {at}; members={:?}",
        bytes.len(),
        members.len(),
        ends
    );
    let cut = held.root().join("cut.tar");
    let length = bytes.len() as u64;
    let mut seed = knob("TOD_KEPT_SEED", 26);
    let cuts = knob("TOD_KEPT_CUTS", 24);
    let mut lengths: Vec<(String, u64)> = vec![
        ("whole".to_owned(), length),
        ("empty".to_owned(), 0),
        ("the-first-header".to_owned(), 512),
    ];
    for (name, end) in &ends {
        lengths.push((format!("member-end:{name}"), *end));
    }
    for _ in 0..cuts {
        let record = next_of(&mut seed) % (length / 10_240).max(1) * 10_240;
        lengths.push(("record".to_owned(), record));
        lengths.push(("byte".to_owned(), next_of(&mut seed) % length.max(1)));
    }
    for (kind, to) in &lengths {
        let to = usize::try_from(*to).unwrap_or(0).min(bytes.len());
        fs::write(&cut, &bytes[..to]).expect("the cut archive is written");
        let out = lay_by("tar", &cut, &cut, root).output().expect("tar runs");
        let said = String::from_utf8_lossy(&out.stderr);
        let said = said.lines().next().unwrap_or("").to_owned();
        beside.read(&format!(
            "d: tar -xf of the archive cut at {to} of {length} ({kind}): code={:?} said={said:?};",
            out.status.code()
        ));
    }
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    let ordered = held.root().join("copy-blobs-last.tar");
    let made = shell(&format!(
        "tar -C {t} -cf {} --no-recursion data --recursion data/sink.jsonl data/records data/spool \
         data/blobs",
        shown(&ordered)
    ));
    fs::rename(data(root), &retired).expect("data is moved away");
    let ordered_bytes = fs::read(&ordered).expect("the archive with the blob store last reads");
    let mut ordered_ends = Vec::new();
    let mut at = 0_u64;
    for (name, size) in &members_of(&ordered) {
        at += 512 + size.div_ceil(512) * 512;
        ordered_ends.push((name.clone(), at));
    }
    println!(
        "{label}: f: the archive with the blob store last: made={made} bytes={} members={:?}",
        ordered_bytes.len(),
        ordered_ends
    );
    ordered_ends.push(("whole".to_owned(), ordered_bytes.len() as u64));
    for (name, end) in &ordered_ends {
        let to = usize::try_from(*end).unwrap_or(0).min(ordered_bytes.len());
        fs::write(&cut, &ordered_bytes[..to]).expect("the cut archive is written");
        let out = lay_by("tar", &cut, &cut, root).output().expect("tar runs");
        let said = String::from_utf8_lossy(&out.stderr);
        let said = said.lines().next().unwrap_or("").to_owned();
        beside.read(&format!(
            "f: tar -xf of the archive with the blob store last cut at {to} (member-end:{name}): \
             code={:?} said={said:?};",
            out.status.code()
        ));
        if name.contains("/blobs/") && name.ends_with(".db") {
            let laid_again = lay_by("tar", &cut, &cut, root).status();
            lifted(&entry);
            let words = four_words(root);
            let process = start(root, &side);
            let last = usize::try_from(knob("TOD_KEPT_LAST", 40)).unwrap_or(40);
            let repeats = ids.iter().rev().take(last);
            let answered =
                |id: &&String| matches!(side.call(&post("/v1/intake", &event(id))), Ok((202, _)));
            let taken = repeats.filter(answered).count();
            std::thread::sleep(Duration::from_millis(300));
            let rested = comes_inside(Duration::from_secs(30), || at_rest(&side));
            let read = health_through(&side).map(|read| read.line());
            ended_by_term(process);
            let scan = std::panic::catch_unwind(|| rows(root, &ids).line());
            println!(
                "{label}: g: the root with the payloads gone: laid={:?}; the words: {words}; a start, \
                 then a repeat of each of the last {last} keys: answered_202={taken} rested={rested}; \
                 the document: {read:?}; rows {:?}",
                laid_again.map(|status| status.code()),
                scan.ok()
            );
            fs::remove_dir_all(data(root)).expect("the laid copy is removed");
            laid(&entry, "file");
        }
    }
    let zipped = held.root().join("copy.tgz");
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    let made = shell(&format!("tar -C {t} -czf {} data", shown(&zipped)));
    fs::rename(data(root), &retired).expect("data is moved away");
    let bytes = fs::read(&zipped).expect("the compressed archive reads");
    let length = bytes.len() as u64;
    println!("{label}: e: the compressed archive: made={made} bytes={length}");
    for nth in 0..=cuts {
        let to = if nth == cuts {
            length
        } else {
            next_of(&mut seed) % length.max(1)
        };
        let to = usize::try_from(to).unwrap_or(0).min(bytes.len());
        fs::write(&cut, &bytes[..to]).expect("the cut archive is written");
        let out = lay_by("tar", &cut, &cut, root).output().expect("tar runs");
        let said = String::from_utf8_lossy(&out.stderr);
        let said = said.lines().next().unwrap_or("").to_owned();
        beside.read(&format!(
            "e: tar -xf of the compressed archive cut at {to} of {length}: code={:?} said={said:?};",
            out.status.code()
        ));
    }
    lifted(&entry);
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    fs::remove_dir_all(&shm).expect("the copies on the other file system are removed");
    let good = one_arrival(root, &side, "behind-the-walk", &mut ids);
    let rows = rows(root, &ids);
    println!(
        "{label}: h: a last start with one arrival good={good}; rows {}",
        rows.line()
    );
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
}

fn timed_line(line: &str) -> (Option<i32>, u128, String) {
    let from = Instant::now();
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(line).stdin(Stdio::null());
    let output = command.output().expect("the shell runs");
    let took = from.elapsed().as_millis();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    let first: Vec<&str> = text.lines().take(3).collect();
    (output.status.code(), took, first.join(" | "))
}

fn out_of_cache(places: &[&Path]) {
    for place in places {
        let line = format!(
            "find {} -type f -size +0 -exec sh -c 'for f; do dd of=\"$f\" oflag=nocache \
             conv=notrunc,fdatasync count=0 status=none; done' sh {{}} +",
            place.display()
        );
        let _ = shell(&line);
    }
}

fn file_ending(dir: &Path, end: &str) -> PathBuf {
    let mut found = Vec::new();
    support::files_under(dir, &mut found);
    found.sort();
    let ends = |path: &&PathBuf| path.to_str().is_some_and(|name| name.ends_with(end));
    let file = found.iter().find(ends);
    file.cloned()
        .unwrap_or_else(|| panic!("a file that ends in {end} under {}", dir.display()))
}

fn cut_to(file: &Path, length: u64) {
    let open = fs::OpenOptions::new().write(true).open(file);
    let open = open.expect("the file opens for the cut");
    open.set_len(length).expect("the file is cut");
}

fn one_byte_changed(file: &Path) {
    use std::os::unix::fs::FileExt;

    let open = fs::OpenOptions::new().read(true).write(true).open(file);
    let open = open.expect("the file opens for the change");
    let at = open.metadata().expect("the file's length").len() / 2;
    let mut byte = [0_u8; 1];
    open.read_exact_at(&mut byte, at).expect("one byte reads");
    byte[0] = !byte[0];
    open.write_all_at(&byte, at).expect("one byte is written");
}

fn named_events(root: &Path, named: &[String]) -> Option<[usize; 4]> {
    let read = || {
        let opened = stores::open_on(&data(root), tod::load::host_clock()).ok()?;
        let wanted: HashSet<&str> = named.iter().map(String::as_str).collect();
        let events = support::events(&opened.records);
        let (mut found, mut handled, mut held) = (0, 0, 0);
        for event in &events {
            if wanted.contains(event.delivery_id.key().as_str()) {
                found += 1;
                handled += usize::from(event.status == EventStatus::Handled);
                let stored = opened.blobs.get(event.compartment, &event.payload_hash);
                held += usize::from(matches!(stored, Ok(Some(_))));
            }
        }
        Some([events.len(), found, handled, held])
    };
    std::panic::catch_unwind(read).ok().flatten()
}

fn last_life(root: &Path, named: &[String]) -> String {
    match named_events(root, named) {
        Some([events, found, handled, held]) => format!(
            "events={events} of_the_named_{}: found={found} handled={handled} payload_held={held}",
            named.len()
        ),
        None => "the stores did not open".to_owned(),
    }
}

struct Up {
    came: bool,
    told: String,
    accepted: Option<u64>,
    tried: Tried,
}

fn up_over(root: &Path, side: &Side) -> Up {
    let limit = u128::from(knob("TOD_START_LIMIT_S", 60)) * 1_000;
    let halt = AtomicBool::new(false);
    let (tried, reasons) = std::thread::scope(|scope| {
        let watch = scope.spawn(|| {
            let (from, mut seen) = (Instant::now(), Vec::<(u128, String)>::new());
            while !halt.load(Ordering::SeqCst) && from.elapsed().as_millis() < limit + 5_000 {
                let read = health_of(root);
                if seen.last().is_none_or(|last| last.1 != read) {
                    seen.push((from.elapsed().as_millis(), read));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            seen
        });
        let tried = tried_within(root, side, limit);
        halt.store(true, Ordering::SeqCst);
        let seen = watch.join().expect("the watch of the health file ends");
        (tried, seen)
    });
    let came = tried.up.is_some() && tried.end.is_none();
    let read = if came {
        let _ = comes_inside(Duration::from_secs(5), || health_through(side).is_ok());
        health_through(side).ok()
    } else {
        None
    };
    let told = match &read {
        Some(read) => format!(
            "up in {:?} ms; the health file by ms: {reasons:?}; the document: {}",
            tried.up,
            read.line()
        ),
        None => format!(
            "ended: {}; the health file by ms: {reasons:?}",
            tried.line()
        ),
    };
    Up {
        came,
        told,
        accepted: read.and_then(|read| read.accepted),
        tried,
    }
}

fn document_text(side: &Side) -> String {
    match side.call(&get("/v1/health")) {
        Ok((code, body)) => format!("{code} {}", String::from_utf8_lossy(&body)),
        Err(error) => format!("no answer: {error}"),
    }
}

#[test]
fn the_compare_of_the_laid_files_with_the_copys_list_tells_each_damaged_laying_of_a_kept_root() {
    let label = "proof";
    let Some(kept) = std::env::var_os("TOD_PROOF_ROOT").map(PathBuf::from) else {
        return;
    };
    let (case, held) = (Case::new("proof-root"), Case::new("proof-side"));
    let root = case.root();
    let shown = |path: &Path| path.display().to_string();
    let by_reference = format!(
        "cp -a --reflink=always {}/var {}/",
        shown(&kept),
        shown(root)
    );
    let copied = timed_line(&by_reference);
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let (tod, entry) = (root.join("var/tod"), root.join("var/tod/restoring"));
    let (d, t, h) = (shown(&data(root)), shown(&tod), shown(held.root()));
    println!(
        "{label}: a: the kept root copied by reference: code, ms, said={copied:?}; files={}",
        stamps(&data(root)).len()
    );
    let last = knob("TOD_PROOF_LAST", 40);
    let Up {
        came,
        told,
        accepted,
        tried: life,
    } = up_over(root, &side);
    println!("{label}: a: the start over the kept root: {told}");
    assert!(came, "{label}: the start over the kept root came up");
    let before = accepted.unwrap_or(0);
    let taken = std::sync::atomic::AtomicU64::new(0);
    let ids = burst_of(&side, "last-life", last, &taken);
    let rests_at = |count: u64, pending: u64| {
        let read = health_through(&side).ok();
        read.is_some_and(|read| {
            read.accepted == Some(count) && read.pending == Some(pending) && read.leases == 0
        })
    };
    until(
        "the last life's arrivals end",
        Duration::from_secs(120),
        || rests_at(before + last, 0),
    );
    std::thread::sleep(Duration::from_millis(300));
    let ahead = health_through(&side).ok().and_then(|read| read.accepted);
    let ahead = ahead.unwrap_or(0);
    life.stop();
    let files = stamps(&data(root));
    println!(
        "{label}: a: the last life: answered_202={} accepted at rest={ahead} (before it {before}); \
         stopped by SIGTERM; files under data={} bytes={} logs={:?}",
        ids.len(),
        files.len(),
        files.iter().map(|file| file.1).sum::<u64>(),
        log_bytes(root)
    );
    for file in &files {
        println!("{label}: a: file {} {}", file.0, file.1);
    }
    let (tree, archive) = (held.root().join("tree"), held.root().join("copy.tar"));
    let (lists, ordered) = (
        held.root().join("lists"),
        held.root().join("blobs-last.tar"),
    );
    fs::create_dir(&lists).expect("the lists' directory");
    let (c, a, l, o) = (
        shown(&tree),
        shown(&archive),
        shown(&lists),
        shown(&ordered),
    );
    let makes = [
        ("rsync -a", format!("rsync -a {d}/ {c}/")),
        ("tar -cf", format!("tar -C {t} -cf {a} data")),
        (
            "tar -cf with the blob store last",
            format!(
                "tar -C {t} -cf {o} --no-recursion data --recursion data/sink.jsonl data/records \
                 data/spool data/blobs"
            ),
        ),
        (
            "the list of names",
            format!("(cd {c} && find . -type f | sort) > {l}/copy.names; wc -l < {l}/copy.names"),
        ),
        (
            "the list of names and sizes",
            format!("(cd {c} && find . -type f -printf '%p %s\\n' | sort) > {l}/copy.sizes"),
        ),
        (
            "the list of sums",
            format!(
                "(cd {c} && find . -type f -exec sha256sum {{}} + | sort -k 2) > {l}/copy.sums"
            ),
        ),
        (
            "the archive's sum",
            format!("sha256sum {a} > {l}/archive.sum"),
        ),
        (
            "the archive's count of members",
            format!("tar -tf {a} | wc -l > {l}/archive.members; cat {l}/archive.members"),
        ),
    ];
    for (name, line) in &makes {
        println!(
            "{label}: b: made: {name}: code, ms, said={:?}",
            timed_line(line)
        );
    }
    let mut cut_at = 0_u64;
    let mut at = 0_u64;
    for (name, size) in &members_of(&ordered) {
        at += 512 + size.div_ceil(512) * 512;
        if name.contains("/blobs/") && name.ends_with(".db") {
            cut_at = at;
        }
    }
    let cut = held.root().join("cut.tar");
    let made = shell(&format!("head -c {cut_at} {o} > {}", shown(&cut)));
    println!(
        "{label}: b: the archive with the blob store last cut behind the compartment's file at {cut_at} of {at}: made={made}"
    );
    let forms = [
        (
            "count-and-names",
            format!("(cd {d} && find . -type f | sort) | diff - {l}/copy.names"),
        ),
        (
            "names-and-sizes",
            format!("(cd {d} && find . -type f -printf '%p %s\\n' | sort) | diff - {l}/copy.sizes"),
        ),
        (
            "sums",
            format!("cd {d} && sha256sum --quiet -c {l}/copy.sums"),
        ),
        ("diff-r", format!("diff -r {c} {d}")),
        ("tar-d", format!("tar -C {t} -df {a}")),
    ];
    let proofs = [
        (
            "archive-sum",
            format!("sha256sum --quiet -c {l}/archive.sum"),
        ),
        (
            "archive-members",
            format!("test \"$(tar -tf {a} | wc -l)\" = \"$(cat {l}/archive.members)\""),
        ),
    ];
    let retired = held.root().join("retired-data");
    laid(&entry, "file");
    fs::rename(data(root), &retired).expect("data is moved away");
    let whole = timed_line(&format!("cp -a {c} {d}"));
    println!("{label}: c: the whole laying by cp -a: code, ms, said={whole:?}");
    let times = knob("TOD_PROOF_TIMES", 3);
    for state in ["out-of-cache", "in-cache"] {
        if state == "in-cache" {
            let read =
                format!("cat {a} > /dev/null; find {d} {c} -type f -exec cat {{}} + > /dev/null");
            println!("{label}: c: each file read once: {:?}", timed_line(&read));
        }
        for (name, line) in forms.iter().chain(&proofs) {
            let mut took = Vec::new();
            let mut codes = Vec::new();
            for _ in 0..times {
                if state == "out-of-cache" {
                    out_of_cache(&[&data(root), &tree, &archive]);
                }
                let (code, ms, _) = timed_line(line);
                took.push(ms);
                codes.push(code);
            }
            println!("{label}: c: the compare {name} {state}: ms={took:?} codes={codes:?}");
        }
    }
    out_of_cache(&[&data(root)]);
    println!(
        "{label}: c: the record store's file behind a drop of its cached pages: {:?}",
        said_by(&format!("fincore {d}/records/store.db"))
    );
    fs::remove_dir_all(data(root)).expect("the laid copy is removed");
    let blobs = data(root).join("blobs");
    let half = |file: &Path| cut_to(file, fs::metadata(file).map_or(0, |meta| meta.len()) / 2);
    let kinds = [
        "whole",
        "no-blob-log",
        "no-record-log",
        "no-spool-log",
        "empty-blob-log",
        "blob-log-in-part",
        "record-main-in-part",
        "one-byte-changed",
        "status-over-it",
        "tar-cut-blobs-last",
        "tar-whole",
    ];
    for kind in kinds {
        let laying = match kind {
            "tar-whole" => timed_line(&format!("tar -C {t} -xf {a}")),
            "tar-cut-blobs-last" => timed_line(&format!("tar -C {t} -xf {}", shown(&cut))),
            _ => timed_line(&format!("cp -a {c} {d}")),
        };
        match kind {
            "no-blob-log" => {
                fs::remove_file(file_ending(&blobs, ".db-wal")).expect("the log leaves");
            }
            "no-record-log" => {
                fs::remove_file(data(root).join("records/store.db-wal")).expect("the log leaves");
            }
            "no-spool-log" => {
                fs::remove_file(data(root).join("spool/spool.db-wal")).expect("the log leaves");
            }
            "empty-blob-log" => cut_to(&file_ending(&blobs, ".db-wal"), 0),
            "blob-log-in-part" => half(&file_ending(&blobs, ".db-wal")),
            "record-main-in-part" => half(&data(root).join("records/store.db")),
            "one-byte-changed" => one_byte_changed(&file_ending(&blobs, ".db")),
            "status-over-it" => {
                lifted(&entry);
                let said = word_on(root, "status", None);
                laid(&entry, "file");
                println!("{label}: d: a status over the laid copy: {said}");
            }
            _ => {}
        }
        let mut answers = Vec::new();
        for (name, line) in &forms {
            let (code, ms, said) = timed_line(line);
            answers.push(format!("{name}: code={code:?} ms={ms} said={said:?}"));
        }
        lifted(&entry);
        let Up {
            came,
            told,
            accepted,
            tried,
        } = up_over(root, &side);
        tried.stop();
        let scan = if came {
            last_life(root, &ids)
        } else {
            "-".to_owned()
        };
        println!(
            "{label}: d: the laying {kind}: laid={laying:?}; the compares: {}; the entry away: {told}; \
             accepted equal to the count ahead={}; the last life: {scan}",
            answers.join("; "),
            accepted == Some(ahead)
        );
        if data(root).exists() {
            fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        }
        laid(&entry, "file");
    }
    for road in ["no-blob-log", "tar-cut-blobs-last"] {
        let laying = if road == "no-blob-log" {
            let laying = timed_line(&format!("cp -a {c} {d}"));
            fs::remove_file(file_ending(&blobs, ".db-wal")).expect("the log leaves");
            laying
        } else {
            timed_line(&format!("tar -C {t} -xf {}", shown(&cut)))
        };
        lifted(&entry);
        let Up {
            came, told, tried, ..
        } = up_over(root, &side);
        let (mut new_ids, mut drained) = (Vec::new(), false);
        if came {
            new_ids = burst_of(&side, &format!("behind-{road}"), 20, &taken);
            drained = comes_inside(Duration::from_secs(30), || rests_at(ahead + 20, 0));
        }
        let document = document_text(&side);
        tried.stop();
        println!(
            "{label}: e: handled events without their payloads by the road {road}: laid={laying:?}; a \
             start: {told}; 20 new keys: answered_202={} drained={drained}; the document: {document}; \
             the last life: {}; the new keys: {}; the words on the stopped root: {}; the status: {}",
            new_ids.len(),
            last_life(root, &ids),
            last_life(root, &new_ids),
            four_words(root),
            binary(root, &["status"])
        );
        fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        laid(&entry, "file");
    }
    lifted(&entry);
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    let Up {
        came,
        told,
        tried: life,
        ..
    } = up_over(root, &side);
    assert!(came, "{label}: the life under a pause came up: {told}");
    let paused = word_through(&side, "pause", None).map(|said| (said.exit, said.out));
    let held_ids = burst_of(&side, "paused-life", last, &taken);
    let stood = comes_inside(Duration::from_secs(60), || rests_at(ahead + last, last));
    let document = document_text(&side);
    life.stop();
    println!(
        "{label}: f: a life under a pause: paused={paused:?} answered_202={} stood pending={stood}; the \
         document: {document}; logs={:?}",
        held_ids.len(),
        log_bytes(root)
    );
    let c2 = format!("{h}/tree-paused");
    let copy = timed_line(&format!("rsync -a {d}/ {c2}/"));
    println!("{label}: f: the copy of the paused root by rsync -a: {copy:?}");
    laid(&entry, "file");
    fs::rename(data(root), &retired).expect("data is moved away");
    let brief = |read: &Document| {
        format!(
            "status={} paused={:?} state={} accepted={:?} pending={:?} leases_held={}",
            read.status, read.paused, read.state, read.accepted, read.pending, read.leases
        )
    };
    for road in ["whole", "no-blob-log"] {
        let laying = timed_line(&format!("cp -a {c2} {d}"));
        if road == "no-blob-log" {
            fs::remove_file(file_ending(&blobs, ".db-wal")).expect("the log leaves");
        }
        lifted(&entry);
        let said = side.text("err").len();
        let Up {
            told, mut tried, ..
        } = up_over(root, &side);
        let resumed =
            word_through(&side, "resume", None).map(|said| (said.exit, said.out, said.err));
        let (from, mut seen) = (Instant::now(), Vec::<(u128, String)>::new());
        while from.elapsed() < Duration::from_secs(knob("TOD_PROOF_DRAIN_S", 15)) {
            let line = health_through(&side).map_or_else(|error| error, |read| brief(&read));
            if seen.last().is_none_or(|last| last.1 != line) {
                seen.push((from.elapsed().as_millis(), line));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let through =
            word_through(&side, "status", None).map(|said| (said.exit, said.out, said.err));
        let new_ids = burst_of(&side, &format!("behind-pending-{road}"), 20, &taken);
        let _ = comes_inside(Duration::from_secs(10), || at_rest(&side));
        let behind = health_through(&side).map_or_else(|error| error, |read| brief(&read));
        let answered =
            |id: &&String| matches!(side.call(&post("/v1/intake", &event(id))), Ok((202, _)));
        let repeats = held_ids.iter().filter(answered).count();
        let rested = comes_inside(Duration::from_secs(30), || at_rest(&side));
        let document = document_text(&side);
        let state = |process: &std::process::Child| support::process_state(process.id());
        let ended = if tried.process.as_ref().map(state) == Some('Z') {
            let status = tried
                .process
                .take()
                .and_then(|mut process| process.wait().ok());
            format!("by itself: {status:?}")
        } else {
            tried.stop();
            "by SIGTERM".to_owned()
        };
        let err = side.text("err");
        let err = err
            .get(said..)
            .unwrap_or("")
            .replace(&shown(root), "<root>");
        println!(
            "{label}: g: pending events without their payloads, the laying {road}: laid={laying:?}; a \
             start: {told}; resume through the endpoint: {resumed:?}; the document by ms: {seen:?}; the \
             status through the endpoint: {through:?}; 20 new keys behind it: answered_202={} and the \
             document up to 10 s on: {behind}; a repeat of each key: answered_202={repeats} \
             rested={rested}; the document: {document}; the service ended {ended}; its standard \
             error: {err:?}; the paused life: {}; the new keys: {}; the status on the stopped root: {}",
            new_ids.len(),
            last_life(root, &held_ids),
            last_life(root, &new_ids),
            binary(root, &["status"])
        );
        fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        laid(&entry, "file");
    }
    lifted(&entry);
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    println!(
        "{label}: h: the root behind the walk: {}",
        last_life(root, &ids)
    );
    case.finish();
    held.finish();
}

fn one_more_life(
    label: &str,
    root: &Path,
    side: &Side,
    tag: &str,
    last: u64,
) -> (Vec<String>, u64) {
    let Up {
        came,
        told,
        accepted,
        tried: life,
    } = up_over(root, side);
    assert!(
        came,
        "{label}: the start over the kept root came up: {told}"
    );
    let before = accepted.unwrap_or(0);
    let taken = std::sync::atomic::AtomicU64::new(0);
    let ids = burst_of(side, tag, last, &taken);
    until("the life's arrivals end", Duration::from_secs(120), || {
        let read = health_through(side).ok();
        read.is_some_and(|read| {
            read.accepted == Some(before + last) && read.pending == Some(0) && read.leases == 0
        })
    });
    std::thread::sleep(Duration::from_millis(300));
    let ahead = health_through(side).ok().and_then(|read| read.accepted);
    let ahead = ahead.unwrap_or(0);
    life.stop();
    println!(
        "{label}: a: one more life: {told}; answered_202={} accepted at rest={ahead}; stopped by \
         SIGTERM; logs={:?}",
        ids.len(),
        log_bytes(root)
    );
    (ids, ahead)
}

type AtomicCount = std::sync::atomic::AtomicU64;

static WORD_SPANS: Mutex<Vec<(String, u128, u128, bool)>> = Mutex::new(Vec::new());

static FLIGHT_TRACES: AtomicCount = AtomicCount::new(0);

fn epoch_us() -> u128 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.expect("a clock behind 1970").as_micros()
}

fn status_until(
    root: &Path,
    gap: Duration,
    halt: &AtomicBool,
    tally: &Mutex<BTreeMap<String, u64>>,
    (says, phase): (&[&str], Duration),
    (first, base, mark, flown): (usize, Instant, &AtomicCount, &AtomicCount),
) {
    let shown = root.display().to_string();
    let waited = |length: Duration| {
        let from = Instant::now();
        while from.elapsed() < length && !halt.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    waited(phase);
    let mut said = first;
    while !halt.load(Ordering::SeqCst) {
        let word = says[said % says.len()];
        let (word, task) = word
            .split_once(':')
            .map_or((word, None), |(word, task)| (word, Some(task)));
        said += 1;
        let trace_dir = std::env::var_os("TOD_LOOP_FLIGHT_TRACE").filter(|_| said == first + 1);
        let mut command = if let Some(dir) = trace_dir {
            let _ = fs::create_dir_all(&dir);
            let nth = FLIGHT_TRACES.fetch_add(1, Ordering::SeqCst);
            let to = Path::new(&dir).join(format!("flight-{nth}-{word}.strace"));
            let mut traced = Command::new("strace");
            traced.args(["-f", "-ttt", "-T", "-o"]).arg(to);
            traced.arg(env!("CARGO_BIN_EXE_tod"));
            traced
        } else {
            Command::new(env!("CARGO_BIN_EXE_tod"))
        };
        command.arg(word).arg(data(root)).stdin(Stdio::null());
        if let Some(task) = task {
            command.arg(task);
        }
        for name in NAMES {
            command.env_remove(name);
        }
        let began = base.elapsed().as_micros();
        let Ok(output) = command.output() else {
            continue;
        };
        let ended = base.elapsed().as_micros();
        let entry_at = u128::from(mark.load(Ordering::SeqCst));
        let in_flight = entry_at > 0 && began <= entry_at && ended >= entry_at;
        if in_flight {
            flown.fetch_add(1, Ordering::SeqCst);
        }
        let err = String::from_utf8_lossy(&output.stderr);
        let first = err.lines().next().unwrap_or("").replace(&shown, "<root>");
        let flight = if in_flight {
            " in-flight-at-the-entry"
        } else {
            ""
        };
        let key = format!(
            "{word}{flight} code={:?} err={first:?}",
            output.status.code()
        );
        let span = (
            format!("{word} code={:?}", output.status.code()),
            began,
            ended,
            in_flight,
        );
        WORD_SPANS.lock().expect("the spans").push(span);
        *tally.lock().expect("the tally").entry(key).or_default() += 1;
        waited(gap);
    }
}

fn holders_named(dir: &str) -> (Vec<String>, u128) {
    let from = Instant::now();
    let said = said_by(&format!("lsof +D {dir} 2>/dev/null"));
    let ms = from.elapsed().as_millis();
    let commands = said.lines().skip(1);
    let mut names: Vec<String> = commands
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names.dedup();
    (names, ms)
}

fn holders_until(
    dir: &str,
    halt: &AtomicBool,
    tally: &Mutex<BTreeMap<String, u64>>,
    lengths: &Mutex<Vec<u128>>,
) {
    while !halt.load(Ordering::SeqCst) {
        let (names, ms) = holders_named(dir);
        let key = format!("a read of the holders in the loop named {names:?}");
        *tally.lock().expect("the tally").entry(key).or_default() += 1;
        lengths.lock().expect("the lengths").push(ms);
    }
}

fn left_open(label: &str, root: &Path, side: &Side, held: &Path) -> (u64, Option<String>) {
    let taken = std::sync::atomic::AtomicU64::new(0);
    let claims = || -> usize { side.lives().iter().map(|life| life.claims.len()).sum() };
    let (mut ahead, mut tries) = (0, Vec::new());
    for nth in 0..knob("TOD_LOOP_OPEN_TRIES", 8) {
        let Up {
            came,
            told,
            mut tried,
            ..
        } = up_over(root, side);
        assert!(came, "{label}: the start of the open life came up: {told}");
        let rested = comes_inside(Duration::from_secs(60), || at_rest(side));
        let paused = word_through(side, "pause", None).map(|said| said.exit);
        let before = health_through(side).ok().and_then(|read| read.accepted);
        let count = knob("TOD_LOOP_OPEN_KEYS", 64);
        let ids = burst_of(side, &format!("open-life-{nth}"), count, &taken);
        let stood = comes_inside(Duration::from_secs(60), || {
            let read = health_through(side).ok();
            read.and_then(|read| read.pending) == Some(count)
        });
        ahead = health_through(side)
            .ok()
            .and_then(|read| read.accepted)
            .unwrap_or(0);
        let claimed = claims();
        let resumed = word_through(side, "resume", None).map(|said| said.exit);
        let from = Instant::now();
        while claims() == claimed && from.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_micros(200));
        }
        let mut process = tried.process.take().expect("the open life's process");
        process.kill().expect("the service takes SIGKILL");
        let _ = process.wait();
        let probe = held.join(format!("probe-{nth}"));
        fs::create_dir(&probe).expect("the probe's directory");
        let copied = shell(&format!(
            "cp -a --reflink=always {}/var {}/",
            root.display(),
            probe.display()
        ));
        let open = open_tasks(&probe);
        let _ = fs::remove_dir_all(&probe);
        tries.push(format!(
            "try {nth}: rested={rested} pause={paused:?} accepted before={before:?} keys={} pending \
             stood={stood} accepted={ahead} resume={resumed:?} killed {} us behind the resume; the \
             probe copied={copied}; tasks that are not done: {open:?}",
            ids.len(),
            from.elapsed().as_micros()
        ));
        if let Some((id, _)) = open.first() {
            println!(
                "{label}: a: a life ended by SIGKILL inside its drain: {tries:#?}; logs={:?}",
                log_bytes(root)
            );
            return (ahead, Some(id.clone()));
        }
    }
    println!("{label}: a: no task was left open: {tries:#?}");
    (ahead, None)
}

#[test]
fn a_status_in_a_loop_of_its_own_beside_a_tools_laying_of_a_kept_root_is_read_with_a_start() {
    let label = "loop";
    let Some(kept) = std::env::var_os("TOD_LOOP_ROOT").map(PathBuf::from) else {
        return;
    };
    let (case, held) = (Case::new("loop-root"), Case::new("loop-side"));
    let root = case.root();
    let shown = |path: &Path| path.display().to_string();
    let by_reference = format!(
        "cp -a --reflink=always {}/var {}/",
        shown(&kept),
        shown(root)
    );
    assert!(
        shell(&by_reference),
        "{label}: the kept root is copied by reference"
    );
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let (tod, entry) = (root.join("var/tod"), root.join("var/tod/restoring"));
    let (d, t) = (shown(&data(root)), shown(&tod));
    let last = knob("TOD_LOOP_LAST", 40);
    let (ids, ahead) = one_more_life(label, root, &side, "last-life", last);
    let (ahead, task) = if std::env::var_os("TOD_LOOP_OPEN").is_some() {
        left_open(label, root, &side, held.root())
    } else {
        (ahead, None)
    };
    let (tree, archive) = (held.root().join("tree"), held.root().join("copy.tar"));
    let (c, a) = (shown(&tree), shown(&archive));
    let o = shown(&held.root().join("blobs-last.tar"));
    let copies = [
        timed_line(&format!("rsync -a {d}/ {c}/")),
        timed_line(&format!("tar -C {t} -cf {a} data")),
        timed_line(&format!(
            "tar -C {t} -cf {o} --no-recursion data --recursion data/sink.jsonl data/records \
             data/spool data/blobs"
        )),
    ];
    let reference = prints(&data(root));
    println!(
        "{label}: a: the copies by rsync -a, tar -cf and tar -cf with the blob store last: {copies:?}; files of the stopped root={} bytes={}",
        reference.len(),
        reference.iter().map(|file| file.1).sum::<u64>()
    );
    let line_of = |tool: &str| match tool {
        "cp" => format!("cp -a {c} {d}"),
        "cpb" => format!("cp -a --reflink=never {c} {d}"),
        "tar" => format!("tar -C {t} -xf {a}"),
        "last" => format!("tar -C {t} -xf {o}"),
        _ => format!("rsync -a {c}/ {d}/"),
    };
    let retired = held.root().join("retired-data");
    let tools = std::env::var("TOD_LOOP_TOOLS").unwrap_or_else(|_| "cp,tar,rsync".to_owned());
    let arms =
        std::env::var("TOD_LOOP_ARMS").unwrap_or_else(|_| "entry,entry-lsof,bare".to_owned());
    fs::rename(data(root), &retired).expect("data is moved away");
    for tool in tools.split(',') {
        let mut took = Vec::new();
        for _ in 0..3 {
            took.push(timed_line(&line_of(tool)).1);
            fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        }
        println!("{label}: a: a whole laying by {tool} with nothing beside it: ms={took:?}");
    }
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    let (words, gap) = (knob("TOD_LOOP_WORDS", 1), knob("TOD_LOOP_GAP_MS", 0));
    let gap = Duration::from_millis(gap);
    let mut seed = knob("TOD_LOOP_SEED", 27);
    let says = std::env::var("TOD_LOOP_SAYS").unwrap_or_else(|_| "status".to_owned());
    let cancel = format!("cancel:{}", task.as_deref().unwrap_or(NO_TASK));
    let says = says.split(',');
    let says: Vec<&str> = says
        .map(|word| {
            if word == "cancel" {
                cancel.as_str()
            } else {
                word
            }
        })
        .collect();
    let holders = knob("TOD_LOOP_HOLDERS", 0);
    let phase_ms = knob("TOD_LOOP_PHASE_MS", 0);
    let start_equal = knob("TOD_LOOP_START_EQUAL", 1) == 1;
    let held_us = knob("TOD_LOOP_HELD_US", 12_000).max(1);
    let sized = |files: &[(String, u64, u64)]| -> Vec<(String, u64)> {
        files.iter().map(|file| (file.0.clone(), file.1)).collect()
    };
    let full = usize::try_from(last).unwrap_or(0);
    for arm in arms.split(',') {
        let rounds = if arm == "bare" {
            knob("TOD_LOOP_BARE", 30)
        } else {
            knob("TOD_LOOP_ROUNDS", 40)
        };
        for tool in tools.split(',') {
            let tally = Mutex::new(BTreeMap::new());
            let lengths = Mutex::new(Vec::new());
            let (mut same, mut whole, mut lost, mut ended) = (0_u64, 0_u64, 0_u64, 0_u64);
            let mut alike = 0_u64;
            let (mut flights, mut flight_differs, mut ahead_of_stop) = (0_u64, 0_u64, 0_u64);
            let mut lay_ms = Vec::new();
            for round in 0..rounds {
                let halt = AtomicBool::new(false);
                let ahead_of_it = next_of(&mut seed) % 8_000;
                let wait = match knob("TOD_LOOP_ENTRY_WITHIN_MS", 0) {
                    0 => Duration::from_millis(30) + Duration::from_micros(ahead_of_it),
                    within => Duration::from_micros(next_of(&mut seed) % (within * 1_000)),
                };
                let phase = match phase_ms {
                    0 => Duration::ZERO,
                    phase_ms => Duration::from_millis(next_of(&mut seed) % phase_ms),
                };
                let (held_arm, gated) = (arm.starts_with("held"), arm.ends_with("-gate"));
                let turn = usize::try_from(round).unwrap_or(0);
                let (base, mark) = (Instant::now(), AtomicCount::new(0));
                let flown = AtomicCount::new(0);
                let first = if gap.is_zero() { 0 } else { turn };
                if std::env::var_os("TOD_LOOP_COLD").is_some() {
                    out_of_cache(&[&data(root), &tree]);
                }
                if std::env::var_os("TOD_LOOP_KILLED").is_some() {
                    let Up {
                        came, mut tried, ..
                    } = up_over(root, &side);
                    if came {
                        for nth in 0..knob("TOD_LOOP_KILLED_KEYS", 1) {
                            let id = format!("killed-{arm}-{tool}-{round}-{nth}");
                            let _ = side.call(&post("/v1/intake", &event(&id)));
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    if let Some(mut process) = tried.process.take() {
                        let _ = process.kill();
                        let _ = process.wait();
                    }
                }
                let logs_ahead: u64 = log_bytes(root).iter().map(|log| log.1).sum();
                if let Some(dir) = std::env::var_os("TOD_LOOP_TRACE") {
                    let _ = fs::create_dir_all(&dir);
                    let to = Path::new(&dir).join(format!("round-{round}.strace"));
                    let line = format!(
                        "strace -f -ttt -T -o {} {} status {} > /dev/null 2>&1",
                        to.display(),
                        env!("CARGO_BIN_EXE_tod"),
                        data(root).display()
                    );
                    println!(
                        "{label}: t: round={round} log_bytes_ahead={logs_ahead} a status under a \
                         trace: {:?}; log bytes behind it: {:?}",
                        timed_line(&line),
                        log_bytes(root)
                    );
                }
                let mut held_word = None;
                if held_arm {
                    let word = says[turn % says.len()];
                    let (word, task) = word
                        .split_once(':')
                        .map_or((word, None), |(word, task)| (word, Some(task)));
                    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
                    command.arg(word).arg(data(root)).stdin(Stdio::null());
                    if let Some(task) = task {
                        command.arg(task);
                    }
                    command.stdout(Stdio::piped()).stderr(Stdio::piped());
                    for name in NAMES {
                        command.env_remove(name);
                    }
                    let child = command.spawn().expect("the word runs");
                    let pid = child.id();
                    std::thread::sleep(Duration::from_micros(next_of(&mut seed) % held_us));
                    let _ = support::signal(pid, SUSPEND);
                    if halted(pid, Duration::from_millis(200)) == 'Z' {
                        let _ = child.wait_with_output();
                        ahead_of_stop += 1;
                        continue;
                    }
                    let key = format!("the held word {word} stood at {}", stands_at(root, pid));
                    *tally.lock().expect("the tally").entry(key).or_default() += 1;
                    held_word = Some((child, word));
                }
                let held_pid = held_word.as_ref().map(|(child, _)| child.id());
                let continued = AtomicBool::new(false);
                let (loops_now, readers_now) = if held_arm { (0, 0) } else { (words, holders) };
                let mut instants = [0_u128; 3];
                let laying = std::thread::scope(|scope| {
                    let loops: Vec<_> = (0..loops_now)
                        .map(|_| {
                            scope.spawn(|| {
                                let flight = (first, base, &mark, &flown);
                                status_until(root, gap, &halt, &tally, (&says, phase), flight);
                            })
                        })
                        .collect();
                    let readers: Vec<_> = (0..readers_now)
                        .map(|_| scope.spawn(|| holders_until(&t, &halt, &tally, &lengths)))
                        .collect();
                    if !held_arm {
                        std::thread::sleep(wait);
                    }
                    if arm != "bare" {
                        let at = u64::try_from(base.elapsed().as_micros()).unwrap_or(u64::MAX);
                        mark.store(at.max(1), Ordering::SeqCst);
                        instants[0] = epoch_us();
                        laid(&entry, "file");
                    }
                    if arm == "entry-lsof" {
                        let (names, ms) = holders_named(&t);
                        let key =
                            format!("the read of the holders behind the entry named {names:?}");
                        *tally.lock().expect("the tally").entry(key).or_default() += 1;
                        lengths.lock().expect("the lengths").push(ms);
                    }
                    if gated {
                        let (mut reads, mut named) = (0_u64, 0_u64);
                        loop {
                            let (names, ms) = holders_named(&t);
                            lengths.lock().expect("the lengths").push(ms);
                            reads += 1;
                            if names.is_empty() || reads >= 200 {
                                break;
                            }
                            named += 1;
                            if let Some(pid) = held_pid
                                && !continued.swap(true, Ordering::SeqCst)
                            {
                                let _ = support::signal(pid, CONTINUE);
                                let _ = ends_within(pid, Duration::from_secs(20));
                            }
                        }
                        let key = format!(
                            "the gate passed behind {reads} reads of the holders, {named} of which \
                             named a process"
                        );
                        *tally.lock().expect("the tally").entry(key).or_default() += 1;
                    }
                    fs::rename(data(root), &retired).expect("data is moved away");
                    instants[1] = epoch_us();
                    let laying = timed_line(&line_of(tool));
                    instants[2] = epoch_us();
                    if std::env::var_os("TOD_LOOP_SYNC").is_some() {
                        let synced = timed_line(&format!("sync -f {d}"));
                        println!(
                            "{label}: y: arm={arm} tool={tool} round={round} a sync of the data \
                             directory's file system behind the laying: {synced:?}"
                        );
                    }
                    halt.store(true, Ordering::SeqCst);
                    for one in loops.into_iter().chain(readers) {
                        one.join().expect("a loop ends");
                    }
                    laying
                });
                if let Some((mut child, word)) = held_word {
                    let pid = child.id();
                    if !continued.swap(true, Ordering::SeqCst) {
                        let _ = support::signal(pid, CONTINUE);
                    }
                    if !ends_within(pid, Duration::from_secs(20)) {
                        let _ = child.kill();
                    }
                    let output = child.wait_with_output().expect("the word ends");
                    let err = String::from_utf8_lossy(&output.stderr);
                    let shown_root = root.display().to_string();
                    let first = err.lines().next().unwrap_or("");
                    let first = first.replace(&shown_root, "<root>");
                    let key = format!(
                        "the held word {word} ended with code={:?} err={first:?}",
                        output.status.code()
                    );
                    *tally.lock().expect("the tally").entry(key).or_default() += 1;
                }
                let in_flight = flown.load(Ordering::SeqCst) > 0;
                flights += u64::from(in_flight);
                lay_ms.push(laying.1);
                let found = prints(&data(root));
                let told = against(&reference, &found);
                let by_sizes = sized(&reference) == sized(&found);
                let equal =
                    told.differ.is_empty() && told.absent.is_empty() && told.extra.is_empty();
                if entry.exists() {
                    lifted(&entry);
                }
                same += u64::from(equal);
                if std::env::var_os("TOD_LOOP_FLIGHT_TRACE").is_some() {
                    let [entry_us, moved_us, laid_us] = instants;
                    println!(
                        "{label}: f: arm={arm} tool={tool} round={round} traces_so_far={} \
                         in_flight={in_flight} equal={equal} entry_us={entry_us} moved_us={moved_us} \
                         laid_us={laid_us} differ={:?} absent={:?} extra={:?}",
                        FLIGHT_TRACES.load(Ordering::SeqCst),
                        told.differ,
                        told.absent,
                        told.extra
                    );
                }
                flight_differs += u64::from(!equal && in_flight);
                alike += u64::from(!equal && by_sizes);
                let spans = std::mem::take(&mut *WORD_SPANS.lock().expect("the spans"));
                if std::env::var_os("TOD_LOOP_SPANS").is_some() {
                    let at = u128::from(mark.load(Ordering::SeqCst));
                    let mut lengths: Vec<u128> = spans.iter().map(|span| span.2 - span.1).collect();
                    lengths.sort_unstable();
                    let flying = spans.iter().filter(|span| span.3);
                    let flying: Vec<String> = flying
                        .map(|(word, began, ended, _)| {
                            format!(
                                "{word} us={} began_us_ahead_of_the_entry={} ended_us_behind_it={}",
                                ended - began,
                                at - began,
                                ended - at
                            )
                        })
                        .collect();
                    let first_word = spans
                        .first()
                        .map(|(word, began, ended, _)| format!("{word} us={}", ended - began));
                    println!(
                        "{label}: s: arm={arm} tool={tool} round={round} equal={equal} \
                         log_bytes_ahead={logs_ahead} first_word={first_word:?} words={} us min, \
                         median, max={:?}; in flight at the entry: {flying:?}; the cached pages of \
                         the record store as the root stands: {}",
                        spans.len(),
                        (
                            lengths.first(),
                            lengths.get(lengths.len() / 2),
                            lengths.last()
                        ),
                        said_by(&format!(
                            "fincore --noheadings -o PAGES {}/records/store.db",
                            shown(&retired)
                        ))
                        .trim()
                    );
                }
                if !equal || (arm == "bare" && start_equal) {
                    START_TRACED.store(true, Ordering::SeqCst);
                    let Up {
                        came,
                        told: start,
                        accepted,
                        tried,
                    } = up_over(root, &side);
                    START_TRACED.store(false, Ordering::SeqCst);
                    tried.stop();
                    let scan = if came { named_events(root, &ids) } else { None };
                    let held = |[_, found, handled, held]: [usize; 4]| {
                        found == full && handled == full && held == full
                    };
                    let sound = came && accepted == Some(ahead) && scan.is_some_and(held);
                    match (sound, came) {
                        (true, _) => whole += 1,
                        (false, true) => lost += 1,
                        (false, false) => ended += 1,
                    }
                    println!(
                        "{label}: b: arm={arm} tool={tool} round={round} in_flight={in_flight}: laid={laying:?}; against the \
                         copy: differ={:?} absent={:?} extra={:?} names_and_sizes_equal={by_sizes}; a start: {start}; accepted equal to \
                         the count ahead={}; events, and of the last life found, handled, held={scan:?}; \
                         sound={sound}",
                        told.differ,
                        told.absent,
                        told.extra,
                        accepted == Some(ahead)
                    );
                }
                if data(root).exists() {
                    fs::remove_dir_all(data(root)).expect("the laid copy is removed");
                }
                fs::rename(&retired, data(root)).expect("the retired data is laid back");
            }
            lay_ms.sort_unstable();
            let mut read_ms = lengths.into_inner().expect("the lengths");
            read_ms.sort_unstable();
            println!(
                "{label}: c: arm={arm} tool={tool}: reads of the holders={} ms min, median, max={:?}",
                read_ms.len(),
                (
                    read_ms.first(),
                    read_ms.get(read_ms.len() / 2),
                    read_ms.last()
                )
            );
            println!(
                "{label}: c: arm={arm} tool={tool}: rounds with a word in flight when the entry was laid=\
                 {flights}, of which differ={flight_differs}; held words that ended ahead of their \
                 stop={ahead_of_stop}"
            );
            println!(
                "{label}: c: arm={arm} tool={tool}: rounds={rounds} loops={words} says={says:?} gap={gap:?} phase_below_ms={phase_ms}; the laying \
                 ms min, median, max={:?}; the words by code and line={:?}; layings whose files \
                 equal the copy's={same}; layings that differ with names and sizes equal={alike}; judged by a start: whole={whole} came up with a loss={lost} \
                 ended={ended}",
                (lay_ms.first(), lay_ms.get(lay_ms.len() / 2), lay_ms.last()),
                tally.lock().expect("the tally")
            );
        }
    }
    println!(
        "{label}: d: the root behind the walk: {}",
        last_life(root, &ids)
    );
    case.finish();
    held.finish();
}

#[test]
fn a_start_over_a_kept_root_is_timed_with_its_files_out_of_the_page_cache_and_in_it() {
    let label = "cold";
    let Some(kept) = std::env::var_os("TOD_COLD_ROOT").map(PathBuf::from) else {
        return;
    };
    let (case, held) = (Case::new("cold-root"), Case::new("cold-side"));
    let root = case.root();
    let shown = |path: &Path| path.display().to_string();
    let by_reference = format!(
        "cp -a --reflink=always {}/var {}/",
        shown(&kept),
        shown(root)
    );
    assert!(
        shell(&by_reference),
        "{label}: the kept root is copied by reference"
    );
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let sizes: Vec<(String, u64)> = stamps(&data(root))
        .into_iter()
        .map(|file| (file.0, file.1))
        .collect();
    println!("{label}: the files under data: {sizes:?}");
    let states = std::env::var("TOD_COLD_STATES");
    let states = states.unwrap_or_else(|_| "as-copied,in-cache,out-of-cache,in-cache".to_owned());
    for state in states.split(',') {
        if state == "out-of-cache" {
            out_of_cache(&[&data(root)]);
        }
        let store = format!("{}/records/store.db", shown(&data(root)));
        let cached = said_by(&format!("fincore --noheadings -o RES {store}"));
        let io = |pid: u32| {
            let text = fs::read_to_string(format!("/proc/{pid}/io")).unwrap_or_default();
            text.replace('\n', " ")
        };
        let Up {
            came, told, tried, ..
        } = up_over(root, &side);
        let read = tried.process.as_ref().map(|process| io(process.id()));
        tried.stop();
        println!(
            "{label}: a start {state}: the record store's cached bytes ahead of it={:?}; came={came}; \
             {told}; the process's io at its start line={read:?}; logs={:?}",
            cached.trim(),
            log_bytes(root)
        );
    }
    case.finish();
    held.finish();
}

const TRACED: &str = "trace=open,openat,unlink,unlinkat,rename,renameat,renameat2,ftruncate,flock,fcntl,\
pwrite64,write,fsync,fdatasync";

fn traced_word(root: &Path, word: &str, trace: &Path) -> String {
    let shown = data(root).display().to_string();
    let mut command = Command::new("strace");
    command
        .args(["-f", "-y", "-e", TRACED])
        .arg("-o")
        .arg(trace);
    command
        .arg(env!("CARGO_BIN_EXE_tod"))
        .arg(word)
        .arg(data(root));
    if word == "cancel" {
        command.arg(NO_TASK);
    }
    for name in NAMES {
        command.env_remove(name);
    }
    let from = Instant::now();
    let output = command.stdin(Stdio::null()).output();
    let output = output.expect("the trace runs");
    let ms = from.elapsed().as_millis();
    let out = String::from_utf8_lossy(&output.stdout);
    let err = String::from_utf8_lossy(&output.stderr);
    let err = err.trim_end().replace(&shown, "<data>");
    let text = fs::read_to_string(trace).unwrap_or_default();
    let mut calls: BTreeMap<String, u64> = BTreeMap::new();
    for line in text.lines() {
        let Some(at) = line.find(&shown) else {
            continue;
        };
        let name = line[at + shown.len()..].split(['"', '>']).next();
        let name = name.unwrap_or("").trim_start_matches('/');
        let call = line.split('(').next().unwrap_or("");
        let call = call.split_whitespace().last().unwrap_or("");
        let flags = [
            "O_RDWR",
            "O_WRONLY",
            "O_CREAT",
            "LOCK_EX",
            "LOCK_SH",
            "F_SETLK",
            "F_OFD_SETLK",
        ];
        let flags: Vec<&str> = flags
            .into_iter()
            .filter(|flag| line.contains(flag))
            .collect();
        let result = line.rsplit(" = ").next().unwrap_or("");
        let result = if result.starts_with("-1") {
            result.split_whitespace().nth(1).unwrap_or("failed")
        } else {
            "ok"
        };
        let key = format!("{call} {name:?} {} {result}", flags.join("+"));
        *calls.entry(key).or_default() += 1;
    }
    format!(
        "{word}: code={:?} lines={} err={err:?} ms_under_the_trace={ms} calls_on_names_under_data={calls:?}",
        output.status.code(),
        out.lines().count()
    )
}

fn timed_word(root: &Path, word: &str) -> String {
    let from = Instant::now();
    let said = word_on(root, word, (word == "cancel").then_some(NO_TASK));
    format!("{said} us={}", from.elapsed().as_micros())
}

fn sizes_under(dir: &Path) -> Vec<(String, u64)> {
    let files = stamps(dir).into_iter();
    files.map(|file| (file.0, file.1)).collect()
}

#[test]
fn the_four_words_and_a_put_back_of_the_spool_are_read_beside_a_service_and_on_a_stopped_root() {
    let label = "owner";
    if std::env::var_os("TOD_OWNER_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("owner-root"), Case::new("owner-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let shown = |path: &Path| path.display().to_string();
    let (d, h) = (shown(&data(root)), shown(held.root()));
    let (entry, spool) = (root.join("var/tod/restoring"), data(root).join("spool"));
    let taken = std::sync::atomic::AtomicU64::new(0);
    let accepted = || health_through(&side).ok().and_then(|read| read.accepted);
    let rests_at = |count: u64| {
        let _ = comes_inside(Duration::from_secs(120), || {
            accepted() == Some(count) && at_rest(&side)
        });
        std::thread::sleep(Duration::from_millis(300));
        accepted().unwrap_or(0)
    };
    let process = start(root, &side);
    let mut ids = burst_of(&side, "first-life", knob("TOD_OWNER_BEFORE", 300), &taken);
    let ahead_1 = rests_at(ids.len() as u64);
    println!(
        "{label}: a: the first life at rest: answered_202={} accepted={ahead_1}; the document: {}; the \
         spool's files beside the running service: {:?}",
        ids.len(),
        document_text(&side),
        sizes_under(&spool)
    );
    ended_by_term(process);
    let copy_1 = timed_line(&format!("rsync -a {d}/ {h}/copy-1/"));
    println!(
        "{label}: a: behind the stop by SIGTERM: the files under data: {:?}; the copy copy-1 by rsync \
         -a: {copy_1:?}",
        sizes_under(&data(root))
    );
    let ids_1 = ids.clone();
    let process = start(root, &side);
    let ahead_of_the_words = document_text(&side);
    println!(
        "{label}: b: the second start: the spool's files: {:?}; the document: {ahead_of_the_words}",
        sizes_under(&spool)
    );
    for word in ["status", "pause", "resume", "cancel"] {
        let before = stamps(&spool);
        let plain = timed_word(root, word);
        let trace = held.root().join(format!("trace-held-{word}"));
        let traced = traced_word(root, word, &trace);
        let changed = names_changed(&before, &stamps(&spool));
        println!(
            "{label}: b: beside the running service, no front named: {plain}; under a trace: {traced}; \
             the spool's files that changed across both={changed:?}"
        );
    }
    println!(
        "{label}: b: the document behind the four words: {}",
        document_text(&side)
    );
    ids.extend(burst_of(
        &side,
        "second-life",
        knob("TOD_OWNER_LAST", 200),
        &taken,
    ));
    let ahead_2 = rests_at(ids.len() as u64);
    let live_rest = timed_line(&format!("rsync -a {d}/ {h}/live-rest/"));
    let ids_2 = ids.clone();
    println!(
        "{label}: c: a copy of the running service's root at rest, accepted={ahead_2}: {live_rest:?}; \
         its files: {:?}",
        sizes_under(&held.root().join("live-rest"))
    );
    let fed = knob("TOD_OWNER_FED", 1_500);
    let (fed_ids, live_fed, at_copy) = std::thread::scope(|scope| {
        let feed = scope.spawn(|| burst_of(&side, "fed-life", fed, &taken));
        let from = ids_2.len() as u64 + fed / 5;
        let _ = comes_inside(Duration::from_secs(60), || {
            taken.load(Ordering::SeqCst) >= from
        });
        let at_copy = (taken.load(Ordering::SeqCst), accepted());
        let live_fed = timed_line(&format!("rsync -a {d}/ {h}/live-fed/"));
        (feed.join().expect("the feed ends"), live_fed, at_copy)
    });
    ids.extend(fed_ids);
    let ahead_3 = rests_at(ids.len() as u64);
    println!(
        "{label}: c: a copy of the running service's root under a feed: answered and accepted as the \
         copy began={at_copy:?}; the copy: {live_fed:?}; its files: {:?}; accepted at rest behind the \
         feed={ahead_3}; the spool's files: {:?}",
        sizes_under(&held.root().join("live-fed")),
        sizes_under(&spool)
    );
    ended_by_term(process);
    let copy_2 = timed_line(&format!("rsync -a {d}/ {h}/copy-2/"));
    println!(
        "{label}: c: behind the second stop by SIGTERM: the files under data: {:?}; the copy copy-2: \
         {copy_2:?}",
        sizes_under(&data(root))
    );
    let ids_3 = ids.clone();
    for word in ["status", "pause", "status", "resume", "cancel"] {
        let before = stamps(&data(root));
        let trace = held.root().join(format!("trace-stopped-{word}"));
        let traced = traced_word(root, word, &trace);
        let changed = names_changed(&before, &stamps(&data(root)));
        println!(
            "{label}: d: on the stopped root: {traced}; the files under data that changed={changed:?}; \
             the spool's files behind it: {:?}",
            sizes_under(&spool)
        );
    }
    let good = one_arrival(root, &side, "behind-the-words", &mut ids);
    println!(
        "{label}: d: a start behind the words with one arrival: good={good}; the files under data \
         behind its stop: {:?}",
        sizes_under(&data(root))
    );
    let ahead_4 = ahead_3 + 1;
    let retired = held.root().join("retired-data");
    let put_back = |what: &str, lines: &[String], known: &[String], count: u64| {
        laid(&entry, "file");
        fs::rename(data(root), &retired).expect("data is moved away");
        let laying: Vec<bool> = lines.iter().map(|line| shell(line)).collect();
        let files = sizes_under(&data(root));
        lifted(&entry);
        let behind = start_over(root, &side, known);
        let scan = std::panic::catch_unwind(|| rows(root, known).line());
        let scan = scan.unwrap_or_else(|panic| {
            let text = panic.downcast_ref::<String>().cloned();
            let text = text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
            format!("the scan ended: {}", text.unwrap_or_default())
        });
        let mut more = Vec::new();
        let next =
            behind.came && one_arrival(root, &side, &format!("behind-{}", what.len()), &mut more);
        println!(
            "{label}: e: {what}: laid={laying:?}; {}; the scan again: {scan}; one new arrival behind \
             it: good={next}; the status on the stopped root: {}; the files laid: {files:?}",
            behind.told(count),
            binary(root, &["status"])
        );
        if data(root).exists() {
            fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        }
        fs::rename(&retired, data(root)).expect("the retired data is laid back");
    };
    let copy = |name: &str| format!("cp -a {h}/{name} {d}");
    let at_the_copy = at_copy.1.unwrap_or(0);
    put_back(
        "the copy made behind the first stop, whole",
        &[copy("copy-1")],
        &ids_1,
        ahead_1,
    );
    put_back(
        "the copy made of the running service at rest, whole",
        &[copy("live-rest")],
        &ids_2,
        ahead_2,
    );
    put_back(
        "the copy made of the running service under a feed, whole",
        &[copy("live-fed")],
        &ids_2,
        at_the_copy,
    );
    put_back(
        "the copy made behind the second stop, whole",
        &[copy("copy-2")],
        &ids_3,
        ahead_3,
    );
    let stands = format!("cp -a {} {d}", shown(&retired));
    put_back(
        "the root as it stands, laid again whole",
        std::slice::from_ref(&stands),
        &ids,
        ahead_4,
    );
    let spool_of_1 = [
        stands.clone(),
        format!("mv {d}/spool {h}/spool-moved-away"),
        format!("cp -a {h}/copy-1/spool {d}/spool"),
    ];
    put_back(
        "the root as it stands with the whole spool directory of copy-1",
        &spool_of_1,
        &ids,
        ahead_4,
    );
    for from in ["copy-1", "copy-2"] {
        let main_alone = [
            stands.clone(),
            format!("cp -a {h}/{from}/spool/spool.db {d}/spool/spool.db"),
        ];
        put_back(
            &format!("the root as it stands with spool.db alone of {from} beside the standing log"),
            &main_alone,
            &ids,
            ahead_4,
        );
    }
    let mains = [
        stands.clone(),
        format!("cp -a {h}/copy-2/records/store.db {d}/records/store.db"),
        format!("cp -a {h}/copy-2/blobs/*.db {d}/blobs/"),
        format!("cp -a {h}/copy-2/spool/spool.db {d}/spool/spool.db"),
    ];
    put_back(
        "the root as it stands with each store's main file of copy-2 beside the standing logs",
        &mains,
        &ids,
        ahead_4,
    );
    let good = one_arrival(root, &side, "behind-the-walk", &mut ids);
    let rows = rows(root, &ids);
    println!(
        "{label}: f: a last start with one arrival good={good}; rows {}",
        rows.line()
    );
    assert!(rows.whole(ids.len()), "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
}

#[test]
fn a_first_start_or_word_of_this_build_over_a_kept_root_is_timed_and_tried_again_under_a_timeout() {
    let label = "raise";
    let Some(kept) = std::env::var_os("TOD_RAISE_ROOT").map(PathBuf::from) else {
        return;
    };
    let arm = std::env::var("TOD_RAISE_ARM").unwrap_or_else(|_| "timeout".to_owned());
    let limit = Duration::from_secs(knob("TOD_RAISE_TIMEOUT_S", 16));
    let (case, held) = (Case::new("raise-root"), Case::new("raise-side"));
    let root = case.root();
    let shown = |path: &Path| path.display().to_string();
    let by_reference = format!(
        "cp -a --reflink=always {}/var {}/",
        shown(&kept),
        shown(root)
    );
    assert!(
        shell(&by_reference),
        "{label}: the kept root is copied by reference"
    );
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let d = shown(&data(root));
    if arm == "read-once" || std::env::var_os("TOD_RAISE_READ_FIRST").is_some() {
        let read = format!("find {d} -type f -exec cat {{}} + > /dev/null");
        println!(
            "{label}: each file under data read once: {:?}",
            timed_line(&read)
        );
    }
    let store = format!("{d}/records/store.db");
    let cached = || said_by(&format!("fincore --noheadings -o RES {store}"));
    println!(
        "{label}: arm={arm}: the record store's cached bytes ahead: {:?}",
        cached().trim()
    );
    if arm == "order" {
        if manager() {
            raise_order(label, root, &side, limit);
        }
        case.finish();
        held.finish();
        return;
    }
    if arm == "unit" {
        if manager() {
            raise_unit(label, root, &side, limit);
        }
        case.finish();
        held.finish();
        return;
    }
    if arm == "status" {
        let first = timed_word(root, "status");
        let second = timed_word(root, "status");
        println!(
            "{label}: the first status of this build on the stopped root: {first}; the second: \
             {second}; the files under data behind them: {:?}",
            sizes_under(&data(root))
        );
    }
    if arm == "kill" || arm == "budget" {
        let layout = || {
            let mut head = [0_u8; 64];
            let read = File::open(&store).and_then(|mut file| file.read_exact(&mut head));
            read.map(|()| big_word(&head, 60)).ok()
        };
        let read = || {
            let pairs = pairs_under(&data(root));
            let brief: Vec<String> = pairs.iter().map(Pair::brief).collect();
            let lines: Vec<String> = pairs.iter().map(Pair::line).collect();
            (brief.join(" "), lines)
        };
        println!(
            "{label}: arm={arm}: ahead: layout {:?}; the files: {:?}; the reads: {}",
            layout(),
            sizes_under(&data(root)),
            read().0
        );
        let list = std::env::var("TOD_RAISE_AT").unwrap_or_default();
        let room = std::env::var_os("TOD_SCRATCH_ROOM_FILE").map(PathBuf::from);
        for (nth, at) in list
            .split(',')
            .filter_map(|at| at.parse::<u64>().ok())
            .enumerate()
        {
            if let Some(room) = room.as_ref().filter(|_| arm == "budget") {
                fs::write(room, at.to_string()).expect("the scratch room file");
            }
            let (lines, from, said) = (side.lines(), Instant::now(), side.text("err").len());
            let mut process = plain(root, &side);
            let wait = if arm == "kill" {
                Duration::from_millis(at)
            } else {
                limit
            };
            let _ = comes_inside(wait, || {
                side.lines() > lines || support::process_state(process.id()) == 'Z'
            });
            let up = side.lines() > lines;
            let by_itself = support::process_state(process.id()) == 'Z';
            if !by_itself {
                let _ = process.kill();
            }
            let status = process.wait().map(|status| status.to_string());
            let ms = from.elapsed().as_millis();
            if let Some(room) = &room {
                let _ = fs::remove_file(room);
            }
            let err = side.text("err");
            let (brief, told) = read();
            println!(
                "{label}: try {nth}: arm={arm} at={at}: up={up} ended_by_itself={by_itself} \
                 status={status:?} {ms} ms in; standard error: {:?}; the health file: {}; layout {:?}; \
                 the files: {:?}; the reads: {brief}; {told:#?}",
                err.get(said..).unwrap_or("").trim_end(),
                health_of(root),
                layout(),
                sizes_under(&data(root))
            );
        }
    }
    if arm == "timeout" {
        let (began, mut tries) = (Instant::now(), Vec::new());
        loop {
            let (lines, from) = (side.lines(), Instant::now());
            let process = plain(root, &side);
            let up = comes_inside(limit, || side.lines() > lines);
            let at = from.elapsed().as_millis();
            let health = health_of(root);
            let held_bytes = cached();
            ended_by_term(process);
            if up {
                tries.push(format!("up at {at} ms"));
                break;
            }
            tries.push(format!(
                "ended by SIGTERM at {at} ms; the health file: {health}; cached: {}",
                held_bytes.trim()
            ));
            assert!(tries.len() < 60, "{label}: a start comes up: {tries:?}");
        }
        println!(
            "{label}: a start ended by SIGTERM at {limit:?} and tried again at once: tries={tries:?}; \
             in all {} ms",
            began.elapsed().as_millis()
        );
    }
    let Up {
        came, told, tried, ..
    } = up_over(root, &side);
    tried.stop();
    println!(
        "{label}: a start behind it: came={came}; {told}; the status on the stopped root: {}",
        binary(root, &["status"])
    );
    case.finish();
    held.finish();
}

fn raise_order(label: &str, root: &Path, side: &Side, limit: Duration) {
    let mistake = std::env::var("TOD_RAISE_MISTAKE").unwrap_or_else(|_| "none".to_owned());
    let hand = std::env::var("TOD_RAISE_HAND").unwrap_or_else(|_| "status".to_owned());
    let act_ms = knob("TOD_RAISE_ACT_MS", 10_000);
    let watch = Duration::from_secs(knob("TOD_START_LIMIT_S", 300));
    let after = Duration::from_secs(knob("TOD_RAISE_AFTER_S", 3));
    let left_ms = u128::from(knob("TOD_RAISE_LEFT_S", 40)) * 1_000;
    let health = root.join("var/tod/health.json");
    let store = data(root).join("records/store.db");
    let cached = || {
        let said = said_by(&format!("fincore --noheadings -o RES {}", store.display()));
        said.trim().to_owned()
    };
    let layout = || {
        let mut head = [0_u8; 64];
        let read = File::open(&store).and_then(|mut file| file.read_exact(&mut head));
        read.map(|()| big_word(&head, 60)).ok()
    };
    let word = |dir: &Path| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg("status").arg(dir).stdin(Stdio::null());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        for name in NAMES {
            command.env_remove(name);
        }
        command.spawn().expect("the word runs")
    };
    let shown = root.display().to_string();
    let said = |child: std::process::Child, from: Instant| {
        let output = child.wait_with_output().expect("the word ends");
        let ms = from.elapsed().as_millis();
        let out = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr).replace(&shown, "<root>");
        let first: Option<String> = out
            .lines()
            .next()
            .map(|line| line.chars().take(100).collect());
        format!(
            "ended with {} {ms} ms in; lines on standard output: {}; the first: {first:?}; standard \
             error: {:?}",
            output.status,
            out.lines().count(),
            err.trim_end()
        )
    };
    let mut steps = Vec::<String>::new();
    let cold = matches!(
        mistake.as_str(),
        "no-read" | "no-hand" | "ended" | "early-unit" | "second-word"
    );
    steps.push(format!(
        "ahead: cached {}; layout {:?}; the health file: {}",
        cached(),
        layout(),
        health_of(root)
    ));
    if mistake == "root" {
        let from = Instant::now();
        let child = word(root);
        steps.push(format!(
            "`tod status <root>`, the service's root in the place of data: {}; layout {:?}; cached {}",
            said(child, from),
            layout(),
            cached()
        ));
    }
    if !cold {
        let read = timed_line(&format!("cat {} > /dev/null", store.display()));
        steps.push(format!(
            "the store's file read once: {read:?}; cached {}",
            cached()
        ));
    }
    let mut running: Option<(std::process::Child, Instant)> = None;
    let mut left: Option<std::process::Child> = None;
    if mistake == "no-hand" {
        steps.push("no open by hand".to_owned());
    } else if hand == "start" || mistake == "left" {
        let (lines, from) = (side.lines(), Instant::now());
        let process = plain(root, side);
        let up = comes_inside(watch, || side.lines() > lines);
        let (at, read) = (from.elapsed().as_millis(), health_of(root));
        if mistake == "left" {
            steps.push(format!(
                "a start by hand: its start line={up} {at} ms in; the health file: {read}; left running"
            ));
            left = Some(process);
        } else {
            ended_by_term(process);
            steps.push(format!(
                "a start by hand: its start line={up} {at} ms in; the health file: {read}; ended by \
                 SIGTERM at its start line; the health file behind it: {}; layout {:?}",
                health_of(root),
                layout()
            ));
        }
    } else {
        let from = Instant::now();
        let by_terminal = std::env::var("TOD_RAISE_ACT_BY").is_ok_and(|by| by == "terminal");
        let mut child = if by_terminal && mistake == "ended" {
            let line = format!(
                "{} status {}",
                env!("CARGO_BIN_EXE_tod"),
                data(root).display()
            );
            let mut command = Command::new("env");
            command.args([
                "--default-signal=INT",
                "script",
                "-qfec",
                &line,
                "/dev/null",
            ]);
            command.stdin(Stdio::piped());
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            for name in NAMES {
                command.env_remove(name);
            }
            command.spawn().expect("the word runs under a terminal")
        } else {
            word(&data(root))
        };
        match mistake.as_str() {
            "ended" => {
                std::thread::sleep(Duration::from_millis(act_ms));
                let number = i32::try_from(knob("TOD_RAISE_ACT_SIGNAL", 15)).unwrap_or(15);
                let (sent, how) = if let Some(mut keys) = child.stdin.take() {
                    let typed = keys.write_all(b"\x03").and_then(|()| keys.flush());
                    std::thread::sleep(Duration::from_millis(500));
                    (
                        typed.is_ok(),
                        "the interrupt character typed at its terminal".to_owned(),
                    )
                } else {
                    (
                        support::signal(child.id(), number),
                        format!("signal {number}"),
                    )
                };
                steps.push(format!(
                    "`tod status <data>` by hand, {how} {act_ms} ms in sent={sent}: {}; cached {}; \
                     layout {:?}; the files: {:?}",
                    said(child, from),
                    cached(),
                    layout(),
                    sizes_under(&data(root))
                ));
                let from = Instant::now();
                let again = word(&data(root));
                steps.push(format!(
                    "said again: {}; layout {:?}",
                    said(again, from),
                    layout()
                ));
            }
            "second-word" => {
                std::thread::sleep(Duration::from_millis(act_ms));
                let beside = Instant::now();
                let second = word(&data(root));
                steps.push(format!(
                    "a second `tod status <data>` {act_ms} ms in, beside the first: {}; the health \
                     file: {}",
                    said(second, beside),
                    health_of(root)
                ));
                steps.push(format!(
                    "the first: {}; layout {:?}",
                    said(child, from),
                    layout()
                ));
            }
            "early-unit" => {
                std::thread::sleep(Duration::from_millis(act_ms));
                steps.push(format!(
                    "`tod status <data>` by hand runs; the unit is started {act_ms} ms in"
                ));
                running = Some((child, from));
            }
            _ => steps.push(format!(
                "`tod status <data>` by hand: {}; layout {:?}; cached {}",
                said(child, from),
                layout(),
                cached()
            )),
        }
    }
    let settings: Vec<String> = [
        "Restart=always",
        "RestartSec=5s",
        "StartLimitIntervalSec=0",
        "UMask=0077",
    ]
    .iter()
    .map(|setting| (*setting).to_owned())
    .collect();
    let read_health = || {
        let text = fs::read_to_string(&health).unwrap_or_default();
        let line: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let word = |name: &str| line[name].as_str().unwrap_or("-").to_owned();
        let pid = line["pid"].as_u64().unwrap_or(0);
        (format!("{}/{}", word("status"), word("reason")), pid)
    };
    let began_ms = now_ms();
    let unit = Unit::service("order", &settings, root, side);
    let from = Instant::now();
    let mut seen = Vec::<(u128, String)>::new();
    let mut mains = Vec::<(u128, String)>::new();
    let mut checks = Vec::<String>::new();
    let (mut judged, mut since) = (String::new(), Instant::now());
    let mut up = None::<(u128, Instant)>;
    while from.elapsed() < watch {
        let at = from.elapsed().as_millis();
        let shown_unit = unit.show();
        let main = shown_unit.get("MainPID").cloned().unwrap_or_default();
        let runs = !main.is_empty() && main != "0";
        let (read, pid) = read_health();
        let ours = runs && pid.to_string() == main;
        let whose = if ours { "" } else { " of another process" };
        let line = format!("unit={} health={read}{whose}", state_of(&shown_unit));
        if seen.last().is_none_or(|last| last.1 != line) {
            seen.push((at, line));
        }
        if runs && mains.last().is_none_or(|last| last.1 != main) {
            mains.push((at, main.clone()));
            since = Instant::now();
        }
        let good = ours && read.starts_with("healthy/");
        if runs && judged != main && since.elapsed() >= limit {
            judged.clone_from(&main);
            let verdict = if good {
                "a good start"
            } else {
                "no good start"
            };
            checks.push(format!(
                "at {at} ms the check read {read}{whose} for {main}: {verdict}"
            ));
        }
        let ended = running
            .as_mut()
            .is_some_and(|(child, _)| matches!(child.try_wait(), Ok(Some(_))));
        if ended && let Some((child, began)) = running.take() {
            steps.push(format!(
                "{at} ms behind the unit's start the open by hand: {}; layout {:?}",
                said(child, began),
                layout()
            ));
        }
        if at >= left_ms
            && let Some(process) = left.take()
        {
            let document = health_through(side).map_or_else(|error| error, |read| read.line());
            ended_by_term(process);
            steps.push(format!(
                "{at} ms behind the unit's start: the document: {document}; the start by hand is \
                 ended by SIGTERM"
            ));
        }
        if good {
            up = up.or(Some((at, Instant::now())));
        } else {
            up = None;
        }
        let stood = up.is_some_and(|(_, since)| since.elapsed() >= after);
        if stood && running.is_none() && left.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let document = health_through(side).map_or_else(|error| error, |read| read.line());
    let journal: Vec<String> = unit
        .journal()
        .into_iter()
        .map(|(at, said)| format!("{}: {said}", i128::from(at) - i128::from(began_ms)))
        .collect();
    let mut errors: BTreeMap<String, u64> = BTreeMap::new();
    for line in side.text("err").lines() {
        *errors.entry(line.replace(&shown, "<root>")).or_default() += 1;
    }
    println!(
        "{label}: order: mistake={mistake} hand={hand}: the steps: {steps:#?}; healthy at {:?} ms behind \
         the unit's start; the main processes by ms: {mains:?}; the unit and the health file by ms: \
         {seen:#?}; the check {limit:?} behind each start: {checks:#?}; the journal by ms: \
         {journal:#?}; the service's standard error by line and count: {errors:#?}; the unit at the \
         end: {}; cached: {}; the document: {document}",
        up.map(|(at, _)| at),
        state_of(&unit.show()),
        cached()
    );
    let stop_ms = unit.stop();
    drop(unit);
    if let Some(process) = left.take() {
        ended_by_term(process);
    }
    if let Some((child, began)) = running.take() {
        println!(
            "{label}: order: the open by hand at the end: {}",
            said(child, began)
        );
    }
    println!(
        "{label}: order: stopped in {stop_ms} ms; the status on the stopped root: {}; layout behind: \
         {:?}; the files under data: {:?}",
        binary(root, &["status"]),
        layout(),
        sizes_under(&data(root))
    );
}

fn raise_unit(label: &str, root: &Path, side: &Side, limit: Duration) {
    let form = std::env::var("TOD_RAISE_UNIT_FORM").unwrap_or_else(|_| "setting".to_owned());
    let kill_ms = u128::from(knob("TOD_RAISE_KILL_MS", 0));
    let kill_by = std::env::var("TOD_RAISE_KILL_BY").unwrap_or_else(|_| "KILL".to_owned());
    let watch = Duration::from_secs(knob("TOD_START_LIMIT_S", 300));
    let after = Duration::from_secs(knob("TOD_RAISE_AFTER_S", 8));
    let health = root.join("var/tod/health.json");
    let store = data(root).join("records/store.db");
    let cached = || {
        let said = said_by(&format!("fincore --noheadings -o RES {}", store.display()));
        said.trim().to_owned()
    };
    let layout = || {
        let mut head = [0_u8; 64];
        let read = File::open(&store).and_then(|mut file| file.read_exact(&mut head));
        read.map(|()| big_word(&head, 60)).ok()
    };
    let mut settings: Vec<String> = [
        "Restart=always",
        "RestartSec=5s",
        "StartLimitIntervalSec=0",
        "UMask=0077",
    ]
    .iter()
    .map(|setting| (*setting).to_owned())
    .collect();
    settings.push(format!("TimeoutStartSec={}s", limit.as_secs()));
    if form == "post" {
        let script = side.dir.join("wait-healthy");
        let text = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$MAINPID\" >> '{dir}/post-pids'\nwhile :; do\n  \
             if grep -q '\"status\":\"healthy\"' '{file}' 2>/dev/null && \
             grep -q \"\\\"pid\\\":$MAINPID[,}}]\" '{file}' 2>/dev/null; then exit 0; fi\n  \
             sleep 0.1\ndone\n",
            dir = side.dir.display(),
            file = health.display()
        );
        fs::write(&script, text).expect("the wait's script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).expect("the script runs");
        settings.push(format!("ExecStartPost={}", script.display()));
    }
    if form == "notify" {
        settings.push("Type=notify".to_owned());
    }
    let read_health = || {
        let text = fs::read_to_string(&health).unwrap_or_default();
        let line: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let word = |name: &str| line[name].as_str().unwrap_or("-").to_owned();
        let pid = line["pid"].as_u64().unwrap_or(0);
        (format!("{}/{}", word("status"), word("reason")), pid)
    };
    let (ahead, layout_ahead, began_ms) = (cached(), layout(), now_ms());
    let unit = Unit::service("raise", &settings, root, side);
    let from = Instant::now();
    let mut seen = Vec::<(u128, String)>::new();
    let mut mains = Vec::<(u128, String)>::new();
    let (mut killed, mut checks) = (None::<String>, Vec::<String>::new());
    let (mut judged, mut since) = (String::new(), Instant::now());
    let mut up = None::<(u128, Instant)>;
    while from.elapsed() < watch {
        let at = from.elapsed().as_millis();
        let shown = unit.show();
        let main = shown.get("MainPID").cloned().unwrap_or_default();
        let runs = !main.is_empty() && main != "0";
        let (word, pid) = read_health();
        let ours = runs && pid.to_string() == main;
        let whose = if ours { "" } else { " of another process" };
        let line = format!("unit={} health={word}{whose}", state_of(&shown));
        if seen.last().is_none_or(|last| last.1 != line) {
            seen.push((at, line));
        }
        if runs && mains.last().is_none_or(|last| last.1 != main) {
            mains.push((at, main.clone()));
            since = Instant::now();
        }
        if kill_ms > 0 && killed.is_none() && at >= kill_ms {
            let held = cached();
            let signal = format!("--signal={kill_by}");
            let (sent, _) = ctl(&["kill", &signal, "--kill-whom=main", &unit.name]);
            killed = Some(format!(
                "SIG{kill_by} to the main process {main} at {at} ms sent={sent}; the health file: \
                 {word}{whose}; cached: {held}"
            ));
        }
        let good = ours && word.starts_with("healthy/");
        if form == "check" && runs && judged != main && since.elapsed() >= limit {
            judged.clone_from(&main);
            if good {
                checks.push(format!("at {at} ms the check read {word}"));
            } else {
                let held = cached();
                let (sent, _) = ctl(&["restart", "--no-block", &unit.name]);
                checks.push(format!(
                    "at {at} ms the check read {word}{whose} for {main} and restarted the unit \
                     sent={sent}; cached: {held}"
                ));
            }
        }
        if good {
            up = up.or(Some((at, Instant::now())));
        } else {
            up = None;
        }
        if up.is_some_and(|(_, since)| since.elapsed() >= after) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let document = health_through(side).map_or_else(|error| error, |read| read.line());
    let journal: Vec<String> = unit
        .journal()
        .into_iter()
        .map(|(at, said)| format!("{}: {said}", i128::from(at) - i128::from(began_ms)))
        .collect();
    let (state, behind) = (state_of(&unit.show()), cached());
    println!(
        "{label}: unit form={form} TimeoutStartSec={limit:?}: cached ahead: {ahead}; layout ahead: \
         {layout_ahead:?}; healthy at {:?} ms; the main processes by ms: {mains:?}; the unit and the \
         health file by ms: {seen:#?}; the kill: {killed:?}; the check: {checks:#?}; the journal by \
         ms: {journal:#?}; the unit at the end: {state}; cached: {behind}; the document: {document}; \
         the wait's main process ids: {:?}",
        up.map(|(at, _)| at),
        side.text("post-pids")
            .split_whitespace()
            .collect::<Vec<_>>()
    );
    let stop_ms = unit.stop();
    drop(unit);
    println!(
        "{label}: unit: stopped in {stop_ms} ms; the status on the stopped root: {}; layout behind: \
         {:?}; the files under data: {:?}",
        binary(root, &["status"]),
        layout(),
        sizes_under(&data(root))
    );
}

#[test]
fn pending_events_without_their_payloads_are_watched_to_the_restart_bound_and_cancelled_by_id() {
    let label = "stuck";
    if std::env::var_os("TOD_STUCK_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("stuck-root"), Case::new("stuck-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let shown = |path: &Path| path.display().to_string();
    let (d, h) = (shown(&data(root)), shown(held.root()));
    let entry = root.join("var/tod/restoring");
    let count = knob("TOD_STUCK_COUNT", 40);
    let taken = std::sync::atomic::AtomicU64::new(0);
    let brief = |read: &Document| {
        format!(
            "status={} paused={:?} state={} accepted={:?} pending={:?} leases_held={}",
            read.status, read.paused, read.state, read.accepted, read.pending, read.leases
        )
    };
    let read = || health_through(&side).map_or_else(|error| error, |read| brief(&read));
    let pending = || health_through(&side).ok().and_then(|read| read.pending);
    let process = start(root, &side);
    let first = burst_of(&side, "first-life", knob("TOD_STUCK_BEFORE", 100), &taken);
    let rested = comes_inside(Duration::from_secs(120), || at_rest(&side));
    let paused = word_through(&side, "pause", None).map(|said| said.exit);
    let held_ids = burst_of(&side, "paused-life", count, &taken);
    let stood = comes_inside(Duration::from_secs(60), || pending() == Some(count));
    let ahead = read();
    ended_by_term(process);
    let copy = timed_line(&format!("rsync -a {d}/ {h}/tree/"));
    println!(
        "{label}: a: a first life of {} keys rested={rested}; a pause {paused:?}; {} keys under it stood \
         pending={stood}; the document: {ahead}; stopped by SIGTERM; the copy: {copy:?}; logs={:?}",
        first.len(),
        held_ids.len(),
        log_bytes(root)
    );
    let retired = held.root().join("retired-data");
    laid(&entry, "file");
    fs::rename(data(root), &retired).expect("data is moved away");
    let laying = timed_line(&format!("cp -a {h}/tree {d}"));
    fs::remove_file(file_ending(&data(root).join("blobs"), ".db-wal")).expect("the log leaves");
    lifted(&entry);
    let in_unit = std::env::var_os("TOD_STUCK_UNIT").is_some() && manager();
    let settings: Vec<String> = [
        "Restart=always",
        "RestartSec=5s",
        "StartLimitIntervalSec=0",
        "UMask=0077",
    ]
    .iter()
    .map(|setting| (*setting).to_owned())
    .collect();
    let lines = side.lines();
    let unit = in_unit.then(|| Unit::service("stuck", &settings, root, &side));
    let (told, mut tried) = if let Some(unit) = &unit {
        let from = Instant::now();
        let came = comes_inside(Duration::from_secs(60), || {
            side.lines() > lines && health_through(&side).is_ok()
        });
        let told = format!(
            "the unit came up={came} in {} ms; unit={}; the document: {}",
            from.elapsed().as_millis(),
            state_of(&unit.show()),
            read()
        );
        (told, None)
    } else {
        let Up { told, tried, .. } = up_over(root, &side);
        (told, Some(tried))
    };
    let resumed = word_through(&side, "resume", None).map(|said| (said.exit, said.out));
    println!(
        "{label}: b: laid={laying:?}; a start: {told}; a resume through the endpoint: {resumed:?}"
    );
    let status = || {
        let said = word_through(&side, "status", None);
        said.map(|said| said.out).unwrap_or_default()
    };
    let alerts_of = |lines: &[String]| -> Vec<String> {
        let alerts = lines.iter().filter(|line| line.starts_with("alert "));
        let named = alerts.map(|line| {
            let words: Vec<&str> = line.split_whitespace().skip(1).take(2).collect();
            words.join(" ")
        });
        named.collect()
    };
    let watch = Duration::from_secs(knob("TOD_STUCK_WATCH_S", 280));
    let (from, mut next) = (Instant::now(), 0_u64);
    let mut seen = Vec::<(u64, String)>::new();
    let mut told_alerts = Vec::<(u64, Vec<String>)>::new();
    while from.elapsed() < watch {
        let (at, line) = (from.elapsed().as_secs(), read());
        if seen.last().is_none_or(|last| last.1 != line) {
            seen.push((at, line));
        }
        if at >= next {
            next += 30;
            told_alerts.push((at, alerts_of(&status())));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let last = status();
    let restarts = last
        .iter()
        .filter(|line| line.starts_with("alert kind=restarts "));
    let ids: Vec<String> = restarts
        .filter_map(|line| {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix("subject="))
        })
        .map(str::to_owned)
        .collect();
    println!(
        "{label}: c: the document by s: {seen:?}; the alerts by s: {told_alerts:?}; the status at the \
         end: {last:?}"
    );
    let ids_of = |lines: &[String]| -> Vec<String> {
        let restarts = lines
            .iter()
            .filter(|line| line.starts_with("alert kind=restarts "));
        let named = restarts.filter_map(|line| {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix("subject="))
        });
        named.map(str::to_owned).collect()
    };
    let lone_count = knob("TOD_STUCK_LONE", 0);
    let lone_ahead = Duration::from_secs(knob("TOD_STUCK_LONE_AHEAD_S", 0));
    let lone_limit = Duration::from_secs(knob("TOD_STUCK_LONE_LIMIT_S", 70));
    let lone_gap = Duration::from_secs(knob("TOD_STUCK_LONE_GAP_S", 5));
    let lone_of = |count: u64, tag: &str| {
        let mut rows = Vec::new();
        std::thread::sleep(lone_ahead);
        for nth in 0..count {
            let ends = || {
                side.lives()
                    .iter()
                    .map(|life| life.ends.len())
                    .sum::<usize>()
            };
            let (before, ahead, id) = (ends(), read(), format!("{tag}-{nth}"));
            let (sent, began) = (now_ms(), Instant::now());
            let answered = side.call(&post("/v1/intake", &event(&id)));
            let (code, answered_ms) = (answered.map(|(code, _)| code), began.elapsed().as_millis());
            let ended = comes_inside(lone_limit, || ends() > before);
            let lives = side.lives();
            let behind = |notes: &Vec<u64>| notes.iter().filter(|at| **at >= sent).count();
            let next = |notes: &Vec<u64>| notes.iter().find(|at| **at >= sent).map(|at| at - sent);
            let claim = lives.iter().filter_map(|life| next(&life.claims)).next();
            let end = lives.iter().filter_map(|life| next(&life.ends)).next();
            let waits: usize = lives.iter().map(|life| behind(&life.waits)).sum();
            let claims: usize = lives.iter().map(|life| behind(&life.claims)).sum();
            rows.push(format!(
                "{id}: answered {code:?} in {answered_ms} ms; ended={ended}; ms from the post to the \
                 next claim: {claim:?}, to the next end: {end:?}; the loop's waits behind the post: \
                 {waits}, its claims: {claims}; the document ahead: {ahead}; behind: {}",
                read()
            ));
            std::thread::sleep(lone_gap);
        }
        rows
    };
    let lone_rows = || lone_of(lone_count, "lone");
    let feed_of = |seconds: u64, tag: &str| {
        let rate = knob("TOD_STUCK_FEED_RATE", 30);
        let ends_all = || {
            let lives = side.lives();
            let mut all: Vec<u64> = lives.iter().flat_map(|life| life.ends.clone()).collect();
            all.sort_unstable();
            all
        };
        let (began, halt, ahead) = (now_ms(), AtomicBool::new(false), read());
        let (fed, looks) = std::thread::scope(|scope| {
            let feeding = scope.spawn(|| feed_tagged(&side, tag, rate, seconds, &halt));
            let mut looks = Vec::new();
            while !feeding.is_finished() {
                let look = health_through(&side).ok();
                let look = look.map(|read| (read.accepted, read.pending, read.oldest_ms));
                looks.push(((now_ms() - began) / 1_000, look));
                std::thread::sleep(Duration::from_secs(1));
            }
            (feeding.join().expect("the feed ends"), looks)
        });
        let count = fed.ids.len();
        let since = |all: Vec<u64>| -> Vec<u64> {
            let behind = all.into_iter().filter(|at| *at >= began);
            behind.collect()
        };
        let limit = Duration::from_secs(knob("TOD_STUCK_DRAIN_S", 120));
        let drained = comes_inside(limit, || since(ends_all()).len() >= count);
        let drained_ms = now_ms() - began;
        let (mut taken, ends) = (fed.taken.clone(), since(ends_all()));
        taken.sort_unstable();
        let pairs = taken.iter().zip(&ends);
        let mut waits: Vec<u64> = pairs.map(|(sent, end)| end.saturating_sub(*sent)).collect();
        let inside = |notes: &Vec<u64>| {
            let feed = began..=began + seconds * 1_000;
            notes.iter().filter(|at| feed.contains(at)).count()
        };
        let lives = side.lives();
        let idle: usize = lives.iter().map(|life| inside(&life.waits)).sum();
        let claims: usize = lives.iter().map(|life| inside(&life.claims)).sum();
        format!(
            "{tag}: {rate} new keys a second for {seconds} s: taken={count} refused={} slowest_202_ms={} \
             gave_up={}; ends behind its start: {}; drained={drained} {drained_ms} ms behind its start; \
             ms from each 202 to the end of the same rank: {}; inside the feed the loop's waits: {idle}, \
             its claims: {claims}; the document ahead: {ahead}; (accepted, pending, oldest ms) by s: \
             {looks:?}; behind: {}",
            fed.refused.len(),
            fed.slowest,
            fed.gave_up,
            ends.len(),
            spread(&mut waits),
            read()
        )
    };
    let slow_of = |seconds: u64, tag: &str| {
        let each = knob("TOD_STUCK_SLOW_EACH_MS", 15_000).max(1);
        let look = knob("TOD_STUCK_SLOW_LOOK_MS", 5_000);
        let (began, ahead) = (now_ms(), read());
        let noted = |which: usize| -> Vec<u64> {
            let lives = side.lives();
            let notes = lives.iter().flat_map(|life| match which {
                0 => life.claims.clone(),
                1 => life.ends.clone(),
                _ => life.waits.clone(),
            });
            let mut all: Vec<u64> = notes.filter(|at| *at >= began).collect();
            all.sort_unstable();
            all
        };
        let (sent, looks) = std::thread::scope(|scope| {
            let feeding = scope.spawn(|| {
                let mut sent = Vec::<(u64, u64, Option<u16>)>::new();
                for nth in 0..seconds * 1_000 / each {
                    let due = began + nth * each;
                    std::thread::sleep(Duration::from_millis(due.saturating_sub(now_ms())));
                    let from = now_ms();
                    let answered = side.call(&post("/v1/intake", &event(&format!("{tag}-{nth}"))));
                    sent.push((from, now_ms() - from, answered.ok().map(|(code, _)| code)));
                }
                sent
            });
            let (mut looks, mut due) = (Vec::new(), 0_u64);
            while !feeding.is_finished() {
                let at = now_ms() - began;
                if look > 0 && at >= due {
                    due = at + look;
                    let seen = health_through(&side).ok();
                    looks.push((at / 1_000, seen.map(|read| (read.accepted, read.pending))));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            (feeding.join().expect("the slow feed ends"), looks)
        });
        let taken = sent.iter().filter(|post| post.2 == Some(202)).count();
        let limit = Duration::from_secs(knob("TOD_STUCK_DRAIN_S", 120));
        let drained = comes_inside(limit, || noted(1).len() >= taken);
        let drained_ms = now_ms() - began;
        let (claims, ends, waits) = (noted(0), noted(1), noted(2).len());
        let posts = sent.iter().enumerate();
        let rows: Vec<String> = posts
            .map(|(nth, (at, ms, code))| {
                let wait = |notes: &[u64]| notes.get(nth).map(|end| end.saturating_sub(*at));
                format!(
                    "{} s: {code:?} in {ms} ms, claim {:?} ms, end {:?} ms",
                    (at - began) / 1_000,
                    wait(&claims),
                    wait(&ends)
                )
            })
            .collect();
        format!(
            "{tag}: one new key each {each} ms for {seconds} s: posts={} answered_202={taken}; \
             drained={drained} {drained_ms} ms behind its start; claims behind its start: {}, ends: {}, \
             the loop's waits: {waits}; each post by its s, with ms from the post to the claim and the \
             end of the same rank: {rows:#?}; the document ahead: {ahead}; (accepted, pending) by s: \
             {looks:?}; behind: {}",
            sent.len(),
            claims.len(),
            ends.len(),
            read()
        )
    };
    let watch_to = |until_s: u64| {
        let (mut rows, mut last) = (Vec::<String>::new(), String::new());
        let (mut due, mut alerts) = (0_u64, String::new());
        let each = knob("TOD_STUCK_WATCH_EACH_S", 10);
        while from.elapsed().as_secs() < until_s {
            let at = from.elapsed().as_secs();
            if at >= due {
                due = at + each;
                let lines = status();
                let first = lines
                    .iter()
                    .find(|line| line.starts_with("alert kind=restarts "));
                alerts = format!(
                    "restart_alerts={} first={:?}",
                    ids_of(&lines).len(),
                    first.map(|line| line.chars().take(160).collect::<String>())
                );
            }
            let lives = side.lives();
            let claims: usize = lives.iter().map(|life| life.claims.len()).sum();
            let line = format!("{} claims={claims} {alerts}", read());
            if line != last {
                rows.push(format!("{at} s behind the resume: {line}"));
                last = line;
            }
            std::thread::sleep(Duration::from_millis(knob(
                "TOD_STUCK_WATCH_LOOK_MS",
                2_000,
            )));
        }
        rows
    };
    let plan = std::env::var("TOD_STUCK_PLAN").unwrap_or_default();
    let mut early = String::new();
    let lone = if std::env::var_os("TOD_STUCK_REPEAT_FIRST").is_some() {
        let all: Vec<&String> = first.iter().chain(&held_ids).collect();
        let sent =
            |id: &&&String| matches!(side.call(&post("/v1/intake", &event(id))), Ok((202, _)));
        let count = all.iter().filter(sent).count();
        let (from, mut seen) = (Instant::now(), Vec::<(u64, String)>::new());
        let rows = std::thread::scope(|scope| {
            let beside = scope.spawn(lone_rows);
            while from.elapsed() < Duration::from_secs(knob("TOD_STUCK_AFTER_S", 100)) {
                let line = format!("{} restart_alerts={}", read(), ids_of(&status()).len());
                if seen.last().is_none_or(|last| last.1 != line) {
                    seen.push((from.elapsed().as_secs(), line));
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            beside.join().expect("the lone arrivals end")
        });
        early = format!(
            "ahead of any cancel a repeat of each of the {} keys: answered_202={count}; the document \
             and the count of restart alerts by s behind it: {seen:?};",
            all.len()
        );
        rows
    } else if !plan.is_empty() {
        let mut rows = Vec::new();
        for (nth, phase) in plan.split(',').enumerate() {
            let (kind, size) = phase.split_once(':').unwrap_or((phase, "0"));
            let size: u64 = size.parse().unwrap_or(0);
            let at = from.elapsed().as_secs();
            match kind {
                "lone" => {
                    let lone = lone_of(size, &format!("lone{nth}")).into_iter();
                    rows.extend(lone.map(|row| format!("from {at} s behind the resume: {row}")));
                }
                "feed" => {
                    let fed = feed_of(size, &format!("feed{nth}"));
                    rows.push(format!("from {at} s behind the resume: {fed}"));
                }
                "slow" => {
                    let fed = slow_of(size, &format!("slow{nth}"));
                    rows.push(format!("from {at} s behind the resume: {fed}"));
                }
                "watch" => rows.extend(watch_to(size)),
                _ => rows.push(format!("an unknown phase {phase}")),
            }
        }
        rows
    } else {
        lone_rows()
    };
    println!(
        "{label}: lone: {} new arrivals, one at a time, beside the tasks that stand: {lone:#?}",
        lone.len()
    );
    let ids = if early.is_empty() {
        ids
    } else {
        ids_of(&status())
    };
    let mut cancelled = Vec::new();
    for id in &ids {
        let said = word_through(&side, "cancel", Some(id));
        let said = said.map(|said| (said.exit, said.out, said.err));
        cancelled.push(format!("{id}: {said:?}"));
    }
    std::thread::sleep(Duration::from_secs(knob("TOD_STUCK_BEHIND_S", 8)));
    let (behind, status_behind) = (read(), alerts_of(&status()));
    let answered =
        |id: &&String| matches!(side.call(&post("/v1/intake", &event(id))), Ok((202, _)));
    let repeats = held_ids.iter().filter(answered).count();
    let rested = comes_inside(Duration::from_secs(40), || at_rest(&side));
    let (at_the_end, status_at_the_end) = (read(), status());
    let state = |process: &std::process::Child| support::process_state(process.id());
    let ended = if let Some(unit) = &unit {
        let shown = state_of(&unit.show());
        format!(
            "by the unit's stop in {} ms; the unit ahead of it: {shown}; behind it: {}",
            unit.stop(),
            state_of(&unit.show())
        )
    } else if tried
        .as_ref()
        .and_then(|tried| tried.process.as_ref().map(state))
        == Some('Z')
    {
        let status = tried
            .as_mut()
            .and_then(|tried| tried.process.take())
            .and_then(|mut process| process.wait().ok());
        format!("by itself: {status:?}")
    } else {
        if let Some(tried) = tried.take() {
            tried.stop();
        }
        "by SIGTERM".to_owned()
    };
    drop(unit);
    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    for (_, state) in open_tasks(root) {
        *states.entry(state).or_default() += 1;
    }
    println!(
        "{label}: d: {early} the restart alerts then named {} tasks; a cancel of each through the endpoint: \
         {cancelled:?}; the document behind them: {behind}; the alerts behind them: {status_behind:?}; \
         a repeat of each of the {} keys: answered_202={repeats} rested={rested}; the document: \
         {at_the_end}; the status: {status_at_the_end:?}; the service ended {ended}; the paused life: \
         {}; tasks that are not done, by state: {states:?}",
        ids.len(),
        held_ids.len(),
        last_life(root, &held_ids)
    );
    fs::remove_dir_all(data(root)).expect("the laid copy is removed");
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    case.finish();
    held.finish();
}

#[test]
fn a_page_of_tasks_that_runs_brought_to_the_restart_bound_beside_a_lone_arrival_and_a_cancel() {
    let label = "page";
    if std::env::var_os("TOD_PAGE_WALK").is_none() || !manager() {
        return;
    }
    let (case, held) = (Case::new("page-root"), Case::new("page-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let shown = |path: &Path| path.display().to_string();
    let (d, h) = (shown(&data(root)), shown(held.root()));
    let entry = root.join("var/tod/restoring");
    let count = knob("TOD_PAGE_COUNT", 64);
    let taken = std::sync::atomic::AtomicU64::new(0);
    let pending = || health_through(&side).ok().and_then(|read| read.pending);
    let process = start(root, &side);
    let first = burst_of(&side, "first-life", 20, &taken);
    let rested = comes_inside(Duration::from_secs(120), || at_rest(&side));
    let paused = word_through(&side, "pause", None).map(|said| said.exit);
    let held_ids = burst_of(&side, "paused-life", count, &taken);
    let stood = comes_inside(Duration::from_secs(60), || pending() == Some(count));
    ended_by_term(process);
    let copy = timed_line(&format!("rsync -a {d}/ {h}/tree/"));
    let logs = log_bytes(root);
    let retired = held.root().join("retired-data");
    laid(&entry, "file");
    fs::rename(data(root), &retired).expect("data is moved away");
    let laying = timed_line(&format!("cp -a {h}/tree {d}"));
    fs::remove_file(file_ending(&data(root).join("blobs"), ".db-wal")).expect("the log leaves");
    lifted(&entry);
    println!(
        "{label}: a: a first life of {} keys rested={rested}; a pause {paused:?}; {} keys under it \
         stood pending={stood}; stopped by SIGTERM; the copy: {copy:?}; logs={logs:?}; laid={laying:?} \
         with the blob store's log taken out",
        first.len(),
        held_ids.len()
    );
    let runs = held.root().join("runs");
    let mut settings: Vec<String> = [
        "Restart=always",
        "RestartSec=5s",
        "StartLimitIntervalSec=0",
        "UMask=0077",
    ]
    .iter()
    .map(|setting| (*setting).to_owned())
    .collect();
    settings.push(format!("Environment=TOD_SCRATCH_RUNS={}", runs.display()));
    let lines = side.lines();
    let unit = Unit::service("page", &settings, root, &side);
    let came = comes_inside(Duration::from_secs(60), || {
        side.lines() > lines && health_through(&side).is_ok()
    });
    let began = now_ms();
    let t = |at: u64| (at as f64 - began as f64) / 1_000.0;
    let resumed = word_through(&side, "resume", None).map(|said| (said.exit, said.out));
    println!(
        "{label}: b: the unit came up={came}; unit={}; a resume through the endpoint: {resumed:?}; \
         the document: {}",
        state_of(&unit.show()),
        document_line(&side)
    );
    let subjects_now = || {
        word_through(&side, "status", None)
            .map(|said| restart_subjects(&said.out.join("\n")))
            .unwrap_or_default()
    };
    let starts = || -> Vec<u64> {
        let text = fs::read_to_string(&runs).unwrap_or_default();
        text.lines().filter_map(|line| line.parse().ok()).collect()
    };
    let mut seen: Vec<(u64, usize, Option<u64>, usize)> = Vec::new();
    let all = comes_inside(Duration::from_secs(knob("TOD_PAGE_BOUND_S", 420)), || {
        std::thread::sleep(Duration::from_millis(2_000));
        let named = subjects_now().len();
        if seen.last().is_none_or(|last| last.1 != named) {
            seen.push(((now_ms() - began) / 1_000, named, pending(), starts().len()));
        }
        named as u64 >= count
    });
    let alert_at = now_ms();
    println!(
        "{label}: c: the status named {count} tasks at the restart bound: {all}, t={:.1} s behind the \
         resume; by s as (s, named, pending, runs begun): {seen:?}; the document: {}",
        t(alert_at),
        document_line(&side)
    );
    let each_s = knob("TOD_PAGE_LONE_EACH_S", 12);
    let first_at = now_ms() + each_s * 1_000;
    let mut lone_ids = Vec::new();
    for nth in 0..knob("TOD_PAGE_LONE", 5) {
        wait_until(first_at + nth * each_s * 1_000);
        let before = pending();
        let id = format!("lone-{nth}");
        let posted = now_ms();
        let answered = side.call(&post("/v1/intake", &event(&id)));
        let answered_ms = now_ms() - posted;
        let started = || starts().into_iter().find(|at| *at >= posted);
        let came = comes_inside(Duration::from_secs(90), || started().is_some());
        let start = started();
        let level =
            || health_through(&side).is_ok_and(|read| read.pending == before && read.leases == 0);
        let ended = comes_inside(Duration::from_secs(60), level);
        println!(
            "{label}: d: t={:.1} s a lone arrival {id} beside the page: answered {:?} in \
             {answered_ms} ms; pending ahead of it {before:?}; its run began {:?} ms behind the post \
             (noted {came}); pending back at {before:?} with no held lease by {} ms behind the post \
             ({ended})",
            t(posted),
            answered.map(|(code, _)| code),
            start.map(|at| at.saturating_sub(posted)),
            now_ms() - posted
        );
        lone_ids.push(id);
    }
    let quiet_from = now_ms() + 1_000;
    std::thread::sleep(Duration::from_secs(knob("TOD_PAGE_QUIET_S", 17)));
    idle_told(
        &side,
        "beside the page of tasks at the restart bound",
        quiet_from,
        now_ms(),
    );
    let subjects = subjects_now();
    let one = subjects.first().cloned();
    let from = now_ms();
    let said = word_through(&side, "cancel", one.as_deref());
    let answered_ms = now_ms() - from;
    let fell = comes_inside(Duration::from_secs(90), || pending() == Some(count - 1));
    let fell_ms = now_ms() - from;
    println!(
        "{label}: e: t={:.1} s the status named {} tasks; a cancel of one through the endpoint in \
         {answered_ms} ms: {:?}; pending read {} behind it: {fell}, {fell_ms} ms behind the cancel; \
         the status then names {}; the document: {}",
        t(from),
        subjects.len(),
        said.map(|said| (said.exit, said.out, said.err)),
        count - 1,
        subjects_now().len(),
        document_line(&side)
    );
    std::thread::sleep(Duration::from_secs(6));
    let from = now_ms();
    let mut exits: BTreeMap<String, usize> = BTreeMap::new();
    for other in subjects.iter().skip(1) {
        let said = word_through(&side, "cancel", Some(other.as_str()));
        *exits
            .entry(format!("{:?}", said.map(|said| said.exit)))
            .or_default() += 1;
    }
    let cancels_ms = now_ms() - from;
    let at_last = pending();
    let fell = comes_inside(Duration::from_secs(120), || pending() == Some(0));
    let zero_ms = now_ms() - from;
    println!(
        "{label}: f: t={:.1} s a cancel of each of the other {} through the endpoint, {cancels_ms} ms \
         in all, by exit: {exits:?}; pending at the last answer {at_last:?}; pending read 0: {fell}, \
         {zero_ms} ms behind the first of them and {} ms behind the last; the status names {}; the \
         document: {}",
        t(from),
        subjects.len().saturating_sub(1),
        zero_ms.saturating_sub(cancels_ms),
        subjects_now().len(),
        document_line(&side)
    );
    let quiet_from = now_ms() + 1_000;
    std::thread::sleep(Duration::from_secs(12));
    idle_told(&side, "behind the cancels", quiet_from, now_ms());
    let posted = now_ms();
    let answered = side.call(&post("/v1/intake", &event("lone-behind")));
    let started = || starts().into_iter().find(|at| *at >= posted);
    let came = comes_inside(Duration::from_secs(60), || started().is_some());
    let start = started().map(|at| at.saturating_sub(posted));
    lone_ids.push("lone-behind".to_owned());
    let rested = comes_inside(Duration::from_secs(40), || at_rest(&side));
    let document = document_line(&side);
    let took = unit.stop();
    drop(unit);
    let mut states: BTreeMap<String, usize> = BTreeMap::new();
    for (_, state) in open_tasks(root) {
        *states.entry(state).or_default() += 1;
    }
    let mut fed = first.clone();
    fed.extend(lone_ids.iter().cloned());
    let rows = rows(root, &fed);
    println!(
        "{label}: g: a lone arrival behind the cancels: answered {:?}, its run began {start:?} ms \
         behind the post (noted {came}); at rest {rested}; the document: {document}; the unit's stop \
         {took} ms; tasks that are not done, by state: {states:?}; the first life's and the lone \
         keys, {}: rows {}; runs begun in all: {}",
        answered.map(|(code, _)| code),
        fed.len(),
        rows.line(),
        starts().len()
    );
    fs::remove_dir_all(data(root)).expect("the laid copy is removed");
    fs::rename(&retired, data(root)).expect("the retired data is laid back");
    case.finish();
    held.finish();
}

#[derive(Debug, Default, Clone)]
struct Pair {
    name: String,
    page: u64,
    main_pages: u64,
    head_pages: u64,
    counter: u32,
    log_bytes: u64,
    frames: usize,
    commits: u64,
    last_pages: u64,
    logged: usize,
    ones: Option<(u32, u32)>,
    missing: usize,
    met: usize,
    same: usize,
    copied: Option<usize>,
    unlaid: usize,
    tail_frames: usize,
    tail_met: usize,
    tail_other: usize,
    step: Option<Step>,
    plain_us: u128,
    page_step: Option<Step>,
    leaf_step: Option<Step>,
    prefix: bool,
    strays: Vec<(u32, u8, usize, bool)>,
    wrote: Option<(u32, u8)>,
    as_of: Option<usize>,
    ahead: Option<(u64, u64)>,
    views: Option<Views>,
    built: Option<Option<&'static str>>,
    built_us: u128,
}

fn owners_of(main: &Path, pages: &[u32], scratch: &Path) -> String {
    if pages.is_empty() || fs::create_dir_all(scratch).is_err() {
        return "none read".to_owned();
    }
    let copy = scratch.join("owners.db");
    let line = format!("cp --reflink=auto {} {}", main.display(), copy.display());
    let list: Vec<String> = pages.iter().map(u32::to_string).collect();
    let read = || -> rusqlite::Result<Vec<String>> {
        let db = rusqlite::Connection::open(&copy)?;
        let sql = format!(
            "SELECT pageno, name, pagetype, ncell, path FROM dbstat WHERE pageno IN ({}) ORDER BY pageno",
            list.join(",")
        );
        let mut query = db.prepare(&sql)?;
        let rows = query.query_map([], |row| {
            let (page, name): (u32, String) = (row.get(0)?, row.get(1)?);
            let (kind, cells, path): (String, u32, String) =
                (row.get(2)?, row.get(3)?, row.get(4)?);
            Ok(format!("{page}={name}:{kind}:cells={cells}:path={path}"))
        })?;
        rows.collect()
    };
    let from = Instant::now();
    let told = if shell(&line) {
        read().map_or_else(
            |error| format!("the read ended: {error}"),
            |rows| rows.join(" "),
        )
    } else {
        "the scratch copy was not laid".to_owned()
    };
    let _ = fs::remove_dir_all(scratch);
    format!("{told} (read in {} ms)", from.elapsed().as_millis())
}

/// `pair_of` reads a store's main file, its log and its index with no engine: the header of the main
/// file, the log's committed frames, and the main file's copy of each page that the log holds.
fn timed_plain(main: &Path, under: &Path) -> Pair {
    let from = Instant::now();
    let built = built_read(main);
    let built_us = from.elapsed().as_micros();
    let from = Instant::now();
    let mut pair = pair_plain(main, under);
    pair.plain_us = from.elapsed().as_micros();
    (pair.built, pair.built_us) = (built, built_us);
    pair
}

fn pair_of(main: &Path, under: &Path) -> Pair {
    let mut pair = timed_plain(main, under);
    let records = pair.page >= 512 && main.ends_with("records/store.db");
    let beside = under.ancestors().nth(4).unwrap_or(under);
    let scratch = beside.join(format!("step-{}", std::process::id()));
    if records && std::env::var_os("TOD_STEP_READ").is_some() {
        pair.step = stepped(main, pair.page, &scratch);
    }
    if records && std::env::var_os("TOD_STEP_PAGES").is_some() {
        pair.page_step = stepped_by(main, pair.page, &scratch, true);
    }
    if records && std::env::var_os("TOD_STEP_LEAVES").is_some() {
        pair.leaf_step = leafed(main, pair.page);
        pair.ahead = ahead_of_the_log(main, pair.page);
    }
    if records && std::env::var_os("TOD_STEP_VIEWS").is_some() {
        pair.views = ahead_by_two_views(main, &scratch);
    }
    pair
}

fn pair_plain(main: &Path, under: &Path) -> Pair {
    use std::os::unix::fs::FileExt;

    let name = main
        .strip_prefix(under)
        .unwrap_or(main)
        .display()
        .to_string();
    let beside = |end: &str| fs::read(format!("{}{end}", main.display())).unwrap_or_default();
    let (log, index) = (beside("-wal"), beside("-shm"));
    let mut pair = Pair {
        name,
        log_bytes: log.len() as u64,
        ..Pair::default()
    };
    let Ok(file) = File::open(main) else {
        return pair;
    };
    let mut head = [0_u8; 100];
    if file.read_exact_at(&mut head, 0).is_err() {
        return pair;
    }
    let page = match u16::from_be_bytes([head[16], head[17]]) {
        1 => 65_536,
        size => u64::from(size),
    };
    if page < 512 {
        return pair;
    }
    let size = usize::try_from(page).expect("a page size");
    pair.page = page;
    pair.main_pages = file.metadata().map_or(0, |meta| meta.len()) / page;
    pair.head_pages = u64::from(big_word(&head, 28));
    pair.counter = big_word(&head, 24);
    let (order, commits, last_pages) = committed(&log, page);
    (pair.frames, pair.commits, pair.last_pages) = (order.len(), commits, last_pages);
    let mut last: BTreeMap<u32, usize> = BTreeMap::new();
    let mut ones = Vec::new();
    for (number, at) in &order {
        last.insert(*number, *at);
        if *number == 1 {
            ones.push(big_word(&log, at + 24));
        }
    }
    pair.logged = last.len();
    pair.ones = ones.first().copied().zip(ones.last().copied());
    let past = pair.main_pages + 1..=pair.last_pages;
    let absent =
        |number: &u64| u32::try_from(*number).is_ok_and(|number| !last.contains_key(&number));
    pair.missing = past.filter(absent).count();
    let mut held = vec![0_u8; size];
    let mut reads = |number: u32| {
        let at = (u64::from(number) - 1) * page;
        (u64::from(number) <= pair.main_pages && file.read_exact_at(&mut held, at).is_ok())
            .then(|| held.clone())
    };
    let (mut shaped, mut gap) = (true, false);
    let mut above = Vec::new();
    for (number, at) in &last {
        if let Some(laid) = reads(*number) {
            let same = laid[..] == log[*at..*at + size];
            pair.met += 1;
            pair.same += usize::from(same);
            shaped &= !(same && gap);
            if same && gap {
                above.push(*number);
            }
            gap |= !same;
        }
    }
    pair.prefix = shaped;
    let frame = 24 + size;
    let now_salt = big_word(&log, 16);
    let mut images: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (number, at) in &order {
        images.entry(*number).or_default().push(*at);
    }
    for number in above {
        let ats = images.get(&number).map_or(&[][..], Vec::as_slice);
        let Some(newest) = ats.last() else { continue };
        let kind = log[*newest + if number == 1 { 100 } else { 0 }];
        let image = |at: &usize| &log[*at..*at + size];
        let equal = ats.iter().all(|at| image(at) == image(newest));
        pair.strays.push((number, kind, ats.len(), equal));
    }
    let mut held_as: BTreeMap<u32, usize> = BTreeMap::new();
    for (number, ats) in &images {
        if let Some(laid) = reads(*number) {
            let as_one = ats
                .iter()
                .rev()
                .find(|at| laid[..] == log[**at..**at + size]);
            if let Some(at) = as_one {
                held_as.insert(*number, *at);
            }
        }
    }
    for (nth, (_, at)) in order.iter().enumerate() {
        if big_word(&log, *at - 20) == 0 {
            continue;
        }
        let named = images.iter().filter(|(_, ats)| ats[0] <= *at);
        let mut as_of = named.map(|(number, ats)| {
            let newest = ats.iter().rev().find(|image| **image <= *at);
            newest.is_some() && held_as.get(number) == newest
        });
        let run = as_of.by_ref().take_while(|held| *held).count();
        if run > 0 && !as_of.any(|held| held) {
            pair.as_of = Some(nth + 1);
        }
    }
    let mut tail: Vec<(u32, usize, bool)> = Vec::new();
    let mut before: Option<Vec<u8>> = None;
    let mut at = 32 + order.len() * frame;
    while log.len() >= 32 && at + frame <= log.len() {
        let head = &log[at..at + 24];
        let first = big_word(head, 8);
        if first == now_salt {
            at += frame;
            continue;
        }
        let salts = head[8..16].to_vec();
        if first != now_salt.wrapping_sub(1) || *before.get_or_insert(salts.clone()) != salts {
            break;
        }
        tail.push((big_word(head, 0), at + 24, big_word(head, 4) != 0));
        at += frame;
    }
    let trusted = tail.iter().rposition(|(_, _, commit)| *commit);
    pair.tail_frames = trusted.map_or(0, |last| last + 1);
    let mut tail_last: BTreeMap<u32, usize> = BTreeMap::new();
    for (number, at, _) in &tail[..pair.tail_frames] {
        tail_last.insert(*number, *at);
    }
    for (number, at) in &tail_last {
        let Some(laid) = reads(*number) else {
            continue;
        };
        pair.tail_met += 1;
        let as_tail = laid[..] == log[*at..*at + size];
        let valid = images.get(number);
        let as_valid =
            valid.is_some_and(|ats| ats.iter().any(|at| laid[..] == log[*at..*at + size]));
        pair.tail_other += usize::from(!(as_tail || as_valid));
    }
    let native = |at: usize| {
        let four = index.get(at..at + 4).and_then(|four| four.try_into().ok());
        four.map(u32::from_ne_bytes).map(|word| word as usize)
    };
    let sound = index.len() >= 136 && index[..48] == index[48..96] && log.len() >= 32;
    if sound && index[32..40] == log[16..24] {
        let copied = native(96).unwrap_or(0).min(order.len());
        pair.copied = Some(copied);
        let mut floor: BTreeMap<u32, usize> = BTreeMap::new();
        for (nth, (number, _)) in order.iter().enumerate().take(copied) {
            floor.insert(*number, nth);
        }
        for (number, from) in &floor {
            let mut later = order
                .iter()
                .skip(*from)
                .filter(|(named, _)| named == number);
            let laid = reads(*number);
            let stands =
                laid.is_some_and(|laid| later.any(|(_, at)| laid[..] == log[*at..*at + size]));
            pair.unlaid += usize::from(!stands);
        }
    }
    pair
}

impl Pair {
    fn verdicts(&self) -> [bool; 6] {
        let held = self.commits > 0;
        let outside = |(first, last): (u32, u32)| {
            self.counter.saturating_add(1) < first || self.counter > last
        };
        let step = self.step.as_ref();
        [
            held && self.main_pages > self.last_pages,
            held && self.missing > 0,
            self.ones.is_some_and(outside),
            self.unlaid > 0,
            self.tail_other > 0,
            step.is_some_and(|step| step.odd > 0),
        ]
    }

    fn state(&self) -> &'static str {
        match (self.log_bytes, self.commits, self.met, self.same) {
            (0, ..) => "no-log",
            (_, 0, ..) => "log-with-no-commit",
            (_, _, 0, _) => "no-page-of-the-log-in-the-main-file",
            (_, _, _, 0) => "none-laid",
            (_, _, met, same) if met == same => "all-laid",
            _ => "part-laid",
        }
    }

    fn line(&self) -> String {
        let [size, cover, counter, index, tail, step] = self.verdicts();
        format!(
            "{}: page={} main_pages={} head_pages={} counter={} log_bytes={} frames={} commits={} \
             last_pages={} logged_pages={} counters_of_page_1={:?} past_the_end_absent={} \
             in_main={} laid_as_the_last_copy={} laid_in_page_order={} index_copied={:?} not_as_copied={} \
             tail_frames={} tail_pages_in_main={} tail_pages_as_neither={} step_read={:?} \
             page_step_read={:?} plain_read_us={} state={} => \
             size={size} cover={cover} counter={counter} index={index} tail={tail} step={step} \
             page_step={} leaf_step_read={:?} fourth_by_engine={} fourth_by_images={} \
             held_as_of_a_commit_at_frames={:?} fourth_as_of_a_commit_by_images={} \
             fourth_ruled_by_engine={} fourth_ruled_by_images={} \
             held_above_a_page_not_held={:?} fourth_with_four_passed_over_by_engine={} \
             fourth_with_four_passed_over_by_images={} rows_read_and_ahead_of_the_logs_last_image={:?} \
             fourth_with_the_row_clause_by_images={} built_read={:?} built_read_us={} \
             the_clause_by_two_views_of_the_engine={:?}",
            self.name,
            self.page,
            self.main_pages,
            self.head_pages,
            self.counter,
            self.log_bytes,
            self.frames,
            self.commits,
            self.last_pages,
            self.logged,
            self.ones,
            self.missing,
            self.met,
            self.same,
            self.prefix,
            self.copied,
            self.unlaid,
            self.tail_frames,
            self.tail_met,
            self.tail_other,
            self.step,
            self.page_step,
            self.plain_us,
            self.state(),
            self.page_step_odd(),
            self.leaf_step,
            self.fourth(self.page_step.as_ref()),
            self.fourth(self.leaf_step.as_ref()),
            self.as_of,
            self.fourth_as_of(self.leaf_step.as_ref()),
            self.fourth_ruled(self.page_step.as_ref()),
            self.fourth_ruled(self.leaf_step.as_ref()),
            self.strays,
            self.fourth_over(self.page_step.as_ref(), 4),
            self.fourth_over(self.leaf_step.as_ref(), 4),
            self.ahead,
            self.fourth_ahead(self.leaf_step.as_ref(), 4),
            self.built,
            self.built_us,
            self.views
        )
    }

    fn fourth_ahead(&self, step: Option<&Step>, most: usize) -> &'static str {
        let answer = self.fourth_over(step, most);
        let ruled = answer.ends_with("-rule") || answer.ends_with("-held");
        if ruled && matches!(self.ahead, Some((_, 1..))) {
            "refused-by-a-row-ahead-of-the-log"
        } else {
            answer
        }
    }

    fn fourth(&self, step: Option<&Step>) -> &'static str {
        match step {
            None => "not-read",
            Some(step) if step.odd > 0 => "refused-by-its-verdict",
            Some(step) if step.ended.is_none() && step.behind == 0 => "passed-by-its-verdict",
            Some(_) if self.same == 0 => "refused-with-no-last-image-held",
            Some(_) if self.prefix => "passed-by-the-page-order-rule",
            Some(_) => "refused-by-the-page-order-rule",
        }
    }

    fn fourth_as_of(&self, step: Option<&Step>) -> &'static str {
        match step {
            None => "not-read",
            Some(step) if step.odd > 0 => "refused-by-its-verdict",
            Some(step) if step.ended.is_none() && step.behind == 0 => "passed-by-its-verdict",
            Some(_) if self.as_of.is_some() => "passed-as-of-one-commit",
            Some(_) => "refused-as-of-no-commit",
        }
    }

    fn fourth_ruled(&self, step: Option<&Step>) -> &'static str {
        self.fourth_over(step, 0)
    }

    fn fourth_over(&self, step: Option<&Step>, most: usize) -> &'static str {
        let run = self.same.saturating_sub(self.strays.len());
        match step {
            None => "not-read",
            Some(step) if step.odd > 0 && run == 0 => "refused-by-its-verdict",
            Some(step) if step.odd == 0 && step.ended.is_none() && step.behind == 0 => {
                "passed-by-its-verdict"
            }
            Some(_) if run == 0 => "refused-with-no-last-image-held",
            Some(_) if self.strays.len() <= most => "passed-by-the-page-order-rule",
            Some(_) => "refused-by-the-page-order-rule",
        }
    }

    fn page_step_odd(&self) -> bool {
        self.page_step.as_ref().is_some_and(|step| step.odd > 0)
    }

    fn brief(&self) -> String {
        let told = self.verdicts();
        let names = ["size", "cover", "counter", "index", "tail", "step"];
        let mut said: Vec<&str> = names
            .iter()
            .zip(told)
            .filter(|(_, said)| *said)
            .map(|(name, _)| *name)
            .collect();
        if self.page_step_odd() {
            said.push("pagestep");
        }
        if self.leaf_step.as_ref().is_some_and(|step| step.odd > 0) {
            said.push("leafstep");
        }
        let store = self.name.split('/').next().unwrap_or("");
        format!(
            "{store}={}",
            if said.is_empty() {
                "none".to_owned()
            } else {
                said.join("+")
            }
        )
    }
}

fn pairs_under(data: &Path) -> Vec<Pair> {
    pairs_by(data, pair_of)
}

fn pairs_by(data: &Path, read: fn(&Path, &Path) -> Pair) -> Vec<Pair> {
    let mut found = Vec::new();
    support::files_under(data, &mut found);
    found.sort();
    let mains = found
        .iter()
        .filter(|path| path.extension().is_some_and(|end| end == "db"));
    mains.map(|main| read(main, data)).collect()
}

/// `checked` runs the engine's `quick_check` on a scratch copy's main file through a read-only connection
/// and answers its first line.
fn checked(main: &Path) -> String {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let read = || -> rusqlite::Result<String> {
        let db = rusqlite::Connection::open_with_flags(main, flags)?;
        db.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
    };
    read().unwrap_or_else(|error| format!("the check ended: {error}"))
}

fn ended_by_kill(mut process: std::process::Child) {
    process.kill().expect("the service takes SIGKILL");
    let _ = process.wait();
}

fn aimed(root: &Path, side: &Side, nth: u64) -> std::process::Child {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new("strace");
    command
        .args(["-f", "-qq", "-o", "/dev/null", "-e", "trace=pwrite64", "-P"])
        .arg(data(root).join("records/store.db"))
        .arg("-e")
        .arg(format!("inject=pwrite64:signal=KILL:when={nth}"))
        .arg(exe)
        .args(words())
        .envs(given(side))
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(file(side, "out"))
        .stderr(file(side, "err"));
    command.spawn().expect("the tracer runs")
}

fn prefixes_of(main: &Path, scratch: &Path, from: usize, engine: bool) -> Vec<(usize, Pair)> {
    use std::os::unix::fs::FileExt;

    let _ = fs::remove_dir_all(scratch);
    let dir = scratch.join("records");
    let copy = dir.join("store.db");
    let mut laid = fs::create_dir_all(&dir).is_ok();
    for end in ["", "-wal", "-shm"] {
        let (source, target) = (main.display(), copy.display());
        laid = laid && shell(&format!("cp --reflink=always {source}{end} {target}{end}"));
    }
    let log = fs::read(format!("{}-wal", copy.display())).unwrap_or_default();
    let page = pair_plain(&copy, scratch).page;
    let Some(size) = usize::try_from(page)
        .ok()
        .filter(|size| laid && *size >= 512)
    else {
        return Vec::new();
    };
    let (order, _, _) = committed(&log, page);
    let last: BTreeMap<u32, usize> = order.into_iter().collect();
    let read = |written: usize| {
        let mut pair = timed_plain(&copy, scratch);
        pair.leaf_step = leafed(&copy, page);
        pair.ahead = ahead_of_the_log(&copy, page);
        if std::env::var_os("TOD_STEP_VIEWS").is_some() {
            pair.views = ahead_by_two_views(&copy, &scratch.join("views"));
        }
        let leaf = pair.leaf_step.as_ref();
        if engine || leaf.is_some_and(|step| step.odd > 0 || step.ended.is_some()) {
            pair.page_step = stepped_by(&copy, page, &scratch.join("step"), true);
        }
        (written, pair)
    };
    let mut told = Vec::new();
    let Ok(file) = File::options().write(true).open(&copy) else {
        return told;
    };
    let mut wrote = None;
    for (nth, (number, at)) in last.iter().enumerate() {
        if nth >= from {
            let (written, mut pair) = read(nth);
            pair.wrote = wrote;
            told.push((written, pair));
        }
        let place = (u64::from(*number) - 1) * page;
        if file.write_all_at(&log[*at..*at + size], place).is_err() {
            return told;
        }
        wrote = Some((*number, log[*at + if *number == 1 { 100 } else { 0 }]));
    }
    let (written, mut pair) = read(last.len());
    pair.wrote = wrote;
    told.push((written, pair));
    let _ = fs::remove_dir_all(scratch);
    told
}

#[test]
fn each_read_of_a_main_file_against_its_log_is_tried_over_sound_stops_of_a_fed_service() {
    let label = "tell";
    if std::env::var_os("TOD_TELL_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("tell-root"), Case::new("tell-side"));
    let root = case.root();
    if let Some(kept) = std::env::var_os("TOD_TELL_ROOT").map(PathBuf::from) {
        let by_reference = format!(
            "cp -a --reflink=always {}/var {}/",
            kept.display(),
            root.display()
        );
        assert!(
            shell(&by_reference),
            "{label}: the kept root is copied by reference"
        );
        let d = data(root).display().to_string();
        let read = timed_line(&format!("find {d} -type f -exec cat {{}} + > /dev/null"));
        let opened = Instant::now();
        let said = binary(root, &["status"]);
        println!(
            "{label}: the kept root copied by reference; each file read once: {read:?}; this build's \
             status on the stopped root in {} ms: {said}",
            opened.elapsed().as_millis()
        );
    }
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let stops = knob("TOD_TELL_STOPS", 200);
    let (mut read_us, mut page_ms, mut page_refused) = (Vec::new(), Vec::new(), Vec::new());
    let mut no_verdict: BTreeMap<String, u64> = BTreeMap::new();
    let mut verdict_states: BTreeMap<String, u64> = BTreeMap::new();
    let mut no_verdict_pairs: Vec<String> = Vec::new();
    let mut leaf_us = Vec::new();
    let mut leaf_rows: Vec<u64> = Vec::new();
    let mut fourth: BTreeMap<String, u64> = BTreeMap::new();
    let (mut fourth_refused, mut differing) = (Vec::new(), Vec::new());
    let mut seed = knob("TOD_TELL_SEED", 28);
    let mut draw = |below: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };
    let halt = AtomicBool::new(false);
    let next = std::sync::atomic::AtomicU64::new(0);
    let answered = Mutex::new(Vec::<String>::new());
    let record_log = data(root).join("records/store.db-wal");
    let gap = Duration::from_millis(knob("TOD_TELL_GAP_MS", 15));
    let frame = 4_096 + 24;
    let mut tally: BTreeMap<String, u64> = BTreeMap::new();
    let mut said: BTreeMap<String, u64> = BTreeMap::new();
    let mut refused = Vec::new();
    let repeats = knob("TOD_TELL_REPEATS", 0);
    let aim_writes = knob("TOD_TELL_AIM_WRITES", 0);
    let aim_limit = Duration::from_secs(knob("TOD_TELL_AIM_LIMIT_S", 40));
    let no_pass = std::env::var_os("TOD_TELL_NO_PASS").is_some();
    let each = knob("TOD_TELL_LINES", 40).max(1);
    let prefixes = std::env::var_os("TOD_TELL_PREFIXES").is_some();
    let prefix_engine = std::env::var_os("TOD_TELL_PREFIX_ENGINE").is_some();
    let mut ruled: BTreeMap<String, u64> = BTreeMap::new();
    let (mut odd_pairs, mut ruled_refused) = (Vec::new(), Vec::new());
    let mut prefix_tally: BTreeMap<String, u64> = BTreeMap::new();
    let (mut prefix_odd, mut prefix_refused) = (Vec::new(), Vec::new());
    let (mut prefix_logs, mut prefix_states, mut prefix_odd_logs) = (0_u64, 0_u64, 0_u64);
    let mut strays: BTreeMap<String, u64> = BTreeMap::new();
    let mut views_us: Vec<u64> = Vec::new();
    let mut odd_edges: Vec<String> = Vec::new();
    let mut four_refused: Vec<String> = Vec::new();
    let mut built_tally: BTreeMap<String, u64> = BTreeMap::new();
    let mut built_spoke: Vec<String> = Vec::new();
    let mut count_strays = |place: &str, pair: &Pair| {
        let [size, _, counter, ..] = pair.verdicts();
        *strays
            .entry(format!("{place}: the read of the sizes spoke: {size}"))
            .or_default() += 1;
        *strays
            .entry(format!(
                "{place}: the read of the change counter spoke: {counter}"
            ))
            .or_default() += 1;
        let Some(leaf) = pair.leaf_step.as_ref() else {
            return;
        };
        let many = pair.strays.len().min(9);
        let ahead = match pair.ahead {
            None => "not read",
            Some((_, 0)) => "none",
            Some(_) => "some",
        };
        *strays
            .entry(format!(
                "{place}: rows of the main file ahead of the log's last image: {ahead}"
            ))
            .or_default() += 1;
        if let Some(views) = &pair.views {
            let told = match (&views.ended, views.ahead) {
                (Some(error), _) => format!("ended: {error}"),
                (None, 0) => "none".to_owned(),
                (None, _) => "some".to_owned(),
            };
            *strays
                .entry(format!(
                    "{place}: a source's row ahead by the engine's two views: {told}; the reader \
                     says {ahead}; cursors read {}",
                    views.read
                ))
                .or_default() += 1;
            *strays
                .entry(format!(
                    "{place}: files of the pair that the two views changed: {:?}",
                    views.changed
                ))
                .or_default() += 1;
            views_us.push(u64::try_from(views.us).unwrap_or(u64::MAX));
        }
        *strays
            .entry(format!(
                "{place}: the count of rows that the reader read: {}",
                pair.ahead.map_or(0, |(read, _)| read).min(1)
            ))
            .or_default() += 1;
        *strays
            .entry(format!(
                "{place}: with the row clause and at most 4 passed over: {}",
                pair.fourth_ahead(Some(leaf), 4)
            ))
            .or_default() += 1;
        *strays
            .entry(format!("{place}: pairs with {many} such pages"))
            .or_default() += 1;
        for (_, kind, images, equal) in &pair.strays {
            let images = (*images).min(3);
            *strays
                .entry(format!(
                    "{place}: pages of type {kind:#04x} with {images} images, all equal={equal}"
                ))
                .or_default() += 1;
        }
        for most in 0..7 {
            let answer = pair.fourth_over(Some(leaf), most);
            *strays
                .entry(format!(
                    "{place}: with at most {most} passed over: {answer}"
                ))
                .or_default() += 1;
        }
        if let Some(engine) = pair.page_step.as_ref() {
            let answer = pair.fourth_over(Some(engine), 4);
            *strays
                .entry(format!(
                    "{place}: the engine's form with at most 4 passed over: {answer}"
                ))
                .or_default() += 1;
        }
        let by_images = pair.fourth_over(Some(leaf), 4).starts_with("refused");
        let by_engine = pair
            .fourth_over(pair.page_step.as_ref(), 4)
            .starts_with("refused");
        if by_images || by_engine || matches!(pair.ahead, Some((_, 1..))) {
            four_refused.push(format!("{place}: {}", pair.line()));
        }
    };
    let rested = std::thread::scope(|scope| {
        let feed = || {
            while !halt.load(Ordering::SeqCst) {
                let nth = next.fetch_add(1, Ordering::SeqCst);
                let id = if repeats > 0 {
                    format!("tell-r-{}", nth % repeats)
                } else {
                    format!("tell-{nth}")
                };
                if matches!(side.call(&post("/v1/intake", &event(&id))), Ok((202, _))) {
                    answered.lock().expect("the answered ids").push(id);
                    std::thread::sleep(gap);
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        };
        let senders: Vec<_> = (0..knob("TOD_TELL_SENDERS", 2))
            .map(|_| scope.spawn(feed))
            .collect();
        let behind_start = std::env::var_os("TOD_TELL_BEHIND_START").is_some();
        let mut at_stop: BTreeMap<String, (u64, usize, usize)> = BTreeMap::new();
        for nth in 0..stops {
            let kind = if aim_writes > 0 {
                "write"
            } else if no_pass {
                ["term", "kill"][usize::try_from(nth % 2).expect("a kind")]
            } else {
                ["term", "kill", "pass"][usize::try_from(nth % 3).expect("a kind")]
            };
            let aim = 1 + draw(aim_writes.max(1));
            let process = if kind == "write" {
                aimed(root, &side, aim)
            } else {
                start(root, &side)
            };
            if behind_start {
                for pair in pairs_under(&data(root)) {
                    println!(
                        "{label}: behind a start: nth={nth} {}: at the stop ahead of it \
                         (log_bytes, frames, left_over_frames)={:?}; behind the start log_bytes={} \
                         frames={} commits={} left_over_frames={}",
                        pair.name,
                        at_stop.get(&pair.name),
                        pair.log_bytes,
                        pair.frames,
                        pair.commits,
                        pair.tail_frames
                    );
                }
            }
            let from = Instant::now();
            let reader_ms = knob("TOD_TELL_READER_MS", 0);
            let reader = ((kind == "pass" || std::env::var_os("TOD_TELL_READER_ALL").is_some())
                && reader_ms > 0)
                .then(|| {
                    std::thread::sleep(Duration::from_millis(reader_ms));
                    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
                    let path = data(root).join("records/store.db");
                    let held =
                        rusqlite::Connection::open_with_flags(path, flags).and_then(|other| {
                            other.execute_batch("BEGIN")?;
                            let _: i64 =
                                other
                                    .query_row("SELECT count(*) FROM meta", [], |row| row.get(0))?;
                            Ok(other)
                        });
                    *said
                        .entry(format!("a reader beside the service held={}", held.is_ok()))
                        .or_default() += 1;
                    held.ok()
                });
            if kind == "pass" {
                let aim = (1_000 - draw(4)) * frame;
                let grown = || fs::metadata(&record_log).map_or(0, |meta| meta.len()) >= aim;
                while from.elapsed() < Duration::from_secs(20) && !grown() {
                    std::thread::sleep(Duration::from_micros(200));
                }
                std::thread::sleep(Duration::from_micros(draw(3_000)));
            } else if kind != "write" {
                std::thread::sleep(Duration::from_millis(
                    100 + draw(knob("TOD_TELL_LIFE_MS", 1_900).max(1)),
                ));
            }
            let mut process = process;
            let mut kind = kind;
            if kind == "write" {
                let gone =
                    |process: &mut std::process::Child| matches!(process.try_wait(), Ok(Some(_)));
                while from.elapsed() < aim_limit && !gone(&mut process) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if from.elapsed() >= aim_limit {
                    kind = "write-not-reached";
                    let _ = support::signal(process.id(), support::SIGTERM);
                }
                let _ = process.wait();
            }
            let ran = from.elapsed().as_millis();
            if kind == "term" {
                ended_by_term(process);
            } else if kind != "write" && kind != "write-not-reached" {
                ended_by_kill(process);
            }
            drop(reader);
            let pairs = pairs_under(&data(root));
            for pair in &pairs {
                let stood = (pair.log_bytes, pair.frames, pair.tail_frames);
                at_stop.insert(pair.name.clone(), stood);
            }
            let all_us = pairs.iter().map(|pair| pair.plain_us).sum::<u128>();
            read_us.push(u64::try_from(all_us).unwrap_or(u64::MAX));
            for pair in &pairs {
                let store = pair.name.split('/').next().unwrap_or("").to_owned();
                if let Some(step) = &pair.page_step {
                    page_ms.push(u64::try_from(step.ms).unwrap_or(u64::MAX));
                    let read = if step.ended.is_some() {
                        "ended-in-an-error"
                    } else if step.odd > 0 {
                        "odd"
                    } else if step.behind > 0 {
                        "rows-behind-the-main-file"
                    } else if step.changed > 0 {
                        "rows-changed"
                    } else {
                        "no-row-changed"
                    };
                    *said
                        .entry(format!("{store} page_step_read={read}"))
                        .or_default() += 1;
                    if step.odd > 0 {
                        page_refused
                            .push(format!("stop {nth} {kind} at {ran} ms: {}", pair.line()));
                    }
                    if step.ended.is_some() || step.behind > 0 {
                        let cause = step.ended.as_deref().unwrap_or("rows behind the main file");
                        *no_verdict
                            .entry(format!(
                                "{kind} {} {cause} in_page_order={}",
                                pair.state(),
                                pair.prefix
                            ))
                            .or_default() += 1;
                        no_verdict_pairs.push(format!(
                            "stop {nth} {kind} at {ran} ms: state={} frames={} commits={} \
                             in_main={} laid_as_the_last_copy={} index_copied={:?} \
                             tail_frames={} changed={} behind={} cause={cause}",
                            pair.state(),
                            pair.frames,
                            pair.commits,
                            pair.met,
                            pair.same,
                            pair.copied,
                            pair.tail_frames,
                            step.changed,
                            step.behind
                        ));
                    } else {
                        *verdict_states
                            .entry(format!(
                                "{kind} {} in_page_order={}",
                                pair.state(),
                                pair.prefix
                            ))
                            .or_default() += 1;
                    }
                }
                let built = pair
                    .built
                    .map_or_else(|| "not read".to_owned(), |answer| format!("{answer:?}"));
                *built_tally
                    .entry(format!("a stop, {store}: the built read: {built}"))
                    .or_default() += 1;
                if matches!(pair.built, Some(Some(_))) {
                    built_spoke.push(format!("stop {nth} {kind} {store}: {}", pair.line()));
                }
                if let Some(leaf) = &pair.leaf_step {
                    leaf_us.push(u64::try_from(leaf.us).unwrap_or(u64::MAX));
                    leaf_rows.push(leaf.rows);
                    let by_engine = pair.fourth(pair.page_step.as_ref());
                    let by_images = pair.fourth(Some(leaf));
                    let as_of = pair.fourth_as_of(Some(leaf));
                    let state = pair.state();
                    *fourth
                        .entry(format!(
                            "{kind} {state} engine={by_engine} images={by_images} \
                             as_of_a_commit={as_of}"
                        ))
                        .or_default() += 1;
                    if by_engine.starts_with("refused")
                        || by_images.starts_with("refused")
                        || as_of.starts_with("refused")
                    {
                        fourth_refused
                            .push(format!("stop {nth} {kind} at {ran} ms: {}", pair.line()));
                    }
                    let counts = |step: &Step| (step.changed, step.odd, step.behind);
                    let engine = pair.page_step.as_ref().filter(|step| step.ended.is_none());
                    if engine.is_some_and(|engine| counts(engine) != counts(leaf))
                        || leaf.ended.is_some()
                    {
                        differing.push(format!(
                            "stop {nth} {kind} at {ran} ms: state={state} in_page_order={} \
                             laid_as_the_last_copy={} of {}: engine={:?} images={leaf:?}",
                            pair.prefix, pair.same, pair.met, pair.page_step
                        ));
                    }
                    let ruled_engine = pair.fourth_ruled(pair.page_step.as_ref());
                    let ruled_images = pair.fourth_ruled(Some(leaf));
                    *ruled
                        .entry(format!(
                            "{kind} {state} engine: built={by_engine} ruled={ruled_engine}; \
                             images: built={by_images} ruled={ruled_images}"
                        ))
                        .or_default() += 1;
                    let engine_odd = pair.page_step.as_ref().is_some_and(|step| step.odd > 0);
                    if engine_odd || leaf.odd > 0 {
                        odd_pairs.push(format!(
                            "stop {nth} {kind} aim={aim} at {ran} ms: {}",
                            pair.line()
                        ));
                    }
                    if ruled_engine.starts_with("refused") || ruled_images.starts_with("refused") {
                        ruled_refused.push(format!(
                            "stop {nth} {kind} aim={aim} at {ran} ms: {}",
                            pair.line()
                        ));
                    }
                }
                if store == "records" {
                    count_strays("a stop", pair);
                    let rows = match &pair.leaf_step {
                        None => "no-first-commit-read",
                        Some(leaf) if leaf.rows == 0 => "0",
                        Some(_) => "1-or-more",
                    };
                    *said
                        .entry(format!(
                            "records first_commit_rows={rows} left_over_frames={}",
                            pair.tail_frames > 0
                        ))
                        .or_default() += 1;
                }
                if store == "records" && prefixes && pair.same < pair.logged && pair.commits > 0 {
                    let beside = data(root).ancestors().nth(4).unwrap_or(root).to_path_buf();
                    let scratch = beside.join(format!("prefixes-{}", std::process::id()));
                    let main = data(root).join(&pair.name);
                    let from_page = if pair.prefix { pair.same } else { 0 };
                    let states = prefixes_of(&main, &scratch, from_page, prefix_engine);
                    prefix_logs += u64::from(!states.is_empty());
                    let mut any_odd = false;
                    let mut was_odd = false;
                    for (written, state) in &states {
                        let is_odd = state.leaf_step.as_ref().is_some_and(|leaf| leaf.odd > 0);
                        if is_odd != was_odd {
                            let edge = if is_odd { "begin" } else { "end" };
                            let kind = state.wrote.map(|(_, kind)| kind);
                            *prefix_tally
                                .entry(format!(
                                    "odd rows {edge} behind the write of a page of type {kind:02x?}"
                                ))
                                .or_default() += 1;
                            odd_edges.push(format!(
                                "stop {nth}: odd rows {edge} at {written} of {} pages, behind the \
                                 write of {:?}",
                                state.logged, state.wrote
                            ));
                        }
                        was_odd = is_odd;
                    }
                    for (written, state) in &states {
                        count_strays("a written prefix", state);
                        let answer = state
                            .built
                            .map_or_else(|| "not read".to_owned(), |answer| format!("{answer:?}"));
                        *built_tally
                            .entry(format!(
                                "a written prefix, records: the built read: {answer}"
                            ))
                            .or_default() += 1;
                        if matches!(state.built, Some(Some(_))) && built_spoke.len() < 40 {
                            built_spoke
                                .push(format!("a written prefix of stop {nth}: {}", state.line()));
                        }
                        let leaf = state.leaf_step.as_ref();
                        let (built, by_rule) = (state.fourth(leaf), state.fourth_ruled(leaf));
                        prefix_states += 1;
                        *prefix_tally
                            .entry(format!("images: built={built} ruled={by_rule}"))
                            .or_default() += 1;
                        let told = || {
                            format!(
                                "stop {nth} {kind}: {written} of {} pages written in page order: \
                                 laid_as_the_last_copy={} laid_in_page_order={} \
                                 held_above_a_page_not_held={:?} images={leaf:?} \
                                 built={built} ruled={by_rule} engine={:?} engine_built={} \
                                 engine_ruled={}",
                                state.logged,
                                state.same,
                                state.prefix,
                                state.strays,
                                state.page_step,
                                state.fourth(state.page_step.as_ref()),
                                state.fourth_ruled(state.page_step.as_ref())
                            )
                        };
                        if leaf.is_some_and(|leaf| leaf.odd > 0) {
                            any_odd = true;
                            prefix_odd.push(told());
                        }
                        let engine_refused = state
                            .fourth_ruled(state.page_step.as_ref())
                            .starts_with("refused");
                        if by_rule.starts_with("refused") || engine_refused {
                            prefix_refused.push(told());
                        }
                    }
                    prefix_odd_logs += u64::from(any_odd);
                }
                *tally
                    .entry(format!("{kind} {store} {}", pair.state()))
                    .or_default() += 1;
                let copied = pair.copied.map_or("no-index", |copied| {
                    if copied == 0 { "copied=0" } else { "copied>0" }
                });
                *said.entry(format!("{store} {copied}")).or_default() += 1;
                let tail = pair.tail_met > 0;
                *said
                    .entry(format!("{store} tail_pages_read={tail}"))
                    .or_default() += 1;
                let step = pair.step.as_ref().map_or("none", |step| {
                    if step.ended.is_some() {
                        "ended-in-an-error"
                    } else if step.behind > 0 {
                        "rows-behind-the-main-file"
                    } else if step.changed > 0 {
                        "rows-changed"
                    } else {
                        "no-row-changed"
                    }
                });
                *said.entry(format!("{store} step_read={step}")).or_default() += 1;
                if pair.verdicts().iter().any(|told| *told) {
                    refused.push(format!("stop {nth} {kind} at {ran} ms: {}", pair.line()));
                }
                if nth < 3 || nth % each == 0 {
                    println!(
                        "{label}: stop {nth} {kind} aim={aim} at {ran} ms: {}",
                        pair.line()
                    );
                }
            }
        }
        let process = start(root, &side);
        halt.store(true, Ordering::SeqCst);
        for sender in senders {
            sender.join().expect("a sender ends");
        }
        std::thread::sleep(Duration::from_millis(500));
        let rested = comes_inside(Duration::from_secs(240), || at_rest(&side));
        std::thread::sleep(Duration::from_millis(500));
        let rested = rested && comes_inside(Duration::from_secs(60), || at_rest(&side));
        ended_by_term(process);
        rested
    });
    let mut ids = answered.into_inner().expect("the answered ids");
    ids.sort();
    ids.dedup();
    let rows = rows(root, &ids);
    println!(
        "{label}: {stops} stops of a fed service, each followed by a read of each store's main file \
         against its log: the states met, by stop and store: {tally:#?}; the index, by store: \
         {said:#?}; pairs that a read refused: {} {refused:#?}",
        refused.len()
    );
    println!(
        "{label}: answered_202={} rested={rested}; rows {}",
        ids.len(),
        rows.line()
    );
    println!(
        "{label}: the plain reads of the three stores' pairs at each stop, in microseconds: {}; the \
         read of the first commit's pages, in milliseconds: {}; pairs that it refused: {} \
         {page_refused:#?}",
        spread(&mut read_us),
        spread(&mut page_ms),
        page_refused.len()
    );
    println!(
        "{label}: the read of the first commit's pages with a verdict, by stop and state: \
         {verdict_states:#?}; with no verdict, by stop, state and cause: {no_verdict:#?}; each such \
         pair: {no_verdict_pairs:#?}"
    );
    println!(
        "{label}: the read of the first commit's rows from the page images, in microseconds: {}; the \
         fourth read's answer with the page-order rule, by stop, state and form: {fourth:#?}; pairs \
         that a form refused: {} {fourth_refused:#?}; pairs where the two forms count other rows or \
         the walk ended unread: {} {differing:#?}",
        spread(&mut leaf_us),
        fourth_refused.len(),
        differing.len()
    );
    let none = leaf_rows.iter().filter(|rows| **rows == 0).count();
    println!(
        "{label}: rows of the record table in the page images of the log's first commit, by stop: \
         {}; stops whose first commit holds no such row: {none}",
        spread(&mut leaf_rows)
    );
    let shown = |lines: &[String]| lines.iter().take(12).cloned().collect::<Vec<_>>();
    println!(
        "{label}: pages of which the main file holds the log's last image above a page of which it \
         does not, and the rule's answer by the form with file reads where at most that many such \
         pages are passed over: {strays:#?}"
    );
    println!(
        "{label}: the engine's two views of a pair, in microseconds: {}",
        spread(&mut views_us)
    );
    println!(
        "{label}: the built read of each pair, by place and store: {built_tally:#?}; the pairs it \
         spoke of: {built_spoke:#?}"
    );
    println!(
        "{label}: the fourth read's answer as built and as ruled, by stop, state and form: \
         {ruled:#?}; pairs with an odd row in a form: {} {:#?}; pairs that the ruled form refuses: \
         {} {:#?}",
        odd_pairs.len(),
        shown(&odd_pairs),
        ruled_refused.len(),
        shown(&ruled_refused)
    );
    println!(
        "{label}: pairs that the rule refuses with at most four such pages passed over, by either \
         form: {} {:#?}",
        four_refused.len(),
        four_refused.iter().take(12).collect::<Vec<_>>()
    );
    println!(
        "{label}: where the odd rows begin and end along the written prefixes: {odd_edges:#?}"
    );
    println!(
        "{label}: each prefix of a log's pages written in page order into a copy of the pair: logs \
         {prefix_logs}, states read {prefix_states}, logs with an odd row at a prefix \
         {prefix_odd_logs}; answers of the form with file reads: {prefix_tally:#?}; states with \
         an odd row: {} {:#?}; states that the ruled form refuses: {} {:#?}",
        prefix_odd.len(),
        shown(&prefix_odd),
        prefix_refused.len(),
        shown(&prefix_refused)
    );
    let sound = rows.faults.iter().all(|count| *count == 0) && rows.events >= ids.len();
    assert!(sound, "{label}: the rows: {}", rows.line());
    case.finish();
    held.finish();
}

#[test]
fn a_main_file_laid_beside_another_lifes_log_is_read_by_each_candidate_and_then_started() {
    let label = "lives";
    if std::env::var_os("TOD_LIVES_WALK").is_none() {
        return;
    }
    let kept = std::env::var_os("TOD_LIVES_ROOT").map(PathBuf::from);
    let (case, held) = (Case::new("lives-root"), Case::new("lives-side"));
    let root = case.root();
    let shown = |path: &Path| path.display().to_string();
    let (d, h) = (shown(&data(root)), shown(held.root()));
    if let Some(kept) = &kept {
        let by_reference = format!(
            "cp -a --reflink=always {}/var {}/",
            shown(kept),
            shown(root)
        );
        assert!(
            shell(&by_reference),
            "{label}: the kept root is copied by reference"
        );
        let read = format!("find {d} -type f -exec cat {{}} + > /dev/null");
        println!(
            "{label}: a: the kept root copied by reference; each file read once: {:?}",
            timed_line(&read)
        );
    }
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let entry = root.join("var/tod/restoring");
    let taken = std::sync::atomic::AtomicU64::new(0);
    let mut ids: Vec<String> = Vec::new();
    let told_under = |data: &Path| {
        let pairs = pairs_under(data);
        let brief: Vec<String> = pairs.iter().map(Pair::brief).collect();
        let lines: Vec<String> = pairs.iter().map(Pair::line).collect();
        (brief.join(" "), lines)
    };
    let close = std::env::var_os("TOD_LIVES_CLOSE").is_some();
    let life = |tag: &str, count: u64, ids: &mut Vec<String>, kill: bool| {
        let Up {
            came,
            told,
            accepted,
            mut tried,
        } = up_over(root, &side);
        assert!(came, "{label}: the life {tag} came up: {told}");
        let before = accepted.unwrap_or(0);
        ids.extend(burst_of(&side, tag, count, &taken));
        let rests_at = |want: u64| {
            let read = health_through(&side).ok();
            read.is_some_and(|read| {
                read.accepted == Some(want) && read.pending == Some(0) && read.leases == 0
            })
        };
        let rested = comes_inside(Duration::from_secs(240), || rests_at(before + count));
        if tag == "second-life" {
            std::thread::sleep(Duration::from_secs(knob("TOD_LIVES_SECOND_IDLE_S", 0)));
        }
        let repeats = match tag {
            "third-life" => knob("TOD_LIVES_THIRD_REPEATS", 0),
            "second-life" => knob("TOD_LIVES_SECOND_REPEATS", 0),
            _ => 0,
        };
        let mut repeated = 0_u64;
        for nth in 0..repeats {
            let Some(id) = ids.get(usize::try_from(nth).unwrap_or(0) % ids.len().max(1)) else {
                break;
            };
            let answered = side.call(&post("/v1/intake", &event(id)));
            repeated += u64::from(matches!(answered, Ok((202, _))));
            let taken_in = before + count + repeated;
            let _ = comes_inside(Duration::from_secs(10), || rests_at(taken_in));
        }
        let at_a_pass = std::env::var_os("TOD_LIVES_KILL_AT_PASS").is_some();
        let no_tail = std::env::var_os("TOD_LIVES_NO_TAIL").is_some();
        let one_left = std::env::var_os("TOD_LIVES_ONE_LEFT").is_some_and(|life| life == tag);
        if one_left && !ids.is_empty() {
            let main = data(root).join("records/store.db");
            let (mut met, from) = (None, Instant::now());
            let limit = Duration::from_secs(knob("TOD_LIVES_ONE_LEFT_LIMIT_S", 240));
            for nth in 0..60_000_usize {
                let pair = pair_plain(&main, &data(root));
                if pair.tail_frames == 1 || from.elapsed() > limit {
                    met = (pair.tail_frames == 1).then(|| pair.line());
                    break;
                }
                let answered = side.call(&post("/v1/intake", &event(&ids[nth % ids.len()])));
                repeated += u64::from(matches!(answered, Ok((202, _))));
                let taken_in = before + count + repeated;
                let _ = comes_inside(Duration::from_secs(10), || rests_at(taken_in));
            }
            println!(
                "{label}: a: the life {tag}: repeats went on to {repeated}, {} ms, until the record \
                 store's log held one left-over frame: {met:?}",
                from.elapsed().as_millis()
            );
        }
        if tag == "third-life" && kill && at_a_pass && !ids.is_empty() {
            let main = data(root).join("records/store.db");
            let mut met = None;
            for nth in 0..6_000_usize {
                let pair = pair_plain(&main, &data(root));
                let valid = 32 + pair.frames as u64 * (pair.page + 24);
                let whole = !no_tail || pair.log_bytes == valid;
                if pair.frames >= 900 && pair.copied == Some(pair.frames) && whole {
                    met = Some(pair.line());
                    break;
                }
                let answered = side.call(&post("/v1/intake", &event(&ids[nth % ids.len()])));
                repeated += u64::from(matches!(answered, Ok((202, _))));
                let taken_in = before + count + repeated;
                let _ = comes_inside(Duration::from_secs(10), || rests_at(taken_in));
            }
            println!(
                "{label}: a: the life {tag}: repeats went on to {repeated} until the index counted every \
                 committed frame of the record store's log as copied: {met:?}"
            );
        }
        let count_all = count + repeated;
        std::thread::sleep(Duration::from_millis(300));
        let rested =
            rested && comes_inside(Duration::from_secs(60), || rests_at(before + count_all));
        let ended = if kill {
            let mut process = tried.process.take().expect("the life's process");
            process.kill().expect("the service takes SIGKILL");
            let _ = process.wait();
            "SIGKILL"
        } else {
            tried.stop();
            "SIGTERM"
        };
        let at_the_stop = sizes_under(&data(root));
        let closed = (close && !kill).then(|| binary(root, &["status"]));
        let (brief, lines) = told_under(&data(root));
        println!(
            "{label}: a: the life {tag}: {count} new keys from accepted={before}, then {repeated} repeats one \
             at a time, rested={rested}, \
             stopped by {ended}; the files at the stop: {at_the_stop:?}; a status on the stopped root \
             behind it: {closed:?}; the files then: {:?}; the reads: {brief}; {lines:#?}",
            sizes_under(&data(root))
        );
        before + count_all
    };
    let at_1 = life("first-life", knob("TOD_LIVES_BEFORE", 300), &mut ids, false);
    let copy_1 = timed_line(&format!("cp -a {d} {h}/copy-1"));
    let at_2 = life(
        "second-life",
        knob("TOD_LIVES_LAST", 1_700),
        &mut ids,
        false,
    );
    let copy_2 = timed_line(&format!("cp -a {d} {h}/copy-2"));
    let status = if std::env::var_os("TOD_LIVES_NO_STATUS").is_some() {
        "none said".to_owned()
    } else {
        binary(root, &["status"])
    };
    let behind_status = told_under(&data(root)).0;
    let killed = std::env::var("TOD_LIVES_END").is_ok_and(|end| end == "kill");
    let spill = knob("TOD_LIVES_SPILL", 0);
    let at_3 = if spill > 0 {
        spill_life(label, root, &side, spill, &mut ids);
        at_2
    } else {
        life("third-life", knob("TOD_LIVES_THIRD", 1), &mut ids, killed)
    };
    let same_as_copy_2: Vec<(String, bool)> = ["records/store.db", "spool/spool.db", "blobs/*.db"]
        .iter()
        .map(|name| {
            let same = shell(&format!("cmp -s {d}/{name} {h}/copy-2/{name}"));
            ((*name).to_owned(), same)
        })
        .collect();
    println!(
        "{label}: a: each main file as the root stands against copy-2's, equal by bytes: \
         {same_as_copy_2:?}; the files of copy-2: {:?}",
        sizes_under(&held.root().join("copy-2"))
    );
    let head_of = |path: String| {
        let mut head = [0_u8; 64];
        let read = File::open(&path).and_then(|mut file| file.read_exact(&mut head));
        let words = [24, 28, 36].map(|at| big_word(&head, at));
        read.map(|()| words).ok()
    };
    let differing = said_by(&format!(
        "cmp -l {h}/copy-2/records/store.db {d}/records/store.db 2>/dev/null | awk '{{ print \
         int(($1 - 1) / 4096) + 1 }}' | uniq | tr '\\n' ' '"
    ));
    println!(
        "{label}: a: the record store's header [change counter, pages, free pages] in copy-2: \
         {:?}; as the root stands: {:?}; the pages that differ by bytes inside copy-2's length: {}",
        head_of(format!("{h}/copy-2/records/store.db")),
        head_of(format!("{d}/records/store.db")),
        differing.trim()
    );
    let numbers: Vec<u32> = differing
        .split_whitespace()
        .filter_map(|number| number.parse().ok())
        .collect();
    let standing_log = fs::read(format!("{d}/records/store.db-wal")).unwrap_or_default();
    let mut logged: Vec<u32> = committed(&standing_log, 4_096)
        .0
        .iter()
        .map(|frame| frame.0)
        .collect();
    logged.sort_unstable();
    logged.dedup();
    let (standing, scratch) = (
        data(root).join("records/store.db"),
        held.root().join("owners"),
    );
    println!(
        "{label}: a: dbstat of the record store's main file as the root stands, copied with no log: the \
         pages that differ from copy-2's: {}; the pages that the standing log holds: {}",
        owners_of(&standing, &numbers, &scratch),
        owners_of(&standing, &logged, &scratch)
    );
    println!(
        "{label}: a: accepted behind each life: {at_1}, {at_2}, {at_3}; copy-1 and copy-2 by cp -a: \
         {copy_1:?} {copy_2:?}; a status on the stopped root between the second and the third life: \
         {status}; the reads behind it: {behind_status}; the files as the root stands: {:?}",
        sizes_under(&data(root))
    );
    let retired = held.root().join("retired-data");
    let stands = format!("cp -a {} {d}", shown(&retired));
    let whole = |name: &str| format!("cp -a {h}/{name} {d}");
    let over = |from: &str, store: &str| match store {
        "records" => format!("cp -a {from}/records/store.db {d}/records/store.db"),
        "blobs" => format!("cp -a {from}/blobs/*.db {d}/blobs/"),
        _ => format!("cp -a {from}/spool/spool.db {d}/spool/spool.db"),
    };
    let (r, one, two) = (
        shown(&retired),
        format!("{h}/copy-1"),
        format!("{h}/copy-2"),
    );
    let stores = ["records", "blobs", "spool"];
    let mut rows: Vec<(String, Vec<String>)> = vec![
        (
            "the root as it stands (control)".to_owned(),
            vec![stands.clone()],
        ),
        ("copy-1 whole".to_owned(), vec![whole("copy-1")]),
        ("copy-2 whole".to_owned(), vec![whole("copy-2")]),
        (
            "the whole spool directory of copy-1 in the root as it stands".to_owned(),
            vec![
                stands.clone(),
                format!("mv {d}/spool {h}/spool-moved-away"),
                format!("cp -a {one}/spool {d}/spool"),
            ],
        ),
    ];
    for (copy, from) in [("copy-1", &one), ("copy-2", &two)] {
        for store in stores {
            let what = format!("the main file of {store} of {copy} beside the standing logs");
            rows.push((what, vec![stands.clone(), over(from, store)]));
        }
        let what = format!("each store's main file of {copy} beside the standing logs");
        let mut lines = vec![stands.clone()];
        lines.extend(stores.iter().map(|store| over(from, store)));
        rows.push((what, lines));
    }
    let mut newer = vec![whole("copy-2")];
    newer.extend(stores.iter().map(|store| over(&r, store)));
    rows.push((
        "each store's main file as the root stands beside the logs of copy-2".to_owned(),
        newer,
    ));
    let mut newer = vec![whole("copy-1")];
    newer.extend(stores.iter().map(|store| over(&r, store)));
    rows.push((
        "each store's main file as the root stands beside the logs of copy-1".to_owned(),
        newer,
    ));
    for name in ["copy-2", "copy-1"] {
        let what =
            format!("the record store's main file as the root stands beside the logs of {name}");
        rows.push((what, vec![whole(name), over(&r, "records")]));
    }
    let only: Option<Vec<usize>> = std::env::var("TOD_LIVES_ROW")
        .ok()
        .map(|rows| rows.split(',').filter_map(|row| row.parse().ok()).collect());
    for (nth, (what, lines)) in rows.iter().enumerate() {
        if only.as_ref().is_some_and(|only| !only.contains(&nth)) {
            continue;
        }
        laid(&entry, "file");
        fs::rename(data(root), &retired).expect("data is moved away");
        let laying: Vec<bool> = lines.iter().map(|line| shell(line)).collect();
        if std::env::var_os("TOD_LIVES_PATCH_LOWEST").is_some() {
            use std::os::unix::fs::FileExt;

            let main = data(root).join("records/store.db");
            let log = fs::read(format!("{}-wal", main.display())).unwrap_or_default();
            let (order, _, _) = committed(&log, 4_096);
            let lowest = order.iter().map(|(number, _)| *number).min();
            let image = order
                .iter()
                .rev()
                .find(|(number, _)| Some(*number) == lowest);
            let written = image.map(|(number, at)| {
                let file = fs::OpenOptions::new().write(true).open(&main);
                let to = (u64::from(*number) - 1) * 4_096;
                file.and_then(|file| file.write_all_at(&log[*at..*at + 4_096], to))
                    .is_ok()
            });
            let mut pages: Vec<u32> = order.iter().map(|(number, _)| *number).collect();
            pages.sort_unstable();
            pages.dedup();
            println!(
                "{label}: row {nth}: the log names the pages {pages:?}; the laid main file's page \
                 {lowest:?} overwritten with the log's last image of it: {written:?}"
            );
        }
        if std::env::var_os("TOD_LIVES_DROP_INDEX").is_some() {
            let index = data(root).join("records/store.db-shm");
            println!(
                "{label}: row {nth}: the record store's index file removed behind the laying: {:?}",
                fs::remove_file(&index).is_ok()
            );
        }
        let (brief, told) = told_under(&data(root));
        if std::env::var_os("TOD_LIVES_TIME_READS").is_some() {
            let dropped = shell(&format!(
                "sync; find {d} -type f -exec dd if={{}} iflag=nocache count=0 status=none \\;"
            ));
            for state in ["out of the page cache", "read again at once"] {
                let from = Instant::now();
                let pairs = pairs_by(&data(root), timed_plain);
                let all = from.elapsed().as_micros();
                let each: Vec<String> = pairs
                    .iter()
                    .map(|pair| {
                        format!(
                            "{}: the built read {:?} in {} us, then the plain reads in {} us, log {} bytes, \
                             {} frames, {} left-over frames",
                            pair.name,
                            pair.built,
                            pair.built_us,
                            pair.plain_us,
                            pair.log_bytes,
                            pair.frames,
                            pair.tail_frames
                        )
                    })
                    .collect();
                let records = data(root).join("records/store.db");
                let from = Instant::now();
                let ahead = ahead_of_the_log(&records, 4_096);
                let ahead_us = from.elapsed().as_micros();
                let from = Instant::now();
                let again = ahead_of_the_log(&records, 4_096);
                println!(
                    "{label}: row {nth}: the plain reads of each store's pair, the files {state} \
                     (dropped={dropped}): {all} us in all; {each:?}; behind them the read of the rows \
                     ahead of the log: {ahead:?} in {ahead_us} us, and again at once {again:?} in {} us",
                    from.elapsed().as_micros()
                );
            }
        }
        lifted(&entry);
        let word_first = std::env::var_os("TOD_LIVES_STATUS_FIRST").map(|_| {
            let said = binary(root, &["status"]);
            let reads = told_under(&data(root)).0;
            format!("{said}; the reads behind it: {reads}")
        });
        if std::env::var_os("TOD_LIVES_TRACE").is_some() {
            println!(
                "{label}: row {nth}: a traced status on the laid root: {}",
                traced_status(root, held.root())
            );
        }
        let worded: Vec<usize> = std::env::var("TOD_LIVES_WORDS")
            .map(|rows| rows.split(',').filter_map(|row| row.parse().ok()).collect())
            .unwrap_or_default();
        if worded.contains(&nth) {
            let before = stamped_under(&data(root));
            let none = "00000000000000000000000000000001";
            let said = [
                binary(root, &["pause"]),
                binary(root, &["resume"]),
                binary(root, &["cancel", none]),
            ];
            let after = stamped_under(&data(root));
            let moved: Vec<&String> = after.iter().filter(|line| !before.contains(line)).collect();
            println!(
                "{label}: row {nth}: the words pause, resume and cancel on the laid root: {said:?}; \
                 files under data: {}; those whose length, time or log bytes moved: {moved:?}",
                after.len()
            );
        }
        let Up {
            came,
            told: start,
            accepted,
            mut tried,
        } = up_over(root, &side);
        let mut next = Vec::new();
        let arrival = came.then(|| {
            let answered = side.call(&post("/v1/intake", &event(&format!("row-{nth}"))));
            let good = matches!(answered, Ok((202, _)));
            std::thread::sleep(Duration::from_millis(300));
            let rested = comes_inside(Duration::from_secs(40), || at_rest(&side));
            if good {
                next.push(format!("row-{nth}"));
            }
            (good, rested)
        });
        let third = usize::try_from(knob("TOD_LIVES_THIRD", 1)).unwrap_or(0);
        let again = (came && std::env::var_os("TOD_LIVES_REPEAT_THIRD").is_some()).then(|| {
            let keys = &ids[ids.len().saturating_sub(third)..];
            let answered =
                |id: &&String| matches!(side.call(&post("/v1/intake", &event(id))), Ok((202, _)));
            let answered = keys.iter().filter(answered).count();
            std::thread::sleep(Duration::from_millis(300));
            let rested = comes_inside(Duration::from_secs(40), || at_rest(&side));
            (answered, rested)
        });
        let state = tried
            .process
            .as_ref()
            .map(|process| support::process_state(process.id()));
        let ended = if state == Some('Z') {
            let status = tried
                .process
                .take()
                .and_then(|mut process| process.wait().ok());
            format!("by itself: {status:?}")
        } else {
            tried.stop();
            "by SIGTERM".to_owned()
        };
        let named = last_life(root, &ids);
        let new = last_life(root, &next);
        let mut found = Vec::new();
        support::files_under(&data(root), &mut found);
        found.sort();
        let mains = found
            .iter()
            .filter(|path| path.extension().is_some_and(|end| end == "db"));
        let checks: Vec<String> = mains.map(|main| checked(main)).collect();
        println!(
            "{label}: row {nth}: {what}: laid={laying:?}; the reads: {brief}; a status on the laid root \
             ahead of the start: {word_first:?}; the start: came={came} \
             accepted={accepted:?} (the root as it stands: {at_3}); one new arrival answered and \
             rested: {arrival:?}; a repeat of the third life's new keys, answered and rested: {again:?}; the service ended {ended}; the three lives' {} keys behind the stop: {named}; the new key: \
             {new}; quick_check of each main file: {checks:?}; the start said: {start}; the pairs: \
             {told:#?}",
            ids.len()
        );
        let _ = fs::remove_dir_all(held.root().join("spool-moved-away"));
        if data(root).exists() {
            fs::remove_dir_all(data(root)).expect("the laid copy is removed");
        }
        fs::rename(&retired, data(root)).expect("the retired data is laid back");
    }
    case.finish();
    held.finish();
}

fn big_arrival(id: &str, body: usize) -> tod_core::ports::intake::Arrival {
    use tod_core::records::{DeliveryKey, EventKind};

    let text = "b".repeat(body);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    tod_core::ports::intake::Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

fn spill_life(label: &str, root: &Path, side: &Side, count: u64, ids: &mut Vec<String>) {
    let d = data(root);
    let body = usize::try_from(knob("TOD_LIVES_SPILL_BODY", 1_000_000)).unwrap_or(1_000_000);
    let limit = knob("TOD_LIVES_SPILL_LIMIT", 1_572_864);
    let source = support::source();
    let spool = tod_intake_spool::IntakeSpool::open(&d.join("spool"));
    let spool = spool.expect("the stopped root's spool opens");
    let mut appended = Vec::new();
    for nth in 0..count {
        let id = format!("spill-{nth}");
        let answer = spool.append(&source, &big_arrival(&id, body));
        appended.push(answer.as_ref().map(|_| ()).map_err(ToString::to_string));
        if answer.is_ok() {
            ids.push(id);
        }
    }
    drop(spool);
    let ahead = sizes_under(&d);
    side.put(FILE_LIMIT, &format!("{limit} Healthy\n"));
    let said = side.text("err").len();
    let Up {
        came,
        told,
        mut tried,
        ..
    } = up_over(root, side);
    let gone = |tried: &Tried| {
        let process = tried.process.as_ref();
        process.is_none_or(|process| support::process_state(process.id()) == 'Z')
    };
    let ended = comes_inside(Duration::from_secs(60), || gone(&tried));
    let status = tried.process.take().map(|mut process| {
        if !ended {
            let _ = process.kill();
        }
        process.wait().map(|status| status.to_string())
    });
    let _ = fs::remove_file(side.dir.join(FILE_LIMIT));
    let err = side.text("err");
    let notes = side.text("notes");
    let noted: Vec<&str> = notes
        .lines()
        .filter(|line| line.contains("file-limit") || line.contains("left "))
        .collect();
    let pairs = pairs_under(&d);
    let brief: Vec<String> = pairs.iter().map(Pair::brief).collect();
    let lines: Vec<String> = pairs.iter().map(Pair::line).collect();
    println!(
        "{label}: a: the spill life: {count} deliveries of {body} bytes appended by the library: \
         {appended:?}; the files ahead of the start: {ahead:?}; a file size limit of {limit} bytes at the \
         healthy write; the start: came={came}; {told}; the process ended by itself inside 60 s: {ended}, \
         {status:?}; the child's notes: {noted:?}; standard error: {:?}; the health file: {}; the files \
         behind it: {:?}; the reads: {}; {lines:#?}",
        err.get(said..).unwrap_or("").trim_end(),
        health_of(root),
        sizes_under(&d),
        brief.join(" ")
    );
}

fn word_of(binary: &Path, word: &str, dir: &Path, shown: &str) -> String {
    let mut command = Command::new(binary);
    command.arg(word).arg(dir).stdin(Stdio::null());
    for name in NAMES {
        command.env_remove(name);
    }
    let from = Instant::now();
    let output = command.output().expect("the word runs");
    let ms = from.elapsed().as_millis();
    let out = String::from_utf8_lossy(&output.stdout);
    let err = String::from_utf8_lossy(&output.stderr).replace(shown, "<root>");
    let line = |start: &str| {
        let found = out.lines().find(|line| line.starts_with(start));
        found.map_or_else(|| "-".to_owned(), |line| line.chars().take(160).collect())
    };
    format!(
        "{} in {ms} ms; lines on standard output: {}; {:?}; {:?}; standard error: {:?}",
        output.status,
        out.lines().count(),
        line("source="),
        line("spool "),
        err.trim_end()
    )
}

fn unit_up(unit: &Unit, root: &Path, limit: Duration) -> Option<u64> {
    let health = root.join("var/tod/health.json");
    let from = Instant::now();
    while from.elapsed() < limit {
        let main = unit.show().get("MainPID").cloned().unwrap_or_default();
        let text = fs::read_to_string(&health).unwrap_or_default();
        let line: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let ours = main != "0" && line["pid"].as_u64().map(|pid| pid.to_string()) == Some(main);
        if ours && line["status"].as_str() == Some("healthy") {
            return Some(now_ms());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn counted_by(root: &Path, groups: &[&[String]]) -> Option<(usize, Vec<[usize; 4]>)> {
    let read = || {
        let opened = stores::open_on(&data(root), tod::load::host_clock()).ok()?;
        let mut group_of: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, group) in groups.iter().enumerate() {
            group_of.extend(group.iter().map(|id| (id.as_str(), index)));
        }
        let events = support::events(&opened.records);
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        let mut counts = vec![[0_usize; 4]; groups.len()];
        for event in &events {
            let key = event.delivery_id.key().as_str();
            let Some(group) = group_of.get(key) else {
                continue;
            };
            let times = seen.entry(key).or_default();
            *times += 1;
            let count = &mut counts[*group];
            count[0] += usize::from(*times == 1);
            count[1] += usize::from(event.status == EventStatus::Handled);
            let stored = opened.blobs.get(event.compartment, &event.payload_hash);
            count[2] += usize::from(matches!(stored, Ok(Some(_))));
            count[3] += usize::from(*times == 2);
        }
        Some((events.len(), counts))
    };
    std::panic::catch_unwind(read).ok().flatten()
}

fn phases_told(label: &str, looks: &[Look], began: u64, marks: &[(&str, u64)], terms: Terms) {
    let on: Vec<Vec<&'static str>> = (0..looks.len()).map(|at| shows(looks, at, terms)).collect();
    let phase = |at: u64| {
        let found = marks.iter().rposition(|(_, from)| at >= *from);
        found.unwrap_or(0)
    };
    let mut counts = vec![0_usize; marks.len()];
    for look in looks {
        counts[phase(look.at)] += 1;
    }
    let named = marks.iter().zip(&counts);
    let named: Vec<String> = named
        .map(|((name, from), count)| {
            format!(
                "{name} from {:.1} s: {count} looks",
                (*from as f64 - began as f64) / 1_000.0
            )
        })
        .collect();
    println!("{label}: watch: the phases: {named:#?}");
    for rule in RULES {
        let mut by = vec![0_usize; marks.len()];
        for (look, on) in looks.iter().zip(&on) {
            by[phase(look.at)] += usize::from(on.contains(&rule));
        }
        if by.iter().any(|count| *count > 0) {
            println!("{label}: watch: rule={rule} looks_on_by_phase={by:?}");
        }
    }
    let mut last: Option<&Vec<&'static str>> = None;
    for (look, on) in looks.iter().zip(&on) {
        if last.is_none_or(|last| last != on) {
            println!(
                "{label}: watch: t={:.1} s phase={} on={on:?} {}",
                (look.at as f64 - began as f64) / 1_000.0,
                marks[phase(look.at)].0,
                look.line(began)
            );
        }
        last = Some(on);
    }
}

struct Served {
    exec: Vec<String>,
    settings: Vec<String>,
    hint: String,
}

impl Served {
    fn new(side: &Side, stop_s: u64) -> Self {
        let wrap = side.dir.join("serve-wrap.sh");
        let text = "#!/bin/sh\nset -eu\nclient=$1\nshift\nmount --bind \"$client\" /usr/bin/aws\n\
                    exec \"$@\"\n";
        fs::write(&wrap, text).expect("the wrapper is written");
        fs::set_permissions(&wrap, fs::Permissions::from_mode(0o700)).expect("the wrapper runs");
        let port = side.port.to_string();
        let line = support::LINE.map(|word| if word == "0" { port.as_str() } else { word });
        let shown = |path: &Path| path.display().to_string();
        let mut exec: Vec<String> = ["/usr/bin/unshare", "--user", "--map-root-user", "--mount"]
            .iter()
            .map(|word| (*word).to_owned())
            .collect();
        exec.extend(["/bin/sh".to_owned(), shown(&wrap), shown(&side.client)]);
        exec.extend([env!("CARGO_BIN_EXE_tod").to_owned(), "serve".to_owned()]);
        exec.extend(line.iter().map(|word| (*word).to_owned()));
        let settings = [
            "Restart=always".to_owned(),
            "RestartSec=5s".to_owned(),
            "StartLimitIntervalSec=0".to_owned(),
            "UMask=0077".to_owned(),
            "MemoryMax=128M".to_owned(),
            "MemorySwapMax=0".to_owned(),
            format!("TimeoutStopSec={stop_s}s"),
            "KillMode=mixed".to_owned(),
            "LimitCORE=0".to_owned(),
        ];
        let mut settings = settings.to_vec();
        if std::env::var_os("TOD_SERVE_NO_LIMITCORE").is_some() {
            settings.retain(|setting| setting != "LimitCORE=0");
        }
        if let Some(mark) = std::env::var_os("TOD_SCRATCH_HOLD") {
            let mark = PathBuf::from(mark);
            settings.push(format!("Environment=TOD_SCRATCH_HOLD={}", mark.display()));
        }
        Self {
            exec,
            settings,
            hint: "serve".to_owned(),
        }
    }

    fn file(&self, root: &Path, side: &Side) -> Unit {
        let name = format!("tod-walk-{}-{}.service", std::process::id(), self.hint);
        let file = side.dir.join(&name);
        if !file.exists() {
            let mut text = format!(
                "[Unit]\nDescription=Tod, the built binary's serve\nStartLimitIntervalSec=0\n\n\
                 [Service]\nType=exec\nWorkingDirectory={}\n",
                root.display()
            );
            for (stream, to) in [("StandardOutput", "out"), ("StandardError", "err")] {
                let path = side.dir.join(to);
                text.push_str(&format!("{stream}=append:{}\n", path.display()));
            }
            for setting in &self.settings {
                if setting.starts_with("StartLimit") {
                    continue;
                }
                text.push_str(&format!("{setting}\n"));
            }
            for (key, value) in [
                ("TOD_TLS_KEY", KEY),
                ("TOD_TLS_CERT", CHAIN),
                ("TOD_FRONT_CERT", ANCHOR),
            ] {
                text.push_str(&format!("Environment={key}={value}\n"));
            }
            text.push_str(&format!("ExecStart={}\n", self.exec.join(" ")));
            fs::write(&file, text).expect("the unit file is written");
            let linked = ctl(&["link", "--runtime", &file.display().to_string()]);
            assert!(linked.0, "the unit file {name} is linked: {}", linked.1);
        }
        let started = ctl(&["start", "--no-block", &name]);
        assert!(started.0, "the unit {name} is started: {}", started.1);
        Unit { name, plan: None }
    }

    fn unit(&self, hint: &str, root: &Path, side: &Side) -> Unit {
        if std::env::var("TOD_SERVE_UNIT").is_ok_and(|kind| kind == "file") {
            return self.file(root, side);
        }
        let name = format!(
            "tod-walk-{}-{hint}-{}.service",
            std::process::id(),
            now_ms()
        );
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--quiet", "--no-block", "-p", "Type=exec"]);
        command.arg(format!("--unit={name}"));
        command.arg(format!("--working-directory={}", root.display()));
        for (stream, to) in [("StandardOutput", "out"), ("StandardError", "err")] {
            let path = side.dir.join(to);
            command.args(["-p", &format!("{stream}=append:{}", path.display())]);
        }
        for setting in &self.settings {
            command.args(["-p", setting]);
        }
        for (key, value) in [
            ("TOD_TLS_KEY", KEY),
            ("TOD_TLS_CERT", CHAIN),
            ("TOD_FRONT_CERT", ANCHOR),
        ] {
            command.arg(format!("--setenv={key}={value}"));
        }
        command.args(&self.exec);
        made(command, &name);
        Unit { name, plan: None }
    }
}

fn up_within(unit: &Unit, root: &Path, limit: Duration) -> Option<u64> {
    let from = now_ms();
    unit_up(unit, root, limit).map(|at| at - from)
}

fn tails(side: &Side, root: &Path, from: (usize, usize)) -> String {
    let shown = root.display().to_string();
    let read = |name: &str, from: usize| {
        let text = side.text(name);
        let rest = text.get(from..).unwrap_or("").replace(&shown, "<root>");
        rest.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    format!(
        "out={:?} err={:?}",
        read("out", from.0),
        read("err", from.1)
    )
}

#[test]
fn marked() {
    let Some(dir) = std::env::var_os("TOD_MARKED_DIR").map(PathBuf::from) else {
        return;
    };
    if std::env::var_os("TOD_MARKED_FORBID").is_some() {
        forbid_core_dumps().expect("the process forbids its core dumps");
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a listener");
    let port = listener
        .local_addr()
        .expect("the listener's address")
        .port();
    let me = std::process::id();
    let held = File::create(dir.join(format!("held-{me}"))).expect("a held file");
    held.try_lock().expect("the child locks its file");
    fs::write(dir.join(format!("port-{me}")), port.to_string()).expect("the port is told");
    std::thread::sleep(Duration::from_secs(knob("TOD_MARKED_S", 30)));
    drop((listener, held));
}

#[test]
fn a_process_that_forbids_its_core_dumps_is_read_by_its_own_user() {
    let label = "marked";
    if std::env::var_os("TOD_MARKED_WALK").is_none() {
        return;
    }
    let case = Case::new("marked-dir");
    let dir = case.root().to_path_buf();
    for (form, limit, forbid) in [
        ("as inherited", None, false),
        ("a core limit of 0 alone", Some("0:0"), false),
        ("a core limit of 1 alone", Some("1:1"), false),
        ("the draft's forbid", None, true),
        (
            "the draft's forbid under a hard limit of 0",
            Some("0:0"),
            true,
        ),
    ] {
        let marks = forbid;
        let forbid = form;
        let exe = std::env::current_exe().expect("the test binary's path");
        let mut command = match limit {
            Some(limit) => {
                let mut command = Command::new("prlimit");
                command.arg(format!("--core={limit}")).arg(exe);
                command
            }
            None => Command::new(exe),
        };
        command
            .args(["marked", "--exact", "--nocapture", "--test-threads=1"])
            .env("TOD_MARKED_DIR", &dir)
            .env_remove("TOD_MARKED_WALK")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if marks {
            command.env("TOD_MARKED_FORBID", "1");
        }
        let mut child = command.spawn().expect("the marked child runs");
        let pid = child.id();
        let told = dir.join(format!("port-{pid}"));
        let came = comes_inside(Duration::from_secs(20), || told.exists());
        std::thread::sleep(Duration::from_millis(200));
        let port = fs::read_to_string(&told).unwrap_or_default();
        println!("{label}: forbid={forbid} pid={pid} the child told its port: {came} {port}");
        let shown = dir.display().to_string();
        let reads = [
            format!("grep -i 'core file size' /proc/{pid}/limits"),
            format!(
                "grep -E '^(Name|State|Uid|Threads|VmRSS):' /proc/{pid}/status | tr '\\n\\t' '  '"
            ),
            format!(
                "stat -c '%n %U %a' /proc/{pid} /proc/{pid}/fd /proc/{pid}/limits /proc/{pid}/status /proc/{pid}/environ | tr '\\n' ';'"
            ),
            format!("ls /proc/{pid}/fd | wc -l"),
            format!("readlink /proc/{pid}/exe | wc -c"),
            format!("readlink /proc/{pid}/cwd | wc -c"),
            format!("head -c 12 /proc/{pid}/environ | wc -c"),
            format!("cat /proc/{pid}/io | head -1"),
            format!("ss -ltnp | grep ':{port} '"),
            format!("ss -ltn | grep ':{port} '"),
            format!("lsof -p {pid} | wc -l"),
            format!("lsof +D {shown} | grep -c held-{pid}"),
            format!("lsof {shown}/held-{pid} | wc -l"),
            format!("grep ' {pid} ' /proc/locks | head -3 | tr '\\n' ';'"),
            format!(
                "strace -qq -p {pid} -e trace=none -o /dev/null & tracer=$!; sleep 1; kill $tracer; wait $tracer; echo tracer=$?"
            ),
            format!("cat /proc/{pid}/cgroup | tail -c 40"),
            format!("ps -o pid=,user=,comm= -p {pid}"),
        ];
        for line in &reads {
            let (code, _, out) = timed_line(&format!("{{ {line}; }} 2>&1"));
            let out = out.replace(&shown, "<dir>");
            let line = line.replace(&shown, "<dir>");
            println!("{label}: forbid={forbid} `{line}`: {code:?} {out:?}");
        }
        let sent = support::signal(pid, 6);
        let status = child.wait().expect("the marked child is reaped");
        let (signal, dumped) = {
            use std::os::unix::process::ExitStatusExt;
            (status.signal(), status.core_dumped())
        };
        std::thread::sleep(Duration::from_millis(2_500));
        let list = format!("coredumpctl --no-pager --no-legend list {pid} 2>&1 | tail -1");
        println!(
            "{label}: forbid={forbid} SIGABRT sent={sent}: ended by signal {signal:?}, core_dumped={dumped}; \
             coredumpctl={:?}",
            timed_line(&list).2
        );
    }
    case.finish();
}

#[test]
fn the_built_binarys_serve_runs_under_the_unit_of_the_conditions_and_stops_at_a_signal() {
    let label = "serve";
    if std::env::var_os("TOD_SERVE_WALK").is_none() || !manager() {
        return;
    }
    let tod = env!("CARGO_BIN_EXE_tod");
    for words in [
        vec!["serve"],
        vec!["serve", "--mode", "shadow"],
        vec!["Serve"],
    ] {
        let output = Command::new(tod).args(&words).stdin(Stdio::null()).output();
        let output = output.expect("the built binary runs");
        println!(
            "{label}: `tod {}`: {:?} out={:?} err={:?}",
            words.join(" "),
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let each_ms = knob("TOD_SERVE_EACH_MS", 100).max(1);
    let stop_s = knob("TOD_SERVE_STOP_S", 60);
    let (case, held) = (Case::new("serve-root"), Case::new("serve-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let served = Served::new(&side, stop_s);
    if let Some(kept) = std::env::var_os("TOD_SERVE_ROOT").map(PathBuf::from) {
        let by_reference = format!(
            "cp -a --reflink=always {}/var {}/",
            kept.display(),
            root.display()
        );
        assert!(
            shell(&by_reference),
            "{label}: the kept root is copied by reference"
        );
        let d = data(root).display().to_string();
        let read = timed_line(&format!("find {d} -type f -exec cat {{}} + > /dev/null"));
        let opened = Instant::now();
        let said = binary(root, &["status"]);
        println!(
            "{label}: the kept root copied by reference; each file read once: {read:?}; this build's \
             status on the stopped root in {} ms: {said}; the files: {:?}",
            opened.elapsed().as_millis(),
            sizes_under(&data(root))
        );
    }
    println!(
        "{label}: each_ms={each_ms} the unit: {:?}; the line: {:?}",
        served.settings,
        &served.exec[7..]
    );
    let limit = Duration::from_secs(60);
    let terms = Terms {
        silent_ms: knob("TOD_WATCH_SILENT_S", 10) * 1_000,
        held_ms: 2_000,
        over: (10_000 / each_ms).max(1),
    };
    let began = now_ms();
    let unit = served.unit("serve", root, &side);
    let up = up_within(&unit, root, limit);
    let mut steps: Vec<String> = Vec::new();
    let mut say = |text: String| {
        let at = (now_ms() as f64 - began as f64) / 1_000.0;
        steps.push(format!("t={at:.1} s: {text}"));
    };
    say(format!(
        "the first start from an empty root: healthy {up:?} ms behind the unit's start; the unit \
         {}; the health file {}; {}; the document: {}",
        state_of(&unit.show()),
        health_of(root),
        tails(&side, root, (0, 0)),
        document_line(&side)
    ));
    assert!(up.is_some(), "{label}: the binary's first start comes up");
    let current = Mutex::new(unit.name.clone());
    let sent: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());
    let flags = [(); 2].map(|()| AtomicBool::new(false));
    let [halt, done] = &flags;
    let mut marks: Vec<(&str, u64)> = vec![("the first start", began)];
    let (fed, looks, unit) = std::thread::scope(|scope| {
        let _halts = flags.each_ref().map(Halts);
        let sender = scope.spawn(|| sender_by_the_clock(&side, each_ms, &sent, halt));
        let watcher = scope.spawn(|| watch_by_the_second(root, &side, &current, done));
        wait_until(began + 16_000);
        say(format!(
            "the check 16 s behind the unit's start: the health file {}; the unit {}",
            health_of(root),
            state_of(&unit.show())
        ));
        let pid = unit.show().get("MainPID").cloned().unwrap_or_default();
        let names = "StartLimitIntervalUSec,StartLimitBurst,LimitCORE,TimeoutStopUSec,KillMode,Restart,RestartUSec,UMask,MemoryMax,Type";
        let (_, set) = ctl(&["show", &unit.name, "-p", names]);
        say(format!(
            "the unit as the manager holds it: {:?}",
            set.lines().collect::<Vec<_>>()
        ));
        let port = side.port;
        let reads = [
            format!("grep -i 'core file size' /proc/{pid}/limits"),
            format!(
                "grep -E '^(Name|State|Uid|Threads|VmRSS):' /proc/{pid}/status | tr '\\n\\t' '  '"
            ),
            format!(
                "stat -c '%n %U %a' /proc/{pid} /proc/{pid}/fd /proc/{pid}/limits /proc/{pid}/status /proc/{pid}/environ | tr '\\n' ';'"
            ),
            format!("ls /proc/{pid}/fd | wc -l"),
            format!("readlink /proc/{pid}/exe"),
            format!("readlink /proc/{pid}/cwd"),
            format!("head -c 40 /proc/{pid}/environ | tr '\\0' ' '"),
            format!("ss -ltnp | grep ':{port} '"),
            format!("ss -ltn | grep ':{port} '"),
            format!("lsof -p {pid} | wc -l"),
            format!("lsof +D {}/var/tod | wc -l", root.display()),
            format!("grep -c . /proc/{pid}/task/{pid}/comm"),
            format!("cat /proc/{pid}/cgroup | tail -c 60"),
            format!("grep ' {pid} ' /proc/locks | head -4 | tr '\\n' ';'"),
        ];
        for line in &reads {
            let (code, _, out) = timed_line(&format!("{{ {line}; }} 2>&1"));
            let shown = out.replace(&root.display().to_string(), "<root>");
            let line = line.replace(&root.display().to_string(), "<root>");
            say(format!(
                "as the service's user: `{line}`: {code:?} {shown:?}"
            ));
        }
        say(format!(
            "this build's `tod status <data>` beside the running service: {}",
            binary(root, &["status"])
        ));
        let hold = std::env::var_os("TOD_SCRATCH_HOLD").map(PathBuf::from);
        let mut stop_at = began + 90_000;
        if let Some(mark) = &hold {
            wait_until(began + 20_000);
            let laid = fs::write(mark, "").is_ok();
            let hold_at = now_ms();
            marks.push(("a run is held", hold_at));
            let answered = side.call(&post("/v1/intake", &event("serve-held")));
            let taken = comes_inside(Duration::from_secs(60), || !mark.exists());
            say(format!(
                "the mark that hangs the next run laid: {laid}; one arrival behind it: \
                 {answered:?}; the mark taken {taken}, {} ms behind its laying; the document: {}",
                now_ms() - hold_at,
                document_line(&side)
            ));
            stop_at = hold_at + knob("TOD_SERVE_HOLD_S", 12) * 1_000;
            wait_until(stop_at - 1_000);
            say(format!(
                "inside the hold: the document: {}; the unit {}; the health file {}",
                document_line(&side),
                state_of(&unit.show()),
                health_of(root)
            ));
        }
        if hold.is_none() {
            wait_until(began + 30_000);
            let sizes = (side.text("out").len(), side.text("err").len());
            let (from, pid) = (now_ms(), unit.show().get("MainPID").cloned());
            marks.push(("a restart by the manager", from));
            let (restarted, _) = ctl(&["restart", &unit.name]);
            let took = now_ms() - from;
            let up = up_within(&unit, root, limit);
            say(format!(
                "a restart by the manager: {restarted}, the word returned in {took} ms; main process \
             {pid:?} then {:?}; healthy {up:?} ms behind the word's return; the unit {}; {}",
                unit.show().get("MainPID"),
                state_of(&unit.show()),
                tails(&side, root, sizes)
            ));
            wait_until(began + 60_000);
            let sizes = (side.text("out").len(), side.text("err").len());
            let pid = unit.show().get("MainPID").cloned().unwrap_or_default();
            let from = now_ms();
            marks.push(("a stop signal by hand", from));
            let number: u32 = pid.parse().unwrap_or(0);
            let sent_term = number != 0 && support::signal(number, support::SIGTERM);
            let gone = comes_inside(Duration::from_secs(70), || {
                !Path::new(&format!("/proc/{pid}")).exists()
            });
            let left = now_ms() - from;
            let file = health_of(root);
            let state = state_of(&unit.show());
            let up = up_within(&unit, root, limit);
            say(format!(
                "SIGTERM by hand to the main process {pid}: sent {sent_term}; the process gone {gone}, \
             {left} ms on; the health file then {file}; the unit then {state}; healthy again {up:?} \
             ms behind that read under main process {:?}; the unit {}; {}",
                unit.show().get("MainPID"),
                state_of(&unit.show()),
                tails(&side, root, sizes)
            ));
        }
        wait_until(stop_at);
        let sizes = (side.text("out").len(), side.text("err").len());
        let from = now_ms();
        marks.push(("a stop by the manager", from));
        let took = unit.stop();
        let shown = unit.show();
        say(format!(
            "a stop by the manager under the feed: the word returned in {took} ms; the unit {}; \
             the health file {}; the files: {:?}; {}",
            state_of(&shown),
            health_of(root),
            sizes_under(&data(root)),
            tails(&side, root, sizes)
        ));
        say(format!(
            "this build's `tod status <data>` on the stopped root: {}",
            binary(root, &["status"])
        ));
        say(format!(
            "the files behind that status: {:?}",
            sizes_under(&data(root))
        ));
        wait_until(from + 10_000);
        let journal: Vec<String> = unit
            .journal()
            .iter()
            .map(|(at, said)| format!("{:.1} {said}", (*at as f64 - began as f64) / 1_000.0))
            .map(|line| line.chars().take(150).collect())
            .collect();
        say(format!("the unit's journal: {journal:#?}"));
        drop(unit);
        let again = now_ms();
        marks.push(("a start behind the stop", again));
        let unit = served.unit("again", root, &side);
        *current.lock().expect("the unit's name") = unit.name.clone();
        let up = up_within(&unit, root, limit);
        say(format!(
            "a start behind the stop: healthy {up:?} ms behind the unit's start; the unit {}; \
             the document: {}",
            state_of(&unit.show()),
            document_line(&side)
        ));
        if hold.is_some() {
            let level = || {
                health_through(&side).is_ok_and(|read| read.pending == Some(0) && read.leases == 0)
            };
            let came = comes_inside(Duration::from_secs(120), level);
            say(format!(
                "behind the start the document read no pending event and no held lease: {came}, \
                 {} ms behind the unit's start; the document: {}",
                now_ms() - again,
                document_line(&side)
            ));
        }
        wait_until(again + 20_000);
        halt.store(true, Ordering::SeqCst);
        let fed = sender.join().expect("the sender ends");
        let rested = comes_inside(Duration::from_secs(60), || at_rest(&side));
        say(format!(
            "the feed ended; at rest {rested}; the document: {}",
            document_line(&side)
        ));
        let from = now_ms();
        marks.push(("the last stop", from));
        let took = unit.stop();
        say(format!(
            "the last stop by the manager at rest: the word returned in {took} ms; the unit {}; the \
             health file {}; the files: {:?}",
            state_of(&unit.show()),
            health_of(root),
            sizes_under(&data(root))
        ));
        std::thread::sleep(Duration::from_secs(3));
        done.store(true, Ordering::SeqCst);
        (fed, watcher.join().expect("the watch ends"), unit)
    });
    println!("{label}: the steps: {steps:#?}");
    let mut causes: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new();
    for (at, cause) in &fed.refused {
        let seen = causes.entry(cause.as_str()).or_insert((0, *at, *at));
        *seen = (seen.0 + 1, seen.1.min(*at), seen.2.max(*at));
    }
    let causes: Vec<String> = causes
        .iter()
        .map(|(cause, (count, from, to))| {
            format!(
                "{cause}: {count} from {:.1} s to {:.1} s",
                (*from as f64 - began as f64) / 1_000.0,
                (*to as f64 - began as f64) / 1_000.0
            )
        })
        .collect();
    let waits = fed.taken.iter().zip(&fed.at);
    let worst = waits.map(|(taken, due)| taken.saturating_sub(*due)).max();
    println!(
        "{label}: the sender: answered_202={} gave_up={} refused_tries={} by cause {causes:?}; the \
         longest wait from a key's due time to its 202: {worst:?} ms",
        fed.ids.len(),
        fed.gave_up,
        fed.refused.len()
    );
    phases_told(label, &looks, began, &marks, terms);
    drop(unit);
    let mut ids = fed.ids.clone();
    if std::env::var_os("TOD_SCRATCH_HOLD").is_some() {
        ids.push("serve-held".to_owned());
    }
    let rows = rows(root, &ids);
    println!("{label}: rows {}", rows.line());
    if std::env::var("TOD_SERVE_UNIT").is_ok_and(|kind| kind == "file") {
        let name = format!("tod-walk-{}-serve.service", std::process::id());
        let file = fs::read_to_string(side.dir.join(&name)).unwrap_or_default();
        let unlinked = ctl(&["disable", "--runtime", &name]).0;
        let reloaded = ctl(&["daemon-reload"]).0;
        println!(
            "{label}: the unit file, {} lines: {:?}; unlinked={unlinked} reloaded={reloaded}",
            file.lines().count(),
            file.lines().collect::<Vec<_>>()
        );
    }
    assert!(
        (rows.whole(ids.len())
            || (std::env::var_os("TOD_SERVE_ROOT").is_some()
                && rows.faults.iter().all(|count| *count == 0)
                && rows.events >= ids.len()))
            && !fed.gave_up,
        "{label}: the rows: {}",
        rows.line()
    );
}

fn core_line(pid: &str) -> String {
    let (_, _, line) = timed_line(&format!("grep -i 'core file size' /proc/{pid}/limits 2>&1"));
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn end_told(unit: &Unit, pid: &str, dir: &Path) -> String {
    let gone = comes_inside(Duration::from_secs(15), || {
        !Path::new(&format!("/proc/{pid}")).exists()
    });
    std::thread::sleep(Duration::from_millis(2_500));
    let ends = [
        "Main process exited",
        "Failed with result",
        "timed out",
        "Killing",
    ];
    let journal: Vec<String> = unit
        .journal()
        .iter()
        .filter(|(_, said)| ends.iter().any(|end| said.contains(end)))
        .map(|(_, said)| said.chars().take(140).collect())
        .collect();
    let list = format!("coredumpctl --no-pager --no-legend list {pid} 2>&1 | tail -1");
    let (_, _, dumps) = timed_line(&list);
    let (_, _, files) = timed_line(&format!("ls -A {} | tr '\\n' ' '", dir.display()));
    format!(
        "gone={gone} journal={journal:?} coredumpctl={dumps:?} the working directory: {files:?}"
    )
}

fn process_reads(pid: &str, port: u16, root: &Path) -> Vec<String> {
    let shown = root.display().to_string();
    let reads = [
        format!("grep -E '^(Name|State|Uid|Threads|VmRSS):' /proc/{pid}/status | tr '\\n\\t' '  '"),
        format!(
            "stat -c '%n %U %a' /proc/{pid} /proc/{pid}/fd /proc/{pid}/limits /proc/{pid}/status /proc/{pid}/environ | tr '\\n' ';'"
        ),
        format!("ls /proc/{pid}/fd | wc -l"),
        format!("readlink /proc/{pid}/exe"),
        format!("readlink /proc/{pid}/cwd"),
        format!("head -c 40 /proc/{pid}/environ | tr '\\0' ' '"),
        format!("cat /proc/{pid}/cmdline | tr '\\0' ' ' | cut -c1-60"),
        format!("cat /proc/{pid}/io | head -1"),
        format!("cut -d' ' -f1-3 /proc/{pid}/stat"),
        format!("ss -ltnp | grep ':{port} '"),
        format!("ss -ltn | grep ':{port} '"),
        format!("lsof -p {pid} | wc -l"),
        format!("lsof +D {shown}/var/tod | wc -l"),
        format!("grep ' {pid} ' /proc/locks | head -4 | tr '\\n' ';'"),
        format!("ps -o pid=,user=,stat=,comm= -p {pid}"),
        format!(
            "for p in $(cat /sys/fs/cgroup$(cut -d: -f3 /proc/{pid}/cgroup)/cgroup.procs); do \
             ps -o pid=,ppid=,stat=,comm= -p $p; tr '\\0' ' ' < /proc/$p/cmdline | cut -c1-90; echo; \
             grep -i 'core file size' /proc/$p/limits; stat -c '%U' /proc/$p/fd; done | tr '\\n' ';'"
        ),
        format!(
            "strace -qq -p {pid} -e trace=none -o /dev/null & tracer=$!; sleep 1; kill $tracer; wait $tracer; echo tracer=$?"
        ),
    ];
    let read = |line: &String| {
        let (code, _, out) = timed_line(&format!("{{ {line}; }} 2>&1"));
        let (line, out) = (
            line.replace(&shown, "<root>"),
            out.replace(&shown, "<root>"),
        );
        format!("`{line}`: {code:?} {out:?}")
    };
    reads.iter().map(read).collect()
}

fn posted_ids(side: &Side, stem: &str, count: usize, ids: &mut Vec<String>) -> usize {
    let mut taken = 0;
    for nth in 0..count {
        let id = format!("{stem}{nth}");
        let answered = side.call(&post("/v1/intake", &event(&id)));
        if answered.is_ok_and(|(status, _)| status == 202) {
            ids.push(id);
            taken += 1;
        }
    }
    taken
}

fn unlinked(name: &str) -> bool {
    let unlinked = ctl(&["disable", "--runtime", name]).0;
    let _ = ctl(&["daemon-reload"]);
    unlinked
}

#[test]
fn the_services_core_limit_under_each_unit_form_and_a_stop_past_the_stop_timeout() {
    let label = "core";
    if std::env::var_os("TOD_CORE_WALK").is_none() || !manager() {
        return;
    }
    let named = std::env::var("TOD_CORE_ROWS");
    let named = named.unwrap_or_else(|_| "plain,forms,suspended,stand".to_owned());
    let wanted = |name: &str| named.split(',').any(|row| row == name);
    let host = "cat /proc/sys/kernel/core_pattern /proc/sys/kernel/core_uses_pid \
                /proc/sys/fs/suid_dumpable | tr '\\n' ';'";
    let defaults = [
        "show",
        "-p",
        "DefaultLimitCORE",
        "-p",
        "DefaultLimitCORESoft",
        "-p",
        "Version",
    ];
    println!(
        "{label}: the host: {:?}; the manager: {:?}",
        timed_line(host).2,
        ctl(&defaults).1.lines().collect::<Vec<_>>()
    );
    if wanted("plain") {
        let case = Case::new("core-plain");
        for limit in ["infinity", "0", "1"] {
            let name = format!("tod-walk-{}-plain-{limit}.service", std::process::id());
            let mut command = Command::new("systemd-run");
            command.args(["--user", "--quiet", "--no-block", "-p", "Type=exec"]);
            command.arg(format!("--unit={name}"));
            command.arg(format!("--working-directory={}", case.root().display()));
            command.args(["-p", &format!("LimitCORE={limit}"), "/usr/bin/sleep", "300"]);
            made(command, &name);
            let unit = Unit { name, plan: None };
            let pid_of = || unit.show().get("MainPID").cloned().unwrap_or_default();
            let came = comes_inside(Duration::from_secs(10), || {
                let pid = pid_of();
                !pid.is_empty() && pid != "0"
            });
            std::thread::sleep(Duration::from_millis(300));
            let pid = pid_of();
            let limits = core_line(&pid);
            let number: u32 = pid.parse().unwrap_or(0);
            let sent = number != 0 && support::signal(number, 6);
            println!(
                "{label}: plain LimitCORE={limit}: started={came} pid={pid} limits={limits:?} SIGABRT \
                 sent={sent}; {}; the unit {}",
                end_told(&unit, &pid, case.root()),
                state_of(&unit.show())
            );
        }
    }
    let one_form = std::env::var_os("TOD_CORE_FORM").is_some();
    let forms: &[&str] = match (wanted("forms"), one_form) {
        (true, true) => &["1"],
        (true, false) => &["1", "none", "0", "infinity"],
        _ => &[],
    };
    for form in forms {
        let (case, held) = (Case::new("core-root"), Case::new("core-side"));
        let root = case.root();
        let mut side = Side::new(held.root(), root);
        side.port = free_port();
        let side = side;
        let mut served = Served::new(&side, 60);
        served
            .settings
            .retain(|setting| !setting.starts_with("LimitCORE"));
        if *form != "none" {
            served.settings.push(format!("LimitCORE={form}"));
        }
        served.hint = format!("core-{form}");
        let unit = served.file(root, &side);
        let up = up_within(&unit, root, Duration::from_secs(60));
        let pid = unit.show().get("MainPID").cloned().unwrap_or_default();
        let (_, set) = ctl(&[
            "show",
            &unit.name,
            "-p",
            "LimitCORE,LimitCORESoft,TimeoutStopUSec,KillMode",
        ]);
        println!(
            "{label}: form LimitCORE={form}: healthy {up:?} ms behind the start; pid={pid}; the manager \
             holds {:?}; the limits file: {:?}",
            set.lines().collect::<Vec<_>>(),
            core_line(&pid)
        );
        for read in process_reads(&pid, side.port, root) {
            println!("{label}: form LimitCORE={form}: as the service's user: {read}");
        }
        println!(
            "{label}: form LimitCORE={form}: `tod status <data>` beside the service: {}",
            binary(root, &["status"])
        );
        let mut ids = Vec::new();
        posted_ids(&side, &format!("core-{form}-a"), 5, &mut ids);
        let number: u32 = pid.parse().unwrap_or(0);
        let from = now_ms();
        let sent = number != 0 && support::signal(number, 6);
        let told = end_told(&unit, &pid, root);
        let up = up_within(&unit, root, Duration::from_secs(60)).map(|_| now_ms() - from);
        println!(
            "{label}: form LimitCORE={form}: SIGABRT to the main process sent={sent}; {told}; healthy \
             again {up:?} ms behind the signal under pid {:?}; the limits file: {:?}; the unit {}",
            unit.show().get("MainPID"),
            core_line(&unit.show().get("MainPID").cloned().unwrap_or_default()),
            state_of(&unit.show())
        );
        posted_ids(&side, &format!("core-{form}-b"), 3, &mut ids);
        let rested = comes_inside(Duration::from_secs(60), || at_rest(&side));
        let took = unit.stop();
        let state = state_of(&unit.show());
        let name = unit.name.clone();
        drop(unit);
        let rows = rows(root, &ids);
        println!(
            "{label}: form LimitCORE={form}: at rest {rested}; the stop by the manager {took} ms; the \
             unit {state}; answered_202={} rows {}; unlinked={}",
            ids.len(),
            rows.line(),
            unlinked(&name)
        );
        assert!(
            rows.whole(ids.len()),
            "{label}: form {form}: the rows: {}",
            rows.line()
        );
    }
    if wanted("suspended") {
        let (case, held) = (Case::new("core-root"), Case::new("core-side"));
        let root = case.root();
        let mut side = Side::new(held.root(), root);
        side.port = free_port();
        let side = side;
        let mut served = Served::new(&side, 60);
        served
            .settings
            .retain(|setting| !setting.starts_with("LimitCORE"));
        served.settings.push("LimitCORE=1".to_owned());
        served.hint = "core-suspended".to_owned();
        let unit = served.file(root, &side);
        let up = up_within(&unit, root, Duration::from_secs(60));
        let pid = unit.show().get("MainPID").cloned().unwrap_or_default();
        let mut ids = Vec::new();
        posted_ids(&side, "core-suspended-", 3, &mut ids);
        std::thread::sleep(Duration::from_secs(2));
        let rested = comes_inside(Duration::from_secs(60), || at_rest(&side));
        let number: u32 = pid.parse().unwrap_or(0);
        let suspended = number != 0 && support::signal(number, 19);
        std::thread::sleep(Duration::from_secs(2));
        let (_, _, stat) = timed_line(&format!("ps -o stat= -p {pid}"));
        let before = format!(
            "{}; the health file {}",
            state_of(&unit.show()),
            health_of(root)
        );
        let took = unit.stop();
        println!(
            "{label}: suspended: healthy {up:?} ms behind the start; at rest {rested}; SIGSTOP \
             sent={suspended}; the process state {stat:?}; the unit {before}; the stop by the manager \
             returned in {took} ms; {}; the unit {}; the health file {}",
            end_told(&unit, &pid, root),
            state_of(&unit.show()),
            health_of(root)
        );
        let name = unit.name.clone();
        drop(unit);
        let rows = rows(root, &ids);
        println!(
            "{label}: suspended: answered_202={} rows {}; unlinked={}",
            ids.len(),
            rows.line(),
            unlinked(&name)
        );
        assert!(
            rows.whole(ids.len()),
            "{label}: suspended: the rows: {}",
            rows.line()
        );
    }
    let hows: &[&str] = if wanted("step") {
        &["unit", "hand"]
    } else {
        &[]
    };
    for how in hows {
        let kept = std::env::var_os("TOD_CORE_KEPT").map(PathBuf::from);
        let kept = kept.expect("the kept root of an earlier layout is named");
        let (case, held) = (Case::new("core-root"), Case::new("core-side"));
        let root = case.root();
        let mut side = Side::new(held.root(), root);
        side.port = free_port();
        let side = side;
        let by_reference = format!(
            "cp -a --reflink=always {}/var {}/",
            kept.display(),
            root.display()
        );
        assert!(
            shell(&by_reference),
            "{label}: the kept root is copied by reference"
        );
        let store = data(root).join("records/store.db");
        let layout = || timed_line(&format!("od -An -tu1 -j60 -N4 {}", store.display())).2;
        let cached = || {
            let line = format!("fincore --noheadings -o RES,SIZE {} 2>&1", store.display());
            timed_line(&line).2
        };
        let mut served = Served::new(&side, 60);
        served
            .settings
            .retain(|setting| !setting.starts_with("LimitCORE"));
        served.settings.push("LimitCORE=1".to_owned());
        served.hint = format!("core-step-{how}");
        println!(
            "{label}: step {how}: the copy's layout number ahead: {:?}; its store in the page cache: {:?}",
            layout(),
            cached()
        );
        let from = now_ms();
        let (mut seen, mut last) = (Vec::new(), String::new());
        if *how == "unit" {
            let unit = served.file(root, &side);
            wait_until(from + 2_000);
            let pid = unit.show().get("MainPID").cloned().unwrap_or_default();
            let ahead = format!(
                "{}; the health file {}",
                state_of(&unit.show()),
                health_of(root)
            );
            let asked_at = now_ms();
            let (asked, _) = ctl(&["stop", "--no-block", &unit.name]);
            let mut gone_at = None;
            for second in 0..90_u64 {
                wait_until(asked_at + second * 1_000);
                let alive = Path::new(&format!("/proc/{pid}")).exists();
                let line = format!(
                    "the unit {}; alive={alive}; the health file {}",
                    state_of(&unit.show()),
                    health_of(root)
                );
                if line != last {
                    seen.push(format!("t={second} s: {line}"));
                    last = line;
                }
                if !alive {
                    let at = *gone_at.get_or_insert(now_ms() - asked_at);
                    if now_ms() - asked_at > at + 3_000 {
                        break;
                    }
                }
            }
            let ends_named = [
                "Stopping",
                "Main process exited",
                "Failed with result",
                "timed out",
                "Killing",
                "Stopped",
            ];
            let journal: Vec<String> = unit
                .journal()
                .iter()
                .filter(|(_, said)| ends_named.iter().any(|end| said.contains(end)))
                .map(|(at, said)| {
                    format!(
                        "{:.1} s: {}",
                        (*at as f64 - asked_at as f64) / 1_000.0,
                        said
                    )
                })
                .map(|line: String| line.chars().take(150).collect())
                .collect();
            println!(
                "{label}: step unit: 2 s behind the unit's start: pid={pid} the unit {ahead}; the stop \
                 asked {asked}; the process gone {gone_at:?} ms behind the word; the looks: {seen:#?}; \
                 the journal: {journal:#?}; the unit {}; the layout number behind it: {:?}; the store \
                 in the page cache: {:?}; {}",
                state_of(&unit.show()),
                layout(),
                cached(),
                tails(&side, root, (0, 0))
            );
            let again = now_ms();
            let (started, _) = ctl(&["start", &unit.name]);
            let up = up_within(&unit, root, Duration::from_secs(240)).map(|_| now_ms() - again);
            let mut ids = Vec::new();
            let taken = posted_ids(&side, "step-unit-", 2, &mut ids);
            std::thread::sleep(Duration::from_secs(2));
            let rested = comes_inside(Duration::from_secs(60), || at_rest(&side));
            let document = document_line(&side);
            let took = unit.stop();
            let name = unit.name.clone();
            drop(unit);
            println!(
                "{label}: step unit: the next start {started}: healthy {up:?} ms behind the word; the \
                 layout number {:?}; two posts answered 202: {taken}; at rest {rested}; the document: \
                 {document}; the stop {took} ms; unlinked={}",
                layout(),
                unlinked(&name)
            );
        } else {
            let mut command = Command::new(&served.exec[0]);
            command
                .args(&served.exec[1..])
                .current_dir(root)
                .envs([
                    ("TOD_TLS_KEY", KEY),
                    ("TOD_TLS_CERT", CHAIN),
                    ("TOD_FRONT_CERT", ANCHOR),
                ])
                .stdin(Stdio::null())
                .stdout(file(&side, "out"))
                .stderr(file(&side, "err"));
            let mut child = command.spawn().expect("the start by hand runs");
            wait_until(from + 2_000);
            let ahead = health_of(root);
            let sent_at = now_ms();
            let sent = support::signal(child.id(), 2);
            let mut status = None;
            for second in 0..150_u64 {
                wait_until(sent_at + second * 1_000);
                let line = format!("the health file {}", health_of(root));
                if line != last {
                    seen.push(format!("t={second} s: {line}"));
                    last = line;
                }
                if let Ok(Some(ended)) = child.try_wait() {
                    status = Some(ended);
                    break;
                }
            }
            let ended_ms = now_ms() - sent_at;
            if status.is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
            println!(
                "{label}: step hand: a start by hand; 2 s on the health file {ahead}; SIGINT sent={sent}; \
                 the process ended {status:?}, {ended_ms} ms behind the signal; the looks: {seen:#?}; the \
                 layout number behind it: {:?}; {}; `tod status <data>` then: {}",
                layout(),
                tails(&side, root, (0, 0)),
                binary(root, &["status"])
            );
        }
    }
    let never_alone = std::env::var_os("TOD_CORE_NEVER").is_some();
    let stands: &[&str] = match (wanted("stand"), never_alone) {
        (true, true) => &["never"],
        (true, false) => &["inside", "never"],
        _ => &[],
    };
    for ends in stands {
        let (case, held) = (Case::new("core-root"), Case::new("core-side"));
        let root = case.root();
        let mut side = Side::new(held.root(), root);
        side.port = free_port();
        let side = side;
        let mark = side.dir.join("stand-mark");
        let mut served = Served::new(&side, 60);
        served
            .settings
            .retain(|setting| !setting.starts_with("LimitCORE"));
        served.settings.push("LimitCORE=1".to_owned());
        served
            .settings
            .push(format!("Environment=TOD_SCRATCH_STAND={}", mark.display()));
        served.hint = format!("core-stand-{ends}");
        let unit = served.file(root, &side);
        let up = up_within(&unit, root, Duration::from_secs(60));
        let pid = unit.show().get("MainPID").cloned().unwrap_or_default();
        let mut ids = Vec::new();
        posted_ids(&side, &format!("stand-{ends}-a"), 3, &mut ids);
        std::thread::sleep(Duration::from_secs(2));
        let rested = comes_inside(Duration::from_secs(60), || at_rest(&side));
        let laid = fs::write(&mark, "").is_ok();
        posted_ids(&side, &format!("stand-{ends}-held"), 1, &mut ids);
        std::thread::sleep(Duration::from_millis(1_500));
        println!(
            "{label}: stand {ends}: healthy {up:?} ms behind the start; pid={pid}; at rest {rested}; \
             the mark laid {laid} and one arrival behind it; 1.5 s on: the unit {}; the health file \
             {}; the document: {}",
            state_of(&unit.show()),
            health_of(root),
            document_line(&side)
        );
        let from = now_ms();
        let (asked, _) = ctl(&["stop", "--no-block", &unit.name]);
        let (mut seen, mut last, mut gone_at) = (Vec::new(), String::new(), None);
        let mut waited = 0;
        for second in 0..80_u64 {
            wait_until(from + second * 1_000);
            if second == 30 {
                let procs = format!(
                    "for p in $(cat /sys/fs/cgroup$(cut -d: -f3 /proc/{pid}/cgroup)/cgroup.procs); do \
                     ps -o pid=,ppid=,stat=,lstart=,comm= -p $p; tr '\\0' ' ' < /proc/$p/cmdline | \
                     cut -c1-70; echo; done | tr '\\n' ';'"
                );
                seen.push(format!(
                    "t=30 s: the unit's processes: {}",
                    timed_line(&procs).2
                ));
            }
            if *ends == "inside" && second == 20 {
                let taken = fs::remove_file(&mark).is_ok();
                seen.push(format!("t={second} s: the mark taken away: {taken}"));
            }
            let alive = Path::new(&format!("/proc/{pid}")).exists();
            let state = state_of(&unit.show());
            let taken = if alive {
                posted_ids(&side, &format!("stand-{ends}-w{second}-"), 1, &mut ids)
            } else {
                0
            };
            waited += taken;
            let line = format!(
                "the unit {state}; alive={alive}; the health file {}; a post answered 202: {}",
                health_of(root),
                taken == 1
            );
            if line != last {
                seen.push(format!("t={second} s: {line}"));
                last = line;
            }
            if !alive {
                let at = *gone_at.get_or_insert(now_ms() - from);
                if now_ms() - from > at + 3_000 {
                    break;
                }
            }
        }
        let ends_named = [
            "Stopping",
            "Main process exited",
            "Failed with result",
            "timed out",
            "Killing",
            "Stopped",
            "Deactivated",
        ];
        let journal: Vec<String> = unit
            .journal()
            .iter()
            .filter(|(at, said)| {
                *at + 1_000 >= from && ends_named.iter().any(|end| said.contains(end))
            })
            .map(|(at, said)| format!("{:.1} s: {}", (*at as f64 - from as f64) / 1_000.0, said))
            .map(|line: String| line.chars().take(150).collect())
            .collect();
        let (_, _, dumps) = timed_line(&format!(
            "coredumpctl --no-pager --no-legend list {pid} 2>&1 | tail -1"
        ));
        let at_end = state_of(&unit.show());
        std::thread::sleep(Duration::from_secs(9));
        println!(
            "{label}: stand {ends}: the unit at the loop's end {at_end}; 9 s on, with no word said: {}",
            state_of(&unit.show())
        );
        println!(
            "{label}: stand {ends}: the stop asked {asked}; the process gone {gone_at:?} ms behind the \
             word; posts answered 202 while the stop waited: {waited}; the looks: {seen:#?}; the \
             journal: {journal:#?}; coredumpctl={dumps:?}; the unit {}; the files: {:?}",
            state_of(&unit.show()),
            sizes_under(&data(root))
        );
        let _ = fs::remove_file(&mark);
        let again = now_ms();
        let (started, _) = ctl(&["start", &unit.name]);
        let up = up_within(&unit, root, Duration::from_secs(60));
        let level =
            || health_through(&side).is_ok_and(|read| read.pending == Some(0) && read.leases == 0);
        let came = comes_inside(Duration::from_secs(120), level);
        let level_ms = now_ms() - again;
        posted_ids(&side, &format!("stand-{ends}-b"), 2, &mut ids);
        let rested = comes_inside(Duration::from_secs(60), || at_rest(&side));
        let document = document_line(&side);
        let took = unit.stop();
        let state = state_of(&unit.show());
        let name = unit.name.clone();
        drop(unit);
        let rows = rows(root, &ids);
        println!(
            "{label}: stand {ends}: the next start {started}: healthy {up:?} ms behind the word; no \
             pending event and no held lease {came}, {level_ms} ms behind the word; at rest {rested}; \
             the document: {document}; the last stop {took} ms; the unit {state}; answered_202={} \
             rows {}; unlinked={}",
            ids.len(),
            rows.line(),
            unlinked(&name)
        );
        assert!(
            rows.whole(ids.len()),
            "{label}: stand {ends}: the rows: {}",
            rows.line()
        );
    }
}

type BackRead = (u64, String, Option<u64>, Option<u64>);

fn check_told(label: &str, reads: &[BackRead]) {
    if reads.is_empty() {
        return;
    }
    let healthy = |read: &BackRead| read.1 == "healthy/-/alive=true";
    let first = reads.iter().find(|read| healthy(read)).map(|read| read.0);
    let answered = reads
        .iter()
        .find(|read| read.2.is_some())
        .map(|read| read.0);
    println!(
        "{label}: check: the health file read healthy under a live process first {first:?} ms behind \
         the unit's start; the document answered first at {answered:?} ms; reads: {}",
        reads.len()
    );
    for apart in [1_usize, 6] {
        let pairs = reads.len().saturating_sub(apart);
        let pass = |at: usize| {
            let (one, two) = (&reads[at], &reads[at + apart]);
            healthy(one) && healthy(two) && one.2.is_some() && two.2 > one.2
        };
        let passed = (0..pairs).find(|at| pass(*at));
        let passed = passed.map(|at| (reads[at].0, reads[at + apart].0));
        let stood = (0..pairs).filter(|at| healthy(&reads[*at]) && !pass(*at));
        let stood: Vec<u64> = stood.map(|at| reads[at].0).collect();
        let at_16 = (0..pairs).find(|at| reads[*at].0 >= 16_000);
        let at_16 = at_16.map(|at| (reads[at].0, reads[at + apart].0, pass(at)));
        println!(
            "{label}: check: a read paired with the read {apart} later: the first pair that passes \
             (ms of each read): {passed:?}; pairs with a healthy file that do not pass: {} from \
             {:?} ms to {:?} ms; the pair at 16 s (ms, ms, passes): {at_16:?}",
            stood.len(),
            stood.first(),
            stood.last()
        );
    }
    let lines: Vec<String> = reads
        .iter()
        .map(|(at, file, passes, accepted)| format!("{at}:{file}:{passes:?}:{accepted:?}"))
        .collect();
    println!("{label}: check: reads by ms, file, passes, accepted: {lines:?}");
}

fn document_line(side: &Side) -> String {
    health_through(side).map_or_else(|error| error, |read| read.line())
}

fn sender_by_the_clock(
    side: &Side,
    each_ms: u64,
    sent: &Mutex<Vec<(String, u64)>>,
    halt: &AtomicBool,
) -> Fed {
    let (began, mut fed) = (now_ms(), Fed::default());
    let at_end = std::env::var_os("TOD_REDEPLOY_AT_END").is_some();
    for nth in 0_u64.. {
        let due = began + nth * each_ms;
        while now_ms() < due && !halt.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if halt.load(Ordering::SeqCst) {
            break;
        }
        let id = format!("redeploy-{nth}");
        if at_end {
            let from = now_ms();
            match side.call(&post("/v1/intake", &event(&id))) {
                Ok((202, _)) => {}
                Ok((code, body)) => {
                    fed.refused
                        .push((from, format!("{code} with {} bytes", body.len())));
                    continue;
                }
                Err(cause) => {
                    fed.refused.push((from, cause));
                    continue;
                }
            }
        } else if !fed.offer(side, &id, due, halt) {
            fed.gave_up = !halt.load(Ordering::SeqCst);
            break;
        }
        let taken = now_ms();
        sent.lock()
            .expect("the sent keys")
            .push((id.clone(), taken));
        fed.ids.push(id);
        fed.at.push(due);
        fed.taken.push(taken);
    }
    fed
}

fn watch_by_the_second(
    root: &Path,
    side: &Side,
    current: &Mutex<String>,
    done: &AtomicBool,
) -> Vec<Look> {
    let mut looks: Vec<Look> = Vec::new();
    while !done.load(Ordering::SeqCst) {
        let from = Instant::now();
        let name = current.lock().expect("the unit's name").clone();
        let unit = std::mem::ManuallyDrop::new(Unit { name, plan: None });
        let look = looked(root, side, &unit, looks.last());
        looks.push(look);
        std::thread::sleep(Duration::from_secs(1).saturating_sub(from.elapsed()));
    }
    looks
}

#[test]
fn a_redeployment_with_a_layout_step_carries_a_feed_across_two_builds_under_the_unit_and_back() {
    let label = "redeploy";
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let (Some(kept), Some(old_exe), Some(old_tod)) = (
        named("TOD_REDEPLOY_ROOT"),
        named("TOD_REDEPLOY_OLD_EXE"),
        named("TOD_REDEPLOY_OLD_TOD"),
    ) else {
        return;
    };
    if !manager() {
        return;
    }
    let each_ms = knob("TOD_REDEPLOY_EACH_MS", 100).max(1);
    let [ahead_s, raised_s, back_s] = [
        knob("TOD_REDEPLOY_AHEAD_S", 30),
        knob("TOD_REDEPLOY_RAISED_S", 60),
        knob("TOD_REDEPLOY_BACK_S", 30),
    ];
    let (case, held) = (Case::new("redeploy-root"), Case::new("redeploy-side"));
    let root = case.root();
    let shown = root.display().to_string();
    let by_reference = format!("cp -a --reflink=always {}/var {shown}/", kept.display());
    assert!(
        shell(&by_reference),
        "{label}: the kept root is copied by reference"
    );
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    let new_tod = PathBuf::from(env!("CARGO_BIN_EXE_tod"));
    let settings = [
        "Restart=always",
        "RestartSec=5s",
        "StartLimitIntervalSec=0",
        "UMask=0077",
    ];
    let settings: Vec<String> = settings.iter().map(|text| (*text).to_owned()).collect();
    let store = data(root).join("records/store.db");
    let layout = || {
        let mut head = [0_u8; 64];
        let read = File::open(&store).and_then(|mut file| file.read_exact(&mut head));
        read.map(|()| big_word(&head, 60)).ok()
    };
    let limit = Duration::from_secs(knob("TOD_START_LIMIT_S", 300));
    let terms = Terms {
        silent_ms: knob("TOD_WATCH_SILENT_S", 10) * 1_000,
        held_ms: 2_000,
        over: (10_000 / each_ms).max(1),
    };
    println!(
        "{label}: each_ms={each_ms} ahead_s={ahead_s} raised_s={raised_s} back_s={back_s} \
         silent_ms={} over={} settings={settings:?}; layout ahead {:?}",
        terms.silent_ms,
        terms.over,
        layout()
    );
    let one_name = std::env::var("TOD_REDEPLOY_UNIT").is_ok_and(|kind| kind == "file");
    let no_copy = std::env::var("TOD_REDEPLOY_BACK").is_ok_and(|kind| kind == "none");
    let hold_s = knob("TOD_REDEPLOY_HOLD_S", 0);
    let (link, this_exe) = (
        held.root().join("service-exe"),
        std::env::current_exe().expect("the test binary's path"),
    );
    let unit_of = |exe: &Path, hint: &str| {
        if one_name {
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(exe, &link).expect("the service's path names the build");
            Unit::file_of(&link, &settings, root, &side)
        } else {
            Unit::service_of(exe, hint, &settings, root, &side)
        }
    };
    println!(
        "{label}: one_unit_name_with_a_unit_file={one_name} way_back_with_no_copy={no_copy} \
         hold_s_ahead_of_the_units_start={hold_s}"
    );
    let unit_a = unit_of(&old_exe, "old");
    let up_a = unit_up(&unit_a, root, limit);
    assert!(up_a.is_some(), "{label}: the earlier build's unit comes up");
    let _ = comes_inside(Duration::from_secs(10), || health_through(&side).is_ok());
    let began = now_ms();
    let mut steps: Vec<String> = vec![format!(
        "t=0.0 s: the earlier build's unit reads healthy; layout {:?}; the document: {}",
        layout(),
        document_line(&side)
    )];
    let mut say = |text: String| {
        let at = (now_ms() as f64 - began as f64) / 1_000.0;
        steps.push(format!("t={at:.1} s: {text}"));
    };
    let current = Mutex::new(unit_a.name.clone());
    let sent: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());
    let flags = [(); 2].map(|()| AtomicBool::new(false));
    let [halt, done] = &flags;
    let (fed, looks, marks, owed) = std::thread::scope(|scope| {
        let _halts = flags.each_ref().map(Halts);
        let sender = scope.spawn(|| sender_by_the_clock(&side, each_ms, &sent, halt));
        let watcher = scope.spawn(|| watch_by_the_second(root, &side, &current, done));
        std::thread::sleep(Duration::from_secs(ahead_s));
        let stop_a = now_ms();
        let ms = unit_a.stop();
        say(format!(
            "the unit's stop: {ms} ms; the health file: {}",
            health_of(root)
        ));
        drop(unit_a);
        if std::env::var_os("TOD_REDEPLOY_NO_STATUS").is_some() {
            say(format!(
                "no status ahead of the copy; the files as the stop left them: {:?}",
                sizes_under(&data(root))
            ));
        } else {
            say(format!(
                "the earlier build's `tod status <data>`: {}",
                word_of(&old_tod, "status", &data(root), &shown)
            ));
        }
        let copy = held.root().join("copy");
        let by = match std::env::var("TOD_REDEPLOY_COPY_BY").as_deref() {
            Ok("bytes") => "cp -a --reflink=never",
            _ => "cp -a",
        };
        let line = format!("{by} {} {}", data(root).display(), copy.display());
        let copied = timed_line(&line);
        let list = sizes_under(&copy);
        say(format!(
            "the copy by `{by}`: {copied:?}; its list: {} files, {} bytes",
            list.len(),
            list.iter().map(|file| file.1).sum::<u64>()
        ));
        let read = if std::env::var_os("TOD_REDEPLOY_COLD").is_some() {
            let line = format!(
                "sync; find {} -type f -exec dd if={{}} iflag=nocache count=0 status=none \\;",
                data(root).display()
            );
            format!("dropped from the page cache: {:?}", timed_line(&line))
        } else {
            let line = format!("cat {} > /dev/null", store.display());
            format!("read once: {:?}", timed_line(&line))
        };
        say(format!("the store's file {read}"));
        say(format!(
            "the later build's `tod status <data>` by hand: {}; layout {:?}",
            word_of(&new_tod, "status", &data(root), &shown),
            layout()
        ));
        if hold_s > 0 {
            std::thread::sleep(Duration::from_secs(hold_s));
            say(format!("held {hold_s} s ahead of the unit's start"));
        }
        let later = std::env::var("TOD_REDEPLOY_LATER").unwrap_or_default();
        let fails = later == "fails" || later == "refuses";
        let failing = held.root().join("failing-exe");
        if fails {
            let text = if later == "refuses" {
                format!(
                    "#!/bin/sh\n{CLIENT}={}/absent-client exec {} \"$@\"\n",
                    held.root().display(),
                    this_exe.display()
                )
            } else {
                "#!/bin/sh\nexit 1\n".to_owned()
            };
            fs::write(&failing, text).expect("the failing build is written");
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(&failing, mode).expect("the failing build may run");
        }
        let unit_b_at = now_ms();
        let unit_b = unit_of(if fails { &failing } else { &this_exe }, "new");
        *current.lock().expect("the unit's name") = unit_b.name.clone();
        let up_b = if fails {
            let fail_s = knob("TOD_REDEPLOY_FAIL_S", 40);
            let mut seen: Vec<(u64, String)> = Vec::new();
            while now_ms() < unit_b_at + fail_s * 1_000 {
                let read = format!("{} unit {}", health_of(root), state_of(&unit_b.show()));
                if seen.last().is_none_or(|last| last.1 != read) {
                    seen.push((now_ms() - unit_b_at, read));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let err = fs::read_to_string(side.dir.join("err")).unwrap_or_default();
            let last_lines: Vec<String> = err
                .lines()
                .rev()
                .take(2)
                .map(|line| line.replace(&shown, "<root>"))
                .collect();
            say(format!(
                "the later build's unit ({later}) ends at each start; read for {fail_s} s by ms: \
                 {seen:?}; the last lines on standard error: {last_lines:?}"
            ));
            None
        } else {
            let up_b = unit_up(&unit_b, root, limit);
            say(format!(
                "the later build's unit: healthy {:?} ms behind its start; the document: {}",
                up_b.map(|at| at - unit_b_at),
                document_line(&side)
            ));
            wait_until(unit_b_at + 16_000);
            say(format!(
                "the check 16 s behind the unit's start: the health file {}; the unit {}",
                health_of(root),
                state_of(&unit_b.show())
            ));
            wait_until(unit_b_at + raised_s * 1_000);
            up_b
        };
        let back_by = std::env::var("TOD_REDEPLOY_BACK_BY").unwrap_or_default();
        let archive = held.root().join("copy.tar");
        if back_by == "tar" {
            let (c, a) = (shown_of(&copy), shown_of(&archive));
            let line = format!("tar -C {c} -cf {a} . && sync {a}");
            say(format!(
                "the copy archived by `tar -cf` and the archive synced: {:?}",
                timed_line(&line)
            ));
        }
        let stop_b = now_ms();
        let ms = unit_b.stop();
        say(format!(
            "the way back: the unit's stop: {ms} ms; the health file: {}",
            health_of(root)
        ));
        drop(unit_b);
        let before = sizes_under(&data(root));
        let refused = word_of(&old_tod, "status", &data(root), &shown);
        say(format!(
            "the earlier build's `tod status <data>` over the raised root: {refused}; layout {:?}; \
             names and sizes as before the word: {}",
            layout(),
            before == sizes_under(&data(root))
        ));
        let entry = root.join("var/tod/restoring");
        laid(&entry, "file");
        let (names, ms) = holders_named(&root.join("var/tod").display().to_string());
        say(format!(
            "the entry laid; the read of the holders named {names:?} in {ms} ms"
        ));
        let retired = held.root().join("retired-data");
        if no_copy {
            lifted(&entry);
            let over_at = now_ms();
            let over = unit_of(&old_exe, "over");
            *current.lock().expect("the unit's name") = over.name.clone();
            let mut seen: Vec<(u64, String)> = Vec::new();
            while now_ms() < over_at + 13_000 {
                let read = format!("{} unit {}", health_of(root), state_of(&over.show()));
                if seen.last().is_none_or(|last| last.1 != read) {
                    seen.push((now_ms() - over_at, read));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let err = fs::read_to_string(side.dir.join("err")).unwrap_or_default();
            let last_lines: Vec<&str> = err.lines().rev().take(3).collect();
            let ms = over.stop();
            say(format!(
                "no copy: the earlier build's unit started over the raised root, read for 13 s by ms: \
                 {seen:?}; its last lines on standard error: {last_lines:?}; the unit's stop: {ms} \
                 ms; layout {:?}; names and sizes as before: {}",
                layout(),
                before == sizes_under(&data(root))
            ));
            drop(over);
            fs::rename(data(root), &retired).expect("data is moved away");
            say("no copy: the raised data moved aside; nothing laid".to_owned());
        } else {
            fs::rename(data(root), &retired).expect("data is moved away");
            let (c, d) = (shown_of(&copy), shown_of(&data(root)));
            let line = match back_by.as_str() {
                "tar" => format!("mkdir -m 700 {d} && tar -C {d} -xf {}", archive.display()),
                "rsync" => format!("rsync -a {c}/ {d}/"),
                "bytes" => format!("cp -a --reflink=never {c} {d}"),
                _ => format!("{by} {c} {d}"),
            };
            let laid_copy = timed_line(&line);
            let synced = std::env::var_os("TOD_REDEPLOY_BACK_SYNC")
                .map(|_| timed_line(&format!("sync -f {d}")));
            let same = sizes_under(&data(root)) == list;
            lifted(&entry);
            say(format!(
                "data moved away; the copy laid by `{line}`: {laid_copy:?}; a sync of the laid data \
                 directory: {synced:?}; names and sizes equal the copy's list: {same}; the entry \
                 taken away; layout {:?}",
                layout()
            ));
        }
        let back_exe = match std::env::var_os("TOD_REDEPLOY_BACK_TRACE").map(PathBuf::from) {
            Some(to) => {
                let traced = held.root().join("traced-exe");
                let calls = "fsync,fdatasync,ftruncate,fallocate,sync_file_range,pwrite64,write";
                let text = format!(
                    "#!/bin/sh\nexec strace -f -y -ttt -T -e trace={calls} -o {} {} \"$@\"\n",
                    to.display(),
                    old_exe.display()
                );
                fs::write(&traced, text).expect("the traced start is written");
                let mode = fs::Permissions::from_mode(0o755);
                fs::set_permissions(&traced, mode).expect("the traced start may run");
                traced
            }
            None => old_exe.clone(),
        };
        let unit_c_at = now_ms();
        let reads_s = knob("TOD_REDEPLOY_BACK_READS_S", 0);
        let side_read = &side;
        let reader = scope.spawn(move || {
            let mut reads: Vec<BackRead> = Vec::new();
            while now_ms() < unit_c_at + reads_s * 1_000 {
                let from = Instant::now();
                let at = now_ms() - unit_c_at;
                let read = side_read.call_within(&get("/v1/health"), Duration::from_millis(900));
                let read = read.ok().filter(|(code, _)| *code == 200);
                let doc = read
                    .and_then(|(_, body)| serde_json::from_slice::<serde_json::Value>(&body).ok());
                let passes = doc.as_ref().and_then(|doc| doc["passes"].as_u64());
                let source = doc.as_ref().map(|doc| &doc["sources"][0]);
                let accepted = source.and_then(|source| source["accepted"].as_u64());
                reads.push((at, health_of(root), passes, accepted));
                std::thread::sleep(Duration::from_secs(1).saturating_sub(from.elapsed()));
            }
            reads
        });
        let unit_c = unit_of(&back_exe, "back");
        *current.lock().expect("the unit's name") = unit_c.name.clone();
        let up_c = unit_up(&unit_c, root, limit);
        say(format!(
            "the earlier build's unit over the copy: healthy {:?} ms behind its start; the \
             document: {}",
            up_c.map(|at| at - unit_c_at),
            document_line(&side)
        ));
        let owed = |(id, taken): &(String, u64)| {
            let from = if no_copy { 0 } else { stop_a };
            (*taken > from && *taken <= unit_c_at).then(|| id.clone())
        };
        let owed: Vec<String> = {
            let sent = sent.lock().expect("the sent keys");
            sent.iter().filter_map(owed).collect()
        };
        let (mut answers, from) = (BTreeMap::<String, u64>::new(), Instant::now());
        let repeat_each = knob("TOD_REDEPLOY_REPEAT_EACH_MS", 0);
        let repeats_from = now_ms();
        let check_line = || {
            format!(
                "the check 16 s behind the unit's start on the way back: the health file {}; the \
                 unit {}",
                health_of(root),
                state_of(&unit_c.show())
            )
        };
        let mut checked = false;
        for (nth, id) in owed.iter().enumerate() {
            let due = repeats_from + nth as u64 * repeat_each;
            while repeat_each > 0 && now_ms() < due {
                if !checked && now_ms() >= unit_c_at + 16_000 {
                    say(check_line());
                    checked = true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let request = post("/v1/intake", &event(id));
            let mut said = String::new();
            for _ in 0..50 {
                said = match side.call(&request) {
                    Ok((code, _)) => code.to_string(),
                    Err(cause) => cause,
                };
                if said == "202" {
                    break;
                }
                std::thread::sleep(RETRY);
            }
            *answers.entry(said).or_default() += 1;
        }
        say(format!(
            "the sender repeated the {} keys answered 202 behind the copy, one each {repeat_each} \
             ms: answers {answers:?} in {} ms; the document: {}",
            owed.len(),
            from.elapsed().as_millis(),
            document_line(&side)
        ));
        if !checked {
            wait_until(unit_c_at + 16_000);
            say(check_line());
        }
        wait_until(unit_c_at + back_s * 1_000);
        check_told(label, &reader.join().expect("the reads end"));
        halt.store(true, Ordering::SeqCst);
        let fed = sender.join().expect("the sender ends");
        let (mut level, from) = (0, Instant::now());
        while level < 3 && from.elapsed() < Duration::from_secs(90) {
            std::thread::sleep(Duration::from_secs(1));
            let rests = |read: Document| read.pending == Some(0) && read.leases == 0;
            let rests = health_through(&side).is_ok_and(rests);
            level = if rests { level + 1 } else { 0 };
        }
        say(format!(
            "the feed ended; at rest by three reads of the document: {} in {} ms; the document: {}",
            level == 3,
            from.elapsed().as_millis(),
            document_line(&side)
        ));
        let stop_c = now_ms();
        let ms = unit_c.stop();
        say(format!(
            "the unit's stop: {ms} ms; the health file: {}",
            health_of(root)
        ));
        done.store(true, Ordering::SeqCst);
        let looks = watcher.join().expect("the watch ends");
        drop(unit_c);
        let marks = [
            stop_a,
            up_b.unwrap_or(unit_b_at),
            stop_b,
            up_c.unwrap_or(unit_c_at),
            stop_c,
            unit_b_at,
            unit_c_at,
        ];
        (fed, looks, marks, owed)
    });
    let [stop_a, up_b, stop_b, up_c, stop_c, unit_b_at, unit_c_at] = marks;
    println!("{label}: the steps: {steps:#?}");
    let gap = |at: u64| {
        let last = fed.taken.iter().rev().find(|taken| **taken <= at);
        let next = fed.taken.iter().find(|taken| **taken > at);
        last.zip(next).map(|(last, next)| next - last)
    };
    let tries = |from: u64, to: u64| {
        let mut causes: BTreeMap<&str, u64> = BTreeMap::new();
        for (at, cause) in &fed.refused {
            if (from..to).contains(at) {
                *causes.entry(cause.as_str()).or_default() += 1;
            }
        }
        causes
    };
    let waits = fed.taken.iter().zip(&fed.at);
    let worst = waits.map(|(taken, due)| taken.saturating_sub(*due)).max();
    println!(
        "{label}: the sender: answered_202={} gave_up={} refused_tries={} slowest_call_ms={} the longest \
         wait from a key's due time to its 202: {worst:?} ms; between two 202s across the forward \
         leg: {:?} ms (the unit's stop to its next start: {} ms; to healthy: {} ms), refused tries by \
         cause: {:?}; across the way back: {:?} ms (the stop to the next start: {} ms; to healthy: {} \
         ms), refused tries by cause: {:?}; refused tries outside both: {:?}",
        fed.ids.len(),
        fed.gave_up,
        fed.refused.len(),
        fed.slowest,
        gap(stop_a),
        unit_b_at - stop_a,
        up_b - stop_a,
        tries(stop_a, up_b + 1_000),
        gap(stop_b),
        unit_c_at - stop_b,
        up_c - stop_b,
        tries(stop_b, up_c + 1_000),
        tries(0, stop_a)
            .into_iter()
            .chain(tries(up_b + 1_000, stop_b))
            .chain(tries(up_c + 1_000, u64::MAX))
            .collect::<Vec<_>>()
    );
    let marks = [
        ("the earlier build's unit", began),
        ("down on the way forward", stop_a),
        ("the later build's unit", up_b),
        ("down on the way back", stop_b),
        ("the earlier build's unit over the copy", up_c),
        ("behind the last stop", stop_c),
    ];
    phases_told(label, &looks, began, &marks, terms);
    let on: Vec<Vec<&'static str>> = (0..looks.len())
        .map(|at| shows(&looks, at, terms))
        .collect();
    let windows = [
        ("window:the way forward", stop_a),
        ("the check", unit_b_at + 16_000),
        ("window:the way back", stop_b),
        ("the check", unit_c_at + 16_000),
    ];
    stated_window_told(label, &looks, &on, &windows);
    let ruled = [
        ("the way forward", stop_a, unit_b_at + 16_000, stop_b),
        ("the way back", stop_b, unit_c_at + 16_000, stop_c),
    ];
    ruled_window_told(label, &looks, &on, &ruled);
    let mut outside: BTreeMap<&str, usize> = BTreeMap::new();
    let mut sound_looks = 0_usize;
    for (look, on) in looks.iter().zip(&on) {
        let forward = (stop_a..unit_b_at + 16_000).contains(&look.at);
        let back = (stop_b..unit_c_at + 16_000).contains(&look.at);
        if forward || back || look.at >= stop_c {
            continue;
        }
        sound_looks += 1;
        for rule in on.iter().filter(|rule| !rule.contains(':')) {
            *outside.entry(*rule).or_default() += 1;
        }
    }
    println!(
        "{label}: window: looks outside both windows and ahead of the last stop: {sound_looks}; rules \
         on there, by looks: {outside:?}"
    );
    if one_name {
        let name = format!("tod-walk-{}-one.service", std::process::id());
        let file = fs::read_to_string(side.dir.join(&name)).unwrap_or_default();
        let unlinked = ctl(&["disable", "--runtime", &name]).0;
        let reloaded = ctl(&["daemon-reload"]).0;
        println!(
            "{label}: the unit file, {} lines: {:?}; unlinked={unlinked} reloaded={reloaded}",
            file.lines().count(),
            file.lines()
                .filter(|line| !line.starts_with("Environment="))
                .collect::<Vec<_>>()
        );
    }
    let class = |from: u64, to: u64| {
        let pairs = fed.ids.iter().zip(&fed.taken);
        let inside = pairs.filter(|(_, taken)| **taken > from && **taken <= to);
        inside.map(|(id, _)| id.clone()).collect::<Vec<String>>()
    };
    let (ahead, behind, after) = (
        class(0, stop_a),
        class(stop_a, unit_c_at),
        class(unit_c_at, u64::MAX),
    );
    println!(
        "{label}: keys answered 202 ahead of the first stop: {}; behind the copy and up to the \
         put-back's start: {} (repeated: {}); behind the put-back's start: {}",
        ahead.len(),
        behind.len(),
        owed.len(),
        after.len()
    );
    let old_word = word_of(&old_tod, "status", &data(root), &shown);
    println!(
        "{label}: the root behind the way back: the earlier build's `tod status <data>`: \
         {old_word}; layout {:?}",
        layout()
    );
    let back = counted_by(root, &[&ahead, &behind, &after]);
    println!(
        "{label}: the root behind the way back, by this build's read of every event: (events, \
         [found, handled, payload held, doubled] for the keys ahead, behind the copy, behind the \
         put-back): {back:?}"
    );
    let put_back = held.root().join("put-back-data");
    fs::rename(data(root), &put_back).expect("the put-back data is moved aside");
    let retired = held.root().join("retired-data");
    fs::rename(&retired, data(root)).expect("the raised data is laid back");
    let lines = side.lines();
    let process = plain(root, &side);
    let came = comes_inside(limit, || side.lines() > lines);
    let rested = came && comes_inside(Duration::from_secs(120), || at_rest(&side));
    let document = document_line(&side);
    ended_by_term(process);
    let forward = counted_by(root, &[&ahead, &behind]);
    println!(
        "{label}: the raised root that the way back retired, behind one more start of this build: \
         came={came} rested={rested}; the document: {document}; (events, [found, handled, payload \
         held, doubled] for the keys ahead of the first stop, behind it): {forward:?}"
    );
    let whole = |counts: &[usize; 4], keys: &[String]| {
        let all = keys.len();
        *counts == [all, all, all, 0]
    };
    let forward_whole = forward
        .as_ref()
        .is_some_and(|(_, counts)| whole(&counts[0], &ahead) && whole(&counts[1], &behind));
    let beyond = |read: &Option<(usize, Vec<[usize; 4]>)>| {
        let (events, counts) = read.as_ref()?;
        Some(*events - counts.iter().map(|count| count[0]).sum::<usize>())
    };
    println!(
        "{label}: events beyond the sender's keys: the raised root {:?}, the root behind the way \
         back {:?}",
        beyond(&forward),
        beyond(&back)
    );
    let back_whole = back.as_ref().is_some_and(|(_, counts)| {
        whole(&counts[0], &ahead) && whole(&counts[1], &behind) && whole(&counts[2], &after)
    });
    println!(
        "{label}: the forward leg whole (each key answered 202 up to the way back one handled event \
         with its payload): {forward_whole}; the way back whole (each key one handled event behind \
         the repeats): {back_whole}; the sender gave up: {}",
        fed.gave_up
    );
    let _ = fs::remove_dir_all(&put_back);
    let _ = fs::remove_dir_all(held.root().join("copy"));
    assert!(
        forward_whole && back_whole && !fed.gave_up,
        "{label}: a key is lost or doubled"
    );
    case.finish();
    held.finish();
}

#[test]
fn a_status_through_the_front_while_one_run_is_held_reads_the_age_of_the_last_good_check() {
    let label = "held";
    let Some(mark) = std::env::var_os("TOD_SCRATCH_HOLD").map(PathBuf::from) else {
        return;
    };
    let (case, held, celled) = (
        Case::new("held-root"),
        Case::new("held-side"),
        Case::new("held-cell"),
    );
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let Some(cell) = Cell::new(celled.root(), &side) else {
        println!("{label}: this host makes no private mount namespace; the case ran nothing");
        return;
    };
    let _ = fs::remove_file(&mark);
    let (rate, each_ms) = (knob("TOD_HELD_RATE", 4), knob("TOD_HELD_EACH_MS", 5_000));
    let (ahead_s, read_s) = (knob("TOD_HELD_AHEAD_S", 10), knob("TOD_HELD_READ_S", 170));
    let process = Lives(Some(plain(root, &side)));
    until("the start line", Duration::from_secs(60), || {
        side.lines() > 0
    });
    let names = front_names(CELL_DATA);
    let say = |words: &[&str]| cell.word((root, &side), &cell.client, "/", &names, words);
    let field = |line: &str, name: &str| {
        let found = line
            .split_whitespace()
            .find_map(|pair| pair.strip_prefix(name));
        found.unwrap_or("-").to_owned()
    };
    let (halt, fed_halt) = (AtomicBool::new(false), AtomicBool::new(false));
    let seconds = ahead_s + read_s + 5;
    let (fed, held_at, reads) = std::thread::scope(|scope| {
        let front = scope.spawn(|| made_front(&side, &halt));
        let _halts = Halts(&halt);
        let feed = scope.spawn(|| feed_by_the_clock(&side, rate, seconds, &fed_halt));
        let began = Instant::now();
        let mut reads: Vec<String> = Vec::new();
        let mut held_at = None;
        let mut next = Duration::ZERO;
        while began.elapsed() < Duration::from_secs(ahead_s + read_s) {
            if held_at.is_none() && began.elapsed() >= Duration::from_secs(ahead_s) {
                fs::write(&mark, "").expect("the mark of the held run is laid");
                let taken = comes_inside(Duration::from_secs(20), || !mark.exists());
                held_at = taken.then(|| began.elapsed());
                println!(
                    "{label}: the mark was taken by a run: {taken}, {:.1} s behind the start of the feed",
                    began.elapsed().as_secs_f64()
                );
            }
            if began.elapsed() >= next {
                next += Duration::from_millis(each_ms);
                let at = began.elapsed().as_secs_f64();
                let behind = held_at.map(|held| at - held.as_secs_f64());
                let said = say(&["status", CELL_DATA]);
                let source = said.out.iter().find(|line| line.starts_with("source="));
                let source = source.cloned().unwrap_or_default();
                let alerts = said.out.iter().filter(|line| line.starts_with("alert "));
                let alerts: Vec<String> = alerts.map(|line| field(line, "kind=")).collect();
                reads.push(format!(
                    "t={at:.1} s behind_the_hold={behind:.1?} s: code={:?} ms={} state={} pending={} \
                     last_good_check_age_ms={} oldest_pending_age_ms={} alerts={alerts:?} err={:?}; \
                     the document: {}",
                    said.code,
                    said.ms,
                    field(&source, "state="),
                    field(&source, "pending="),
                    field(&source, "last_good_check_age_ms="),
                    field(&source, "oldest_pending_age_ms="),
                    said.err,
                    document_line(&side)
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        fed_halt.store(true, Ordering::SeqCst);
        let fed = feed.join().expect("the feed ends");
        halt.store(true, Ordering::SeqCst);
        let _ = front.join();
        (fed, held_at, reads)
    });
    println!(
        "{label}: rate={rate} a second; a status through the front each {each_ms} ms; the hold began \
         {held_at:?} behind the start of the feed; the reads: {reads:#?}"
    );
    let rested = comes_inside(Duration::from_secs(700), || at_rest(&side));
    println!(
        "{label}: posts taken={} refused={} gave_up={}; at rest behind the feed: {rested}; the \
         document: {}",
        fed.ids.len(),
        fed.refused.len(),
        fed.gave_up,
        document_line(&side)
    );
    process.end();
    let rows = rows(root, &fed.ids);
    println!("{label}: rows {}", rows.line());
    assert!(
        rows.whole(fed.ids.len()),
        "the root's rows: {}",
        rows.line()
    );
    let _ = fs::remove_file(&mark);
    case.finish();
    held.finish();
    celled.finish();
}

#[test]
fn a_first_start_beside_the_health_files_staging_name_and_an_absent_data_is_read() {
    let label = "leftover";
    if std::env::var_os("TOD_LEFTOVER_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("leftover-root"), Case::new("leftover-side"));
    let (root, side) = (case.root(), Side::new(held.root(), case.root()));
    let tod = root.join("var/tod");
    let names = || {
        let listed = fs::read_dir(&tod).map(|list| list.flatten().collect::<Vec<_>>());
        let mut names: Vec<String> = listed
            .unwrap_or_default()
            .iter()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    for (nth, end) in ["SIGTERM", "SIGKILL"].iter().enumerate() {
        let Up {
            came,
            told,
            mut tried,
            ..
        } = up_over(root, &side);
        let answered =
            |id: String| matches!(side.call(&post("/v1/intake", &event(&id))), Ok((202, _)));
        let taken = (0..5)
            .filter(|key| answered(format!("leftover-{nth}-{key}")))
            .count();
        let rested = comes_inside(Duration::from_secs(40), || at_rest(&side));
        let document = document_line(&side);
        if *end == "SIGKILL" {
            if let Some(mut process) = tried.process.take() {
                let _ = process.kill();
                let _ = process.wait();
            }
        } else {
            tried.stop();
        }
        let behind_the_stop = names();
        let aside = held.root().join(format!("aside-data-{nth}"));
        let moved = data(root).exists() && fs::rename(data(root), &aside).is_ok();
        println!(
            "{label}: life {nth}: came={came} ({told}); {taken} of 5 posts answered 202, at rest: \
             {rested}; the document: {document}; ended by {end}; var/tod behind the stop: \
             {behind_the_stop:?}; data moved aside: {moved}, var/tod then: {:?}",
            names()
        );
    }
    let Up {
        came, told, tried, ..
    } = up_over(root, &side);
    let err = side.text("err");
    let last: Vec<&str> = err.lines().rev().take(2).collect();
    println!(
        "{label}: the start beside what the two lives left and an absent data: came={came} ({told}); \
         var/tod: {:?}; the last lines on standard error: {last:?}",
        names()
    );
    tried.stop();
    case.finish();
    held.finish();
}
