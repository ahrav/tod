use std::cell::Cell;
use std::fs::{self, File};
use std::ops::Range;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::functions::{Aggregate, Context, FunctionFlags};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, params};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, MAX_BODY_LEN, Position, Timestamp};

use super::scratch::Scratch;
use super::{
    BASE, NOW, PROBED, READ_LOCKED, REFUSAL, arrival, at, case, counting, files, index_of, log_of,
    once, other, positioned, recorded, set_len, source, stepped, summed, synced,
};
use crate::{
    FILE_NAME, HOLD, IntakeSpool, OpenError, Positions, Share, Source, compare, index_header,
    rewrite, told, walk,
};

impl From<u64> for Source<'_> {
    fn from(frame: u64) -> Self {
        let read = &|| {
            Ok(Some(Positions {
                root: 0,
                base: 0,
                admitted: 0,
            }))
        };
        Self { frame, read }
    }
}

const FRAME: usize = 4_120;
const PAGE_BYTE: usize = 124;
const STORED_SUM: usize = 16;
const LONG: usize = 460_000;
const REFUSED: OpenError = OpenError::CommitsBehindFailingFrame;

fn place(frame: usize) -> usize {
    32 + frame * FRAME
}

fn payload(bytes: usize) -> Arrival {
    let key = DeliveryKey::new("payload").expect("a valid key");
    let kind = EventKind::new("failure-bundle").expect("a valid kind");
    Arrival::new(key, kind, Vec::new(), vec![7; bytes])
}

/// `Kill::of` snapshots the spool's files after `acts`, before it drops the handle.
struct Kill {
    case: Scratch,
    dir: PathBuf,
    main: Vec<u8>,
    index: Vec<u8>,
    earlier: Vec<u8>,
    log: Vec<u8>,
    root: u32,
    ends: Vec<usize>,
    acts: &'static str,
    drained: u64,
}

impl Kill {
    fn of(anew: bool, acts: &'static str) -> Self {
        const EARLIER: u64 = 80;
        let mut case = case("failing-frame");
        let dir = case.spool("spool");
        let handle = IntakeSpool::create_sole(&dir, Timestamp::from_millis(NOW));
        let mut handle = handle.expect("create");
        let name = source("producer");
        let drained = if anew { EARLIER } else { 0 };
        for before in 0..drained {
            handle.threshold = if before + 1 == EARLIER { 1 } else { u64::MAX };
            let appended = handle.append(&name, &arrival("earlier"));
            appended.expect("an append of an earlier filling");
        }
        handle.threshold = u64::MAX;
        let earlier = fs::read(log_of(&dir)).expect("read the log");
        let (mut acked, mut ends) = (BASE, Vec::new());
        for act in acts.chars() {
            let done = match act {
                'a' => handle.append(&name, &arrival("small")),
                'b' => handle.append(&source("second"), &arrival("small")),
                'A' => handle.append(&name, &payload(12_000)),
                'L' => handle.append(&name, &payload(LONG)),
                'M' => handle.append(&name, &payload(MAX_BODY_LEN)),
                _ => {
                    acked += 1;
                    handle.ack(&name, at(acked)).map(|()| at(acked))
                }
            };
            done.expect("an act of the case");
            let main = dir.join(FILE_NAME);
            let share = Share::take(&main);
            let header = index_header(share.as_ref(), &main).expect("the index's header");
            let frames = u32::from_ne_bytes(*header[16..].first_chunk().expect("a word"));
            ends.push(usize::try_from(frames).expect("a frame count"));
        }
        let kept = handle.lock();
        let sql = "SELECT rootpage FROM sqlite_schema WHERE name = 'source'";
        let connection = kept.as_ref().expect("a live connection");
        let root = connection.query_row(sql, [], |row| row.get(0));
        let root = root.expect("read the positions' root page");
        drop(kept);
        let ((main, log), index) = (files(&dir), fs::read(index_of(&dir)));
        let index = index.expect("read the index");
        drop(handle);
        let end = place(*ends.last().expect("an act"));
        assert_eq!(log.len() > end, anew, "an earlier filling behind the log");
        assert!(ends[0] <= 10, "the first act opens the filling");
        Self {
            case,
            dir,
            main,
            index,
            earlier,
            log,
            root,
            ends,
            acts,
            drained,
        }
    }

    fn span(&self, act: usize) -> Range<usize> {
        let start = if act == 0 { 0 } else { self.ends[act - 1] };
        start..self.ends[act]
    }

    fn lay_over(&self, log: &mut Vec<u8>, bytes: Range<usize>) {
        log.resize(log.len().max(bytes.end), 0);
        log[bytes.clone()].copy_from_slice(&self.log[bytes]);
    }

    fn ahead(&self, act: usize) -> Vec<u8> {
        let mut log = self.earlier.clone();
        self.lay_over(&mut log, 0..place(self.span(act).start));
        log
    }

    fn stood(&self, mut log: Vec<u8>) -> Vec<u8> {
        log.resize(self.log.len(), 0);
        log
    }

    fn log_file(&self) -> File {
        let mut file = File::options();
        let file = file.read(true).write(true).open(log_of(&self.dir));
        file.expect("open the log")
    }

    fn positions(&self, admitted: u64) -> impl Fn() -> Result<Option<Positions>, OpenError> {
        let (root, base, admitted) = (self.root, BASE.cast_signed(), admitted.cast_signed());
        move || {
            Ok(Some(Positions {
                root,
                base,
                admitted,
            }))
        }
    }

    fn changed(&self, byte: usize) -> Vec<u8> {
        let mut log = self.log.clone();
        log[byte] ^= 1;
        log
    }

    fn holds_root(&self, frame: usize) -> bool {
        self.log[place(frame)..place(frame) + 4] == self.root.to_be_bytes()
    }

    fn marked(&self, frame: usize) -> bool {
        self.log[place(frame) + 4..place(frame) + 8] != [0; 4]
    }

    fn untold(&self, act: usize, frame: usize) -> bool {
        let append = self.acts.as_bytes()[act] != b'k';
        append && (self.holds_root(frame) || frame + 1 == self.span(act).end)
    }

    fn lay(&self, log: &[u8]) {
        let files = [
            (self.dir.join(FILE_NAME), self.main.as_slice()),
            (log_of(&self.dir), log),
            (index_of(&self.dir), &self.index),
        ];
        for (path, bytes) in files {
            let mut file = File::options();
            let file = file.write(true).create(true).truncate(true).mode(0o600);
            let file = file.open(path).expect("open a file of the image");
            file.write_all_at(bytes, 0).expect("write the image");
        }
    }

    #[track_caller]
    fn refuses(&self, log: &[u8], what: &str) {
        self.answers(log, &REFUSED, what);
    }

    #[track_caller]
    fn refuses_with_no_act(&self, log: &[u8], what: &str) {
        self.refuses(log, what);
        for sole in [false, true] {
            self.lay(log);
            let (checkpoints, syncs) = (Arc::new(AtomicU64::new(0)), Cell::new(0));
            let sync = |file: &File| {
                let log = synced(file, &self.dir).0 == "log";
                syncs.set(syncs.get() + u64::from(log));
                file.sync_all()
            };
            let answer = IntakeSpool::enter_as(
                sole,
                &self.dir,
                counting(&checkpoints, false),
                |dir| File::open(dir),
                &sync,
                std::time::Instant::now,
                |_, _| false,
            );
            assert_eq!(answer.map(drop), Err(REFUSED), "{what}; sole: {sole}");
            let acts = (syncs.get(), checkpoints.load(Ordering::Relaxed));
            assert_eq!(acts, (0, 0), "syncs and checkpoints: {what}; sole: {sole}");
            let kept = files(&self.dir) == (self.main.clone(), log.to_vec());
            assert!(kept, "both files: {what}; sole: {sole}");
        }
    }

    #[track_caller]
    fn answers(&self, log: &[u8], refusal: &OpenError, what: &str) {
        self.lay(log);
        for open in [IntakeSpool::open, IntakeSpool::open_sole] {
            drop(positioned());
            let answer = open(&self.dir).map(drop);
            assert_eq!(answer.as_ref(), Err(refusal), "{what}");
            let wrote = positioned().iter().any(|call| call.0 == "write");
            assert!(!wrote, "no write of the log ahead of the refusal: {what}");
            let (main, kept) = files(&self.dir);
            assert!(main == self.main, "the spool file keeps its bytes: {what}");
            assert!(kept == log, "the log keeps its bytes: {what}");
        }
    }

    fn kept(&self, log: &[u8]) -> usize {
        let stands = |act: &usize| {
            let bytes = place(self.span(*act).start)..place(self.span(*act).end);
            log.get(bytes.clone()) == Some(&self.log[bytes])
        };
        (0..self.acts.len()).take_while(stands).count()
    }

    fn blocks(&self, frames: &Range<usize>, stood: &[u8]) -> Vec<Range<usize>> {
        let (start, end) = (place(frames.start), place(frames.end));
        let differs = |bytes: Range<usize>| self.log[bytes.clone()] != stood[bytes];
        let mut blocks = Vec::new();
        for unit in [512, 4_096] {
            let ahead = blocks.len();
            for block in start / unit..end.div_ceil(unit) {
                let lost = (block * unit).max(start)..((block + 1) * unit).min(end);
                let spans = |edge: usize| {
                    lost.start < edge
                        && edge + 24 <= lost.end
                        && differs(lost.start..edge)
                        && differs(edge..edge + 24)
                };
                if (frames.start + 1..frames.end).map(place).any(spans) {
                    blocks.push(lost);
                }
            }
            assert!(blocks.len() > ahead, "{unit} bytes over two frames");
        }
        blocks
    }

    #[track_caller]
    fn opens(&self, log: &[u8], kept: usize, what: &str) {
        for open in [IntakeSpool::open, IntakeSpool::open_sole] {
            self.lay(log);
            let handle = open(&self.dir);
            let handle = handle.unwrap_or_else(|error| panic!("{what}: {error}"));
            let count = |act| self.acts[..kept].matches(act).count() as u64;
            let (second, acked) = (count('b'), count('k'));
            let last = self.drained + kept as u64 - second - acked;
            let name = source("producer");
            assert_eq!(
                (handle.last(&name), handle.acked(&name)),
                (Ok(at(BASE + last)), Ok(at(BASE + acked))),
                "the last and the acknowledged position: {what}"
            );
            let other = source("second");
            assert_eq!(handle.last(&other), Ok(at(BASE + second)), "{what}");
            assert_eq!(handle.acked(&other), Ok(at(BASE)), "{what}");
            let producer = std::iter::repeat_n('e', self.drained as usize)
                .chain(
                    self.acts[..kept]
                        .chars()
                        .filter(|act| !matches!(act, 'b' | 'k')),
                )
                .skip(acked as usize)
                .map(|act| match act {
                    'e' => arrival("earlier"),
                    'a' => arrival("small"),
                    'A' => payload(12_000),
                    'L' => payload(LONG),
                    'M' => payload(MAX_BODY_LEN),
                    _ => unreachable!(),
                });
            let batch = handle.read(&name, Position::START, 1_000).expect("read");
            assert!(
                producer.eq(batch.arrivals().iter().cloned()),
                "producer: {what}"
            );
            let batch = handle.read(&other, Position::START, 1_000).expect("read");
            let expected = std::iter::repeat_with(|| arrival("small")).take(second as usize);
            assert!(
                expected.eq(batch.arrivals().iter().cloned()),
                "second: {what}"
            );
        }
    }
}

#[test]
fn a_page_byte_in_an_append_that_the_spool_alone_holds_is_refused() {
    const SIXTY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    for anew in [false, true] {
        let kill = Kill::of(anew, SIXTY);
        let middle = kill.ends[SIXTY.len() - 1] / 2;
        let log = kill.changed(place(middle) + PAGE_BYTE);
        kill.refuses(&log, &format!("frame {middle}; anew: {anew}"));
        kill.opens(&kill.log, SIXTY.len(), "the log as the kill left it");
        kill.case.remove();
    }
}

#[test]
fn a_stored_sum_byte_in_the_append_ahead_of_the_last_is_refused() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aaa");
        let last = kill.span(1).end - 1;
        assert!(kill.marked(last), "the append's last frame");
        let log = kill.changed(place(last) + STORED_SUM);
        kill.refuses(&log, &format!("frame {last}; anew: {anew}"));
        kill.case.remove();
    }
}

#[test]
fn two_appends_told_behind_a_failing_frame_are_refused_and_fewer_are_a_stated_limit() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aaaa");
        let last = |act: usize| kill.span(act).end - 1;
        let root = |act: usize| {
            let root = kill.span(act).find(|frame| kill.holds_root(*frame));
            root.expect("the positions' frame")
        };
        let mut unmarked = kill.log.clone();
        unmarked[place(last(2)) + 4..place(last(2)) + 8].fill(0);
        kill.refuses(&unmarked, &format!("a mark field of zero; anew: {anew}"));
        let changed = |frame: &dyn Fn(usize) -> usize| {
            let mut log = kill.log.clone();
            for act in 1..4 {
                log[place(frame(act)) + PAGE_BYTE] ^= 1;
            }
            log
        };
        kill.refuses(
            &changed(&last),
            &format!("three marked frames; anew: {anew}"),
        );
        let what = format!("three frames of the positions' page; anew: {anew}");
        kill.opens(&changed(&root), 1, &what);
        let stood = kill.stood(kill.earlier.clone());
        let block = place(kill.span(3).start) / 4_096 * 4_096;
        for lost in [&[0; 4_096][..], &stood[block..block + 4_096]] {
            let mut log = kill.log.clone();
            log[block..block + 4_096].copy_from_slice(lost);
            let what = format!("a lost block between the last two; anew: {anew}");
            kill.opens(&log, 2, &what);
        }
        kill.case.remove();
    }
}

#[test]
fn a_page_byte_in_an_append_ahead_of_a_part_of_the_next_one_is_refused() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aaaA");
        let next = kill.span(3);
        let root = next.clone().find(|frame| kill.holds_root(*frame));
        let told = root.expect("the positions' frame") + 1;
        assert!(told < next.end - 1, "frames behind the positions' frame");
        for written in next.start..next.end {
            let mut part = kill.ahead(3);
            kill.lay_over(&mut part, place(next.start)..place(written));
            for frame in kill.span(2) {
                let mut log = part.clone();
                log[place(frame) + PAGE_BYTE] ^= 1;
                let what = format!("{written} frames, frame {frame}; anew: {anew}");
                if written == next.start || (written < told && kill.untold(2, frame)) {
                    kill.opens(&log, 2, &format!("a stated limit: {what}"));
                } else {
                    kill.refuses(&log, &what);
                }
            }
        }
        kill.case.remove();
    }
}

#[test]
fn a_whole_frame_of_the_next_append_refuses_the_open_and_a_part_of_one_does_not() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aaaA");
        let (append, next) = (kill.span(2), kill.span(3).start);
        assert!(
            !kill.holds_root(next),
            "a frame ahead of the positions' one"
        );
        let between = append.start + 1;
        assert!(between < append.end - 1, "a frame ahead of the last");
        assert!(!kill.holds_root(between), "another page's frame");
        for (bytes, refused) in [(0, false), (24, false), (FRAME / 2, false), (FRAME, true)] {
            let mut log = kill.ahead(3);
            kill.lay_over(&mut log, place(next)..place(next) + bytes);
            log[place(between) + PAGE_BYTE] ^= 1;
            let whole = log.get(place(next)..place(next + 1));
            let whole = whole == Some(&kill.log[place(next)..place(next + 1)]);
            assert_eq!(whole, refused, "{bytes} bytes of the frame");
            let what = format!("{bytes} bytes; anew: {anew}");
            if refused {
                kill.refuses(&log, &what);
            } else {
                kill.opens(&log, 2, &what);
            }
        }
        kill.case.remove();
    }
}

#[test]
fn a_page_byte_in_an_append_ahead_of_one_acknowledgement_is_refused() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aak");
        let roots = kill.span(1).filter(|frame| kill.holds_root(*frame));
        assert_eq!(roots.count(), 1, "one frame of the positions' page");
        for frame in kill.span(1) {
            let log = kill.changed(place(frame) + PAGE_BYTE);
            let what = format!("frame {frame}; anew: {anew}");
            if kill.holds_root(frame) {
                kill.opens(&log, 1, &format!("a stated limit: {what}"));
            } else {
                kill.refuses(&log, &what);
            }
        }
        kill.case.remove();
        let kill = Kill::of(anew, "aaakkk");
        for frame in kill.span(2) {
            let log = kill.changed(place(frame) + PAGE_BYTE);
            kill.refuses(&log, &format!("three behind frame {frame}; anew: {anew}"));
        }
        kill.case.remove();
    }
}

#[test]
fn each_part_of_an_append_in_flight_opens() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aaA");
        let (frames, ahead) = (kill.span(2), kill.ahead(2));
        assert!((4..=8).contains(&frames.len()), "{frames:?}");
        let mut between = frames.start + 1..frames.end - 2;
        let stale = |frame| ahead.get(place(frame) + 4..place(frame) + 8);
        let marks = between.any(|frame| stale(frame).is_some_and(|mark| mark != [0; 4]));
        assert_eq!(marks, anew, "an earlier mark stands inside the append");
        for written in 0..1_u32 << frames.len() {
            let mut log = ahead.clone();
            for (bit, frame) in frames.clone().enumerate() {
                if written >> bit & 1 == 1 {
                    kill.lay_over(&mut log, place(frame)..place(frame + 1));
                }
            }
            let kept = 2 + usize::from(written + 1 == 1 << frames.len());
            kill.opens(&log, kept, &format!("frames {written:b}; anew: {anew}"));
        }
        let cut = &kill.log[..place(frames.end - 1) + 2_000];
        kill.opens(cut, 2, "a log cut inside its last frame");
        let stood = kill.stood(ahead);
        for lost in kill.blocks(&frames, &stood) {
            let mut log = kill.log.clone();
            log[lost.clone()].copy_from_slice(&stood[lost.clone()]);
            kill.opens(&log, 2, &format!("a lost block {lost:?}; anew: {anew}"));
        }
        kill.case.remove();
    }
}

fn every_tail_opens(anew: bool, acts: &'static str) {
    let bytes = |frames: Range<usize>| place(frames.start)..place(frames.end);
    let kill = Kill::of(anew, acts);
    let first = acts.find('k').expect("an acknowledgement");
    let stood = kill.stood(kill.ahead(first));
    let mut tails = Vec::new();
    for written in 0..8 {
        let lost = (0..3).filter(|act| written >> act & 1 == 0);
        tails.push(lost.map(|act| bytes(kill.span(first + act))).collect());
    }
    for frame in kill.span(first).start..kill.span(first + 2).end {
        tails.push(vec![bytes(frame..frame + 1)]);
        let head = place(frame)..place(frame) + 8;
        tails.push(vec![head]);
    }
    let unsynced = kill.span(first).start..kill.span(acts.len() - 1).end;
    for block in kill.blocks(&unsynced, &stood) {
        tails.push(vec![block]);
    }
    for lost in tails {
        let mut log = kill.log.clone();
        for bytes in lost.iter().cloned() {
            log[bytes.clone()].copy_from_slice(&stood[bytes]);
        }
        let kept = kill.kept(&log);
        assert!(
            kept >= first,
            "each answered append stands ahead of the tail"
        );
        kill.opens(&log, kept, &format!("{acts}: {lost:?}; anew: {anew}"));
    }
    kill.case.remove();
}

#[test]
fn each_tail_of_acknowledgements_that_no_sync_followed_opens_with_every_answered_append() {
    for anew in [false, true] {
        every_tail_opens(anew, "aaakkk");
    }
}

#[test]
fn each_such_tail_opens_with_the_append_in_flight_whole_behind_it() {
    for anew in [false, true] {
        every_tail_opens(anew, "aaakkka");
        every_tail_opens(anew, "aabakkkb");
    }
    every_tail_opens(true, "kkka");
}

#[test]
fn a_tail_opens_again_beside_the_spool_file_that_its_first_open_checkpointed() {
    for anew in [false, true] {
        let mut kill = Kill::of(anew, "aaakkka");
        let lost = place(kill.span(4).start)..place(kill.span(4).end);
        let stood = kill.stood(kill.ahead(3));
        let mut log = kill.log.clone();
        log[lost.clone()].copy_from_slice(&stood[lost]);
        kill.opens(&log, 4, &format!("the first open; anew: {anew}"));
        let copied = files(&kill.dir).0;
        assert!(copied != kill.main, "the open wrote the spool file");
        kill.main = copied;
        kill.opens(&log, 4, &format!("the log untruncated; anew: {anew}"));
        kill.case.remove();
    }
}

#[test]
fn a_lost_acknowledgement_over_an_append_that_never_ended_is_refused_a_stated_limit() {
    let commit = |act: char, acked: u64| match act {
        'k' => format!(
            "UPDATE source SET acked = {acked}; DELETE FROM delivery WHERE position <= {acked}"
        ),
        _ => "UPDATE source SET last = last + 1;
              INSERT INTO delivery
              SELECT source, position + 1, key, kind, subjects, payload, correlation, task
              FROM delivery ORDER BY position DESC LIMIT 1"
            .to_owned(),
    };
    for (acts, whole, torn, refused) in [
        ("ka", false, true, true),
        ("kk", false, true, true),
        ("kkk", true, false, true),
        ("kka", true, false, true),
        ("kkk", true, true, true),
        ("kka", true, true, true),
        ("kk", true, false, false),
        ("ka", false, false, true),
        ("ka", true, false, false),
    ] {
        for anew in [false, true] {
            let kill = Kill::of(anew, "aaaa");
            let turned_back = kill.span(3);
            assert!(kill.holds_root(turned_back.start), "the positions' frame");
            let mut stood = kill.ahead(3);
            let unmarked = place(turned_back.start)..place(turned_back.end - 1);
            kill.lay_over(&mut stood, unmarked);
            kill.lay(&stood);
            let peer = other(&kill.dir, Duration::ZERO);
            let held = peer.set_db_config(HOLD, true);
            held.expect("keep the log at close");
            for (acked, act) in (BASE + 1..).zip(acts.chars()) {
                let sql = format!("BEGIN IMMEDIATE; {}; COMMIT", commit(act, acked));
                let ended = peer.execute_batch(&sql);
                ended.expect("a commit over the unmarked frames");
            }
            drop(peer);
            let (main, mut log) = files(&kill.dir);
            assert!(main == kill.main, "no checkpoint ran");
            stood.resize(log.len(), 0);
            let marked = |frame: &usize| log[place(*frame) + 4..place(*frame) + 8] != [0; 4];
            let ends = (turned_back.start..).filter(marked);
            let ends: Vec<_> = ends.take(acts.len()).collect();
            let last = ends[0];
            assert!(last > turned_back.start, "an acknowledgement of two frames");
            assert!(last < turned_back.end, "over the unmarked frames");
            let end = if whole { last } else { turned_back.start } + 1;
            let first = place(turned_back.start)..place(end);
            let behind = torn.then(|| {
                let [.., ahead, last] = ends[..] else {
                    panic!("two commits");
                };
                assert!(ahead + 2 <= last, "a last commit of two frames");
                place(ahead + 2)..place(last + 1)
            });
            for lost in std::iter::once(first).chain(behind) {
                log[lost.clone()].copy_from_slice(&stood[lost]);
            }
            let what = format!(
                "{acts}, the first lost whole: {whole}, the last torn: {torn}; anew: {anew}"
            );
            if refused {
                kill.refuses(&log, &what);
                let index = fs::read(index_of(&kill.dir)).expect("read the index");
                let admitted = u32::from_ne_bytes(*index[16..].first_chunk().expect("a word"));
                assert_eq!(admitted as usize, kill.ends[2], "three answered appends");
            } else {
                kill.opens(&log, 3, &what);
            }
            kill.case.remove();
        }
    }
}

#[test]
fn an_acknowledgement_cut_behind_its_first_frame_refuses_the_open_with_no_act_on_the_log() {
    for anew in [false, true] {
        for (acts, failing) in [("aaak", 2), ("aaakak", 3)] {
            let kill = Kill::of(anew, acts);
            let next = kill.span(acts.len() - 1);
            assert!(!kill.marked(next.start), "an acknowledgement's first frame");
            let told = |frame: &usize| !kill.untold(failing, *frame);
            let frames: Vec<_> = kill.span(failing).filter(told).collect();
            assert!(!frames.is_empty(), "a frame that leaves the append told");
            for frame in frames {
                let mut log = kill.log[..place(next.start + 1)].to_vec();
                log[place(frame) + PAGE_BYTE] ^= 1;
                let what = format!("{acts}: frame {frame}; anew: {anew}");
                kill.refuses_with_no_act(&log, &what);
            }
            kill.case.remove();
        }
    }
}

#[test]
fn an_append_told_ahead_of_one_frame_of_an_acknowledgement_stays_out_of_the_spool_file() {
    for anew in [false, true] {
        let mut kill = Kill::of(anew, "aaak");
        let (append, next) = (kill.span(2), kill.span(3).start);
        let (first, last) = (append.start, append.end - 1);
        assert!(kill.holds_root(first), "the positions' frame");
        assert!(kill.marked(last) && !kill.marked(next), "the append's mark");
        let mut log = kill.ahead(3);
        kill.lay_over(&mut log, place(next)..place(next + 1));
        for frame in first + 1..last {
            assert!(!kill.holds_root(frame), "another page's frame");
            let mut log = log.clone();
            log[place(frame) + PAGE_BYTE] ^= 1;
            let what = format!("frame {frame}; anew: {anew}");
            kill.refuses_with_no_act(&log, &what);
            let alone = kill.case.path().join(format!("alone-{frame}.db"));
            let alone = kill.case.database(alone);
            fs::write(&alone, files(&kill.dir).0).expect("copy the spool file");
            let copy = Connection::open(&alone).expect("open the copy");
            let sql = "SELECT coalesce(max(last), (SELECT position FROM base)) FROM source";
            let held = copy.query_row(sql, [], |row| row.get::<_, i64>(0));
            let held = held.expect("read the copy's last position");
            assert_eq!(held, (BASE + kill.drained).cast_signed(), "{what}");
        }
        kill.case.remove();
    }
}

#[test]
fn an_answered_append_ahead_of_a_whole_frame_of_an_acknowledgement_is_refused_where_it_is_told() {
    for anew in [false, true] {
        for (acts, failing) in [("aaak", 2), ("aaakak", 3)] {
            let kill = Kill::of(anew, acts);
            let next = kill.span(acts.len() - 1);
            assert!(next.len() > 1, "a part of the acknowledgement");
            for written in next.start + 1..next.end {
                let mut part = kill.ahead(acts.len() - 1);
                kill.lay_over(&mut part, place(next.start)..place(written));
                for frame in kill.span(failing) {
                    let mut log = part.clone();
                    log[place(frame) + PAGE_BYTE] ^= 1;
                    let what = format!("{acts}: {written} frames, frame {frame}; anew: {anew}");
                    if kill.untold(failing, frame) {
                        kill.opens(&log, failing, &format!("a stated limit: {what}"));
                    } else {
                        kill.refuses(&log, &what);
                    }
                }
            }
            kill.case.remove();
        }
    }
}

#[test]
fn an_answered_append_ahead_of_a_damaged_acknowledgement_is_refused_by_its_whole_first_frame() {
    for anew in [false, true] {
        for (acts, failing) in [("aaak", 2), ("aaakak", 3)] {
            let kill = Kill::of(anew, acts);
            let next = kill.span(acts.len() - 1);
            for behind in next.clone() {
                for frame in kill.span(failing) {
                    let mut log = kill.changed(place(frame) + PAGE_BYTE);
                    log[place(behind) + PAGE_BYTE] ^= 1;
                    let what = format!("{acts}: frames {frame} and {behind}; anew: {anew}");
                    if behind == next.start || kill.untold(failing, frame) {
                        kill.opens(&log, failing, &format!("a stated limit: {what}"));
                    } else {
                        kill.refuses(&log, &what);
                    }
                }
            }
            kill.case.remove();
        }
        let kill = Kill::of(anew, "aaak");
        let last = place(kill.span(2).end - 1);
        let mut unmarked = kill.log.clone();
        unmarked[last + 4..last + 8].fill(0);
        kill.opens(&unmarked, 2, &format!("a mark field of zero; anew: {anew}"));
        kill.case.remove();
    }
}

#[test]
fn a_whole_acknowledgement_behind_a_lost_frame_of_its_append_and_ahead_of_a_lost_first_frame_opens_a_stated_limit()
 {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aakakk");
        let (append, whole, torn) = (kill.span(3), kill.span(4), kill.span(5));
        assert!(kill.holds_root(append.start), "the positions' frame");
        let stood = kill.stood(kill.ahead(3));
        let mut log = kill.log.clone();
        for frame in [append.start, torn.start] {
            let lost = place(frame)..place(frame + 1);
            log[lost.clone()].copy_from_slice(&stood[lost]);
        }
        let held = place(whole.start)..place(whole.end);
        assert!(
            log[held.clone()] == kill.log[held],
            "a whole acknowledgement"
        );
        let limit = "a failing frame in each commit behind an answered append";
        kill.opens(&log, 3, &format!("a stated limit, {limit}; anew: {anew}"));
        kill.case.remove();
    }
}

// Limit "the same block between an append and a last acknowledgement": reopening recovers the prefix before the append.
#[test]
fn a_lost_last_frame_of_an_append_ahead_of_one_whole_acknowledgement_opens_a_stated_limit() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aakak");
        let (append, whole) = (kill.span(3), kill.span(4));
        let stood = kill.stood(kill.ahead(3));
        let mut log = kill.log.clone();
        let lost = place(append.end - 1)..place(append.end);
        log[lost.clone()].copy_from_slice(&stood[lost]);
        let held = place(whole.start)..place(whole.end);
        assert!(
            log[held.clone()] == kill.log[held],
            "a whole acknowledgement"
        );
        let limit = "the same block between an append and a last acknowledgement";
        kill.opens(&log, 3, &format!("a stated limit, {limit}; anew: {anew}"));
        kill.case.remove();
    }
}

#[test]
fn a_lost_block_that_ends_inside_a_header_of_an_append_in_flight_is_a_stated_limit() {
    let kill = Kill::of(true, "aaL");
    let (frames, stood) = (kill.span(2), kill.stood(kill.ahead(2)));
    let root = frames.clone().find(|frame| kill.holds_root(*frame));
    let told = root.expect("the positions' frame");
    let (mut refused, mut opened) = (0, 0);
    for frame in told + 2..frames.end - 1 {
        for kept in [8, 16] {
            let edge = place(frame) + kept;
            if !edge.is_multiple_of(512) {
                continue;
            }
            let mut log = kill.log.clone();
            log[edge - 512..edge].copy_from_slice(&stood[edge - 512..edge]);
            let what = format!("frame {frame}, its first {kept} bytes");
            if stood[place(frame) + 4..place(frame) + 8] == [0; 4] {
                kill.opens(&log, 2, &what);
                opened += 1;
            } else {
                kill.refuses(&log, &what);
                refused += 1;
            }
        }
    }
    assert_eq!((refused, opened), (2, 1), "an earlier mark and none");
    kill.case.remove();
}

#[test]
fn a_page_byte_behind_the_appends_of_two_sources_is_refused() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "ababab");
        for frame in kill.span(3) {
            let log = kill.changed(place(frame) + PAGE_BYTE);
            kill.refuses(&log, &format!("frame {frame}; anew: {anew}"));
        }
        kill.opens(&kill.log, 6, "the log as the kill left it");
        kill.case.remove();
    }
}

#[test]
fn a_page_byte_in_an_acknowledgement_ahead_of_an_append_that_a_commit_follows_is_refused() {
    for acts in ["aaaakkkak", "aaaakkkaa"] {
        for anew in [false, true] {
            let kill = Kill::of(anew, acts);
            for frame in kill.span(4).start..kill.span(6).end {
                let log = kill.changed(place(frame) + PAGE_BYTE);
                kill.refuses(&log, &format!("{acts}: frame {frame}; anew: {anew}"));
            }
            kill.case.remove();
        }
    }
}

#[test]
fn a_lost_block_across_two_frames_among_appends_is_refused() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aaaaaaaaaaaa");
        let frame = kill.ends[11] / 2;
        let block = (place(frame) / 4_096 + 1) * 4_096;
        let edge = place(frame + 1);
        assert!(block < edge && edge + 24 < block + 4_096, "two frames fail");
        let lost = [block..edge, edge..block + 4_096];
        let held = lost.map(|bytes| kill.log[bytes].iter().any(|byte| *byte != 0));
        assert_eq!(held, [true; 2], "both frames change");
        let stood = kill.stood(kill.earlier.clone());
        for lost in [&[0; 4_096][..], &stood[block..block + 4_096]] {
            let mut log = kill.log.clone();
            log[block..block + 4_096].copy_from_slice(lost);
            kill.refuses(&log, &format!("a lost block at {block}; anew: {anew}"));
        }
        kill.case.remove();
    }
}

#[track_caller]
fn refused_at_a_count_of_0(kill: &Kill, frame: usize, what: &str) {
    kill.refuses(&kill.changed(place(frame) + PAGE_BYTE), what);
    let index = fs::read(index_of(&kill.dir)).expect("read the index");
    assert_eq!(index[16..20], [0; 4], "an admitted count of 0: {what}");
}

#[test]
fn a_failing_frame_of_the_first_commit_is_refused_at_a_count_of_0() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "Aaa");
        for frame in kill.span(0) {
            refused_at_a_count_of_0(&kill, frame, &format!("frame {frame}; anew: {anew}"));
        }
        kill.case.remove();
    }
}

#[test]
fn a_page_byte_in_the_logs_first_append_ahead_of_one_acknowledgement_is_refused() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "ak");
        assert!(kill.holds_root(0), "the positions' page comes first");
        for frame in kill.span(0).skip(1) {
            let what = format!("frame {frame}; anew: {anew}");
            assert!(!kill.holds_root(frame), "{what}");
            refused_at_a_count_of_0(&kill, frame, &what);
        }
        kill.case.remove();
    }
}

#[test]
fn the_walk_reads_its_pieces_under_the_write_lock_ahead_of_the_headers_write() {
    use recorded::unnoted::WALKED;
    const PIECE: usize = (1 << 20) / FRAME * FRAME;
    let kill = Kill::of(false, "aaM");
    let (start, end) = (place(kill.span(2).start), place(kill.span(2).end - 1));
    assert!(start + PIECE < end && end < start + 2 * PIECE, "two pieces");
    let heads = (end - start) / FRAME;
    let read =
        |from: usize, to: usize, heads: usize| (READ_LOCKED, from as u64, to - from, 1 + heads);
    let pieces = vec![
        read(start, start + PIECE, heads),
        read(start + PIECE, end, heads),
    ];
    let mut zeros = kill.log[..start].to_vec();
    zeros.resize(start + 15 * FRAME + 2_000, 0);
    for (log, reads, what) in [
        (&kill.log[..end + 2_000], pieces, "an append in flight"),
        (&zeros, vec![read(start, start + 15 * FRAME, 15)], "zeros"),
    ] {
        kill.lay(log);
        drop(positioned());
        WALKED.set(Some(Vec::new()));
        PROBED.set(Some(kill.dir.clone()));
        let handle = IntakeSpool::open(&kill.dir);
        PROBED.set(None);
        let walked = WALKED.take().expect("the armed list");
        drop(handle.expect(what));
        assert_eq!(
            walked, reads,
            "{what}: behind the reads of the header and of the first 12 bytes of each frame behind the count"
        );
        let mut calls = super::pieces(start as u64, 4_096);
        calls.splice(1..1, super::firsts(start as u64, log.len() as u64, 4_096));
        assert_eq!(
            positioned(),
            super::under_lock(calls),
            "{what}: those reads and the admitted frames alone"
        );
    }
    kill.case.remove();
}

#[track_caller]
fn a_cut_log_is_refused(kill: &Kill, cut: usize) {
    kill.lay(&kill.log);
    let log = log_of(&kill.dir);
    let stop = once(move || set_len(&log, cut as u64));
    let open = stepped(&kill.dir, false, || {}, stop);
    assert_eq!(
        (open.opened.map(drop), open.record),
        (Err(REFUSAL), vec![("BEGIN", 0), ("ROLLBACK", 0)]),
        "the length's refusal at {cut} bytes, with no sync and no checkpoint"
    );
    assert_eq!(positioned(), [], "no call on the log of {cut} bytes");
    let kept = files(&kill.dir) == (kill.main.clone(), kill.log[..cut].to_vec());
    assert!(kept, "both files behind the cut at {cut} bytes");
}

#[test]
fn a_log_cut_inside_its_admitted_positions_page_answers_the_comparisons_refusal() {
    let kill = Kill::of(false, "aaa");
    let root = kill.span(2).find(|frame| kill.holds_root(*frame));
    a_cut_log_is_refused(&kill, place(root.expect("the positions' frame")) + 100);
    kill.case.remove();
}

#[test]
fn a_log_cut_inside_its_header_beside_admitted_frames_answers_the_comparisons_refusal() {
    for cut in [1, 31] {
        let kill = Kill::of(false, "aaa");
        a_cut_log_is_refused(&kill, cut);
        kill.case.remove();
    }
}

#[test]
fn a_later_commit_past_the_first_piece_of_the_walk_is_refused() {
    let kill = Kill::of(false, "aMa");
    let (first, last) = (kill.span(1).start, kill.span(2).end - 1);
    let walked = place(last) - place(first);
    assert!(walked > 1 << 20, "{walked} bytes ahead of the later mark");
    kill.refuses(&kill.changed(place(first + 1) + PAGE_BYTE), "two pieces");
    kill.opens(&kill.log, 3, "the log as the kill left it");
    kill.case.remove();
}

fn positions_page(size: usize, rows: &[(usize, i64)]) -> Vec<u8> {
    let mut case = case("positions-page");
    let file = case.database(case.path().join("page.db"));
    let made = Connection::open(&file).expect("make a file");
    let pages = format!("PRAGMA page_size = {size}; {}", crate::layout::STEP_1);
    made.execute_batch(&pages).expect("make the tables");
    for (row, (name, last)) in (0_u8..).zip(rows) {
        let sql = "INSERT INTO source (name, last, acked) VALUES (?1, ?2, 1)";
        let written = made.execute(sql, params![vec![row; *name], last]);
        written.expect("write a row of positions");
    }
    let sql = "SELECT rootpage FROM sqlite_schema WHERE name = 'source'";
    let root = made.query_row(sql, [], |row| row.get::<_, u32>(0));
    let root = root.expect("read the root page's number") as usize;
    drop(made);
    let pages = fs::read(&file).expect("read the made file");
    case.remove();
    pages[(root - 1) * size..root * size].to_vec()
}

#[test]
fn a_page_of_positions_tells_the_appends_of_its_rows() {
    for (width, base) in [
        (1, 1),
        (2, 1_000),
        (3, 40_000),
        (4, 1 << 30),
        (5, 5_000_000_000),
        (6, BASE.cast_signed()),
    ] {
        let page = positions_page(4_096, &[(8, base + 5)]);
        let cell = usize::from(u16::from_be_bytes([page[8], page[9]]));
        assert_eq!(page[cell + 3], width, "the integer type over {base}");
        assert_eq!(told(&page, base), Some(5), "one row over {base}");
        let rows = [(8, base + 5), (60, base + 1), (200, base + 30)];
        let page = positions_page(4_096, &rows);
        assert_eq!(told(&page, base), Some(36), "three rows over {base}");
    }
    for (size, types, whole) in [(4_096, 5, 1_002), (65_536, 6, 16_422)] {
        let read = |payload: usize| {
            let page = positions_page(size, &[(payload - types - 8, 1 << 60)]);
            told(&page, 0)
        };
        let answers = [whole, whole + 1].map(read);
        assert_eq!(answers, [Some(1 << 60), None], "{whole} bytes of payload");
    }
    assert_eq!(told(&positions_page(4_096, &[]), 1), Some(0), "no row");
}

#[test]
fn a_page_that_does_not_read_tells_nothing() {
    let page = positions_page(4_096, &[(8, 100)]);
    let cell = usize::from(u16::from_be_bytes([page[8], page[9]]));
    assert_eq!(page[cell..cell + 5], [13, 4, 28, 1, 9], "the row's cell");
    let changed = |at: usize, bytes: &[u8]| {
        let mut page = page.clone();
        page[at..at + bytes.len()].copy_from_slice(bytes);
        page
    };
    let minus_two = changed(cell + 13, &[0xfe]);
    assert_eq!(told(&minus_two, -10), Some(8), "a signed integer");
    for (at, bytes, what) in [
        (0, &[2][..], "an inner page"),
        (0, &[13], "a leaf of a table with row ids"),
        (8, &[0x10, 0], "a cell at the page's end"),
        (8, &[0xff, 0xff], "a cell past the page"),
        (cell, &[14], "a payload past the page"),
        (cell, &[0x80, 0x80, 0x80, 13], "a payload of four bytes"),
        (cell + 1, &[127], "a header past the page"),
        (cell + 2, &[11], "a name of no length"),
        (cell + 2, &[127], "a name past the page"),
        (cell + 3, &[0], "a second column of no value"),
        (cell + 3, &[7], "a second column that is no integer"),
        (cell + 3, &[9], "a second column with no bytes"),
        (cell + 3, &[4], "a second column past the page"),
    ] {
        assert_eq!(told(&changed(at, bytes), 1), None, "{what}");
    }
    let mut pointers = [10, 0, 0, 0, 0, 0, 0, 0].to_vec();
    pointers.extend([0x0c, 4].repeat(2_044));
    for (rows, answer) in [(2_044_u16, Some(2_044 * 0x040c_040c)), (2_045, None)] {
        pointers[3..5].copy_from_slice(&rows.to_be_bytes());
        assert_eq!(told(&pointers, 0), answer, "{rows} pointers");
    }
    let most = positions_page(4_096, &[(8, i64::MAX), (9, i64::MAX)]);
    let answers = (told(&most, -1), told(&most, 0));
    assert_eq!(answers, (None, None), "a sum past the integers");
    for (length, answer) in [
        (5, None),
        (11, None),
        (12, None),
        (103, None),
        (104, Some(0)),
    ] {
        let mut short = vec![0; length];
        short[0] = 10;
        assert_eq!(told(&short, 0), answer, "a page of {length} bytes");
    }
    for (cell, answer, what) in [
        (
            &[5, 1, 12, 1, 9, 8][..],
            None,
            "types outside the record header",
        ),
        (&[4, 2, 12, 1, 8], None, "the second type behind the header"),
        (
            &[4, 3, 12, 1, 8],
            Some(7),
            "a header that ends at its types",
        ),
        (
            &[5, 0x80, 4, 12, 1, 8],
            Some(7),
            "a header length of two bytes",
        ),
        (&[4, 3, 12, 2, 0, 8], None, "a field past the payload"),
        (&[0x87, 0x6a, 4, 12, 1, 9, 8][..], Some(7), "1,002 bytes"),
        (&[0x87, 0x6b, 4, 12, 1, 9, 8], None, "1,003 bytes"),
        (&[0x80, 0x80, 5, 4, 12, 1, 9, 8], Some(7), "three bytes"),
        (&[0x80, 0x80, 0x80, 5, 4, 12, 1, 9, 8], None, "four bytes"),
        (
            &[0x87, 0x6a, 4, 12, 6, 9, 0, 8],
            Some((8 << 48) - 1),
            "type 6",
        ),
        (&[0x87, 0x6a, 4, 12, 7, 9, 0, 8], None, "type 7"),
    ] {
        let mut page = vec![0; 4_096];
        page[..10].copy_from_slice(&[10, 0, 0, 0, 1, 0, 0, 0, 0, 16]);
        page[16..16 + cell.len()].copy_from_slice(cell);
        assert_eq!(told(&page, 1), answer, "with bytes behind it: {what}");
    }
}

const SUM: (u32, u32) = (3, 5);

/// Each letter of `letters` is a frame of 536 bytes, and `!` behind it sets its mark. `f` is a sound frame. A digit
/// encodes that many appends above base 7 in a sound frame for root page 3, and `u` gives that page the type 2. `p`
/// changes a page byte, `s` and `t` a stored-sum word, `o` and `q` a salt, and `z` sets page number 0.
fn made(big: bool, letters: &str) -> Vec<u8> {
    let mut log = vec![0; 32];
    log[3] = u8::from(big);
    log[16..24].fill(6);
    let mut sum = SUM;
    for (at, letter) in letters.char_indices().filter(|each| each.1 != '!') {
        let mut one = vec![0; 536];
        one[3] = match letter {
            '0'..='9' | 'u' => 3,
            'z' => 0,
            _ => 9,
        };
        one[4] = u8::from(letters[at + 1..].starts_with('!'));
        one[8..16].fill(6);
        let told = u8::try_from(letter.to_digit(10).unwrap_or(9)).expect("a digit");
        one[24..34].copy_from_slice(&[10, 0, 0, 0, 1, 0, 0, 0, 1, 0]);
        one[280..286].copy_from_slice(&[5, 4, 12, 1, 9, 7 + told]);
        if letter == 'u' {
            one[24] = 2;
        }
        sum = summed(big, summed(big, sum, &one[..8]), &one[24..]);
        one[16..20].copy_from_slice(&sum.0.to_be_bytes());
        one[20..24].copy_from_slice(&sum.1.to_be_bytes());
        let changed = match letter {
            'p' => Some(40),
            's' => Some(16),
            't' => Some(20),
            'o' => Some(8),
            'q' => Some(12),
            _ => None,
        };
        if let Some(byte) = changed {
            one[byte] ^= 1;
        }
        log.extend(one);
    }
    log
}

fn walked(log: &[u8], end: usize, admitted: i64) -> std::io::Result<bool> {
    let mut case = case("walked-frames");
    let path = case.file(case.path().join("made-wal"));
    fs::write(&path, log).expect("write the made log");
    let file = File::open(&path).expect("open the made log");
    let header = log.first_chunk().expect("a header");
    let positions = Positions {
        root: 3,
        base: 7,
        admitted,
    };
    let answer = walk(&file, 32..end as u64, header, SUM, 536, Some(positions));
    case.remove();
    answer
}

#[test]
fn the_walk_refuses_behind_an_answered_append_or_two_told_ones_alone() {
    for (letters, refused) in [
        ("1f!2f!3f!", false),
        ("p!f!f!f!", false),
        ("p!1f!", false),
        ("p!1f!f!", true),
        ("p!1!f!", true),
        ("p!2f!", true),
        ("p!2f", true),
        ("p!1f", false),
        ("p!1f!f", true),
        ("p!1!f", true),
        ("1pf!f", true),
        ("1pf!p", false),
        ("1pf!pf", false),
        ("1pf!p!f", false),
        ("1pf!pf!f", true),
        ("1p!f", false),
        ("1p!p!f", false),
        ("p!f!f", false),
        ("p!f!1f", false),
        ("1f!f", false),
        ("p2", true),
        ("2fp", true),
        ("pf!1f!", false),
        ("pf!1f!f!", true),
        ("p2f!", true),
        ("p1f!", false),
        ("p20f!", true),
        ("p2p!", true),
        ("1pf!", false),
        ("1pf!f!", true),
        ("1p!", false),
        ("1p!f!", true),
        ("1f!p!f!", true),
        ("1pf!pf!", false),
        ("1pf!pf!f!", true),
        ("2p!10f!", true),
        ("p!20f!", true),
        ("p!uf!f!", false),
        ("p!uf!1f!", false),
        ("1s!f!", true),
        ("1t!f!", true),
        ("1o!f!", true),
        ("1q!f!", true),
        ("1z!f!", true),
        ("1p!pf!", false),
        ("1ss!f!", true),
        ("1sss!f!", false),
        ("1sss!ff!", false),
        ("1sss!ff!f!", true),
        ("1p!s!f!", true),
    ] {
        for big in [false, true] {
            let log = made(big, letters);
            let answer = walked(&log, log.len(), 0);
            let what = format!("{letters}; big-endian: {big}");
            assert_eq!(answer.ok(), Some(refused), "{what}");
        }
    }
    let log = made(false, "4p!4f!5f!f!");
    let answers = [3, 4, 5].map(|admitted| walked(&log, log.len(), admitted).ok());
    let expected = [Some(true), Some(true), Some(false)];
    assert_eq!(answers, expected, "appends over the admitted ones");
}

#[test]
fn the_walk_reads_whole_frames_across_its_pieces_and_answers_a_failed_read() {
    const PIECE: usize = (1 << 20) / 536;
    for ahead in PIECE - 3..=PIECE {
        let log = made(false, &format!("{}1p!f!", "f".repeat(ahead)));
        let answers = [log.len(), log.len() - 1].map(|end| walked(&log, end, 0).ok());
        assert_eq!(answers, [Some(true), Some(false)], "{ahead} frames ahead");
        let more = [log.as_slice(), &[1; 535]].concat();
        let answer = walked(&more, more.len(), 0);
        assert_eq!(answer.ok(), Some(true), "a part of a frame behind");
    }
    for frames in [1, PIECE] {
        let log = made(false, &"f".repeat(frames));
        let failed = walked(&log, log.len() + 536, 0).map_err(|error| error.kind());
        let short = Err(std::io::ErrorKind::UnexpectedEof);
        assert_eq!(failed, short, "a frame past the {frames} of the file");
    }
    let log = made(false, &format!("p2f!{}", "f".repeat(PIECE - 3)));
    let answer = walked(&log, log.len() + 536, 0);
    assert_eq!(answer.ok(), Some(true), "two told ahead of a failed read");
    for (behind, refused) in [("f!", false), ("f!f!", true), ("ff!", false)] {
        let lost = "f".repeat(2 * PIECE - 1);
        let mut log = made(false, &format!("1{lost}{behind}"));
        log[32 + PIECE * 536..][..PIECE * 536].fill(0);
        let answer = walked(&log, log.len(), 0);
        assert_eq!(answer.ok(), Some(refused), "{behind} behind zeros");
    }
    let answers = beside_zeros(&format!("1{}", "f".repeat(PIECE - 1)), "f!f!");
    let expected = [Some(false), Some(true)];
    assert_eq!(answers, expected, "a piece of zeros between sound frames");
}

fn beside_zeros(ahead: &str, behind: &str) -> [Option<bool>; 2] {
    const PIECE: usize = (1 << 20) / 536;
    let frames = ahead.matches(|letter| letter != '!').count();
    assert_eq!(frames % PIECE, 0, "whole pieces ahead of the zeros");
    let sound = made(false, &format!("{ahead}{behind}"));
    let (ahead, behind) = sound.split_at(32 + frames * 536);
    let log = [ahead, &vec![0; PIECE * 536], behind].concat();
    [&sound, &log].map(|log| walked(log, log.len(), 0).ok())
}

#[test]
fn a_frame_behind_a_piece_of_zeros_continues_no_sum_from_ahead_of_the_zeros() {
    for letters in ["1!f!", "2!", "1!f!f!"] {
        let expected = [Some(false), Some(false)];
        assert_eq!(
            beside_zeros("", letters),
            expected,
            "{letters} with no zeros and behind them"
        );
    }
}

#[test]
fn two_appends_told_ahead_of_a_piece_of_zeros_at_the_logs_end_are_refused() {
    const PIECE: usize = (1 << 20) / 536;
    for (told, refused) in [("2", true), ("2f!", true), ("1", false), ("1f!", false)] {
        let frames = told.matches(|letter| letter != '!').count();
        let answers = beside_zeros(&format!("{told}{}", "f".repeat(PIECE - frames)), "");
        let expected = [Some(false), Some(refused)];
        assert_eq!(answers, expected, "{told} ahead of the zeros");
    }
}

#[test]
fn the_first_mark_behind_a_piece_of_zeros_ends_the_commit_that_the_zeros_stand_in() {
    const PIECE: usize = (1 << 20) / 536;
    let rest = "f".repeat(PIECE - 3);
    let mut behind = made(false, "f!f!").split_off(32);
    let mut sum = (0, 0);
    for one in behind.chunks_mut(536) {
        sum = summed(false, summed(false, sum, &one[..8]), &one[24..]);
        one[16..20].copy_from_slice(&sum.0.to_be_bytes());
        one[20..24].copy_from_slice(&sum.1.to_be_bytes());
    }
    let zeros = vec![0; PIECE * 536];
    for (ahead, refused, what) in [
        (format!("p!1f!{rest}"), true, "frames behind the told mark"),
        (format!("{rest}p!1f!"), false, "the told mark alone"),
    ] {
        let ahead = made(false, &ahead);
        let answers = [536, 1_072].map(|kept| {
            let log = [ahead.as_slice(), &zeros, &behind[..kept]].concat();
            walked(&log, log.len(), 0).ok()
        });
        let expected = [Some(refused), Some(true)];
        assert_eq!(answers, expected, "one mark and two behind zeros: {what}");
    }
}

#[test]
fn a_told_mark_at_a_pieces_edge_refuses_at_the_next_pieces_first_frame_that_chains() {
    const PIECE: usize = (1 << 20) / 536;
    let rest = "f".repeat(PIECE - 3);
    for (ahead, behind, refused) in [
        ("p!1f!", "", false),
        ("p!1f!", "f", true),
        ("p!1f!", "f!", true),
        ("p!1f!", "p", false),
        ("p!1f!", "pf", false),
        ("f1p!", "f", false),
        ("f1p!", "f!", true),
    ] {
        let log = made(false, &format!("{rest}{ahead}{behind}"));
        let answer = walked(&log, log.len(), 0);
        assert_eq!(answer.ok(), Some(refused), "{ahead} ahead of {behind}");
    }
}

#[test]
fn a_piece_of_zeros_clears_a_told_mark_that_did_not_chain() {
    const PIECE: usize = (1 << 20) / 536;
    let ahead = made(false, &format!("{}1p!", "f".repeat(PIECE - 2)));
    let mut behind = made(false, "f!f!").split_off(32);
    let mut sum = (0, 0);
    for one in behind.chunks_mut(536) {
        sum = summed(false, summed(false, sum, &one[..8]), &one[24..]);
        one[16..20].copy_from_slice(&sum.0.to_be_bytes());
        one[20..24].copy_from_slice(&sum.1.to_be_bytes());
    }
    let zeros = vec![0; PIECE * 536];
    let answers = [0, 536, 1_072].map(|kept| {
        let log = [ahead.as_slice(), &zeros, &behind[..kept]].concat();
        walked(&log, log.len(), 0).ok()
    });
    let expected = [Some(false), Some(false), Some(true)];
    assert_eq!(answers, expected, "no mark, one and two behind the zeros");
}

#[test]
fn a_decided_refusal_reads_no_further_piece_and_stands_ahead_of_its_failed_read() {
    use recorded::unnoted::WALKED;
    const PIECE: usize = (1 << 20) / 536;
    const PIECES: usize = 4;
    let offset = |piece: usize| (32 + piece * PIECE * 536) as u64;
    for (letters, sound, refused, read, what) in [
        ("2p", 1, true, 1, "an unmarked frame decides"),
        ("2", 1, true, 2, "a piece of zeros decides"),
        (
            "2",
            2,
            true,
            3,
            "a piece with no failing frame ahead of the zeros",
        ),
        ("2", PIECES, false, PIECES, "two told and no failing frame"),
        ("1p", 1, false, PIECES, "one told append"),
        ("f", 1, false, PIECES, "zeros alone"),
    ] {
        let rest = "f".repeat(sound * PIECE - letters.len());
        let mut log = made(false, &format!("{letters}{rest}"));
        log.resize(32 + PIECES * PIECE * 536, 0);
        WALKED.set(Some(Vec::new()));
        let answer = walked(&log, log.len(), 0);
        let calls = WALKED.take().expect("the armed list");
        assert_eq!(answer.ok(), Some(refused), "{what}");
        let calls: Vec<_> = calls.into_iter().map(|call| call.1).collect();
        let expected: Vec<_> = (0..read).map(offset).collect();
        assert_eq!(calls, expected, "the pieces read: {what}");
        for piece in 0..PIECES {
            recorded::FAULT.set(Some(("read", offset(piece), 5)));
            let answer = walked(&log, log.len(), 0);
            recorded::FAULT.set(None);
            let answer = answer.map_err(|error| error.raw_os_error());
            let expected = if piece < read {
                Err(Some(5))
            } else {
                Ok(refused)
            };
            assert_eq!(answer, expected, "{what}; a failed read of piece {piece}");
        }
    }
}

struct FailedSum;

impl Aggregate<(), i64> for FailedSum {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<()> {
        Ok(())
    }

    fn step(&self, _: &mut Context<'_>, (): &mut ()) -> rusqlite::Result<()> {
        let error = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_READ);
        Err(rusqlite::Error::SqliteFailure(error, None))
    }

    fn finalize(&self, _: &mut Context<'_>, _: Option<()>) -> rusqlite::Result<i64> {
        Ok(0)
    }
}

#[test]
fn a_failed_read_of_the_walk_refuses_the_open_at_the_logs_step_with_the_systems_code() {
    let kill = Kill::of(false, "aaaa");
    let log = kill.changed(place(kill.span(1).start) + PAGE_BYTE);
    let first = u64::try_from(place(kill.span(1).start)).expect("an offset");
    let failed = OpenError::Failed {
        step: "sync the spool's log",
        code: 5,
    };
    for open in [IntakeSpool::open, IntakeSpool::open_sole] {
        kill.lay(&log);
        drop(positioned());
        recorded::FAULT.set(Some(("read", first, 5)));
        let answer = open(&kill.dir).map(drop);
        recorded::FAULT.set(None);
        assert_eq!(answer, Err(failed.clone()), "the walk's first read");
        assert_eq!(positioned(), [("read", 0, 32)], "no write of the log");
        let kept = files(&kill.dir) == (kill.main.clone(), log.clone());
        assert!(kept, "both files");
    }
    kill.case.remove();
}

fn index_at_a_count_of_0(salts: &[u8], frame_sum: u8) -> Vec<u8> {
    let mut copy = super::made(0);
    copy[24..32].fill(frame_sum);
    copy[32..40].copy_from_slice(salts);
    let sum = summed(cfg!(target_endian = "big"), (0, 0), &copy[..40]);
    copy[40..44].copy_from_slice(&sum.0.to_ne_bytes());
    copy[44..48].copy_from_slice(&sum.1.to_ne_bytes());
    [copy.clone(), copy, vec![0; 40]].concat()
}

#[test]
fn at_a_count_of_0_the_walk_runs_beside_an_index_that_holds_the_logs_salts_alone() {
    use recorded::unnoted::WALKED;
    let kill = Kill::of(false, "aaa");
    let log = kill.changed(place(0) + PAGE_BYTE);
    kill.lay(&log);
    let main = kill.dir.join(FILE_NAME);
    let share = Share::take(&main);
    let file = kill.log_file();
    let mut first = log[16..24].to_vec();
    first[0] ^= 1;
    let mut second = log[16..24].to_vec();
    second[7] ^= 1;
    for (salts, answer) in [
        (&log[16..24], Err(REFUSED)),
        (&first, Ok(())),
        (&second, Ok(())),
    ] {
        let index = index_at_a_count_of_0(salts, 0);
        fs::write(index_of(&kill.dir), index).expect("write the index");
        let read = kill.positions(0);
        let source = Source {
            frame: 4_120,
            read: &read,
        };
        WALKED.set(Some(Vec::new()));
        let found = compare(share.as_ref(), &main, &file, source, &File::sync_all);
        let walked = WALKED.take().expect("the armed list");
        let passed = answer.is_ok();
        assert_eq!(found, answer, "an index of the salts {salts:?}");
        assert_eq!(walked.is_empty(), passed, "the walk's reads: {salts:?}");
    }
    drop(share);
    assert!(files(&kill.dir) == (kill.main.clone(), log), "both files");
    kill.case.remove();
}

#[test]
fn the_refusals_text_is_whole() {
    let text = "whole commits stand in the spool's log behind a frame that fails; copy the data \
                directory aside with the service stopped and run no word on this root";
    assert_eq!(REFUSED.to_string(), text);
}

fn emptying(code: i32) -> OpenError {
    OpenError::Failed {
        step: "empty the spool's log",
        code,
    }
}

#[test]
fn a_positions_page_of_the_spool_file_that_does_not_read_refuses_an_open_at_a_count_of_0() {
    for (byte, what) in [(0, "the page's type"), (3, "the row count")] {
        for anew in [false, true] {
            let what = format!("{what}; anew: {anew}");
            let mut kill = Kill::of(anew, "aaa");
            let log = kill.changed(place(0) + PAGE_BYTE);
            kill.refuses(&log, &format!("beside the sound file: {what}"));
            let page = (kill.root as usize - 1) * 4_096;
            kill.main[page + byte] ^= 0xff;
            kill.answers(&log, &emptying(rusqlite::ffi::SQLITE_CORRUPT), &what);
            let index = fs::read(index_of(&kill.dir)).expect("read the index");
            assert_eq!(index[16..20], [0; 4], "an admitted count of 0: {what}");
            kill.opens(&kill.log, 3, &format!("the page from the log: {what}"));
            kill.case.remove();
        }
    }
}

#[test]
fn a_failed_read_of_the_positions_refuses_the_open_with_the_engines_code() {
    let kill = Kill::of(false, "aaa");
    let changed = kill.changed(place(kill.span(1).start) + PAGE_BYTE);
    let main = kill.dir.join(FILE_NAME);
    let denied = emptying(rusqlite::ffi::SQLITE_AUTH);
    let ended = emptying(rusqlite::ffi::SQLITE_IOERR_READ);
    for (row, log, answer) in [
        ("a read that passes", &changed, REFUSED),
        ("a denied read", &changed, denied.clone()),
        ("a denied read", &kill.log, denied),
        ("a read that ends the transaction", &changed, ended.clone()),
        ("a read that ends the transaction", &kill.log, ended),
    ] {
        kill.lay(log);
        let mut connection = other(&kill.dir, Duration::ZERO);
        let held = connection.set_db_config(HOLD, true);
        held.expect("keep the log at close");
        if row == "a denied read" {
            let deny = |context: AuthContext<'_>| match context.action {
                AuthAction::Read {
                    table_name: "source",
                    ..
                } => Authorization::Deny,
                _ => Authorization::Allow,
            };
            let denied = connection.authorizer(Some(deny));
            denied.expect("install the authorizer");
        }
        if row == "a read that ends the transaction" {
            let flags = FunctionFlags::SQLITE_UTF8;
            let made = connection.create_aggregate_function("sum", 1, flags, FailedSum);
            made.expect("replace the sum");
        }
        let share = Share::take(&main);
        let file = kill.log_file();
        drop(positioned());
        let syncs = std::cell::Cell::new(0);
        let sync = |log: &File| {
            syncs.set(syncs.get() + 1);
            log.sync_all()
        };
        recorded::unnoted::WALKED.set(Some(Vec::new()));
        let found = rewrite(&connection, share.as_ref(), &main, &file, &sync);
        let walked = recorded::unnoted::WALKED.take().expect("the armed list");
        let noted = positioned();
        let wrote = noted.iter().any(|call| call.0 == "write");
        let acts = (wrote, syncs.get());
        assert_eq!((found, acts), (Err(answer), (false, 0)), "{row}");
        let sound = log == &kill.log;
        if row == "a read that ends the transaction" {
            let from = if sound {
                log.len()
            } else {
                place(kill.span(1).start)
            };
            let mut heads = super::firsts(from as u64, log.len() as u64, 4_096);
            heads.insert(0, ("read", 0, 32));
            assert_eq!(
                (noted, walked),
                (heads, Vec::new()),
                "{row}: the reads of the header and of the first 12 bytes of each frame behind the count alone"
            );
        } else {
            assert_eq!(walked.is_empty(), sound, "{row}: the frames behind");
        }
        assert!(connection.is_autocommit(), "{row}: no transaction stands");
        drop((connection, share));
        assert!(
            files(&kill.dir) == (kill.main.clone(), log.clone()),
            "{row}"
        );
    }
    kill.case.remove();
}

#[test]
fn at_a_count_of_0_the_walk_starts_from_the_log_headers_own_sum() {
    for anew in [false, true] {
        let kill = Kill::of(anew, "aaa");
        let main = kill.dir.join(FILE_NAME);
        let index = index_at_a_count_of_0(&kill.log[16..24], 7);
        let changed = kill.changed(place(0) + PAGE_BYTE);
        let whole = kill.log[..place(kill.ends[2])].to_vec();
        let behind = if anew { Err(REFUSED) } else { Ok(()) };
        for (log, answer, what) in [
            (&whole, Ok(()), "the three appends"),
            (&kill.log, behind, "an earlier filling behind them"),
            (&changed, Err(REFUSED), "a page byte in the first"),
        ] {
            kill.lay(log);
            let share = Share::take(&main);
            fs::write(index_of(&kill.dir), &index).expect("write the index");
            let file = kill.log_file();
            let read = kill.positions(kill.drained);
            let source = Source {
                frame: 4_120,
                read: &read,
            };
            let found = compare(share.as_ref(), &main, &file, source, &File::sync_all);
            assert_eq!(
                found, answer,
                "an index sum of another filling: {what}; anew: {anew}"
            );
            drop(share);
            let kept = files(&kill.dir) == (kill.main.clone(), log.clone());
            assert!(kept, "both files; anew: {anew}");
        }
        kill.case.remove();
    }
}

#[test]
fn a_payload_length_of_four_bytes_tells_nothing() {
    let page = positions_page(4_096, &[(8, 100)]);
    let cell = usize::from(u16::from_be_bytes([page[8], page[9]]));
    assert_eq!(page[cell..cell + 5], [13, 4, 28, 1, 9], "the row's cell");
    let told_with = |length: &[u8]| {
        let mut page = page.clone();
        let row = [length, &page[cell + 1..cell + 14]].concat();
        let at = cell - 32;
        page[at..at + row.len()].copy_from_slice(&row);
        let pointer = u16::try_from(at).expect("a place in the page");
        page[8..10].copy_from_slice(&pointer.to_be_bytes());
        told(&page, 1)
    };
    let lengths: [&[u8]; 4] = [
        &[13],
        &[0x80, 13],
        &[0x80, 0x80, 13],
        &[0x80, 0x80, 0x80, 13],
    ];
    let answers = lengths.map(told_with);
    let expected = [Some(99), Some(99), Some(99), None];
    assert_eq!(answers, expected, "a payload's length of 1 to 4 bytes");
}

#[test]
fn a_payload_past_its_bound_tells_nothing_where_the_page_holds_that_many_bytes_behind_it() {
    let read = |payload: usize| {
        let rows = [(600, 100), (payload - 5 - 8, 1 << 60)];
        let page = positions_page(4_096, &rows);
        let cells = [8, 10].map(|at| usize::from(u16::from_be_bytes([page[at], page[at + 1]])));
        assert!(
            cells[1] + 2 + payload <= 4_096,
            "{payload} bytes behind the cell"
        );
        told(&page, 0)
    };
    let answers = [1_002, 1_003].map(read);
    let expected = [Some(100 + (1 << 60)), None];
    assert_eq!(answers, expected, "a second row at and past the bound");
}

const WALK_PIECE: usize = (1 << 20) / FRAME * FRAME;

fn summed_from_zeros(kill: &Kill, frames: Range<usize>) -> Vec<u8> {
    let big = kill.log[3] & 1 == 1;
    let mut bytes = kill.log[place(frames.start)..place(frames.end)].to_vec();
    let mut sum = (0, 0);
    for one in bytes.chunks_mut(FRAME) {
        sum = summed(big, summed(big, sum, &one[..8]), &one[24..]);
        one[16..20].copy_from_slice(&sum.0.to_be_bytes());
        one[20..24].copy_from_slice(&sum.1.to_be_bytes());
    }
    bytes
}

struct Gap {
    written: usize,
    end: usize,
    behind: Vec<u8>,
}

impl Gap {
    fn length(&self) -> usize {
        self.end + self.behind.len()
    }

    fn lay(&self, kill: &Kill, start: usize) {
        use std::os::unix::fs::MetadataExt;
        kill.lay(&kill.log[..start]);
        let file = kill.log_file();
        file.set_len(self.length() as u64).expect("set the length");
        let zeros = vec![0; self.written];
        for (bytes, at) in [(&zeros, start), (&self.behind, self.end)] {
            file.write_all_at(bytes, at as u64).expect("write the log");
        }
        let found = file.metadata().expect("the log's metadata");
        assert_eq!(
            found.blocks() * 512 < found.len(),
            start + self.written < self.end,
            "fewer blocks than the length asks where the log holds a hole"
        );
    }
}

type Opened = Result<(Position, Position, Vec<Arrival>), OpenError>;
type Reads = Vec<(u64, usize)>;

fn opened_over(
    kill: &Kill,
    open: fn(&std::path::Path) -> Result<IntakeSpool, OpenError>,
) -> (Opened, [Option<Vec<u8>>; 2], Reads) {
    use recorded::unnoted::WALKED;
    WALKED.set(Some(Vec::new()));
    let handle = open(&kill.dir);
    let walked = WALKED.take().expect("the armed list");
    let opened = handle.map(|handle| {
        let name = source("producer");
        let batch = handle.read(&name, Position::START, 10).expect("read");
        let (last, acked) = (handle.last(&name), handle.acked(&name));
        let arrivals = batch.arrivals().to_vec();
        (last.expect("the last"), acked.expect("the acked"), arrivals)
    });
    let reads = walked.into_iter().map(|call| (call.1, call.2)).collect();
    let paths = [kill.dir.join(FILE_NAME), log_of(&kill.dir)];
    (opened, paths.map(|path| fs::read(path).ok()), reads)
}

fn four_gaps(kill: &Kill, start: usize) -> [(Gap, bool, &'static str); 4] {
    let whole = summed_from_zeros(kill, kill.span(2).start..kill.span(3).end);
    let unchained = kill.log[start..start + FRAME].to_vec();
    let edge = start + 3 * WALK_PIECE;
    let gap = |end, behind| Gap {
        written: 0,
        end,
        behind,
    };
    [
        (gap(edge + 5 * FRAME + 7, Vec::new()), false, "nothing"),
        (gap(edge, whole.clone()), true, "commits that chain"),
        (gap(edge, unchained), false, "a frame that does not chain"),
        (
            gap(edge + 100 * FRAME, whole),
            true,
            "commits from inside a piece",
        ),
    ]
}

#[test]
fn a_hole_behind_the_admitted_frames_opens_or_refuses_as_the_same_range_of_written_zeros() {
    let kill = Kill::of(false, "aaaa");
    let start = place(kill.span(2).start);
    for (mut gap, refused, what) in four_gaps(&kill, start) {
        for open in [IntakeSpool::open, IntakeSpool::open_sole] {
            let answers = [0, gap.end - start].map(|written| {
                gap.written = written;
                gap.lay(&kill, start);
                opened_over(&kill, open)
            });
            let [(hole, hole_files, _), (zeros, zeros_files, _)] = answers;
            assert_eq!(hole, zeros, "{what} behind a hole and behind zeros");
            let same = hole_files == zeros_files;
            assert!(same, "both files behind the open: {what}");
            let last = hole.map(|(last, _, arrivals)| (last, arrivals.len()));
            let expected = if refused {
                Err(REFUSED)
            } else {
                Ok((at(BASE + 2), 2))
            };
            assert_eq!(last, expected, "{what} behind the range");
        }
    }
    kill.case.remove();
}

#[test]
fn a_hole_of_64_pieces_costs_the_walk_no_read_behind_the_piece_that_leads_to_it() {
    const READS: usize = 2;
    let kill = Kill::of(false, "aaaa");
    let start = place(kill.span(2).start);
    let behind = summed_from_zeros(&kill, kill.span(2).start..kill.span(3).end);
    let data = start + 65 * WALK_PIECE;
    let last = 100 * FRAME + behind.len();
    let reads: [_; READS] = [(start as u64, WALK_PIECE), (data as u64, last)];
    for (behind, refused, expected) in
        [(behind, true, &reads[..]), (Vec::new(), false, &reads[..1])]
    {
        let gap = Gap {
            written: WALK_PIECE - (1 << 17),
            end: data + 100 * FRAME,
            behind,
        };
        gap.lay(&kill, start);
        let (opened, _, walked) = opened_over(&kill, IntakeSpool::open);
        assert_eq!(opened.err(), refused.then_some(REFUSED), "the open");
        assert_eq!(walked, expected, "each read's offset and length");
    }
    kill.case.remove();
}

#[test]
fn a_seek_that_fails_leaves_the_walk_to_read_every_piece_of_a_hole() {
    use recorded::unnoted::SEEK_FAULT;
    use rustix::io::Errno;
    let kill = Kill::of(false, "aaaa");
    let start = place(kill.span(2).start);
    for (mut gap, refused, what) in four_gaps(&kill, start) {
        gap.written = gap.end - start;
        gap.lay(&kill, start);
        let zeros = opened_over(&kill, IntakeSpool::open);
        let end = gap.length() - (gap.length() - start) % FRAME;
        let every: Reads = (start..end)
            .step_by(WALK_PIECE)
            .map(|at| (at as u64, WALK_PIECE.min(end - at)))
            .collect();
        assert_eq!(every.len(), 4, "the pieces of the range: {what}");
        for code in [Errno::INVAL, Errno::IO] {
            gap.written = 0;
            gap.lay(&kill, start);
            SEEK_FAULT.set(Some(code));
            let hole = opened_over(&kill, IntakeSpool::open);
            SEEK_FAULT.set(None);
            assert_eq!(hole.0.as_ref().err(), refused.then_some(&REFUSED), "{what}");
            assert_eq!(hole.2, every, "every piece is read: {what}; {code}");
            assert!(hole == zeros, "as beside written zeros: {what}; {code}");
        }
    }
    kill.case.remove();
}
