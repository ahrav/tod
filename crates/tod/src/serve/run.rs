use std::sync::Arc;
use std::time::Duration;

use tod_blob_fs::FsBlobStore;
use tod_core::ports::record_store::{PageLimit, RecordStore};
use tod_core::ports::runner::Runner;
use tod_core::ports::wiring::Ports;
use tod_core::records::Timestamp;
use tod_intake_spool::IntakeSpool;
use tod_kernel::{Kernel, KernelError, PassKind, RunLimits, TakeIn, Worker, WorkerPass};
use tod_store_sqlite::SqliteStore;

use super::Stops;
use super::health::{HealthFile, Reason, Status};
use super::setup::{Opened, source};
use super::stop::Stop;
use crate::operator;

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
            Self::Passed(pass) => match pass.did {
                PassKind::Idle | PassKind::Quiet => true,
                PassKind::Claimed
                | PassKind::Started
                | PassKind::Relayed(_)
                | PassKind::Ended(_) => false,
            },
        }
    }
}

pub struct Stepper {
    worker: Worker,
    reader: Kernel,
    store: Arc<dyn RecordStore>,
    seeking: bool,
}

impl Stepper {
    /// Builds a seeking worker and its pause reader over the same record store.
    ///
    /// # Errors
    ///
    /// The error of `Worker::new`.
    pub fn new(ports: Ports, runner: Arc<dyn Runner>) -> Result<Self, KernelError> {
        let worker = Worker::new(ports.clone(), runner, vec![source()], LIMITS)?;
        Ok(Self {
            worker,
            reader: operator::kernel(&ports),
            store: ports.record_store,
            seeking: true,
        })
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Woke {
    Again,
    Done,
}

pub type Wait = Box<dyn FnMut(Duration) -> Woke + Send>;

pub struct Faults {
    records: Arc<SqliteStore>,
    blobs: Arc<FsBlobStore>,
    spool: Arc<IntakeSpool>,
}

impl Faults {
    #[must_use]
    pub fn of(opened: &Opened) -> Self {
        let (records, blobs) = (opened.records.clone(), opened.blobs.clone());
        let spool = opened.spool.clone();
        Self {
            records,
            blobs,
            spool,
        }
    }

    #[must_use]
    pub fn any(&self) -> bool {
        self.records.fault().is_some() || self.blobs.fault().is_some() || self.spool.is_dead()
    }
}

#[must_use]
pub fn run(
    mut stepper: Stepper,
    faults: &Faults,
    mut wait: Wait,
    stops: &Stops,
    health: &mut HealthFile,
) -> u8 {
    let (source, store) = (source(), stepper.store.clone());
    let mut called: Option<Timestamp> = None;
    loop {
        let stepped = stepper.step();
        if let Ok(now) = store.now()
            && due(called, now)
        {
            let _ = stepper.reader.raise_alerts(&source);
            called = Some(now);
        }
        stops(Stop::Stepped(&stepped));
        if faults.any() {
            return unhealthy(health);
        }
        if stepped.idle() {
            let woke = wait(IDLE);
            if faults.any() {
                return unhealthy(health);
            }
            if woke == Woke::Done {
                return 0;
            }
        }
    }
}

fn due(called: Option<Timestamp>, now: Timestamp) -> bool {
    called.is_none_or(|at| now.as_millis().saturating_sub(at.as_millis()) >= ALERTS_MS)
}

/// Writes `unhealthy` with the reason `stores` and answers 1, whatever the write answers.
#[must_use]
pub fn unhealthy(health: &mut HealthFile) -> u8 {
    let _ = health.write(Status::Unhealthy(Reason::Stores));
    1
}

#[cfg(test)]
mod tests {
    use super::{ALERTS_MS, due};
    use tod_core::records::Timestamp;

    fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    #[test]
    fn the_period_counts_elapsed_store_time_up_to_the_clock_ceiling() {
        assert!(due(None, at(0)));
        assert!(due(None, at(u64::MAX)));
        assert!(due(Some(at(5)), at(5 + ALERTS_MS)));
        assert!(!due(Some(at(5)), at(4 + ALERTS_MS)));
        assert!(!due(Some(at(5)), at(5)));
        assert!(!due(Some(at(5)), at(4)));
        let below = u64::MAX - ALERTS_MS;
        assert!(due(Some(at(below)), at(u64::MAX)));
        assert!(!due(Some(at(below + 1)), at(u64::MAX)));
        assert!(!due(Some(at(u64::MAX)), at(u64::MAX)));
    }
}
