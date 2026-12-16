pub mod args;
pub mod health;
pub mod layout;
pub mod peer;
pub mod run;
pub mod setup;
pub mod stop;
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub mod wire;

use std::sync::Arc;

#[cfg(all(feature = "host-os", feature = "listener-https"))]
use std::{ffi::OsString, io::Write, path::Path};

#[cfg(all(feature = "host-os", feature = "listener-https"))]
use tod_listener_https::{Answer, Code, Handler};
#[cfg(feature = "host-os")]
use tod_store_sqlite::HostClock;

#[cfg(feature = "host-os")]
use self::run::Wait;
use self::stop::Stop;
#[cfg(all(feature = "host-os", feature = "listener-https"))]
use self::{
    health::{Reason, Status},
    run::Faults,
};

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;

/// `Host` lets the caller supply the store clock, the loop's wait, and the stop callback.
#[cfg(feature = "host-os")]
pub struct Host {
    pub store_clock: HostClock,
    pub wait: Wait,
    pub stops: Stops,
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub struct Tls {
    pub key_pem: String,
    pub chain_pem: String,
}

/// After `entry` writes the listener's health status and starts the listener's workers, `entry` attempts to
/// write `STARTED` and the bound address on one line to standard output before the loop's first step.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const STARTED: &str = "tod serve: started on";

/// `entry` runs the service over `root` on the calling thread and returns the process's exit status.
///
/// If `args::parse` fails, `entry` attempts to write `args::USAGE` to stderr and returns 2 before accessing
/// `root`. If `wire::wire` returns `None`, `entry` returns 1. If `wire::worker` fails, `entry` returns the status
/// of `run::unhealthy`. `entry` writes `healthy` to the health file for a wired listener and `unhealthy` with
/// the reason `gate` for an unwired one; if that write fails, `entry` returns 1. Otherwise `entry` starts the
/// listener's workers, attempts to write the `STARTED` line once, and returns the status of `run::run`.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
#[must_use]
pub fn entry(words: Vec<OsString>, root: &Path, host: Host, tls: Tls) -> u8 {
    let Ok(args) = args::parse(words) else {
        let _ = writeln!(std::io::stderr(), "{}", args::USAGE);
        return 2;
    };
    let Some(wired) = wire::wire(&args, root, &host.store_clock, &host.stops, tls) else {
        return 1;
    };
    let (faults, mut health) = (Faults::of(&wired.opened), wired.health);
    let ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let Ok(worker) = wire::worker(&ports, &wired.fixed) else {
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
    let Ok(_serving) = wired.listener.serve(unavailable()) else {
        let _ = health.write(Status::Unhealthy(Reason::Listener));
        return 1;
    };
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{STARTED} {address}").and_then(|()| out.flush());
    run::run(ports, &faults, worker, host.wait, &host.stops, &mut health)
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn unavailable() -> Handler {
    Box::new(|_, _| Answer {
        code: Code::Unavailable,
        body: Vec::new(),
    })
}
