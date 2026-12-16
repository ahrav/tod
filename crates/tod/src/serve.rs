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

#[cfg(feature = "host-os")]
use std::{ffi::OsString, io::Write, path::Path};

#[cfg(feature = "host-os")]
use tod_store_sqlite::HostClock;

use self::stop::Stop;
#[cfg(feature = "host-os")]
use self::{
    health::Status,
    run::{Faults, Stepper, Wait},
};

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;

/// `Host` lets the caller supply the store clock, the loop's wait, and the stop callback.
#[cfg(feature = "host-os")]
pub struct Host {
    pub store_clock: HostClock,
    pub wait: Wait,
    pub stops: Stops,
}

/// After writing `healthy`, `entry` hands `STARTED` to a thread of its own, which writes it to standard output.
#[cfg(feature = "host-os")]
pub const STARTED: &str = "tod serve: started";

#[cfg(feature = "host-os")]
fn announce() {
    let (held, holds) = std::sync::mpsc::channel();
    let line = move || {
        let mut out = std::io::stdout().lock();
        let _ = held.send(());
        let _ = writeln!(out, "{STARTED}").and_then(|()| out.flush());
    };
    let _ = std::thread::Builder::new().spawn(line);
    let _ = holds.recv_timeout(run::IDLE);
}

/// `entry` runs the service over `root` on the calling thread and returns the process's exit status.
///
/// If `args::parse` fails, `entry` attempts to write `args::USAGE` to stderr and returns 2 before accessing
/// `root`. If `wire::wire` returns `None`, `entry` returns 1. If `Stepper::new` fails, `entry` returns the status
/// of `run::unhealthy`. If the write of `healthy` fails, `entry` returns 1. Otherwise `entry` calls `announce` once
/// and returns the status of `run::run`, whose steps can begin before the `STARTED` write completes.
#[cfg(feature = "host-os")]
#[must_use]
pub fn entry(words: Vec<OsString>, root: &Path, host: Host) -> u8 {
    let Ok(args) = args::parse(words) else {
        let _ = writeln!(std::io::stderr(), "{}", args::USAGE);
        return 2;
    };
    let Some(wired) = wire::wire(&args, root, &host.store_clock, &host.stops) else {
        return 1;
    };
    let (faults, mut health) = (Faults::of(&wired.opened), wired.health);
    let ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let Ok(stepper) = Stepper::new(ports, wired.fixed.runner.clone()) else {
        return run::unhealthy(&mut health);
    };
    if health.write(Status::Healthy).is_err() {
        return 1;
    }
    announce();
    run::run(stepper, &faults, host.wait, &host.stops, &mut health)
}
