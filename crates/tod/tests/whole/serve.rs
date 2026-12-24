//! Under `TOD_WHOLE_HOST=serve` the host role builds the service's `Stepper` over its own ports and runner and
//! drives that `Stepper` through `tod::serve::run::run`, with `Faults` over the root's handles and a health
//! file under the root.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
/// With `TOD_WHOLE_SERVE_WAKE=level`, the host ends an idle wait when a poll finds that the last spool
/// position differs from the acknowledged position. For any other set value, the host compares the last
/// position with `seen` (initially `None`). On a difference, the host updates `seen` and ends the wait.
pub const WAKE: &str = "TOD_WHOLE_SERVE_WAKE";
pub const PASS_LOG: &str = "TOD_WHOLE_PASS_LOG";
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

fn stops(
    root: &Path,
    sites: &Arc<Sites>,
    started: Instant,
    limit: Duration,
    mark: &Arc<Mutex<Instant>>,
) -> Stops {
    let (sites, mark) = (Arc::clone(sites), Arc::clone(mark));
    let last = Mutex::new(String::new());
    let logged = std::env::var_os(PASS_LOG).is_some().then(|| {
        let spool = IntakeSpool::open(&root.join(crate::SPOOL)).expect("the pass log's spool handle opens");
        let file = std::fs::File::create(root.join("pass.log")).expect("the pass log opens");
        Mutex::new((spool, std::io::BufWriter::new(file)))
    });
    let counted = AtomicU64::new(0);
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
        let took = mark.elapsed();
        sites.tally.call(&format!("pass:{name}"), took, false);
        let calls = sites.calls.load(Ordering::Relaxed);
        let made = calls - counted.swap(calls, Ordering::Relaxed);
        sites
            .tally
            .call(&format!("calls:{name}"), Duration::from_micros(made), false);
        if let Some(logged) = &logged {
            let mut logged = logged.lock().unwrap_or_else(PoisonError::into_inner);
            let cursor = sites.cursor.load(Ordering::Relaxed);
            let end = logged.0.last(&crate::source()).map_or(0, |last| last.get());
            sites.pass_cursor.store(cursor, Ordering::Relaxed);
            sites.pass_last.store(end, Ordering::Relaxed);
            let _ = writeln!(
                logged.1,
                "{} {} {name} {made} {cursor} {end}",
                crate::feed::unix_ms(),
                took.as_micros()
            );
            if started.elapsed() > limit || name == "Idle" {
                let _ = logged.1.flush();
            }
        }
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
    let stops = stops(root, sites, started, limit, &mark);
    let clock = Arc::clone(&ports.clock);
    let mut health = HealthFile::new(&layout, parsed.region().clone(), clock, stops.clone());
    let written = health
        .write(Status::Starting)
        .and_then(|()| health.write(Status::Unhealthy(Reason::Gate)));
    if let Err(error) = written {
        eprintln!("host: the health file refused: {error}");
        return NO_HEALTH;
    }
    let faults = Faults::of(opened, &opened.spool);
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
    let level = std::env::var(WAKE).is_ok_and(|kind| kind == "level");
    let gap = crate::feed::settled_gap();
    let wait: Wait = {
        let (root, flag) = (root.to_path_buf(), Arc::clone(&timed_out));
        let mut settled_at = None;
        let mut waits = 0_u64;
        let mut checked: Option<Instant> = None;
        let mut seen = None;
        Box::new(move |given: Duration| {
            waits += 1;
            let due = gap.is_none_or(|gap| checked.is_none_or(|at| at.elapsed() >= gap));
            if settled_at.is_none() && due {
                checked = Some(Instant::now());
                if crate::host::settled(&root, records.as_ref(), &watch) {
                    let at = started.elapsed();
                    eprintln!("host: settled at {} ms behind {waits} waits", at.as_millis());
                    settled_at = Some(at);
                }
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
                    let last = watch.last(&source).ok();
                    if level && last != watch.acked(&source).ok() {
                        break;
                    }
                    if !level && last != seen {
                        seen = last;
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
    let board = crate::support::board(&stepper, &health, &opened.spool);
    let status = run::run(stepper, &faults, wait, &stops, &mut health, &board);
    eprintln!("host: the service's loop returned {status}");
    if timed_out.load(Ordering::SeqCst) {
        TIMED_OUT
    } else {
        i32::from(status)
    }
}
