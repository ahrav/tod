use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    Burst,
    Concurrent,
    Growth,
    Recovery,
}

impl Load {
    pub const ALL: [Self; 4] = [Self::Burst, Self::Concurrent, Self::Growth, Self::Recovery];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Burst => "burst",
            Self::Concurrent => "concurrent",
            Self::Growth => "growth",
            Self::Recovery => "recovery",
        }
    }

    /// The names of the load's figures, in the order of its line.
    #[must_use]
    pub const fn figures(self) -> &'static [&'static str] {
        match self {
            Self::Burst => &["burst_intake", "oldest_pending_age"],
            Self::Concurrent => &["oldest_pending_age", "runs"],
            Self::Growth => &["hot_bytes", "bytes_per_event", "events"],
            Self::Recovery => &["recovery_throughput", "items"],
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|load| load.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Figure {
    Count(u64),
    Value(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    Directory,
    Workload,
    Reading,
    Stalled,
}

impl Word {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Directory => "directory",
            Self::Workload => "workload",
            Self::Reading => "reading",
            Self::Stalled => "stalled",
        }
    }
}

impl From<io::Error> for Word {
    fn from(_: io::Error) -> Self {
        Self::Directory
    }
}

#[must_use]
pub fn line(load: Load, figures: &Result<Vec<Figure>, Word>) -> String {
    let names = load.figures();
    let taken = figures.as_ref().map_err(|word| *word).and_then(|figures| {
        let whole = figures.len() == names.len()
            && figures.iter().all(|figure| match figure {
                Figure::Count(_) => true,
                Figure::Value(value) => value.is_finite() && *value > 0.0,
            });
        whole.then_some(figures).ok_or(Word::Reading)
    });
    let load = load.name();
    match taken {
        Ok(figures) => {
            let fields: Vec<String> = names
                .iter()
                .zip(figures)
                .map(|(name, figure)| match figure {
                    Figure::Count(count) => format!(r#""{name}":{count}"#),
                    Figure::Value(value) => format!(r#""{name}":{value}"#),
                })
                .collect();
            let fields = fields.join(",");
            format!(r#"{{"v":1,"load":"{load}","figures":{{{fields}}}}}"#)
        }
        Err(word) => {
            let word = word.word();
            format!(r#"{{"v":1,"load":"{load}","figures":{{}},"error":"{word}"}}"#)
        }
    }
}

pub const FALLBACK: &str = "/var/tmp";

/// `parent` returns `tmpdir` where it names an absolute path, and `FALLBACK` where it is absent, empty or
/// relative.
#[must_use]
pub fn parent(tmpdir: Option<OsString>) -> PathBuf {
    let named = tmpdir.map(PathBuf::from).filter(|dir| dir.is_absolute());
    named.unwrap_or_else(|| PathBuf::from(FALLBACK))
}

pub fn within<T, E: From<io::Error>>(
    parent: &Path,
    run: impl FnOnce(&Path) -> Result<T, E>,
) -> Result<T, E> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = since.map_err(io::Error::other)?.as_nanos();
    let dir = parent.join(format!("tod-{}-{nanos}", std::process::id()));
    DirBuilder::new().mode(0o700).create(&dir)?;
    let made = fs::symlink_metadata(&dir)?;
    if !made.is_dir() || made.mode() & 0o777 != 0o700 {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
    }
    let found = run(&dir)?;
    fs::remove_dir(&dir)?;
    Ok(found)
}

#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
pub use workloads::{
    ARRIVALS, KIND, STALL, burst, burst_figures, concurrent, growth, growth_figures, host_clock,
    recovery, recovery_figures, run, set_up,
};

#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
mod workloads {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use tod_core::ports::clock::Clock;
    use tod_core::ports::entropy::Entropy;
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
    use tod_core::records::{
        CompartmentId, DeliveryKey, EventKind, EventStatus, Key, ScopeId, TaskState,
    };
    use tod_host_os::{OsClock, OsEntropy};
    use tod_kernel::{EndCause, PassKind};
    use tod_store_sqlite::{HostClock, system_clock};

    use super::{Figure, Load, Word, line, within};
    use crate::serve::Stops;
    use crate::serve::layout::{Layout, SINK, SPOOL};
    use crate::serve::run::{Stepped, Stepper};
    use crate::serve::setup::{self, Opened};
    use crate::serve::stop::Stop;
    use crate::serve::wire::{self, Fixed};
    use crate::stores::{ENGINE_SUFFIXES, Scratch, Unremoved};
    use crate::{Footprint, MEASURED, footprint, measured_line, mix};

    pub const ARRIVALS: usize = 300;
    pub const STALL: usize = 64;
    pub const KIND: &str = "load.concurrent";

    #[must_use]
    pub fn run(load: Load, parent: &Path) -> String {
        let figures = within(parent, |dir| match load {
            Load::Burst => burst(dir),
            Load::Concurrent => concurrent_in(dir),
            Load::Growth => growth(dir, mix::EVENTS as usize),
            Load::Recovery => recovery(dir),
        });
        line(load, &figures)
    }

    pub fn burst(dir: &Path) -> Result<Vec<Figure>, Word> {
        burst_figures(&crate::burst::reading(dir).map_err(|_| Word::Workload)?)
    }

    pub fn burst_figures(reading: &crate::burst::Reading) -> Result<Vec<Figure>, Word> {
        let measures = crate::burst::MEASURES;
        let taken = measures
            .iter()
            .all(|measure| crate::burst::line(measure, reading).is_some());
        let (intake, age) = (reading.burst_intake, reading.oldest_pending_age);
        let figures = vec![Figure::Value(intake), Figure::Value(age)];
        taken.then_some(figures).ok_or(Word::Reading)
    }

    pub fn recovery(dir: &Path) -> Result<Vec<Figure>, Word> {
        recovery_figures(&crate::recovery::reading(dir).map_err(|_| Word::Workload)?)
    }

    pub fn recovery_figures(drained: &crate::recovery::Drained) -> Result<Vec<Figure>, Word> {
        crate::drained_line(drained).ok_or(Word::Reading)?;
        let value = drained.items as f64 / drained.elapsed.as_secs_f64();
        Ok(vec![Figure::Value(value), Figure::Count(drained.items)])
    }

    pub fn growth(dir: &Path, events: usize) -> Result<Vec<Figure>, Word> {
        let take = |run: &Path| footprint::footprint(run, events);
        let taken = footprint::reading(Load::Growth.name(), dir, take);
        growth_figures(&taken.map_err(|_| Word::Workload)?)
    }

    pub fn growth_figures(taken: &Footprint) -> Result<Vec<Figure>, Word> {
        let whole = MEASURED
            .iter()
            .all(|measure| measured_line(measure, taken).is_some());
        let per_event = taken.bytes as f64 / mix::EVENTS as f64;
        let figures = vec![
            Figure::Count(taken.bytes),
            Figure::Value(per_event),
            Figure::Count(taken.events),
        ];
        whole.then_some(figures).ok_or(Word::Reading)
    }

    #[must_use]
    pub fn host_clock() -> HostClock {
        Arc::new(system_clock)
    }

    /// `set_up` initializes `root` through `setup::set_up` with an empty publish set and opens the record store
    /// on `store_clock`.
    pub fn set_up(root: &Path, store_clock: &HostClock) -> Result<Opened, Word> {
        let entropy = OsEntropy::system().map_err(|_| Word::Workload)?;
        let ids: (&dyn Clock, &dyn Entropy) = (&OsClock::system(), &entropy);
        let stops: Stops = Arc::new(|_: Stop<'_>| {});
        let publish = BTreeSet::new();
        setup::set_up(&Layout::new(root), store_clock, &publish, ids, &stops)
            .map_err(|_| Word::Workload)
    }

    pub fn concurrent(root: &Path, store_clock: &HostClock) -> Result<Vec<Figure>, Word> {
        steps(&set_up(root, store_clock)?)
    }

    fn concurrent_in(dir: &Path) -> Result<Vec<Figure>, Word> {
        let run = Scratch::new(dir, Load::Concurrent.name())?;
        let opened = set_up(run.path(), &host_clock())?;
        let key = Key::SourceCursor(setup::source());
        let Ok(Some(Record::SourceCursor(cursor))) = opened
            .records
            .get(&key)
            .map(|row| row.map(Versioned::into_record))
        else {
            return Err(Word::Workload);
        };
        let figures = steps(&opened);
        drop(opened);
        let figures = figures?;
        removed(&run, cursor.compartment).map_err(|_| Word::Directory)?;
        Ok(figures)
    }

    fn steps(opened: &Opened) -> Result<Vec<Figure>, Word> {
        let (source, seed) = (setup::source(), footprint::SEED);
        let kind = EventKind::new(KIND).map_err(|_| Word::Workload)?;
        for event in &mix::events(seed)[..ARRIVALS] {
            let key = DeliveryKey::new(&event.delivery_key).map_err(|_| Word::Workload)?;
            let payload = mix::payload(seed, event.payload, event.len);
            let arrival = Arrival::new(key, kind.clone(), Vec::new(), payload);
            let appended = opened.spool.append(&source, &arrival);
            appended.map_err(|_| Word::Workload)?;
        }
        let fixed = Fixed::default();
        let entropy = OsEntropy::system().map_err(|_| Word::Workload)?;
        let clock = Arc::new(OsClock::system());
        let ports = wire::service_ports(opened, &fixed, clock, Arc::new(entropy));
        let worker = wire::worker(&ports, &fixed).map_err(|_| Word::Workload)?;
        let mut stepper = Stepper::new(ports, worker);
        let records = &*opened.records;
        let (mut finished, mut idle, mut oldest) = (0, 0, 0);
        while finished < ARRIVALS && idle < STALL {
            let stepped = stepper.step();
            let end = PassKind::Ended(EndCause::Finished);
            finished += usize::from(matches!(&stepped, Stepped::Passed(pass) if pass.did == end));
            idle = if stepped.idle() { idle + 1 } else { 0 };
            let summary = records.pending_event_summary(&source);
            let pending = summary.map_err(|_| Word::Workload)?.oldest();
            let now = records.now().map_err(|_| Word::Workload)?;
            if let Some(at) = pending {
                oldest = now.as_millis().saturating_sub(at.as_millis()).max(oldest);
            }
        }
        let age = oldest as f64 / 1_000.0;
        Ok(vec![Figure::Value(age), Figure::Count(ended(records)?)])
    }

    /// `ended` returns the count of `Done` tasks where the store holds `ARRIVALS` events, each `Handled`, and
    /// `ARRIVALS` tasks, each `Done`.
    fn ended(records: &dyn RecordStore) -> Result<u64, Word> {
        let scan = |kind| records.scan(kind).map_err(|_| Word::Workload);
        let (events, tasks) = (scan(RecordKind::Event)?, scan(RecordKind::Task)?);
        let handled = events.iter().filter(|row| {
            matches!(row.record(), Record::Event(event) if event.status == EventStatus::Handled)
        });
        let done = tasks.iter().filter(
            |row| matches!(row.record(), Record::Task(task) if task.state == TaskState::Done),
        );
        let done = done.count();
        let counts = [events.len(), handled.count(), tasks.len(), done];
        (counts == [ARRIVALS; 4])
            .then_some(done as u64)
            .ok_or(Word::Stalled)
    }

    fn removed(run: &Scratch, compartment: CompartmentId) -> Result<(), Unremoved> {
        let layout = Layout::new(run.path());
        let spool = layout.data.join(SPOOL);
        let base = tod_intake_spool::FILE_NAME;
        let suffixes = std::iter::once("").chain(ENGINE_SUFFIXES);
        let mut files: Vec<PathBuf> = suffixes
            .map(|suffix| spool.join(format!("{base}{suffix}")))
            .collect();
        files.extend([
            spool.join(tod_intake_spool::LOCK_FILE),
            layout.data.join(SINK),
        ]);
        run.remove(&files, &[spool])?;
        let compartments = [compartment, CompartmentId::of(ScopeId::STORE)];
        run.remove_stores(&layout.data, &compartments)?;
        let var = run.path().join("var");
        run.remove(&[], &[layout.tod, var, run.path().to_path_buf()])
    }
}
