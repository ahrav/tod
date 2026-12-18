//! Under `TOD_WHOLE_HOST=serve` the host role builds the service's `Stepper` over its own ports and runner and
//! drives that `Stepper` through `tod::serve::run::run`, with `Faults` over the root's handles and a health
//! file under the root.

use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod::serve::Stops;
use tod::serve::args;
use tod::serve::health::{HealthFile, Reason, Status};
use tod::serve::layout::Layout;
use tod::serve::run::{self, Faults, Stepped, Stepper, Wait, Woke};
use tod::serve::setup::Opened;
use tod::serve::stop::Stop;
use tod_core::ports::record_store::RecordStore;
use tod_core::ports::runner::Runner;
use tod_core::ports::wiring::Ports;
use tod_intake_spool::IntakeSpool;

use crate::host::TIMED_OUT;
use crate::pace::STAY_MS;
use crate::sites::Sites;

pub const HOST: &str = "TOD_WHOLE_HOST";
/// After an idle step, the host waits `TOD_WHOLE_SERVE_WAIT_MS` milliseconds. Where the variable is unset, the
/// host waits the period that `run::run` passes in.
pub const WAIT_MS: &str = "TOD_WHOLE_SERVE_WAIT_MS";
/// With `TOD_WHOLE_SERVE_WAKE` set, the host polls the spool during an idle wait and returns when the last
/// position differs from the acknowledged position.
pub const WAKE: &str = "TOD_WHOLE_SERVE_WAKE";
pub const NO_STEPPER: i32 = 25;
pub const NO_HEALTH: i32 = 26;
const LINE: [&str; 8] = [
    "--mode",
    "shadow",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "whole-1",
];

pub fn chosen() -> bool {
    std::env::var(HOST).is_ok_and(|kind| kind == "serve")
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|text| text.parse().ok())
}

fn stops(sites: &Arc<Sites>, started: Instant, limit: Duration, mark: &Arc<Mutex<Instant>>) -> Stops {
    let (sites, mark) = (Arc::clone(sites), Arc::clone(mark));
    let last = Mutex::new(String::new());
    Arc::new(move |stop: Stop<'_>| {
        let Stop::Stepped(stepped) = stop else {
            return;
        };
        let kind = match stepped {
            Stepped::Passed(pass) => format!("{:?}", pass.did),
            other => format!("{other:?}"),
        };
        let name = kind.split(['(', ' ', '{']).next().unwrap_or_default();
        let mut mark = mark.lock().unwrap_or_else(PoisonError::into_inner);
        sites
            .tally
            .call(&format!("pass:{name}"), mark.elapsed(), false);
        *mark = Instant::now();
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != kind {
            eprintln!("host: {:>6} ms {kind}", started.elapsed().as_millis());
            *last = kind;
        }
        if started.elapsed() > limit {
            eprintln!("host: unsettled at the limit of {} ms", limit.as_millis());
            sites.tally.print();
            std::process::exit(TIMED_OUT);
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    root: &Path,
    ports: Ports,
    runner: Arc<dyn Runner>,
    opened: &Opened,
    records: Arc<dyn RecordStore>,
    watch: IntakeSpool,
    started: Instant,
    limit: Duration,
    sites: &Arc<Sites>,
) -> i32 {
    let layout = Layout::new(root).expect("the root resolves");
    let parsed = args::parse(LINE.iter().map(OsString::from));
    let Ok(parsed) = parsed else {
        eprintln!("host: the service's line did not parse");
        return NO_HEALTH;
    };
    let mark = Arc::new(Mutex::new(Instant::now()));
    let stops = stops(sites, started, limit, &mark);
    let clock = Arc::clone(&ports.clock);
    let mut health = HealthFile::new(&layout, parsed.region().clone(), clock, stops.clone());
    let written = health
        .write(Status::Starting)
        .and_then(|()| health.write(Status::Unhealthy(Reason::Gate)));
    if let Err(error) = written {
        eprintln!("host: the health file refused: {error}");
        return NO_HEALTH;
    }
    let faults = Faults::of(opened);
    let stepper = match Stepper::new(ports, runner) {
        Ok(stepper) => stepper,
        Err(error) => {
            eprintln!("host: the service's worker refused: {error}");
            return NO_STEPPER;
        }
    };
    let timed_out = Arc::new(AtomicBool::new(false));
    let period = number(WAIT_MS).map(Duration::from_millis);
    let stay = number(STAY_MS).map(Duration::from_millis);
    let wakes = std::env::var_os(WAKE).is_some();
    let wait: Wait = {
        let (root, flag) = (root.to_path_buf(), Arc::clone(&timed_out));
        let mut settled_at = None;
        let mut waits = 0_u64;
        Box::new(move |given: Duration| {
            waits += 1;
            if settled_at.is_none() && crate::host::settled(&root, records.as_ref(), &watch) {
                let at = started.elapsed();
                eprintln!("host: settled at {} ms behind {waits} waits", at.as_millis());
                settled_at = Some(at);
            }
            if settled_at.is_some() && stay.is_none_or(|stay| started.elapsed() >= stay) {
                return Woke::Done;
            }
            if started.elapsed() > limit {
                eprintln!("host: unsettled at the limit of {} ms", limit.as_millis());
                flag.store(true, Ordering::SeqCst);
                return Woke::Done;
            }
            let rest = period.unwrap_or(given);
            if wakes {
                let source = crate::source();
                let until = Instant::now() + rest;
                while let Some(left) = until.checked_duration_since(Instant::now()) {
                    std::thread::sleep(left.min(Duration::from_millis(5)));
                    if watch.last(&source).ok() != watch.acked(&source).ok() {
                        break;
                    }
                }
            } else {
                std::thread::sleep(rest);
            }
            *mark.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
            Woke::Again
        })
    };
    let status = run::run(stepper, &faults, wait, &stops, &mut health);
    eprintln!("host: the service's loop returned {status}");
    if timed_out.load(Ordering::SeqCst) {
        TIMED_OUT
    } else {
        i32::from(status)
    }
}
