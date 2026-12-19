pub mod args;
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub mod endpoints;
pub mod health;
pub mod host;
pub mod layout;
pub mod peer;
pub mod run;
pub mod setup;
pub mod stop;
#[cfg(feature = "host-os")]
pub mod wire;

use std::sync::Arc;

#[cfg(all(feature = "host-os", feature = "listener-https"))]
use std::{
    ffi::OsString,
    fmt::Display,
    io::Write,
    net::SocketAddr,
    os::fd::AsFd,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    sync::mpsc,
    time::Duration,
};

#[cfg(feature = "host-os")]
use tod_store_sqlite::HostClock;

use self::stop::Stop;
#[cfg(all(feature = "host-os", feature = "listener-https"))]
use self::{
    endpoints::{Endpoints, Sink},
    health::{HealthFile, Reason, Refusal, Status},
    run::{Board, Faults, GateCounts, Stepper},
};
#[cfg(feature = "host-os")]
use self::{
    host::HostFns,
    run::{Wait, Wake},
};

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;

#[cfg(feature = "host-os")]
pub struct Host {
    pub store_clock: HostClock,
    pub wait: Wait,
    pub wake: Wake,
    pub stops: Stops,
    pub fns: HostFns,
    #[cfg(feature = "listener-https")]
    pub read_deadline: std::time::Duration,
    #[cfg(feature = "listener-https")]
    pub read_wait: tod_reference_reader::Wait,
}

/// The deadline of each read of a referenced value.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const READ_DEADLINE: Duration = Duration::from_secs(5);

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const CLIENT_PROGRAM: &str = "/usr/bin/aws";

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub struct References {
    pub key: Option<String>,
    pub chain: Option<String>,
    pub anchor: Option<String>,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub struct Reads {
    pub references: References,
    pub client: PathBuf,
    pub deadline: Duration,
    pub wait: tod_reference_reader::Wait,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const STARTED: &str = "tod serve: started on";

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn announce(address: SocketAddr) -> std::io::Result<Announcer> {
    let (go, released) = mpsc::channel();
    let (held, holds) = mpsc::channel();
    let (flushed, receipt) = mpsc::channel();
    let line = move || {
        if released.recv().is_err() {
            return;
        }
        let mut out = std::io::stdout().lock();
        let _ = held.send(());
        if writeln!(out, "{STARTED} {address}")
            .and_then(|()| out.flush())
            .is_ok()
        {
            let _ = flushed.send(());
        }
    };
    std::thread::Builder::new().spawn(line)?;
    Ok(Announcer { go, holds, receipt })
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
struct Announcer {
    go: mpsc::Sender<()>,
    holds: mpsc::Receiver<()>,
    receipt: mpsc::Receiver<()>,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
impl Announcer {
    fn release(self) -> mpsc::Receiver<()> {
        let _ = self.go.send(());
        let _ = self.holds.recv_timeout(run::IDLE);
        self.receipt
    }
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn listener_down(health: &mut HealthFile, address: SocketAddr, found: impl Display) -> u8 {
    let refusal = Refusal::new(Reason::Listener, address, found);
    let _ = health.write(Status::Unhealthy(refusal.reason()));
    let _ = std::io::stderr().write_all(worded(refusal).as_bytes());
    1
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn worded(line: impl Display) -> String {
    format!("tod serve: {line}\n")
}

/// `said` limits the caller's wait for stderr to `run::IDLE` even if the write remains blocked.
/// Only a successfully spawned `writer` can emit the line; `said` returns 1 on either path.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn said(line: impl Display) -> u8 {
    let line = worded(line);
    let (written, acknowledged) = mpsc::channel();
    let writer = move || {
        let _ = match std::io::stderr().as_fd().try_clone_to_owned() {
            Ok(descriptor) => std::fs::File::from(descriptor).write_all(line.as_bytes()),
            Err(_) => std::io::stderr().write_all(line.as_bytes()),
        };
        let _ = written.send(());
    };
    if std::thread::Builder::new().spawn(writer).is_ok() {
        let _ = acknowledged.recv_timeout(run::IDLE);
    }
    1
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn rooted(entry: impl Display, found: impl Display) -> String {
    format!("root: {entry}: {found}")
}

/// `entry` runs the service over `root` on the calling thread and returns the process's exit status.
///
/// If `args::parse` fails, `entry` attempts to write `args::USAGE` to stderr and returns 2 before accessing
/// `root`. If `wire::wire` returns `None`, `entry` returns 1. If `Stepper::new` fails, `entry` returns the status
/// of `run::unhealthy`. `entry` writes `healthy` to the health file for a wired listener and `unhealthy` with
/// the reason `gate` for an unwired one; if that write fails, `entry` returns 1. If listener startup or the
/// spawn of the writer thread fails, `entry` attempts to record `Status::Unhealthy(Reason::Listener)`, stops the
/// listener's workers, and returns 1.
/// The steps of `run::run` can begin before the thread that `announce` spawns completes the `STARTED` write.
/// When the loop returns 0, `entry` waits up to 100 ms for the writer's confirmation that it flushed the line
/// and returns 1 if the confirmation is absent; otherwise `entry` returns the status of `run::run`.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
#[must_use]
pub fn entry(
    words: Vec<OsString>,
    root: &Path,
    host: Host,
    references: References,
    client: &Path,
) -> u8 {
    let Ok(args) = args::parse(words) else {
        let _ = writeln!(std::io::stderr(), "{}", args::USAGE);
        return 2;
    };
    let reads = Reads {
        references,
        client: std::path::absolute(client).unwrap_or_else(|_| client.to_path_buf()),
        deadline: host.read_deadline,
        wait: host.read_wait,
    };
    let Some(wired) = wire::wire(&args, root, &host.store_clock, &host.stops, reads, host.fns)
    else {
        return 1;
    };
    let (faults, mut health) = (Faults::of(&wired.opened, &wired.producer), wired.health);
    let ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let stepper = match Stepper::new(ports.clone(), wired.fixed.runner.clone()) {
        Ok(stepper) => stepper,
        Err(error) => {
            let records = wired.layout.data().join(crate::stores::RECORDS);
            let found = format!("the worker was not built: {error}");
            let status = run::unhealthy(&mut health);
            said(Refusal::new(run::FAULTED, records.display(), found));
            return status;
        }
    };
    let settled = if wired.listener.wired() {
        Status::Healthy
    } else {
        Status::Unhealthy(Reason::Gate)
    };
    let refusals = wired.listener.refusals();
    let refused: run::Refused = Box::new(move || {
        let read = refusals.read();
        GateCounts {
            direct: read.direct,
            verified: read.verified,
        }
    });
    let board = Board::new(&stepper, &health, wired.opened.spool.clone(), refused);
    let settled_flag = Arc::new(AtomicBool::new(false));
    let handler = endpoints::handler(Endpoints {
        producer: wired.producer,
        wake: host.wake,
        stops: host.stops.clone(),
        shown: board.shown.clone(),
        ports,
        root: root.to_path_buf(),
        sink: Sink::new(&wired.layout, &wired.opened),
        settled: settled_flag.clone(),
    });
    let address = wired.listener.address();
    let _serving = match wired.listener.serve(handler) {
        Ok(serving) => serving,
        Err(error) => return listener_down(&mut health, address, format!("{error:?}")),
    };
    let announcer = match announce(address) {
        Ok(announcer) => announcer,
        Err(error) => return listener_down(&mut health, address, error),
    };
    if let Err(error) = health.write(settled) {
        return said(rooted(wired.layout.health().display(), error));
    }
    settled_flag.store(true, Ordering::Release);
    board.post(&stepper, &health);
    let receipt = announcer.release();
    let wait = host.wait;
    let status = run::run(stepper, &faults, wait, &host.stops, &mut health, &board);
    if status != 0 {
        if let Some(refusal) = faults.named(wired.layout.data()) {
            said(refusal);
        }
        return status;
    }
    if receipt.recv_timeout(Duration::from_millis(100)).is_err() {
        let found = "the start line was not written inside 100 ms";
        return said(rooted("standard output", found));
    }
    status
}
