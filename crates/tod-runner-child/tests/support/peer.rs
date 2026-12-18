//! A case function calls `play` first; when `TOD_RUNNER_CHILD_ROLE` is set, `play` runs the selected role and
//! exits the process.
#![allow(
    dead_code,
    reason = "each test binary takes the part of the peer it needs"
)]

use std::collections::BTreeSet;
use std::ffi::{OsString, c_int, c_long};
use std::fs::{self, File};
use std::io::{self, PipeReader, PipeWriter, Read, Write, pipe};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use tod_core::port_error::PortError;
use tod_core::ports::runner::{PeerMove, RunPoll, Runner, ScriptedPeer, Submitted};
use tod_core::records::{CorrelationId, TaskId, Timestamp};
use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};
use tod_runner_child::{ChildRunner, Launch, wire};

#[path = "identity.rs"]
pub mod identity;
#[path = "silence.rs"]
pub mod silence;

static ALONE: Mutex<()> = Mutex::new(());

/// Hold the guard while counting the host's children or their page faults to exclude concurrent `silence::check`
/// calls from `silent`.
pub fn alone() -> MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn silent(this: &str) {
    let _alone = alone();
    silence::check(this);
}

pub const ROLE: &str = "TOD_RUNNER_CHILD_ROLE";
pub const SEED: &str = "TOD_SEED";
const REST: &str = "TOD_RUNNER_CHILD_REST";
const RECEIPT: &str = "TOD_RUNNER_CHILD_RECEIPT";
pub const HANG_GUARD: Duration = Duration::from_secs(20);
pub const PACE: Duration = Duration::from_millis(1);
pub const GRACE: Duration = Duration::from_millis(200);
/// `IDLE_BOUND` idle polls at `PACE` span `HANG_GUARD`.
pub const IDLE_BOUND: u32 = 20_000;
/// `tracing_stop` tolerates up to `ZOMBIE_PACES` consecutive reads of a `Z` line or of no process line while the
/// entry stands.
pub const ZOMBIE_PACES: u32 = 200;
pub const FLAGS: [&str; 3] = ["--exact", "--nocapture", "--test-threads=1"];
/// `CHECKED` tells `Host::checked` that the peer's checks passed.
pub const CHECKED: &[u8] = b"the peer's checks passed";
pub const DRAINED: &[u8] = b"the peer read its input's end";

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
    rest: Option<File>,
    fds: Vec<(u32, Vec<u8>)>,
    parent: u32,
}

impl Peer {
    /// After opening descriptor 3 for writing, the peer continues only if its metadata names a FIFO; otherwise it
    /// exits with status 0 before its first write.
    fn open(fds: Vec<(u32, Vec<u8>)>) -> Self {
        let out = File::options()
            .write(true)
            .open("/dev/fd/3")
            .expect("the peer's descriptor 3 opens for writing");
        let piped = out.metadata().is_ok_and(|meta| meta.file_type().is_fifo());
        if !piped {
            std::process::exit(0);
        }
        let rest = std::env::var_os(REST).map(|path| {
            File::options()
                .write(true)
                .open(path)
                .expect("the pipe that the launch names for the rest of the input opens")
        });
        Self {
            out,
            input: io::stdin(),
            rest,
            fds,
            parent: std::os::unix::process::parent_id(),
        }
    }

    /// The peer writes an all-zero header on a reply read or decode failure.
    pub fn run(&mut self, mut script: Box<dyn ScriptedPeer>, mut hook: Hook) {
        let mut step = script.next(None);
        let mut replies = 0;
        loop {
            match step {
                PeerMove::Ask(request) => {
                    self.send(&request);
                    let reply = self.read_raw().and_then(|raw| {
                        let reply = wire::read_reply(&mut &raw[..]).ok().flatten()?;
                        Some((raw, reply))
                    });
                    let Some((raw, reply)) = reply else {
                        return self.write_raw(&[0; wire::HEADER_LEN]);
                    };
                    replies += 1;
                    hook(replies, &raw);
                    step = script.next(Some(&reply));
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

    /// `read_raw` reads the body only if the header kind is `wire::REPLY` and the body length fits in `usize` and
    /// is at most `MAX_FRAME_BODY_LEN`. It returns the header and body together on success and `None` if a read or
    /// check fails.
    pub fn read_raw(&mut self) -> Option<Vec<u8>> {
        let mut frame = vec![0; wire::HEADER_LEN];
        self.input.read_exact(&mut frame).ok()?;
        let len = u32::from_le_bytes([frame[1], frame[2], frame[3], frame[4]]);
        let len = usize::try_from(len)
            .ok()
            .filter(|len| frame[0] == wire::REPLY && *len <= MAX_FRAME_BODY_LEN)?;
        frame.resize(wire::HEADER_LEN + len, 0);
        self.input.read_exact(&mut frame[wire::HEADER_LEN..]).ok()?;
        Some(frame)
    }

    pub fn reply(&mut self) -> Option<RunReply> {
        self.read_raw()
            .and_then(|raw| wire::read_reply(&mut &raw[..]).ok().flatten())
    }

    /// A report reply other than `Some(RunReply::Stepped)` makes the peer panic before its next request.
    pub fn report(&mut self) {
        let request = self.report_request();
        self.send(&request);
        assert_eq!(self.reply(), Some(RunReply::Stepped), "reply to the report");
    }

    /// A role calls `checked` once its own checks pass.
    pub fn checked(&mut self) {
        self.send(&RunRequest::ModelCall(CHECKED.to_vec()));
    }

    pub fn report_request(&self) -> RunRequest {
        RunRequest::ModelCall(Report::now(self.fds.clone()).encode())
    }

    /// When the launch names a `Rest` pipe, the peer copies its remaining input into that pipe. When the copy
    /// returns `Ok`, the peer writes `DRAINED` to that pipe.
    pub fn drain(&mut self) {
        match &mut self.rest {
            Some(rest) => {
                if io::copy(&mut self.input, rest).is_ok() {
                    let _ = rest.write_all(DRAINED);
                }
            }
            None => {
                let _ = io::copy(&mut self.input, &mut io::sink());
            }
        }
    }

    /// Reparenting releases the stalled peer on its next parent-id check. A peer whose host died ahead of the
    /// peer's first parent-id read sees no later change, so the stall also ends behind ten hang guards of paced
    /// sleeps.
    pub fn stall(&mut self) {
        for _ in 0..10 * IDLE_BOUND {
            if std::os::unix::process::parent_id() != self.parent {
                return;
            }
            thread::sleep(PACE);
        }
    }
}

unsafe extern "C" {
    fn ptrace(request: c_int, ...) -> c_long;
}

const PTRACE_TRACEME: c_int = 0;

/// The parent of this process becomes the calling thread's tracer.
pub fn trace_me() {
    let null = std::ptr::null_mut::<u8>();
    // SAFETY: The kernel ignores the three trailing arguments for `PTRACE_TRACEME`.
    let traced = unsafe { ptrace(PTRACE_TRACEME, 0, null, null) };
    assert_eq!(traced, 0, "the peer's parent becomes its tracer");
}

/// The parent of this process becomes its tracer, and a shell replaces the peer under the same process id. The
/// kernel stops the traced shell with `SIGTRAP` at its start, and the tracer's wait reports that tracing stop.
pub fn stop_traced() {
    trace_me();
    let error = Command::new("/bin/sh").args(["-c", ":"]).exec();
    panic!("a shell replaces the traced peer: {error}");
}

/// `SYS_exit` ends the calling thread; the process's other threads continue.
pub fn end_thread() -> ! {
    // SAFETY: `SYS_exit` takes one integer argument, the thread's exit status.
    unsafe { libc::syscall(libc::SYS_exit, 0) };
    unreachable!("the system call that ends the thread returns to no caller")
}

/// `descriptors` returns descriptor numbers from `/proc/self/fd` with their raw link target bytes. It skips
/// entries whose link read returns `NotFound`. It panics if it cannot open the directory, read an entry, parse
/// its name as `u32`, or if a link read fails with an error other than `NotFound`.
pub fn descriptors() -> Vec<(u32, Vec<u8>)> {
    let entries = fs::read_dir("/proc/self/fd").expect("/proc/self/fd lists");
    entries
        .filter_map(|entry| {
            let entry = entry.expect("each descriptor entry reads");
            let fd = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
                .expect("each descriptor entry is a number");
            listed(fd, fs::read_link(entry.path()))
        })
        .collect()
}

/// `listed` returns `fd` with the target bytes of `link`, and `None` where the link read returned `NotFound`:
/// the descriptor can close between directory enumeration and the link read. `listed` panics on any other read
/// error.
pub fn listed(fd: u32, link: io::Result<PathBuf>) -> Option<(u32, Vec<u8>)> {
    match link {
        Ok(target) => Some((fd, target.into_os_string().into_vec())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("the link of descriptor {fd} reads: {error}"),
    }
}

/// `Report` uses the `postcard` tuple order `(pid, env, args, fds, cwd, group, parent)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub pid: u32,
    pub env: Vec<(Vec<u8>, Vec<u8>)>,
    pub args: Vec<Vec<u8>>,
    pub fds: Vec<(u32, Vec<u8>)>,
    /// The link target of `/proc/self/cwd`.
    pub cwd: Vec<u8>,
    /// The process group id from `/proc/self/stat`.
    pub group: u32,
    /// `parent` stores the raw bytes of `/proc/<parent-pid>/cmdline`.
    pub parent: Vec<u8>,
}

type ReportForm = (
    u32,
    Vec<(Vec<u8>, Vec<u8>)>,
    Vec<Vec<u8>>,
    Vec<(u32, Vec<u8>)>,
    Vec<u8>,
    u32,
    Vec<u8>,
);

impl Report {
    pub fn now(fds: Vec<(u32, Vec<u8>)>) -> Self {
        let parent = std::os::unix::process::parent_id();
        Self {
            pid: std::process::id(),
            env: std::env::vars_os()
                .map(|(key, value)| (key.into_vec(), value.into_vec()))
                .collect(),
            args: std::env::args_os().map(OsString::into_vec).collect(),
            fds,
            cwd: working_directory(),
            group: group(),
            parent: fs::read(format!("/proc/{parent}/cmdline"))
                .expect("the parent's command line reads"),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let form = (
            self.pid,
            &self.env,
            &self.args,
            &self.fds,
            &self.cwd,
            self.group,
            &self.parent,
        );
        postcard::to_allocvec(&form).expect("a report encodes")
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let ((pid, env, args, fds, cwd, group, parent), rest) =
            postcard::take_from_bytes::<ReportForm>(bytes).expect("the report decodes");
        assert!(rest.is_empty(), "the report uses every byte");
        Self {
            pid,
            env,
            args,
            fds,
            cwd,
            group,
            parent,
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

/// The launch of this test binary on the one case `case` under `role`: the shell's `exec` keeps its process id
/// for the peer, gives the peer the host's pipe as descriptor 3 and sends the harness's text to the null device.
pub fn launch(case: &str, role: &str, seed: u64, grace: Duration) -> Launch {
    launch_line("exec \"$0\" \"$@\" 3>&1 1>&2", case, role, seed, grace)
}

/// The shell binds `$0` to the test binary and `$1` to `case`. The caller ends `line` by executing the peer with
/// `exec`.
pub fn launch_line(line: &str, case: &str, role: &str, seed: u64, grace: Duration) -> Launch {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut launch = Launch::new("/bin/sh")
        .arg("-c")
        .arg(line)
        .arg(exe)
        .arg(case);
    for flag in FLAGS {
        launch = launch.arg(flag);
    }
    launch
        .env(SEED, seed.to_string())
        .env(ROLE, role)
        .grace(grace)
        .expect("the case's grace is inside the bound")
}

pub fn kill9_self() {
    let pid = std::process::id();
    let error = Command::new("/bin/sh")
        .args(["-c", "kill -9 \"$1\"", "sh", &pid.to_string()])
        .exec();
    panic!("the kill's shell replaces the peer: {error}");
}

pub fn gone(pid: u32) -> bool {
    assert!(pid > 1, "the id {pid} names a peer");
    !Path::new(&format!("/proc/{pid}"))
        .try_exists()
        .expect("the lookup in /proc succeeds")
}

/// The state letter, the parent and the process group of `pid` from `/proc/<pid>/stat`, or `None` where no
/// process stands under `pid`.
pub fn stat(pid: u32) -> Option<(char, u32, u32)> {
    read_stat(pid).unwrap_or_else(|error| panic!("/proc/{pid}/stat reads: {error}"))
}

fn read_stat(pid: u32) -> io::Result<Option<(char, u32, u32)>> {
    parse_stat(fs::read(format!("/proc/{pid}/stat")))
}

fn parse_stat(stat: io::Result<Vec<u8>>) -> io::Result<Option<(char, u32, u32)>> {
    let stat = match stat {
        Ok(stat) => stat,
        Err(error) if matches!(error.raw_os_error(), Some(2 | 3)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let close = stat
        .iter()
        .rposition(|byte| *byte == b')')
        .expect("a stat line names its command in parentheses");
    let rest = std::str::from_utf8(&stat[close + 1..]).expect("the stat fields are text");
    let mut fields = rest.split_ascii_whitespace();
    let state = fields
        .next()
        .and_then(|field| field.chars().next())
        .expect("a stat line holds a state");
    let parent = fields
        .next()
        .and_then(|field| field.parse().ok())
        .expect("a stat line holds a parent");
    let group = fields
        .next()
        .and_then(|field| field.parse::<i64>().ok())
        .expect("a stat line holds a process group");
    // A stat line can report process group `-1`, which falls outside the `u32` range. Such a line and an `X` line
    // read as no process.
    if state == 'X' || group == -1 {
        return Ok(None);
    }
    let group = u32::try_from(group)
        .map_err(|_| io::Error::other(format!("a stat line holds a process group: {group}")))?;
    Ok(Some((state, parent, group)))
}

#[track_caller]
pub fn await_tracing_stop(pid: u32) {
    tracing_stop(pid, || fs::read(format!("/proc/{pid}/stat")), || !gone(pid));
}

/// `tracing_stop` returns when a read of `stat` holds the state `t` (tracing stop). The peer needs permission to
/// call `PTRACE_TRACEME`, and the wait's panic names that permission: at a read of no process line where `stands`
/// returns `false`, and at `ZOMBIE_PACES + 1` consecutive reads of a `Z` line or of no process line. It also
/// panics after `IDLE_BOUND` unsuccessful reads spaced by `PACE`.
#[track_caller]
pub fn tracing_stop(
    pid: u32,
    mut stat: impl FnMut() -> io::Result<Vec<u8>>,
    mut stands: impl FnMut() -> bool,
) {
    let mut zombie = 0;
    for _ in 0..IDLE_BOUND {
        let read =
            parse_stat(stat()).unwrap_or_else(|error| panic!("/proc/{pid}/stat reads: {error}"));
        match read {
            Some(('t', _, _)) => return,
            Some(('Z', _, _)) if zombie < ZOMBIE_PACES => zombie += 1,
            None if zombie < ZOMBIE_PACES && stands() => zombie += 1,
            Some(('Z', _, _)) | None => panic!(
                "{pid} exited ahead of a tracing stop: the traced cases need a system that grants the peer PTRACE_TRACEME, which Yama's ptrace_scope 2 or 3, a seccomp filter or an outer tracer refuses"
            ),
            Some(_) => zombie = 0,
        }
        thread::sleep(PACE);
    }
    panic!("{pid} reaches no tracing stop in {IDLE_BOUND} paces");
}

/// The process group of this process.
pub fn group() -> u32 {
    let (_, _, group) = stat(std::process::id()).expect("this process stands in /proc");
    group
}

/// The link target of this process's working directory in `/proc`.
pub fn working_directory() -> Vec<u8> {
    fs::read_link("/proc/self/cwd")
        .expect("the working directory's link reads")
        .into_os_string()
        .into_vec()
}

/// The children of this process, each with its state letter from `/proc/<id>/stat`.
pub fn children() -> Vec<(u32, char)> {
    let me = std::process::id();
    let uid = fs::metadata("/proc/self")
        .expect("the host's process directory exists")
        .uid();
    let entries = fs::read_dir("/proc").expect("/proc lists");
    let mut children = Vec::new();
    for entry in entries {
        let entry = entry.expect("each /proc entry reads");
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        match read_stat(pid) {
            Ok(Some((state, parent, _))) if parent == me => children.push((pid, state)),
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                // The test peers inherit the host's UID. Restricted procfs can list a foreign PID while denying its stat.
                match entry.metadata() {
                    Ok(meta) if meta.uid() != uid => (),
                    Ok(_) => panic!("/proc/{pid}/stat reads: {error}"),
                    Err(error) if matches!(error.raw_os_error(), Some(2 | 3)) => (),
                    Err(error) => panic!("/proc/{pid} metadata reads: {error}"),
                }
            }
            Err(error) => panic!("/proc/{pid}/stat reads: {error}"),
        }
    }
    children
}

pub fn live_children() -> BTreeSet<u32> {
    children()
        .into_iter()
        .filter(|(_, state)| *state != 'Z')
        .map(|(pid, _)| pid)
        .collect()
}

/// Linux charges `cminflt` to the parent at wait. An exec'd peer contributes faults even when the parent reaps it
/// before the call that started it returns.
pub fn waited_child_minor_faults() -> u64 {
    let stat = fs::read_to_string("/proc/self/stat").expect("the host's stat reads");
    let (_, fields) = stat.rsplit_once(')').expect("stat encloses the command");
    fields
        .split_ascii_whitespace()
        .nth(8) // Field 11 (cminflt); the suffix starts at field 3 (state).
        .expect("stat holds cminflt")
        .parse()
        .expect("cminflt is a count")
}

pub fn pipe_max_size() -> usize {
    fs::read_to_string("/proc/sys/fs/pipe-max-size")
        .expect("the pipe bound reads")
        .trim()
        .parse()
        .expect("the pipe bound is a number")
}

/// A peer whose launch went through `Rest::named` copies the input it drains into this pipe of the test process.
pub struct Rest {
    reader: PipeReader,
    writer: PipeWriter,
}

impl Rest {
    pub fn new() -> Self {
        let (reader, writer) = pipe().expect("a pipe for the rest of a peer's input");
        Self { reader, writer }
    }

    pub fn named(&self, launch: Launch) -> Launch {
        let path = format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            self.writer.as_raw_fd()
        );
        launch.env(REST, path)
    }

    /// `Rest::read` returns the bytes copied by `Peer::drain` when all pipe writers have closed.
    pub fn read(self) -> Vec<u8> {
        let Self { mut reader, writer } = self;
        drop(writer);
        guarded("the read of the rest of a peer's input", move || {
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).map(|_| rest)
        })
        .expect("the pipe for the rest of a peer's input reads to its end")
    }
}

pub struct Receipt {
    reader: PipeReader,
    writer: PipeWriter,
}

impl Receipt {
    pub fn new() -> Self {
        let (reader, writer) = pipe().expect("a pipe for a peer's receipts");
        Self { reader, writer }
    }

    pub fn named(&self, launch: Launch) -> Launch {
        let path = format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            self.writer.as_raw_fd()
        );
        launch.env(RECEIPT, path)
    }

    pub fn hook() -> Hook {
        let mut receipts = std::env::var_os(RECEIPT).map(|path| {
            File::options()
                .write(true)
                .open(path)
                .expect("the pipe that the launch names for the peer's receipts opens")
        });
        Box::new(move |_, frame| {
            if let Some(receipts) = &mut receipts {
                let _ = receipts.write_all(frame);
            }
        })
    }

    pub fn read(self, len: usize) -> io::Result<Vec<u8>> {
        let Self { mut reader, writer } = self;
        drop(writer);
        guarded("the read of a peer's receipt", move || {
            let mut frame = vec![0; len];
            reader.read_exact(&mut frame).map(|()| frame)
        })
    }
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

/// While a failed case unwinds, `keep_while_panicking` leaks one reference to `runner`, so the adapter value's
/// drop, which a wrong adapter can block, runs in no unwinding case; the test process's exit ends its children.
pub fn keep_while_panicking(runner: &Arc<ChildRunner>) {
    if thread::panicking() {
        std::mem::forget(Arc::clone(runner));
    }
}

/// One adapter value with each port call under the hang guard.
#[derive(Clone)]
pub struct Host(pub Arc<ChildRunner>);

impl Drop for Host {
    fn drop(&mut self) {
        keep_while_panicking(&self.0);
    }
}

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
        guarded("poll", move || runner.poll(run, task()))
    }

    pub fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError> {
        let runner = Arc::clone(&self.0);
        guarded("answer", move || runner.answer(run, task(), seq, reply))
    }

    pub fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
        let runner = Arc::clone(&self.0);
        guarded("stop", move || runner.stop(run, task()))
    }

    /// Polls `run` at `PACE` until a poll returns other than `Idle`, at most `IDLE_BOUND` idle polls.
    #[track_caller]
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
    #[track_caller]
    pub fn started(&self, run: CorrelationId) -> Report {
        assert_eq!(self.submit(run), Ok(Submitted::New), "a fresh id is new");
        let report = Report::of(&self.awaited(run));
        assert!(
            live_children().contains(&report.pid),
            "the reported id {} is a live child of the host",
            report.pid
        );
        assert_eq!(
            self.answer(run, 1, RunReply::Stepped),
            Ok(()),
            "answer 1 is accepted"
        );
        report
    }

    #[track_caller]
    pub fn checked(&self, run: CorrelationId, seq: u64) {
        assert_eq!(
            self.awaited(run),
            RunPoll::Asked {
                seq,
                request: RunRequest::ModelCall(CHECKED.to_vec()),
            },
            "the peer sends its CHECKED request once its own checks pass"
        );
    }
}

pub fn task() -> TaskId {
    task_of(1)
}

pub fn task_of(draw: u128) -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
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
