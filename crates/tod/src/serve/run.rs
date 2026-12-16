use std::sync::Arc;
use std::time::Duration;

use tod_blob_fs::FsBlobStore;
use tod_core::ports::record_store::PageLimit;
use tod_core::ports::wiring::Ports;
use tod_core::records::{Timestamp, WorkerId};
use tod_kernel::{Kernel, PassKind, RunLimits, TakeIn, Worker, WorkerPass};
use tod_store_sqlite::SqliteStore;

use super::Stops;
use super::health::{HealthFile, Reason, Status};
use super::setup::{Opened, source};
use super::stop::Stop;

pub const IDLE: Duration = Duration::from_millis(5_000);
pub const ALERTS_MS: u64 = 30_000;
pub const PAGE: PageLimit = PageLimit::new(64).expect("64 lies inside the page bound");
pub const LIMITS: RunLimits = RunLimits::new(200, 600_000, PAGE);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stepped {
    Paused(TakeIn),
    Unread,
    Passed(WorkerPass),
}

impl Stepped {
    #[must_use]
    pub fn idle(&self) -> bool {
        match self {
            Self::Paused(took) => took.stored == 0,
            Self::Unread => true,
            Self::Passed(pass) => matches!(pass.did, PassKind::Idle | PassKind::Quiet),
        }
    }
}

pub struct Stepper {
    worker: Worker,
    reader: Kernel,
    seeking: bool,
}

impl Stepper {
    /// `worker` is a worker that no pass has stepped, which seeks.
    #[must_use]
    pub fn new(ports: Ports, worker: Worker) -> Self {
        Self {
            worker,
            reader: Kernel::new(ports, reader()),
            seeking: true,
        }
    }

    pub fn step(&mut self) -> Stepped {
        if self.seeking {
            match self.reader.store_scope_row() {
                Err(_) => return Stepped::Unread,
                Ok(Some((scope, _))) if scope.paused_at.is_some() => {
                    return Stepped::Paused(self.worker.take_in());
                }
                Ok(_) => {}
            }
        }
        let pass = self.worker.pass();
        match pass.did {
            PassKind::Idle | PassKind::Ended(_) => self.seeking = true,
            PassKind::Claimed | PassKind::Started | PassKind::Relayed(_) => self.seeking = false,
            PassKind::Quiet => {}
        }
        Stepped::Passed(pass)
    }
}

fn reader() -> WorkerId {
    WorkerId::mint(Timestamp::from_millis(0), 1).expect("time 0 lies inside the id range")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Woke {
    Again,
    Done,
}

pub type Wait = Box<dyn FnMut(Duration) -> Woke + Send>;

pub struct Faults {
    pub records: Arc<SqliteStore>,
    pub blobs: Arc<FsBlobStore>,
}

impl Faults {
    #[must_use]
    pub fn of(opened: &Opened) -> Self {
        let (records, blobs) = (opened.records.clone(), opened.blobs.clone());
        Self { records, blobs }
    }

    #[must_use]
    pub fn any(&self) -> bool {
        self.records.fault().is_some() || self.blobs.fault().is_some()
    }
}

/// `run` returns 0 when `wait` returns `Woke::Done`. When `faults.any()` is true, `run` attempts to write
/// `Status::Unhealthy(Reason::Stores)` and returns 1 even if the write fails.
pub fn run(
    ports: Ports,
    faults: &Faults,
    worker: Worker,
    mut wait: Wait,
    stops: &Stops,
    health: &mut HealthFile,
) -> u8 {
    let (source, store) = (source(), ports.record_store.clone());
    let mut called: Option<Timestamp> = None;
    let mut stepper = Stepper::new(ports, worker);
    loop {
        let stepped = stepper.step();
        if let Ok(now) = store.now()
            && called.is_none_or(|at| now.as_millis() >= at.as_millis().saturating_add(ALERTS_MS))
        {
            let _ = stepper.reader.raise_alerts(&source);
            called = Some(now);
        }
        stops(Stop::Stepped(&stepped));
        if faults.any() {
            return unhealthy(health);
        }
        if stepped.idle() {
            if wait(IDLE) == Woke::Done {
                return 0;
            }
            if faults.any() {
                return unhealthy(health);
            }
        }
    }
}

/// Writes `unhealthy` with the reason `stores` and answers 1, whatever the write answers.
pub fn unhealthy(health: &mut HealthFile) -> u8 {
    let _ = health.write(Status::Unhealthy(Reason::Stores));
    1
}
