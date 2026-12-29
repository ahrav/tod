//! `load` runs one of four workloads in a private directory and prints one JSON line of its figures.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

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

/// `line` accepts every `Count` and requires each `Value` to be finite and greater than zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Figure {
    Count(u64),
    Value(f64),
}

/// The error word of a line with empty figures.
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

/// `line` returns `{"v":1,"load":NAME,"figures":{...}}` and pairs each figure with its key in `Load::figures`
/// by position. If the counts differ or a `Value` is nonfinite or at most zero, `line` returns empty figures
/// with `reading`; for an error it returns empty figures with the error's word.
#[must_use]
pub fn line(load: Load, figures: &Result<Vec<Figure>, Word>) -> String {
    let (names, load) = (load.figures(), load.name());
    let bounded = |figure: &Figure| match figure {
        Figure::Count(_) => true,
        Figure::Value(value) => value.is_finite() && *value > 0.0,
    };
    let word = match figures {
        Ok(figures) if figures.len() == names.len() && figures.iter().all(bounded) => {
            let fields: Vec<String> = names
                .iter()
                .zip(figures)
                .map(|(name, figure)| match figure {
                    Figure::Count(count) => format!(r#""{name}":{count}"#),
                    Figure::Value(value) => format!(r#""{name}":{value}"#),
                })
                .collect();
            let fields = fields.join(",");
            return format!(r#"{{"v":1,"load":"{load}","figures":{{{fields}}}}}"#);
        }
        Ok(_) => Word::Reading.word(),
        Err(word) => word.word(),
    };
    format!(r#"{{"v":1,"load":"{load}","figures":{{}},"error":"{word}"}}"#)
}

pub const FALLBACK: &str = "/var/tmp";

/// `parent` returns `tmpdir` where it names an absolute path, and `FALLBACK` where it is absent, empty or
/// relative.
#[must_use]
pub fn parent(tmpdir: Option<OsString>) -> PathBuf {
    let named = tmpdir.map(PathBuf::from).filter(|dir| dir.is_absolute());
    named.unwrap_or_else(|| PathBuf::from(FALLBACK))
}

#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
pub use workloads::{
    ARRIVALS, KIND, STALL, burst_figures, concurrent, cursor, drive, growth, growth_figures,
    host_clock, open_on_host, private, recovery_figures, removed, run, set_up, within,
};

#[cfg(all(
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file"
))]
mod workloads {
    use std::collections::{BTreeSet, VecDeque};
    use std::fs::{self, DirBuilder, Permissions};
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    use tod_core::ports::clock::Clock;
    use tod_core::ports::entropy::Entropy;
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
    use tod_core::ports::runner::Runner;
    use tod_core::ports::wiring::Ports;
    use tod_core::records::{
        CompartmentId, DeliveryKey, EventKind, EventStatus, Key, Position, ScopeId, SourceCursor,
        TaskState,
    };
    use tod_host_os::{OsClock, OsEntropy, RANDOM_DEVICE};
    use tod_kernel::{EndCause, PassKind};
    use tod_store_sqlite::{HostClock, system_clock};

    use super::{Figure, Load, Word, line};
    use crate::serve::Stops;
    use crate::serve::host::HostFns;
    use crate::serve::layout::{Layout, SINK, SPOOL};
    use crate::serve::run::{Stepped, Stepper};
    use crate::serve::setup::{self, Opened};
    use crate::serve::stop::Stop;
    use crate::serve::wire::{self, Fixed};
    use crate::stores::{self, Place, Scratch, Unremoved};
    use crate::{Footprint, MEASURED, footprint, measured_line, mix};

    pub const ARRIVALS: usize = 300;
    pub const STALL: usize = 64;
    pub const KIND: &str = "load.concurrent";

    #[derive(Clone, Default)]
    struct Draws(Arc<Mutex<VecDeque<u8>>>);

    impl Draws {
        /// `prepare` fills the queue up to `count` draws of 16 bytes. `OsEntropy::next_u128` panics with `SHORT_READ`
        /// when `Draws` holds fewer than 16 bytes. If `read_exact` fails, `prepare` truncates the queue to its earlier
        /// length and returns `Word::Workload`.
        fn prepare(&self, device: &mut impl io::Read, count: usize) -> Result<(), Word> {
            let mut draws = self.0.lock().expect("exclusive access to load entropy");
            let (len, bytes) = (draws.len(), count * 16);
            if len < bytes {
                draws.resize(bytes, 0);
                let added = &mut draws.make_contiguous()[len..];
                if device.read_exact(added).is_err() {
                    draws.truncate(len);
                    return Err(Word::Workload);
                }
            }
            Ok(())
        }
    }

    impl io::Read for Draws {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let mut draws = self.0.lock().expect("exclusive access to load entropy");
            draws.read(bytes)
        }
    }

    fn random_device() -> Result<fs::File, Word> {
        fs::File::open(RANDOM_DEVICE).map_err(|_| Word::Workload)
    }

    pub fn within<T, E: From<io::Error>>(
        parent: &Path,
        run: impl FnOnce(&Path) -> Result<T, E>,
    ) -> Result<T, E> {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let nanos = since.map_err(io::Error::other)?.as_nanos();
        let parent = stores::resolve(parent)?;
        let dir = parent.join(format!("tod-{}-{nanos}", std::process::id()));
        made(&dir)?;
        let found = run(&dir)?;
        fs::remove_dir(&dir)?;
        Ok(found)
    }

    /// `made` creates `dir` at mode 0700 and returns `AlreadyExists` where the name stands.
    fn made(dir: &Path) -> io::Result<()> {
        let uid = stores::run_user()?;
        if let Some((_, kind)) = stores::refused(dir, dir, uid) {
            return Err(kind.into());
        }
        DirBuilder::new().mode(0o700).create(dir)?;
        let made = fs::symlink_metadata(dir)?;
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        if !made.is_dir() || made.uid() != uid {
            return Err(denied());
        }
        if made.mode() & 0o077 != 0 {
            fs::remove_dir(dir)?;
            return Err(denied());
        }
        if made.mode() & 0o7777 != 0o700 {
            fs::set_permissions(dir, Permissions::from_mode(0o700))?;
        }
        let now = fs::symlink_metadata(dir)?;
        let same = (now.dev(), now.ino(), now.uid()) == (made.dev(), made.ino(), uid);
        if !now.is_dir() || !same || now.mode() & 0o7777 != 0o700 {
            return Err(denied());
        }
        Ok(())
    }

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

    fn burst(dir: &Path) -> Result<Vec<Figure>, Word> {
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

    fn recovery(dir: &Path) -> Result<Vec<Figure>, Word> {
        recovery_figures(&crate::recovery::reading(dir).map_err(|_| Word::Workload)?)
    }

    pub fn recovery_figures(drained: &crate::recovery::Drained) -> Result<Vec<Figure>, Word> {
        crate::drained_line(drained).ok_or(Word::Reading)?;
        let value = drained.items as f64 / drained.elapsed.as_secs_f64();
        Ok(vec![Figure::Value(value), Figure::Count(drained.items)])
    }

    pub fn growth(dir: &Path, events: usize) -> Result<Vec<Figure>, Word> {
        let dir = private(dir)?;
        let take = |run: &Path| footprint::footprint(run, events);
        let taken = footprint::reading(Load::Growth.name(), &dir, take);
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
        set_up_from(root, store_clock, random_device()?)
    }

    fn set_up_from(
        root: &Path,
        store_clock: &HostClock,
        mut device: impl io::Read,
    ) -> Result<Opened, Word> {
        let draws = Draws::default();
        draws.prepare(&mut device, 2)?; // Staging name and scope id.
        let ids: (&dyn Clock, &dyn Entropy) = (&OsClock::system(), &OsEntropy::new(draws));
        let stops: Stops = Arc::new(|_: Stop<'_>| {});
        let publish = BTreeSet::new();
        let layout = Layout::new(root).map_err(|_| Word::Workload)?;
        let fns = HostFns::system();
        setup::set_up(&layout, store_clock, &publish, ids, &stops, fns).map_err(|_| Word::Workload)
    }

    pub fn concurrent(root: &Path, store_clock: &HostClock) -> Result<Vec<Figure>, Word> {
        steps(&set_up(root, store_clock)?)
    }

    pub fn open_on_host(dir: &Path) -> Result<(Scratch, Opened), Word> {
        let dir = private(dir)?;
        let run = Scratch::new(&dir, Load::Concurrent.name()).map_err(|_| Word::Workload)?;
        let opened = set_up(run.path(), &host_clock())?;
        Ok((run, opened))
    }

    /// `private` returns the resolved directory if the run's user owns it, write permission is restricted to
    /// the owner, and `stores::refused` accepts the resolved path for the run's user.
    pub fn private(dir: &Path) -> Result<PathBuf, Word> {
        let refused = |_| Word::Workload;
        let (dir, uid) = (
            stores::resolve(dir).map_err(refused)?,
            stores::run_user().map_err(refused)?,
        );
        let found = stores::check_private_root(&dir).map_err(refused)?;
        let above = stores::refused(&dir, &dir, uid);
        (found.uid() == uid && above.is_none())
            .then_some(dir)
            .ok_or(Word::Workload)
    }

    fn concurrent_in(dir: &Path) -> Result<Vec<Figure>, Word> {
        let (run, opened) = open_on_host(dir)?;
        let cursor = cursor(&*opened.records)?;
        let figures = steps(&opened)?;
        drop(opened);
        removed(&run, cursor.compartment).map_err(|_| Word::Workload)?;
        Ok(figures)
    }

    /// `cursor` returns the stored cursor of `setup::source()`, and `Workload` for a failed read or another row.
    pub fn cursor(records: &dyn RecordStore) -> Result<SourceCursor, Word> {
        let row = records.get(&Key::SourceCursor(setup::source()));
        match row.map(|row| row.map(Versioned::into_record)) {
            Ok(Some(Record::SourceCursor(cursor))) => Ok(cursor),
            _ => Err(Word::Workload),
        }
    }

    fn append(opened: &Opened) -> Result<(), Word> {
        let (source, seed) = (setup::source(), footprint::SEED);
        let kind = EventKind::new(KIND).map_err(|_| Word::Workload)?;
        for event in &mix::events(seed)[..ARRIVALS] {
            let key = DeliveryKey::new(&event.delivery_key).map_err(|_| Word::Workload)?;
            let payload = mix::payload(seed, event.payload, event.len);
            let arrival = Arrival::new(key, kind.clone(), Vec::new(), payload);
            let appended = opened.spool.append(&source, &arrival);
            appended.map_err(|_| Word::Workload)?;
        }
        Ok(())
    }

    /// `unused` returns `Workload` for a root whose cursor of `setup::source()` stands past `Position::START`,
    /// whose spool holds a delivery past its acknowledgement, or whose store holds an event or a task. It reads
    /// the cursor, then the spool's positions, and scans the events and the tasks of a root that passes both.
    fn unused(opened: &Opened, records: &dyn RecordStore) -> Result<(), Word> {
        if cursor(records)?.position != Position::START || !drained(opened) {
            return Err(Word::Workload);
        }
        for kind in [RecordKind::Event, RecordKind::Task] {
            let rows = records.scan(kind).map_err(|_| Word::Workload)?;
            if !rows.is_empty() {
                return Err(Word::Workload);
            }
        }
        Ok(())
    }

    fn steps(opened: &Opened) -> Result<Vec<Figure>, Word> {
        steps_from(opened, random_device()?)
    }

    fn steps_from(opened: &Opened, mut device: impl io::Read) -> Result<Vec<Figure>, Word> {
        let fixed = Fixed::default();
        let draws = Draws::default();
        draws.prepare(&mut device, 1)?; // Worker id in Stepper::new.
        let clock = Arc::new(OsClock::system());
        let entropy = Arc::new(OsEntropy::new(draws.clone()));
        let ports = wire::service_ports(opened, &fixed, clock, entropy);
        drive_with(opened, ports, fixed.runner, |stepper| {
            // A seeking step takes at most one page of admissible arrivals and binds one page of
            // events. Each transaction has eight attempts, each with one id per item.
            // A waking step needs two ids; the fixed peer consumes zero entropy draws while running.
            let bound = 2 * crate::serve::run::PAGE.get() * 8;
            draws.prepare(&mut device, bound)?;
            Ok(stepper.step())
        })
    }

    /// `drive` appends the arrivals to the spool of `opened` and steps a worker over `ports` and `runner`. The
    /// caller passes the service's ports of `opened`, and `drive` reads the record store of `ports`. `drive`
    /// returns figures where 300 steps answered a finished run, the store holds 300 events `Handled` and 300
    /// tasks `Done`, and the spool's acknowledged position, read after the last step, equals its last position.
    pub fn drive(
        opened: &Opened,
        ports: Ports,
        runner: Arc<dyn Runner>,
    ) -> Result<Vec<Figure>, Word> {
        drive_with(opened, ports, runner, |stepper| Ok(stepper.step()))
    }

    fn drive_with(
        opened: &Opened,
        ports: Ports,
        runner: Arc<dyn Runner>,
        mut step: impl FnMut(&mut Stepper) -> Result<Stepped, Word>,
    ) -> Result<Vec<Figure>, Word> {
        let store = ports.record_store.clone();
        let records = &*store;
        unused(opened, records)?;
        append(opened)?;
        let source = setup::source();
        let stepper = Stepper::new(ports, runner);
        let mut stepper = stepper.map_err(|_| Word::Workload)?;
        let (mut finished, mut idle, mut oldest) = (0, 0, 0);
        let (end, mut unread) = (PassKind::Ended(EndCause::Finished), false);
        let mut taken = cursor(records)?.position;
        while finished < ARRIVALS && idle < STALL {
            let stepped = step(&mut stepper)?;
            let finish = matches!(&stepped, Stepped::Passed(pass) if pass.did == end);
            finished += usize::from(finish);
            let at = cursor(records)?.position;
            idle = if finish || at > taken { 0 } else { idle + 1 };
            taken = at;
            unread = stepped == Stepped::Unread;
            let summary = records.pending_event_summary(&source);
            let pending = summary.map_err(|_| Word::Workload)?.oldest();
            let now = records.now().map_err(|_| Word::Workload)?;
            if let Some(at) = pending {
                oldest = now.as_millis().saturating_sub(at.as_millis()).max(oldest);
            }
        }
        if unread {
            return Err(Word::Workload);
        }
        let runs = ended(records)?;
        if finished < ARRIVALS || !drained(opened) {
            return Err(Word::Stalled);
        }
        if oldest == 0 {
            return Err(Word::Reading);
        }
        let age = oldest as f64 / 1_000.0;
        Ok(vec![Figure::Value(age), Figure::Count(runs)])
    }

    /// `drained` returns true where the spool reads the acknowledged position and the last position of
    /// `setup::source()` and the two are equal.
    fn drained(opened: &Opened) -> bool {
        let (source, spool) = (setup::source(), &opened.spool);
        let positions = (spool.acked(&source), spool.last(&source));
        matches!(positions, (Ok(acked), Ok(last)) if acked == last)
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

    pub fn removed(run: &Scratch, compartment: CompartmentId) -> Result<(), Unremoved> {
        let layout =
            Layout::new(run.path()).map_err(|error| Unremoved(Place::Run, error.kind()))?;
        let spool = layout.data().join(SPOOL);
        let mut files: Vec<PathBuf> =
            stores::engine_files(&spool, tod_intake_spool::FILE_NAME).collect();
        files.extend([
            spool.join(tod_intake_spool::LOCK_FILE),
            layout.data().join(SINK),
        ]);
        run.remove(&files, &[spool])?;
        let compartments = [compartment, CompartmentId::of(ScopeId::STORE)];
        run.remove_stores(layout.data(), &compartments)?;
        let var = run.path().join("var");
        run.remove(
            &[],
            &[layout.tod().to_path_buf(), var, run.path().to_path_buf()],
        )
    }

    #[cfg(test)]
    mod tests {
        use std::fs;
        use std::io::ErrorKind;
        use std::os::unix::fs::MetadataExt;

        use crate::stores::Scratch;

        #[test]
        fn a_device_that_ends_after_the_worker_id_fails_the_load() {
            use super::{Load, Word, cursor, line, open_on_host, removed, steps_from};

            let binary = std::env::current_exe().expect("the test binary");
            let case = Scratch::new(binary.parent().unwrap(), "load-worker-draw").unwrap();
            let (run, opened) = open_on_host(case.path()).unwrap();
            let compartment = cursor(&*opened.records).unwrap().compartment;
            let result = steps_from(&opened, std::io::Cursor::new([0; 31]));
            assert_eq!(result, Err(Word::Workload));
            assert_eq!(
                line(Load::Concurrent, &result),
                r#"{"v":1,"load":"concurrent","figures":{},"error":"workload"}"#
            );
            drop(opened);
            removed(&run, compartment).unwrap();
            case.remove(&[], &[case.path().to_owned()]).unwrap();
        }

        #[test]
        fn a_short_setup_draw_returns_workload_and_keeps_the_private_directory() {
            use super::{Load, Word, host_clock, line, set_up_from, within};

            let binary = std::env::current_exe().expect("the test binary");
            let case = Scratch::new(binary.parent().unwrap(), "load-short-draw").unwrap();
            let mut kept = None;
            let result = within(case.path(), |dir| {
                kept = Some(dir.to_owned());
                set_up_from(dir, &host_clock(), std::io::Cursor::new([0; 31]))?;
                Ok(Vec::new())
            });
            assert_eq!(result, Err(Word::Workload));
            assert_eq!(
                line(Load::Concurrent, &result),
                r#"{"v":1,"load":"concurrent","figures":{},"error":"workload"}"#
            );
            let kept = kept.unwrap();
            assert_eq!(fs::symlink_metadata(&kept).unwrap().mode() & 0o7777, 0o700);
            case.remove(&[], &[kept, case.path().to_owned()]).unwrap();
        }

        #[test]
        fn a_name_that_stands_is_refused_and_keeps_its_entry() {
            let binary = std::env::current_exe().expect("the test binary");
            let root = binary.parent().expect("the test binary's directory");
            let case = Scratch::new(root, "load-made").expect("a new scratch directory");
            let dir = case.path().join("tod-1-1");
            super::made(&dir).expect("a new name is made");
            let mode = |dir| fs::symlink_metadata(dir).expect("the name reads").mode() & 0o7777;
            assert_eq!(mode(&dir), 0o700);
            let kept = dir.join("kept");
            fs::write(&kept, b"kept").expect("a file under the directory");
            let again = super::made(&dir).map_err(|error| error.kind());
            assert_eq!(again, Err(ErrorKind::AlreadyExists));
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(fs::read(&kept).expect("the file reads"), b"kept");
            case.remove(&[kept], &[dir, case.path().to_path_buf()])
                .expect("the case's names are removed");
        }

        #[test]
        fn the_set_up_and_the_steps_draw_from_the_prepared_queue_alone() {
            use super::{Load, Record, RecordKind, RecordStore, Word};
            use super::{cursor, host_clock, private, removed, set_up_from, steps_from};

            let device = |draws| (1..=draws).flat_map(u128::to_le_bytes).collect::<Vec<u8>>();
            let drawn = |id: [u8; 16]| u128::from_be_bytes(id) & ((1 << 80) - 1);
            let binary = std::env::current_exe().expect("the test binary");
            let case = Scratch::new(binary.parent().unwrap(), "load-queue-wired").unwrap();
            let dir = private(case.path()).unwrap();
            let run = Scratch::new(&dir, Load::Concurrent.name()).unwrap();
            let setup = std::io::Cursor::new(device(2));
            let opened = set_up_from(run.path(), &host_clock(), setup).unwrap();
            let found = cursor(&*opened.records).unwrap();
            assert_eq!(drawn(found.scope.to_bytes()), 2);

            let draws = 1 + 2 * crate::serve::run::PAGE.get() as u128 * 8;
            let result = steps_from(&opened, std::io::Cursor::new(device(draws)));
            assert_eq!(result, Err(Word::Workload));
            let events = opened.records.scan(RecordKind::Event).unwrap();
            assert!(!events.is_empty());
            for event in &events {
                let Record::Event(event) = event.record() else {
                    panic!("{event:?}");
                };
                assert!((2..=draws).contains(&drawn(event.id.to_bytes())));
            }
            drop(opened);
            removed(&run, found.compartment).unwrap();
            case.remove(&[], &[case.path().to_owned()]).unwrap();
        }

        #[test]
        fn a_top_up_keeps_the_unused_draws_and_a_short_one_leaves_the_queue_as_it_stood() {
            use std::io::{Cursor, Read};

            use super::{Draws, Word};

            let mut device = Cursor::new((1..=63).collect::<Vec<u8>>());
            let (mut draws, mut first) = (Draws::default(), [0; 16]);
            draws.prepare(&mut device, 2).unwrap();
            draws.read_exact(&mut first).unwrap();
            assert_eq!(first.to_vec(), (1..=16).collect::<Vec<u8>>());
            draws.clone().prepare(&mut device, 2).unwrap();
            assert_eq!(draws.prepare(&mut device, 3), Err(Word::Workload));
            let mut left = Vec::new();
            draws.read_to_end(&mut left).unwrap();
            assert_eq!(left, (17..=48).collect::<Vec<u8>>());
        }

        #[test]
        fn a_device_one_byte_short_of_a_steps_draws_ends_the_load_ahead_of_that_step() {
            use super::{Word, cursor, open_on_host, removed, steps_from};

            let binary = std::env::current_exe().expect("the test binary");
            let (worker, step) = (1, 2 * crate::serve::run::PAGE.get() * 8);
            let draws = (1..=(worker + step) as u128).flat_map(u128::to_le_bytes);
            let whole: Vec<u8> = draws.collect();
            for (len, stepped) in [(whole.len() - 1, false), (whole.len(), true)] {
                let case = Scratch::new(binary.parent().unwrap(), "load-step-draws").unwrap();
                let (run, opened) = open_on_host(case.path()).unwrap();
                let ahead = cursor(&*opened.records).unwrap();
                let device = std::io::Cursor::new(whole[..len].to_vec());
                let result = steps_from(&opened, device);
                assert_eq!(result, Err(Word::Workload));
                let behind = cursor(&*opened.records).unwrap();
                assert_eq!(behind.position > ahead.position, stepped);
                drop(opened);
                removed(&run, ahead.compartment).unwrap();
                case.remove(&[], &[case.path().to_owned()]).unwrap();
            }
        }
    }
}
