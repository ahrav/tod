pub mod args;
pub mod health;
pub mod layout;
pub mod peer;
pub mod run;
pub mod setup;
pub mod stop;
#[cfg(feature = "host-os")]
pub mod wire;

use std::sync::Arc;

#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
use std::{
    ffi::OsString,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
use tod_listener_https::{Answer, Code, Handler};
#[cfg(feature = "host-os")]
use tod_store_sqlite::HostClock;

#[cfg(feature = "host-os")]
use self::run::Wait;
use self::stop::Stop;
#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
use self::{
    health::{HealthFile, Reason, Status},
    run::{Faults, Stepper},
};

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;

/// `Host` lets the caller supply the store clock, the loop's wait, and the stop callback.
#[cfg(feature = "host-os")]
pub struct Host {
    pub store_clock: HostClock,
    pub wait: Wait,
    pub stops: Stops,
    #[cfg(feature = "reference-reader")]
    pub read_deadline: std::time::Duration,
    #[cfg(feature = "reference-reader")]
    pub read_wait: tod_reference_reader::Wait,
}

/// The deadline of each read of a referenced value.
#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
pub const READ_DEADLINE: Duration = Duration::from_secs(5);

#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
pub const CLIENT_PROGRAM: &str = "/usr/bin/aws";

#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
pub struct References {
    pub key: Option<String>,
    pub chain: Option<String>,
    pub anchor: Option<String>,
}

#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
pub struct Reads {
    pub references: References,
    pub client: PathBuf,
    pub deadline: Duration,
    pub wait: tod_reference_reader::Wait,
}

/// After `entry` records listener health and `wired.listener.serve` succeeds, `announce` attempts to spawn a
/// thread that writes `STARTED` and the bound address on one line to standard output.
#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
pub const STARTED: &str = "tod serve: started on";

/// `announce` returns the receiver on which the writer thread sends one message after it flushes the line.
#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
fn announce(address: SocketAddr) -> std::io::Result<mpsc::Receiver<()>> {
    let (held, holds) = mpsc::channel();
    let (flushed, receipt) = mpsc::channel();
    let line = move || {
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
    let _ = holds.recv_timeout(run::IDLE);
    Ok(receipt)
}

#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
fn listener_down(health: &mut HealthFile) -> u8 {
    let _ = health.write(Status::Unhealthy(Reason::Listener));
    1
}

/// `entry` runs the service over `root` on the calling thread and returns the process's exit status.
///
/// If `args::parse` fails, `entry` attempts to write `args::USAGE` to stderr and returns 2 before accessing
/// `root`. If `wire::wire` returns `None`, `entry` returns 1. If `Stepper::new` fails, `entry` returns the status
/// of `run::unhealthy`. `entry` writes `healthy` to the health file for a wired listener and `unhealthy` with
/// the reason `gate` for an unwired one; if that write fails, `entry` returns 1. If listener startup or the
/// spawn of the writer thread fails, `entry` attempts to record `Status::Unhealthy(Reason::Listener)`, stops the
/// listener's workers, and returns 1. Otherwise `entry` calls `announce` once and runs `run::run`.
/// The steps of `run::run` can begin before the thread that `announce` spawns completes the `STARTED` write.
/// When the loop returns 0, `entry` waits up to 100 ms for the writer's confirmation that it flushed the line
/// and returns 1 if the confirmation is absent; otherwise `entry` returns the status of `run::run`.
#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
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
        client: client.to_path_buf(),
        deadline: host.read_deadline,
        wait: host.read_wait,
    };
    let Some(wired) = wire::wire(&args, root, &host.store_clock, &host.stops, reads) else {
        return 1;
    };
    let (faults, mut health) = (Faults::of(&wired.opened), wired.health);
    let ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let Ok(stepper) = Stepper::new(ports, wired.fixed.runner.clone()) else {
        return run::unhealthy(&mut health);
    };
    let settled = if wired.listener.wired() {
        Status::Healthy
    } else {
        Status::Unhealthy(Reason::Gate)
    };
    if health.write(settled).is_err() {
        return 1;
    }
    let address = wired.listener.address();
    let (_serving, receipt) = match wired.listener.serve(unavailable()) {
        Ok(serving) => match announce(address) {
            Ok(receipt) => (serving, receipt),
            Err(_) => return listener_down(&mut health),
        },
        Err(_) => return listener_down(&mut health),
    };
    let status = run::run(stepper, &faults, host.wait, &host.stops, &mut health);
    if status == 0 && receipt.recv_timeout(Duration::from_millis(100)).is_err() {
        return 1;
    }
    status
}

#[cfg(all(
    feature = "host-os",
    feature = "listener-https",
    feature = "reference-reader"
))]
fn unavailable() -> Handler {
    Box::new(|_, _| Answer {
        code: Code::Unavailable,
        body: Vec::new(),
    })
}
