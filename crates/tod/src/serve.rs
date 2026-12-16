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

use tod_store_sqlite::HostClock;

use self::health::Status;
use self::run::{Faults, Wait};
use self::stop::Stop;

pub type Stops = Arc<dyn Fn(Stop<'_>) + Send + Sync>;

pub struct Host {
    pub store_clock: HostClock,
    pub wait: Wait,
    pub stops: Stops,
}

pub const STARTED: &str = "tod serve: started";

/// If parsing fails or `args::admitted` rejects the mode and destination, `entry` attempts to write
/// `args::USAGE` to stderr and returns 2 before accessing `root`.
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
    let Ok(worker) = wire::worker(&ports, &wired.fixed) else {
        return run::unhealthy(&mut health);
    };
    if health.write(Status::Healthy).is_err() {
        return 1;
    }
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{STARTED}").and_then(|()| out.flush());
    run::run(ports, &faults, worker, host.wait, &host.stops, &mut health)
}
