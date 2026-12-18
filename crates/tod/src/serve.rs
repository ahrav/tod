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

#[cfg(all(feature = "host-os", feature = "listener-https"))]
use std::{
    ffi::OsString,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

#[cfg(all(feature = "host-os", feature = "listener-https"))]
use tod_listener_https::{Answer, Code, Handler};
#[cfg(feature = "host-os")]
use tod_store_sqlite::HostClock;

#[cfg(feature = "host-os")]
use self::run::Wait;
use self::stop::Stop;
#[cfg(all(feature = "host-os", feature = "listener-https"))]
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
    let address = wired.listener.address();
    let Ok(_serving) = wired.listener.serve(unavailable()) else {
        return listener_down(&mut health);
    };
    let Ok(announcer) = announce(address) else {
        return listener_down(&mut health);
    };
    if health.write(settled).is_err() {
        return 1;
    }
    let receipt = announcer.release();
    let status = run::run(stepper, &faults, host.wait, &host.stops, &mut health);
    if status == 0 && receipt.recv_timeout(Duration::from_millis(100)).is_err() {
        return 1;
    }
    status
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn unavailable() -> Handler {
    Box::new(|_, body| drained(body))
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn drained(body: &mut dyn std::io::Read) -> Answer {
    let _ = std::io::copy(body, &mut std::io::sink());
    Answer {
        code: Code::Unavailable,
        body: Vec::new(),
    }
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
#[cfg(test)]
mod tests {
    use std::io::{self, Read};

    use super::*;

    struct Upload {
        left: usize,
        fails_at: Option<usize>,
        ended: bool,
    }

    impl Read for Upload {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.fails_at == Some(self.left) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let taken = buf.len().min(self.left).min(4096);
            self.left -= taken;
            self.ended = taken == 0;
            Ok(taken)
        }
    }

    #[test]
    fn the_placeholder_reads_an_upload_to_its_end_and_then_answers_the_empty_503() {
        let mut upload = Upload {
            left: 1_048_576,
            fails_at: None,
            ended: false,
        };
        let answer = drained(&mut upload);
        assert!(
            upload.left == 0 && upload.ended,
            "the handler read the upload's every byte and its end: {} left",
            upload.left
        );
        assert_eq!((answer.code, answer.body), (Code::Unavailable, Vec::new()));

        let mut failing = Upload {
            left: 8192,
            fails_at: Some(4096),
            ended: false,
        };
        let answer = drained(&mut failing);
        assert_eq!(failing.left, 4096, "a read that fails ends the reading");
        assert_eq!((answer.code, answer.body), (Code::Unavailable, Vec::new()));
    }
}
