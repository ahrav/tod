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
use std::{ffi::OsString, io::Write, net::SocketAddr, path::Path};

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
    run::{Faults, Stepper},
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

/// After `entry` records listener health and `wired.listener.serve` succeeds, `announce` attempts to spawn a
/// thread that writes `STARTED` and the bound address on one line to standard output.
#[cfg(all(feature = "host-os", feature = "listener-https"))]
pub const STARTED: &str = "tod serve: started on";

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn announce(address: SocketAddr) -> std::io::Result<()> {
    let (held, holds) = std::sync::mpsc::channel();
    let line = move || {
        let mut out = std::io::stdout().lock();
        let _ = held.send(());
        let _ = writeln!(out, "{STARTED} {address}").and_then(|()| out.flush());
    };
    std::thread::Builder::new().spawn(line)?;
    let _ = holds.recv_timeout(run::IDLE);
    Ok(())
}

/// `entry` runs the service over `root` on the calling thread and returns the process's exit status.
///
/// If `args::parse` fails, `entry` attempts to write `args::USAGE` to stderr and returns 2 before accessing
/// `root`. If `wire::wire` returns `None`, `entry` returns 1. If `Stepper::new` fails, `entry` returns the status
/// of `run::unhealthy`. `entry` writes `healthy` to the health file for a wired listener and `unhealthy` with
/// the reason `gate` for an unwired one; if that write fails, `entry` returns 1. If listener startup fails,
/// `entry` attempts to record `Status::Unhealthy(Reason::Listener)` and returns 1. On success, `entry` calls
/// `announce` once and returns the status of `run::run`.
/// The steps of `run::run` can begin before the thread that `announce` spawns completes the `STARTED` write.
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
    let _serving = match wired.listener.serve(unavailable()) {
        Ok(serving) if announce(address).is_ok() => serving,
        _ => {
            let _ = health.write(Status::Unhealthy(Reason::Listener));
            return 1;
        }
    };
    run::run(stepper, &faults, host.wait, &host.stops, &mut health)
}

#[cfg(all(feature = "host-os", feature = "listener-https"))]
fn unavailable() -> Handler {
    Box::new(|_, _| Answer {
        code: Code::Unavailable,
        body: Vec::new(),
    })
}
