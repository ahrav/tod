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
use std::{ffi::OsString, io::Write, path::Path, sync::mpsc, time::Duration};

#[cfg(feature = "host-os")]
use tod_store_sqlite::HostClock;

use self::stop::Stop;
#[cfg(feature = "host-os")]
use self::{
    health::{HealthFile, Status},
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
fn announce(health: &mut HealthFile) -> Result<mpsc::Receiver<()>, u8> {
    let (start, healthy) = mpsc::channel();
    let (held, holds) = mpsc::channel();
    let (flushed, receipt) = mpsc::channel();
    let line = move || {
        if healthy.recv().is_err() {
            return;
        }
        let mut out = std::io::stdout().lock();
        let _ = held.send(());
        if writeln!(out, "{STARTED}")
            .and_then(|()| out.flush())
            .is_ok()
        {
            let _ = flushed.send(());
        }
    };
    std::thread::Builder::new()
        .spawn(line)
        .map_err(|_| run::unhealthy(health))?;
    health.write(Status::Healthy).map_err(|_| 1_u8)?;
    start.send(()).map_err(|_| run::unhealthy(health))?;
    let _ = holds.recv_timeout(run::IDLE);
    Ok(receipt)
}

/// `entry` runs the service over `root` on the calling thread and returns the process's exit status.
///
/// Loop steps can begin before the writer finishes writing `STARTED`.
/// When the loop returns 0, `entry` waits up to 100 ms for confirmation that the writer flushed the line.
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
    let receipt = match announce(&mut health) {
        Ok(receipt) => receipt,
        Err(status) => return status,
    };
    let status = run::run(stepper, &faults, host.wait, &host.stops, &mut health);
    if status == 0 && receipt.recv_timeout(Duration::from_millis(100)).is_err() {
        return 1;
    }
    status
}
