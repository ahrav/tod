pub mod args;
pub mod health;
pub mod layout;
pub mod peer;
pub mod run;
pub mod setup;
pub mod stop;
pub mod wire;

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use tod_listener_https::{Answer, Code, Handler};
use tod_store_sqlite::HostClock;

use self::health::{Reason, Status};
use self::run::{Faults, Wait};
use self::stop::Stop;

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;

pub struct Host {
    pub store_clock: HostClock,
    pub wait: Wait,
    pub stops: Stops,
}

pub struct Tls {
    pub key_pem: String,
    pub chain_pem: String,
}

pub const STARTED: &str = "tod serve: started on";

/// If `args::parse` returns an error, `entry` attempts to write `args::USAGE` to stderr and returns 2 before
/// accessing `root`. After starting the listener, `entry` attempts to write `STARTED` and the bound address on
/// one line to stdout, then calls `run::run` regardless of write or flush errors.
#[must_use]
pub fn entry(words: Vec<OsString>, root: &Path, host: Host, tls: Tls) -> u8 {
    let Ok(args) = args::parse(words) else {
        let _ = writeln!(std::io::stderr(), "{}", args::USAGE);
        return 2;
    };
    let wired = wire::wire(&args, root, &host.store_clock, &host.stops, &tls);
    drop(tls);
    let Some(wired) = wired else {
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
    let serving = wired.listener.serve(unavailable());
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{STARTED} {}", serving.address()).and_then(|()| out.flush());
    let status = run::run(ports, &faults, worker, host.wait, &host.stops, &mut health);
    drop(serving);
    status
}

fn unavailable() -> Handler {
    Box::new(|_, _| Answer {
        code: Code::Unavailable,
        body: Vec::new(),
    })
}
