//! A case function calls `play` first; when `TOD_RUNNER_CHILD_ROLE` is set, `play` runs the selected role and
//! exits the process.
#![allow(
    dead_code,
    reason = "each test binary takes the part of the peer it needs"
)]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use tod_core::port_error::PortError;
use tod_core::ports::runner::{PeerMove, RunPoll, Runner, ScriptedPeer, Submitted};
use tod_core::records::{CorrelationId, TaskId, Timestamp};
use tod_core::run::{RunReply, RunRequest};
use tod_runner_child::{ChildRunner, Launch, wire};

pub const ROLE: &str = "TOD_RUNNER_CHILD_ROLE";
pub const SEED: &str = "TOD_SEED";
pub const HANG_GUARD: Duration = Duration::from_secs(20);
pub const PACE: Duration = Duration::from_millis(1);
pub const GRACE: Duration = Duration::from_millis(200);
/// `IDLE_BOUND` idle polls at `PACE` span `HANG_GUARD`.
pub const IDLE_BOUND: u32 = 20_000;
pub const FLAGS: [&str; 3] = ["--exact", "--nocapture", "--test-threads=1"];

pub type Hook = Box<dyn FnMut(u64, &[u8])>;

/// `play` opens descriptor 3 for `Part::Script` and `Part::Peer` and calls the `Part::Host` closure directly.
pub enum Part {
    Script(Box<dyn ScriptedPeer>, Hook),
    Peer(Box<dyn FnOnce(&mut Peer)>),
    Host(Box<dyn FnOnce()>),
}

impl Part {
    pub fn script(script: impl ScriptedPeer + 'static) -> Self {
        Self::Script(Box::new(script), Box::new(|_, _| {}))
    }
}

pub fn seed() -> u64 {
    match std::env::var(SEED) {
        Err(std::env::VarError::NotPresent) => 0,
        Ok(text) => text.parse().expect("TOD_SEED must be a decimal u64"),
        Err(error) => panic!("TOD_SEED is unreadable: {error}"),
    }
}

pub fn play(roles: fn(&str, u64) -> Part) {
    let Some(role) = std::env::var_os(ROLE) else {
        return;
    };
    let fds = descriptors();
    let role = role.into_string().expect("the role is UTF-8");
    match roles(&role, seed()) {
        Part::Host(host) => host(),
        Part::Script(script, hook) => Peer::open(fds).run(script, hook),
        Part::Peer(own) => own(&mut Peer::open(fds)),
    }
    std::process::exit(0)
}

pub struct Peer {
    out: File,
    input: io::Stdin,
    fds: Vec<(u32, Vec<u8>)>,
}

impl Peer {
    fn open(fds: Vec<(u32, Vec<u8>)>) -> Self {
        let out = File::options()
            .write(true)
            .open("/dev/fd/3")
            .expect("the peer's descriptor 3 opens for writing");
        Self {
            out,
            input: io::stdin(),
            fds,
        }
    }

    pub fn run(&mut self, mut script: Box<dyn ScriptedPeer>, mut hook: Hook) {
        let mut step = script.next(None);
        let mut replies = 0;
        loop {
            match step {
                PeerMove::Ask(request) => {
                    self.send(&request);
                    let Some(raw) = self.read_raw() else {
                        return;
                    };
                    replies += 1;
                    hook(replies, &raw);
                    step = script.next(Some(&decode_reply(&raw)));
                }
                PeerMove::Exit => return,
                PeerMove::Hang => return self.drain(),
            }
        }
    }
}

impl Peer {
    pub fn send(&mut self, request: &RunRequest) {
        let frame = wire::request_frame(request).expect("a peer's request fits one frame");
        self.write_raw(&frame);
    }

    /// A peer whose host closed its end exits.
    pub fn write_raw(&mut self, bytes: &[u8]) {
        if self
            .out
            .write_all(bytes)
            .and_then(|()| self.out.flush())
            .is_err()
        {
            std::process::exit(0);
        }
    }

    /// One whole reply frame with its header, or `None` at the end of the input.
    pub fn read_raw(&mut self) -> Option<Vec<u8>> {
        let mut frame = vec![0; wire::HEADER_LEN];
        self.input.read_exact(&mut frame).ok()?;
        let len = u32::from_le_bytes([frame[1], frame[2], frame[3], frame[4]]);
        frame.resize(wire::HEADER_LEN + usize::try_from(len).ok()?, 0);
        self.input.read_exact(&mut frame[wire::HEADER_LEN..]).ok()?;
        Some(frame)
    }

    pub fn reply(&mut self) -> Option<RunReply> {
        self.read_raw().map(|raw| decode_reply(&raw))
    }

    /// Sends the peer's report as request 1 and reads its reply.
    pub fn report(&mut self) {
        let request = self.report_request();
        self.send(&request);
        let _ = self.reply();
    }

    pub fn report_request(&self) -> RunRequest {
        let report = Report {
            pid: std::process::id(),
            env: std::env::vars_os()
                .map(|(key, value)| (key.into_vec(), value.into_vec()))
                .collect(),
            args: std::env::args_os().map(OsString::into_vec).collect(),
            fds: self.fds.clone(),
        };
        RunRequest::ModelCall(report.encode())
    }

    pub fn drain(&mut self) {
        let _ = io::copy(&mut self.input, &mut io::sink());
    }

    /// Never returns; the end sequence's kill ends the process.
    pub fn stall(&mut self) {
        loop {
            thread::sleep(Duration::from_secs(1));
        }
    }
}

pub fn decode_reply(raw: &[u8]) -> RunReply {
    wire::read_reply(&mut &raw[..])
        .expect("the host's reply frame decodes")
        .expect("a whole reply frame")
}

/// Each descriptor of this process with its link's target, listed before the peer opens anything.
pub fn descriptors() -> Vec<(u32, Vec<u8>)> {
    let entries = fs::read_dir("/proc/self/fd").expect("/proc/self/fd lists");
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let fd = entry.file_name().to_str()?.parse().ok()?;
            let target = fs::read_link(entry.path()).ok()?;
            Some((fd, target.into_os_string().into_vec()))
        })
        .collect()
}

/// A peer's process id, environment, arguments and descriptors, carried in the bytes of a `ModelCall`: each
/// count and each length as 4 bytes, least significant first, ahead of its items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub pid: u32,
    pub env: Vec<(Vec<u8>, Vec<u8>)>,
    pub args: Vec<Vec<u8>>,
    pub fds: Vec<(u32, Vec<u8>)>,
}

impl Report {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let put = |out: &mut Vec<u8>, value: usize| {
            let value = u32::try_from(value).expect("a count fits 32 bits");
            out.extend_from_slice(&value.to_le_bytes());
        };
        put(&mut out, self.pid as usize);
        put(&mut out, self.env.len());
        for (key, value) in &self.env {
            for bytes in [key, value] {
                put(&mut out, bytes.len());
                out.extend_from_slice(bytes);
            }
        }
        put(&mut out, self.args.len());
        for arg in &self.args {
            put(&mut out, arg.len());
            out.extend_from_slice(arg);
        }
        put(&mut out, self.fds.len());
        for (fd, target) in &self.fds {
            put(&mut out, *fd as usize);
            put(&mut out, target.len());
            out.extend_from_slice(target);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let mut cursor = Cursor(bytes);
        let pid = cursor.number();
        let env = (0..cursor.number())
            .map(|_| (cursor.bytes(), cursor.bytes()))
            .collect();
        let args = (0..cursor.number()).map(|_| cursor.bytes()).collect();
        let fds = (0..cursor.number())
            .map(|_| (cursor.number(), cursor.bytes()))
            .collect();
        Self {
            pid,
            env,
            args,
            fds,
        }
    }

    /// The report that `poll` handed over as request 1.
    pub fn of(poll: &RunPoll) -> Self {
        match poll {
            RunPoll::Asked {
                seq: 1,
                request: RunRequest::ModelCall(bytes),
            } => Self::decode(bytes),
            other => panic!("request 1 is the peer's report: {other:?}"),
        }
    }
}

struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take(&mut self, len: usize) -> &[u8] {
        let (head, tail) = self.0.split_at(len);
        self.0 = tail;
        head
    }

    fn number(&mut self) -> u32 {
        let raw = self.take(4);
        u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])
    }

    fn bytes(&mut self) -> Vec<u8> {
        let len = self.number() as usize;
        self.take(len).to_vec()
    }
}

/// The launch of this test binary on the one case `case` under `role`: the shell's `exec` keeps its process id
/// for the peer, gives the peer the host's pipe as descriptor 3 and sends the harness's text to the null device.
pub fn launch(case: &str, role: &str, seed: u64, grace: Duration) -> Launch {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut launch = Launch::new("/bin/sh")
        .arg("-c")
        .arg("exec \"$0\" \"$@\" 3>&1 1>&2")
        .arg(exe)
        .arg(case);
    for flag in FLAGS {
        launch = launch.arg(flag);
    }
    launch
        .env(SEED, seed.to_string())
        .env(ROLE, role)
        .grace(grace)
}

/// Ends the process `pid` with signal 9.
pub fn kill9(pid: u32) {
    let status = Command::new("/bin/sh")
        .args(["-c", "kill -9 \"$1\"", "sh", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the kill's shell starts");
    assert!(status.success(), "kill -9 {pid} succeeds");
}

pub fn gone(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}")).exists()
}

/// The children of this process, each with its state letter from `/proc/<id>/stat`.
pub fn children() -> Vec<(u32, char)> {
    let me = std::process::id();
    let entries = fs::read_dir("/proc").expect("/proc lists");
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let mut fields = stat.get(stat.rfind(')')? + 2..)?.split(' ');
            let state = fields.next()?.chars().next()?;
            let parent: u32 = fields.next()?.parse().ok()?;
            (parent == me).then_some((pid, state))
        })
        .collect()
}

pub fn live_children() -> BTreeSet<u32> {
    children()
        .into_iter()
        .filter(|(_, state)| *state != 'Z')
        .map(|(pid, _)| pid)
        .collect()
}

pub fn pipe_max_size() -> usize {
    fs::read_to_string("/proc/sys/fs/pipe-max-size")
        .expect("the pipe bound reads")
        .trim()
        .parse()
        .expect("the pipe bound is a number")
}

/// Runs `call` on a helper thread and fails the case where it outlasts `HANG_GUARD`.
pub fn guarded<T: Send + 'static>(what: &str, call: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(call());
    });
    result
        .recv_timeout(HANG_GUARD)
        .unwrap_or_else(|error| panic!("{what} returns inside the hang guard: {error}"))
}

/// One adapter value with each port call under the hang guard.
#[derive(Clone)]
pub struct Host(pub Arc<ChildRunner>);

impl Host {
    pub fn new(launch: Launch) -> Self {
        Self(Arc::new(ChildRunner::new(launch)))
    }

    pub fn submit(&self, run: CorrelationId) -> Result<Submitted, PortError> {
        let runner = Arc::clone(&self.0);
        guarded("submit", move || runner.submit(run, task()))
    }

    pub fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
        let runner = Arc::clone(&self.0);
        guarded("poll", move || runner.poll(run))
    }

    pub fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError> {
        let runner = Arc::clone(&self.0);
        guarded("answer", move || runner.answer(run, seq, reply))
    }

    pub fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
        let runner = Arc::clone(&self.0);
        guarded("stop", move || runner.stop(run))
    }

    /// Polls `run` at `PACE` until a poll returns other than `Idle`, at most `IDLE_BOUND` idle polls.
    pub fn awaited(&self, run: CorrelationId) -> RunPoll {
        for _ in 0..IDLE_BOUND {
            match self.poll(run) {
                Ok(RunPoll::Idle) => thread::sleep(PACE),
                Ok(poll) => return poll,
                Err(error) => panic!("a poll of an accepted run fails: {error:?}"),
            }
        }
        panic!("{IDLE_BOUND} idle polls pass while the case waits for a request or an end");
    }

    /// Starts a run under `run` and returns the peer's report, request 1, with its reply delivered.
    pub fn started(&self, run: CorrelationId) -> Report {
        assert_eq!(self.submit(run), Ok(Submitted::New), "a fresh id is new");
        let report = Report::of(&self.awaited(run));
        assert_eq!(
            self.answer(run, 1, RunReply::Stepped),
            Ok(()),
            "answer 1 is accepted"
        );
        report
    }
}

pub fn task() -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range")
}

pub fn run_id(draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(9), draw).expect("a time inside the id range")
}

/// The draws of a seed: SplitMix64.
#[derive(Debug, Clone)]
pub struct Draws(u64);

impl Draws {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A draw from `low` to `high`, both included.
    pub fn within(&mut self, low: usize, high: usize) -> usize {
        let span = (high - low) as u64 + 1;
        low + usize::try_from(self.next() % span).expect("a draw fits usize")
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next().to_le_bytes()[0]).collect()
    }
}
