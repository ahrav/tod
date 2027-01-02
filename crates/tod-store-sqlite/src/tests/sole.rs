use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::record_store::{Expect, RecordKind, RecordStore, Transaction};

use super::{clock, connect, fresh, live, remove, subject};
use crate::{
    At, ErrorClass, FILE_NAME, Mark, Mode, ONE_FORM, Older, OpenError, REFUSED, Shared, Sole,
    SqliteStore, Store, checksum, frame_sum, layout, marked, open_file_as, sidecar, store,
    validate,
};

type Form = Store<Sole>;
macro_rules! shared_form {
    ($($case:item)*) => {};
}
#[allow(clippy::duplicate_mod, reason = "the held cases run in each form")]
#[path = "held.rs"]
mod held;

const FRAME: usize = 4_120;
const PAGE: usize = 4_096;

fn file(dir: &Path, suffix: &str) -> PathBuf {
    sidecar(&dir.join(FILE_NAME), suffix)
}

fn put(draw: u128) -> Transaction {
    Transaction::new().put(subject(draw), Expect::Absent)
}

fn opened<M: Mode>(dir: &Path) -> Store<M> {
    let store = Store::<M>::open_held(dir, clock()).expect("a held open");
    store.fold().expect("the fold");
    store
}

fn count<M: Mode>(store: &Store<M>) -> usize {
    store.scan(RecordKind::Subject).expect("a scan").len()
}

/// The index file that the shared form's recovery makes over a copy of the store's two files.
fn recovered_index(dir: &Path) -> Vec<u8> {
    let [main, log] = ["", "-wal"].map(|end| fs::read(file(dir, end)).expect("a file"));
    let copy = fresh("sole-index");
    drop(Store::<Shared>::create(&copy, clock()).expect("create"));
    lay(&copy, &main, &log);
    let reader = connect(&copy);
    rows(&reader).expect("the recovery");
    let index = fs::read(file(&copy, "-shm")).expect("the index");
    drop(reader);
    remove(&copy);
    index
}

/// The records behind a new open, where bytes `laid` of an older index lay under a live handle at its pass.
fn play<M: Mode>(pass: &str, laid: std::ops::Range<usize>, more: bool) -> usize {
    let dir = fresh("sole-play");
    drop(Store::<M>::create(&dir, clock()).expect("create"));
    let store = opened::<M>(&dir);
    let commit = |draw| store.commit(put(draw)).expect("a synced commit");
    (1..=3).for_each(commit);
    let index = file(&dir, "-shm");
    assert_eq!(index.exists(), !M::SOLE, "an index file");
    let image = || match M::SOLE {
        true => recovered_index(&dir),
        false => fs::read(&index).expect("the live index"),
    };
    let old = image();
    (4..=10).for_each(commit);
    let now = image();
    assert!(old[..136] != now[..136] && old[136..] != now[136..]);
    let mut options = File::options();
    let options = options.write(true).create(true).truncate(false).mode(0o600);
    let index = options.open(&index).expect("the index's name");
    let at = laid.start as u64;
    let bytes = index.write_all_at(&now, 0);
    let bytes = bytes.and_then(|()| index.write_all_at(&old[laid], at));
    bytes.expect("older bytes");
    let mut inner = store.raw();
    let connection = inner.connection.as_mut().expect("a live connection");
    let passed = store::checkpoint(connection, pass, true, None);
    assert!(matches!(passed, Ok(store::Pass::Whole(..))), "{pass}");
    let check = "PRAGMA integrity_check";
    let sound = connection.query_row(check, [], |row| row.get::<_, String>(0));
    assert_eq!(sound.as_deref(), Ok("ok"), "{pass}");
    drop(inner);
    if more {
        commit(11);
    }
    drop((store, index));
    let behind = count(&opened::<M>(&dir));
    remove(&dir);
    behind
}

#[test]
fn older_bytes_of_an_index_file_lose_commits_of_the_shared_form_and_none_of_the_one_owner() {
    fn forms<M: Mode>() -> [usize; 3] {
        [
            play::<M>(store::TRUNCATE, 0..136, false),
            play::<M>("PRAGMA main.wal_checkpoint(FULL)", 0..136, true),
            play::<M>(store::TRUNCATE, 136..1 << 15, false),
        ]
    }
    assert_eq!(forms::<Shared>(), [3, 4, 3], "the shared form");
    assert_eq!(forms::<Sole>(), [10, 11, 10], "the form of one owner");
}

const CHILD: &str = "TOD_STORE_SOLE_CHILD";
const CASE: &str = "tests::sole::another_process_and_the_one_owner_each_wait_for_the_other_s_end";

type Outside = (Child, BufReader<ChildStdout>);

/// The value of `CHILD` for a child of this process: the process's number, and the directory of the store.
fn role(parent: u32, dir: &Path) -> String {
    format!("{parent} {}", dir.display())
}

/// A process that reads the store once in each form, prints the two answers and holds its last connection.
fn outside(dir: &Path) -> (Outside, String) {
    let mut child = Command::new(std::env::current_exe().expect("the test binary"));
    let child = child.args(["--exact", CASE, "--nocapture"]);
    let child = child.env(CHILD, role(std::process::id(), dir));
    let child = child.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = child.spawn().expect("a child");
    let mut output = BufReader::new(child.stdout.take().expect("its output"));
    let mut line = String::new();
    while !line.starts_with("read:") {
        line.clear();
        assert!(
            output.read_line(&mut line).expect("a line") > 0,
            "no answer"
        );
    }
    ((child, output), line.trim_end().to_owned())
}

fn ended((mut child, mut output): Outside) {
    drop(child.stdin.take());
    output
        .read_to_string(&mut String::new())
        .expect("its last lines");
    assert!(child.wait().expect("the child's end").success());
}

#[test]
fn another_process_and_the_one_owner_each_wait_for_the_other_s_end() {
    if let Ok(named) = std::env::var(CHILD) {
        let (_, dir) = named.split_once(' ').expect("a parent and a directory");
        let parent = std::os::unix::process::parent_id();
        assert_eq!(named, role(parent, Path::new(dir)), "this child's parent");
        let read = |mode: &str| {
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
            let main = Path::new(dir).join(FILE_NAME);
            let connection = Connection::open_with_flags(main, flags).expect("no read");
            connection
                .busy_timeout(std::time::Duration::ZERO)
                .expect("no wait");
            let mode = connection.query_row(mode, [], |row| row.get::<_, String>(0));
            mode.expect("the mode");
            let count = "SELECT count(*) FROM record";
            let count = connection.query_row(count, [], |row| row.get::<_, i64>(0));
            (connection, count.map_err(|error| error.sqlite_error_code()))
        };
        let (_, sole) = read("PRAGMA main.locking_mode = EXCLUSIVE");
        let (held, shared) = read("PRAGMA main.locking_mode");
        println!("\nread:{sole:?} {shared:?}");
        std::io::stdin()
            .read_line(&mut String::new())
            .expect("the parent's end");
        return drop(held);
    }
    let busy = "Err(Some(DatabaseBusy))";
    let refused = format!("read:{busy} {busy}");
    let dir = fresh("sole-outside");
    drop(Form::create(&dir, clock()).expect("create"));
    let store = opened::<Sole>(&dir);
    store.commit(put(1)).expect("a commit");
    let beside = |what: &str| {
        let (child, answer) = outside(&dir);
        ended(child);
        assert_eq!(answer, refused, "{what}");
    };
    beside("behind the fold");
    let second = Form::open_held(&dir, clock()).expect("a second handle");
    let third = connect(&dir);
    assert_eq!((count(&second), rows(&third).unwrap().1.len()), (1, 1));
    drop((second, third));
    beside("behind the close of two more handles of this process");
    store.raw().bound = 0;
    store.commit(put(2)).expect("a commit behind a pass");
    beside("behind a pass");
    drop(store);
    let (child, answer) = outside(&dir);
    assert_eq!(answer, "read:Ok(2) Ok(2)", "behind the owner's end");
    let (step, class) = (crate::SET_SYNCHRONOUS, ErrorClass::Busy);
    let began = std::time::Instant::now();
    let held = Form::open_held(&dir, clock()).map(drop);
    let code = rusqlite::ffi::SQLITE_BUSY;
    assert_eq!(held, Err(OpenError::Failed { step, class, code }));
    assert!(began.elapsed() >= crate::BUSY_TIMEOUT, "the whole wait");
    let child = std::cell::Cell::new(Some(child));
    let open = |path: &Path| {
        let child = child.take().expect("one open of the directory");
        std::thread::spawn(|| ended(child));
        File::open(path)
    };
    let older = Older::Held { raises: true };
    let waited = Form::enter_by(&dir, clock(), older, &open, &File::sync_all);
    assert_eq!(count(&waited.expect("the lock comes free")), 2);
    remove(&dir);
}

type Rows = (i64, Vec<(Vec<u8>, i64, Vec<u8>)>);

fn rows(connection: &Connection) -> rusqlite::Result<Rows> {
    let mark = "SELECT clock_mark FROM meta";
    let mark = connection.query_row(mark, [], |row| row.get(0))?;
    let mut all = connection.prepare("SELECT key, version, body FROM record ORDER BY key")?;
    let all = all.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok((mark, all.collect::<Result<_, _>>()?))
}

/// The rows that the engine read at its recovery, the answer of the held look, where `look` holds, or of the fold, and
/// the count of syncs in that step. `fall` runs at 0 ahead of the first reading, at 1 ahead of the recovery and at 2
/// ahead of the judged step.
fn step(
    dir: &Path,
    (look, raises): (bool, bool),
    fall: &dyn Fn(usize),
) -> (Option<Rows>, Result<(), OpenError>, usize) {
    let syncs = Cell::new(0);
    let sync = &|file: &File| {
        syncs.set(syncs.get() + 1);
        file.sync_all()
    };
    let older = Older::Held { raises };
    fall(0);
    if look {
        let main = &file(dir, "");
        let mark = Some(crate::mark(main).expect("the first reading"));
        fall(1);
        let mut connection = open_file_as::<Sole>(main).expect("the store file");
        let read = rows(&connection).ok();
        fall(2);
        let (steps, at) = (layout::STEPS, At { main, mark });
        let judged = validate(&mut connection, steps, older, at, true, sync, None);
        return (read, judged.map(drop), syncs.get());
    }
    let open = |path: &Path| {
        fall(1);
        File::open(path)
    };
    let store = match Form::enter_by(dir, clock(), older, &open, sync) {
        Ok(store) => store,
        Err(error) => return (None, Err(error), syncs.get()),
    };
    let read = rows(live(&store.raw())).ok();
    fall(2);
    syncs.set(0);
    let folded = store.fold_by(sync);
    (read, folded, syncs.get())
}

/// A store's file, and its log at the end of a first filling and at four moments of the next: behind a commit, behind
/// the turned-back batch that spilled past it, behind the commit in the batch's place, and last.
fn moments(name: &str) -> (PathBuf, Vec<u8>, [Vec<u8>; 5]) {
    let dir = fresh(name);
    drop(Store::<Shared>::create(&dir, clock()).expect("create"));
    let writer = connect(&dir);
    let kept = writer.set_db_config(crate::NO_CHECKPOINT, true);
    kept.expect("the close checkpoint is off");
    let fill = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 12) \
                INSERT INTO record (kind, key, version, body) SELECT 200, \
                CAST(printf('%016d', (SELECT count(*) FROM record) + i) AS BLOB), 1, \
                CAST(printf('%0900d', (SELECT clock_mark FROM meta) + i) AS BLOB) FROM n;";
    let mark = "UPDATE meta SET clock_mark = clock_mark + 1000;";
    let acts = [
        format!("{fill}{fill}{mark}{fill}{mark} PRAGMA wal_checkpoint(RESTART);"),
        format!("{fill}{mark}"),
        format!("PRAGMA cache_size = 1; BEGIN; {fill}{fill} ROLLBACK; PRAGMA cache_size = 99;"),
        mark.to_owned(),
        format!("{fill}{mark}{mark}"),
    ];
    let logs = acts.map(|act| {
        writer.execute_batch(&act).expect("an act");
        fs::read(file(&dir, "-wal")).expect("the log")
    });
    drop(writer);
    let main = fs::read(file(&dir, "")).expect("the store file");
    (dir, main, logs)
}

/// Lays both files and answers the mark of the log.
fn lay(dir: &Path, main: &[u8], log: &[u8]) -> Mark {
    for (suffix, bytes) in [("", main), ("-wal", log), ("-shm", &[])] {
        let mut options = File::options();
        let options = options.write(true).create(true).truncate(true).mode(0o600);
        let laid = options.open(file(dir, suffix));
        laid.and_then(|mut file| file.write_all(bytes))
            .expect("a file is laid");
    }
    marked(&File::open(file(dir, "-wal")).expect("the log")).expect("a reading")
}

fn write_over(dir: &Path, bytes: &[u8], at: usize) {
    let log = File::options().write(true).open(file(dir, "-wal"));
    let written = log.and_then(|log| log.write_all_at(bytes, at as u64));
    written.expect("bytes of the log");
}

/// The eight bytes at `at` of `frame` under which its sum, from `before`, is `after`.
fn cancelling(frame: &[u8], at: usize, before: [u32; 2], after: [u32; 2]) -> [u8; 8] {
    let word = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().expect("four bytes"));
    let [mut one, mut two] = after;
    for pair in frame[at + 8..].rchunks_exact(8) {
        two = two.wrapping_sub(word(&pair[4..])).wrapping_sub(one);
        one = one.wrapping_sub(word(&pair[..4])).wrapping_sub(two);
    }
    let sum = checksum(checksum(before, &frame[..8], false), &frame[24..at], false);
    let first = one.wrapping_sub(sum[0]).wrapping_sub(sum[1]);
    let second = two.wrapping_sub(sum[1]).wrapping_sub(one);
    (u64::from(first) | u64::from(second) << 32).to_le_bytes()
}

/// The frame at `at` with one bit at `bit` changed, under the sum that it then has, and the sum ahead of it.
fn other_frame(log: &[u8], at: usize, bit: usize) -> ([u32; 2], Vec<u8>) {
    let word = |at: usize| u32::from_be_bytes(log[at..at + 4].try_into().expect("a word"));
    let before = [16, 20].map(|stored| word(at - FRAME + stored));
    let mut frame = log[at..at + FRAME].to_vec();
    frame[bit] ^= 1;
    let sum = frame_sum(before, &frame, false).map(u32::to_be_bytes);
    frame[16..24].copy_from_slice(&sum.concat());
    (before, frame)
}

#[test]
fn a_log_that_falls_back_behind_the_first_reading_is_refused_with_both_files_untouched() {
    let (dir, main, logs) = moments("sole-falls");
    let [_, _, spilled, over, last] = &logs;
    let place = |frame: u32| 32 + (frame as usize - 1) * FRAME;
    let (short, long) = (lay(&dir, &main, over), lay(&dir, &main, last));
    assert!(last[3] & 1 == 0 && long.0 > 8, "little-endian words");
    let at = place(short.0);
    let spill = spilled[at..at + FRAME].to_vec();
    assert!(spill[8..16] == short.1 && spill[..] != over[at..at + FRAME]);
    // The last frame spans two pages. Its first page falls to another frame that chains, its second one cancels the
    // change in the reckoned sum.
    let at = place(long.0);
    let cut = at.next_multiple_of(PAGE) - at;
    let (before, frame) = other_frame(last, at, 1_000);
    let cancel = cancelling(&frame, cut, before, long.2).to_vec();
    let (first, unsealed) = (frame[..cut].to_vec(), vec![0; 16]);
    let cancels = cancelling(&frame, 1_008, before, long.2);
    let other_row = [&frame[1_000..1_008], &cancels].concat();
    // A log whose last commit fails at one byte, and one of other salts whose first frame fails.
    let (mut cut_off, mut unnamed) = (last.clone(), last.clone());
    cut_off[at + 2_000] ^= 1;
    (unnamed[16], unnamed[2_000]) = (last[16] ^ 1, last[2_000] ^ 1);
    let sum = checksum([0, 0], &unnamed[..24], false).map(u32::to_be_bytes);
    unnamed[24..32].copy_from_slice(&sum.concat());
    let behind = OpenError::CommitsBehindFailingFrame;
    let cases = [
        (
            "a spilled frame in the last one's place",
            over,
            vec![(2, place(short.0), spill)],
            REFUSED,
        ),
        (
            "another last frame ahead of the recovery",
            last,
            vec![(1, at, first.clone())],
            REFUSED,
        ),
        (
            "another last frame of the same number",
            last,
            vec![(2, at, first.clone())],
            REFUSED,
        ),
        (
            "two pages at two moments",
            last,
            vec![(1, at, first), (2, at + cut, cancel)],
            REFUSED,
        ),
        (
            "a middle frame's salts and sum",
            last,
            vec![(1, place(2) + 8, unsealed.clone())],
            REFUSED,
        ),
        (
            "a middle frame's salts and sum behind the recovery",
            last,
            vec![(2, place(2) + 8, unsealed)],
            REFUSED,
        ),
        (
            "another row under each sum",
            last,
            vec![(2, at + 1_000, other_row)],
            REFUSED,
        ),
        (
            "a commit that turns whole behind the recovery",
            &cut_off,
            vec![(2, at + 2_000, vec![last[at + 2_000]])],
            behind.clone(),
        ),
        (
            "another header ahead of the recovery, no frame admitted",
            &unnamed,
            vec![(1, 0, last[..32].to_vec())],
            behind,
        ),
    ];
    for (what, log, falls, refusal) in cases {
        for road in [(true, true), (true, false), (false, true), (false, false)] {
            lay(&dir, &main, log);
            let (_, answer, syncs) = step(&dir, road, &|_| ());
            let folds = usize::from(!road.0);
            assert_eq!(answer, Ok(()), "{what}: no fall");
            assert_eq!(syncs.min(1), folds, "{what}: a fold syncs the log");
            lay(&dir, &main, log);
            let left = RefCell::new(log.clone());
            let fall = |moment| {
                let now = falls.iter().filter(|(at, ..)| *at == moment);
                for (_, at, bytes) in now {
                    write_over(&dir, bytes, *at);
                    left.borrow_mut()[*at..at + bytes.len()].copy_from_slice(bytes);
                }
            };
            let (_, answer, syncs) = step(&dir, road, &fall);
            assert_eq!(answer, Err(refusal.clone()), "{what}: {road:?}");
            assert_eq!(syncs, 0, "{what}: {road:?}: no sync");
            let stands = [("", &main), ("-wal", &*left.borrow())];
            let same = |(end, bytes)| fs::read(file(&dir, end)).ok().as_ref() == Some(bytes);
            assert!(stands.into_iter().all(same), "{what}: {road:?}");
        }
    }
    remove(&dir);
}

/// Ahead of each sync a fold refuses a log whose header fell to other salts or to another page size, where a later page
/// hides it from the sum.
#[test]
fn a_log_of_other_salts_under_the_same_sum_is_refused_ahead_of_each_sync() {
    let (dir, main, logs) = moments("sole-salts");
    for (at, bits) in [(16, 1), (10, 0x30)] {
        let (frames, _, sum, _) = lay(&dir, &main, &logs[4]);
        let mut head = logs[4][..32].to_vec();
        let (ahead, last) = logs[4][32..].split_at((frames as usize - 1) * FRAME);
        head[at] ^= bits;
        let other = checksum([0, 0], &head[..24], false);
        head[24..].copy_from_slice(&other.map(u32::to_be_bytes).concat());
        let chain = |sum, each: &[u8]| frame_sum(sum, each, false);
        let before = ahead.chunks(FRAME).fold(other, chain);
        let hides = cancelling(&last[..FRAME], 1_000, before, sum);
        let store = Form::open_held(&dir, clock()).expect("a held handle");
        write_over(&dir, &head, 0);
        write_over(&dir, &hides, 32 + ahead.len() + 1_000);
        let refused = store.fold_by(&|_| panic!("a sync ahead of the refusal"));
        assert_eq!(refused, Err(REFUSED), "byte {at} of the header");
    }
    remove(&dir);
}

/// A page that falls back twice is no history of this case: each drawn page takes one older image at one moment.
#[test]
fn where_the_step_passes_the_rows_behind_it_are_those_of_the_recovery_in_400_drawn_histories() {
    let (dir, main, logs) = moments("sole-drawn");
    let live = &logs[4];
    let last = lay(&dir, &main, live).0 as usize;
    let sealed = (32 + (last - 1) * FRAME + 16) / PAGE;
    let mut state = 788_u64;
    let mut draw = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % below as u64).expect("a small draw")
    };
    let mut ended = [[0; 2]; 3];
    for history in 0..400 {
        let mut pages = match history % 5 {
            0 => vec![sealed],
            1 => vec![sealed, draw(live.len() / PAGE)],
            2 => vec![0],
            3 => vec![0, draw(live.len() / PAGE)],
            _ => (0..=sealed)
                .filter(|page| [0, sealed].contains(page) || draw(3) == 0)
                .collect(),
        };
        pages.dedup();
        let still = history % 4 == 0;
        let falls = pages.into_iter().map(|page| {
            let (at, older) = (page * PAGE, logs.get(draw(5)).filter(|log| *log != live));
            let mut bytes = older.map_or(vec![], |log| log[at.min(log.len())..].to_vec());
            bytes.resize(PAGE.min(live.len() - at), 0);
            (if still { 0 } else { draw(3) }, at, bytes)
        });
        let falls: Vec<_> = falls.collect();
        let (fell, left) = (Cell::new(0), RefCell::new(live.clone()));
        let fall = |moment| {
            let now = falls.iter().filter(|(at, ..)| *at == moment);
            for (_, at, bytes) in now {
                write_over(&dir, bytes, *at);
                left.borrow_mut()[*at..at + bytes.len()].copy_from_slice(bytes);
                fell.set(moment);
            }
        };
        let raises = draw(2) == 0;
        lay(&dir, &main, live);
        let (read, answer, syncs) = step(&dir, (false, raises), &fall);
        ended[fell.get()][usize::from(answer.is_ok())] += 1;
        if answer.is_ok() {
            let behind = rows(&connect(&dir)).expect("the rows behind the step");
            assert_eq!(Some(behind), read, "history {history}");
        } else {
            let stands = ["", "-wal"].map(|end| fs::read(file(&dir, end)).expect("a file"));
            let same = stands[0] == main && stands[1] == *left.borrow();
            assert!(same && syncs == 0, "history {history}: both files");
        }
        if still {
            lay(&dir, &main, live);
            fall(0);
            let shared = Store::<Shared>::open_held(&dir, clock()).and_then(|store| store.fold());
            assert_eq!(answer, shared, "history {history}: one image, two forms");
        }
    }
    assert!(ended.iter().flatten().all(|ends| *ends > 0), "{ended:?}");
    remove(&dir);
}

/// The store is of layout 1 at the current form level, and its log holds three commits.
#[test]
fn a_last_frame_that_falls_ahead_of_a_layout_step_is_refused_ahead_of_the_step_s_commit() {
    let dir = fresh("sole-layout");
    drop(Store::<Shared>::create(&dir, clock()).expect("create"));
    lay(&dir, &[], &[]);
    let writer = connect(&dir);
    let kept = writer.set_db_config(crate::NO_CHECKPOINT, true);
    kept.expect("the close checkpoint is off");
    writer
        .execute_batch("PRAGMA journal_mode = WAL")
        .expect("a log");
    let begun = rusqlite::TransactionBehavior::Immediate;
    let made = crate::transaction(&writer, begun, "layout 1", |guard| {
        layout::apply(guard, &layout::STEPS[..1], 0).map_err(OpenError::engine("layout 1"))
    });
    made.expect("layout 1");
    let marks = "UPDATE meta SET clock_mark = 1; UPDATE meta SET clock_mark = 2";
    writer.execute_batch(marks).expect("two commits");
    drop(writer);
    let [main, log] = ["", "-wal"].map(|end| fs::read(file(&dir, end)).expect("a file"));
    let mark = lay(&dir, &main, &log);
    let (_, answer, _) = step(&dir, (false, true), &|_| ());
    assert_eq!(answer, Ok(()), "no fall");
    let at = 32 + (mark.0 as usize - 1) * FRAME;
    let (_, frame) = other_frame(&log, at, 2_000);
    lay(&dir, &main, &log);
    let fall = |moment| {
        if moment == 2 {
            write_over(&dir, &frame, at);
        }
    };
    let (_, answer, syncs) = step(&dir, (false, true), &fall);
    assert_eq!((answer, syncs), (Err(REFUSED), 0));
    let fallen = [&log[..at], &frame].concat();
    let stands = ["", "-wal"].map(|end| fs::read(file(&dir, end)).expect("a file"));
    assert!(stands == [main, fallen], "both files");
    remove(&dir);
}

#[test]
fn a_mark_takes_an_error_of_the_log_for_no_empty_log_and_a_short_log_for_one() {
    let (dir, main, logs) = moments("sole-unread");
    lay(&dir, &main, &logs[4]);
    let writes = File::options().write(true).open(file(&dir, "-wal"));
    let read = marked(&writes.expect("the log for writes alone"));
    assert_eq!(read.map_err(|error| error.raw_os_error()), Err(Some(9)));
    let short = lay(&dir, &main, &logs[4][..31]);
    assert_eq!(short, Mark::default(), "31 bytes");
    remove(&dir);
}

#[test]
fn beside_another_connection_of_this_process_the_first_handle_of_the_one_owner_is_refused() {
    let dir = fresh("sole-beside");
    drop(Form::create(&dir, clock()).expect("create"));
    let (main, index) = (file(&dir, ""), file(&dir, "-shm"));
    let refused = || {
        let held = Form::open_held(&dir, clock()).map(drop);
        assert_eq!(held, Err(OpenError::setting(ONE_FORM)));
    };
    let other = connect(&dir);
    refused();
    let mark = other.execute_batch("UPDATE meta SET clock_mark = 788");
    mark.expect("a commit");
    refused();
    fs::remove_file(&index).expect("the index's name goes");
    refused();
    assert_eq!(rows(&other).expect("the other connection reads").0, 788);
    drop(other);
    let own = open_file_as::<Sole>(&main).expect("a connection of the owner's file system");
    assert_eq!(rows(&own).expect("its recovery").0, 788);
    refused();
    drop(own);
    let owner = opened::<Sole>(&dir);
    let other = connect(&dir);
    drop(owner);
    assert_eq!(rows(&other).expect("a first read behind the owner").0, 788);
    refused();
    drop(other);
    let mut options = File::options();
    let earlier = options.write(true).create(true).truncate(true).mode(0o600);
    earlier
        .open(&index)
        .expect("an index file of an earlier build");
    let unused = File::open(&index).expect("a descriptor on it");
    let owner = opened::<Sole>(&dir);
    let (child, answer) = outside(&dir);
    ended(child);
    let busy = "Err(Some(DatabaseBusy))";
    assert_eq!(answer, format!("read:{busy} {busy}"));
    drop((owner, unused));
    remove(&dir);
}

#[test]
fn the_handles_of_one_process_on_a_file_are_of_one_form() {
    let dir = fresh("sole-forms");
    drop(Form::create(&dir, clock()).expect("create"));
    let refusal = Err(OpenError::setting(ONE_FORM));
    let owner = opened::<Sole>(&dir);
    for held in [SqliteStore::open, SqliteStore::open_held] {
        assert_eq!(held(&dir, clock()).map(drop), refusal);
    }
    let adopted = SqliteStore::from_connection(connect(&dir), clock());
    assert_eq!(adopted.map(drop), refusal);
    drop(owner);
    let shared = SqliteStore::open(&dir, clock()).expect("the shared form");
    let second = SqliteStore::open(&dir, clock()).expect("a second one");
    assert_eq!(Form::open_held(&dir, clock()).map(drop), refusal);
    drop((shared, second));
    assert_eq!(count(&opened::<Sole>(&dir)), 0);
    remove(&dir);
}

#[test]
fn a_further_handle_of_this_process_waits_for_the_first_use_step_of_the_first_one() {
    let (dir, main, logs) = moments("sole-further");
    let mark = lay(&dir, &main, &logs[4]);
    let further = || Form::open_held(&dir, clock()).map(drop);
    let refusal = Err(OpenError::setting(ONE_FORM));
    let first = Form::open_held(&dir, clock()).expect("the first handle");
    assert_eq!(further(), refusal, "ahead of its fold");
    write_over(&dir, &[0xff; 8], 32 + (mark.0 as usize - 1) * FRAME + 16);
    let stands = || ["", "-wal"].map(|end| fs::read(file(&dir, end)).expect("a file"));
    let fallen = stands();
    assert_eq!(first.fold(), Err(REFUSED));
    let again = Form::open_held(&dir, clock()).expect("a handle beside the failed one");
    assert_eq!(further(), refusal, "ahead of the next one's fold");
    assert!(stands() == fallen, "both files");
    again.fold().expect("the step over the shorter log");
    let further = opened::<Sole>(&dir);
    assert_eq!(rows(live(&further.raw())), rows(live(&again.raw())));
    further.commit(put(1)).expect("a commit");
    drop((first, again, further));
    remove(&dir);
}
