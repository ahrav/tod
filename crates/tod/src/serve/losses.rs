use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use tod_core::records::{Key, TaskId, Timestamp};
use tod_kernel::Loss;

use super::health::one_line;
use crate::render::{CANCEL, dash};

/// `Losses::lines` ends at this count of bytes, 3 more a line for its quotes and its comma in the endpoint's answer.
const LISTED: usize = 512 << 10;

/// The writer of `LossLog` waits this long behind a write that took nothing.
const AGAIN: Duration = Duration::from_millis(100);

/// The task and the onset of a loss, each `None` until a row gives it, and whether a read answered `Loss::Holds`.
type Known = (Option<TaskId>, Option<Timestamp>, bool);

type Ask<'a> = &'a dyn Fn(&Key) -> Loss;

/// The keys that `take_lost` handed out.
#[derive(Default)]
pub(super) struct Losses {
    /// Each key that holds a wait, and each one whose reads have failed since it was met.
    asked: BTreeMap<Key, Known>,
    /// Each key that answered `Loss::Ended`. `look` asks for none of them again.
    ended: BTreeSet<Key>,
    /// Each key whose line `tell` handed out.
    told: BTreeSet<Key>,
}

impl Losses {
    /// `ask` is `held_by_loss`. `look` calls it for each key of `met` that stands in neither `asked` nor `ended`, and in a
    /// `period` for each key of `asked`. It returns whether `asked` changed.
    pub(super) fn look(&mut self, ask: Ask<'_>, mut met: Vec<Key>, period: bool) -> bool {
        met.retain(|key| !self.asked.contains_key(key) && !self.ended.contains(key));
        if period {
            met.extend(self.asked.keys().cloned());
        }
        let mut changed = false;
        for key in met {
            let was = self.asked.get(&key).copied();
            let now = match ask(&key) {
                Loss::Holds(task, onset) => Some((Some(task), Some(onset), true)),
                Loss::Unread(task, onset) => {
                    let (known, since, held) = was.unwrap_or_default();
                    Some((known.or(task), since.or(onset), held))
                }
                Loss::Mended => None,
                Loss::Ended => {
                    self.ended.insert(key.clone());
                    None
                }
            };
            changed |= now != was;
            let _ = match now {
                Some(now) => self.asked.insert(key, now),
                None => self.asked.remove(&key),
            };
        }
        changed
    }

    /// The lines of `tod status`, one for each key of `asked` up to `LISTED`, and one that counts the keys past it.
    pub(super) fn lines(&self) -> Arc<[String]> {
        let (mut room, mut lines) = (LISTED, Vec::new());
        for (key, known) in &self.asked {
            let line = line_of(key, *known);
            let Some(left) = room.checked_sub(line.len() + 3) else {
                break;
            };
            room = left;
            lines.push(line);
        }
        let more = self.asked.len() - lines.len();
        if more > 0 {
            let head = "alert kind=unheld subject=- onset_ms=- recorded=no";
            lines.push(format!("{head} reason=losses_not_listed count={more}"));
        }
        lines.into()
    }

    /// Hands `say` one line for each key that answered `Loss::Holds`, once in the life of `self`.
    pub(super) fn tell(&mut self, blobs: &Path, say: impl Fn(Key, String)) {
        for (key, (_, _, held)) in &self.asked {
            if *held && self.told.insert(key.clone()) {
                let (lost, kind, id, _) = words(key);
                let blobs = blobs.display();
                let text = format!("{blobs}: {lost} missing: {kind} {id}");
                say(key.clone(), one_line(text));
            }
        }
    }
}

fn words(key: &Key) -> (&'static str, &'static str, String, &'static str) {
    match key {
        Key::Event(event) => ("payload", "event", event.to_string(), " completion=yes"),
        Key::Wait(job) => ("command", "wait", job.to_string(), ""),
        other => ("row", "key", format!("{other:?}"), ""),
    }
}

fn line_of(key: &Key, (task, onset, _): Known) -> String {
    let (lost, kind, id, completion) = words(key);
    let cancel = task.map_or_else(String::new, |_| format!(" {CANCEL}"));
    let (task, onset) = (dash(task), dash(onset.map(Timestamp::as_millis)));
    let head = format!("alert kind=unheld subject={task} onset_ms={onset} recorded=no");
    format!("{head} reason={lost}_missing {kind}={id}{completion}{cancel}")
}

/// The one writer of the lines that `Losses::tell` hands out, on a thread of its own.
pub struct LossLog {
    lines: mpsc::Sender<(Key, String)>,
    out: mpsc::Receiver<Key>,
}

impl LossLog {
    /// Starts the writer over standard error.
    ///
    /// # Errors
    ///
    /// The error of the thread's start.
    pub fn start() -> io::Result<Self> {
        Self::over(|bytes| {
            let own = io::stderr().as_fd().try_clone_to_owned()?;
            std::fs::File::from(own).write(bytes)
        })
    }

    /// `put` takes a part of a line and returns the count of the bytes that it took. The writer calls it until a line is out
    /// whole, sends the line's key to `out` and only then begins the next line.
    ///
    /// # Errors
    ///
    /// The error of the thread's start.
    pub fn over(
        mut put: impl FnMut(&[u8]) -> io::Result<usize> + Send + 'static,
    ) -> io::Result<Self> {
        let (lines, handed) = mpsc::channel::<(Key, String)>();
        let (written, out) = mpsc::channel();
        let writer = move || {
            for (key, line) in handed {
                let line = format!("tod serve: {line}\n");
                let mut left = line.as_bytes();
                while !left.is_empty() {
                    match put(left) {
                        Ok(took) if took > 0 => left = left.get(took..).unwrap_or_default(),
                        _ => std::thread::sleep(AGAIN),
                    }
                }
                let _ = written.send(key);
            }
        };
        std::thread::Builder::new().spawn(writer)?;
        Ok(Self { lines, out })
    }

    /// Hands the line of `key` to the writer and returns at once.
    pub fn say(&self, key: Key, line: String) {
        let _ = self.lines.send((key, line));
    }

    /// Returns `true` once each line handed over is out, and `false` where `until` passes first.
    pub fn close(self, until: Instant) -> bool {
        drop(self.lines);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if let Err(error) = self.out.recv_timeout(left) {
                return error == mpsc::RecvTimeoutError::Disconnected;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::io::ErrorKind::WouldBlock;
    use std::path::Path;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use super::{CANCEL, LossLog, Losses};
    use tod_core::records::{CorrelationId, EventId, Key, TaskId, Timestamp};
    use tod_kernel::Loss::{self, Ended, Holds, Mended, Unread};

    const LONG: Duration = Duration::from_secs(60);
    const AT: Timestamp = Timestamp::from_millis(7);

    fn task() -> TaskId {
        TaskId::mint(AT, 2).expect("an id")
    }

    fn event(nth: u32) -> Key {
        Key::Event(EventId::mint(AT, nth.into()).expect("an id"))
    }

    fn job() -> CorrelationId {
        CorrelationId::mint(AT, 1).expect("an id")
    }

    /// The set, the count of its questions and the texts that it handed to the log.
    #[derive(Default)]
    struct Set(Losses, Cell<usize>, RefCell<Vec<String>>);

    impl Set {
        /// Returns whether a key changed, and the lines of `tod status`.
        fn look(&mut self, met: &[Key], period: bool, answer: Loss) -> (bool, Vec<String>) {
            let ask = |_: &Key| {
                self.1.set(self.1.get() + 1);
                answer
            };
            let changed = self.0.look(&ask, met.to_vec(), period);
            let say = |_, line| self.2.borrow_mut().push(line);
            self.0.tell(Path::new("/a\nb/blobs"), say);
            (changed, self.0.lines().to_vec())
        }

        fn since(&self) -> (usize, Vec<String>) {
            (self.1.take(), self.2.take())
        }
    }

    fn line(task: &str, onset: &str, cancel: &str) -> Vec<String> {
        let head = format!("alert kind=unheld subject={task} onset_ms={onset} recorded=no");
        vec![format!(
            "{head} reason=command_missing wait={}{cancel}",
            job()
        )]
    }

    fn whole() -> Vec<String> {
        line(&task().to_string(), "7", &format!(" {CANCEL}"))
    }

    fn text() -> Vec<String> {
        vec![format!("/a\\nb/blobs: command missing: wait {}", job())]
    }

    #[test]
    fn a_lost_key_has_one_line_of_the_log_and_stands_until_an_answer_ends_it() {
        let (mut set, held) = (Set::default(), Holds(task(), AT));
        assert_eq!(set.look(&[], true, held), (false, vec![]), "nothing met");
        assert_eq!(set.since(), (0, vec![]));
        let keys = Vec::from_iter((0..71).map(event).chain([Key::Wait(job())]));
        let (changed, lines) = set.look(&keys, false, held);
        let (asked, said) = set.since();
        assert_eq!(
            (changed, asked, lines.len(), said.len()),
            (true, 72, 72, 72)
        );
        assert_eq!((&lines[71..], &said[71..]), (&whole()[..], &text()[..]));
        let stands = (false, lines);
        for (met, period, answer, asked) in [
            (&keys[..], false, Mended, 0),
            (&[], true, held, 72),
            (&[], true, Unread(None, None), 72),
        ] {
            assert_eq!(set.look(met, period, answer), stands, "{answer:?}");
            assert_eq!(set.since(), (asked, vec![]));
        }
        assert_eq!(set.look(&[], true, Mended), (true, vec![]), "the end");
        assert_eq!(set.look(&[], true, held), (false, vec![]), "and no more");
        assert_eq!(set.since(), (72, vec![]));
    }

    /// The first read of the second loss fails, and the key is met no more.
    #[test]
    fn a_loss_that_comes_back_is_asked_for_until_a_read_answers() {
        let (mut set, met) = (Set::default(), [Key::Wait(job())]);
        set.look(&met, false, Holds(task(), AT));
        assert_eq!(set.look(&[], true, Mended), (true, vec![]), "it is back");
        assert_eq!(set.since(), (2, text()));
        let alone = line("-", "-", "");
        assert_eq!(set.look(&met, false, Unread(None, None)), (true, alone));
        assert_eq!(set.look(&[], true, Holds(task(), AT)), (true, whole()));
        assert_eq!(set.since(), (2, vec![]), "asked each time, logged once");
    }

    #[test]
    fn a_first_read_that_fails_shows_what_the_rows_gave_and_logs_nothing_until_one_answers() {
        for (answer, said) in [(Holds(task(), AT), text()), (Ended, vec![])] {
            let (mut set, met) = (Set::default(), [Key::Wait(job())]);
            let part = set.look(&met, false, Unread(None, Some(AT)));
            assert_eq!(part, (true, line("-", "7", "")));
            let named = set.look(&[], true, Unread(Some(task()), None));
            assert_eq!(named, (true, whole()));
            let kept = set.look(&[], true, Unread(None, None));
            assert_eq!(kept, (false, whole()), "nothing is taken back");
            assert_eq!(set.since(), (3, vec![]), "no line of the log");
            set.look(&[], true, answer);
            set.look(&met, false, answer);
            assert_eq!(set.since(), (1, said), "{answer:?}, and met again");
        }
    }

    #[test]
    fn the_lines_end_at_their_bound_and_the_last_one_counts_the_rest() {
        let (mut set, held) = (Set::default(), Holds(task(), AT));
        let size = |lines: &[String]| lines.iter().map(|line| line.len() + 3).sum::<usize>();
        let (_, one) = set.look(&[event(0)], false, held);
        let most = u32::try_from(524_288 / size(&one)).expect("a count");
        let (_, lines) = set.look(&Vec::from_iter((1..most).map(event)), false, held);
        assert_eq!(lines.len(), set.since().0, "the most that fit");
        let (_, more) = set.look(&[most, most + 1].map(event), false, held);
        let (last, named) = more.split_last().expect("lines");
        assert_eq!((named, size(named) <= 524_288), (&lines[..], true));
        let rest = "subject=- onset_ms=- recorded=no reason=losses_not_listed count=2";
        assert_eq!(last, &format!("alert kind=unheld {rest}"));
        assert_eq!(set.since().1.len(), 2, "the log has each");
    }

    /// A stream that takes as many bytes as the next count says, and every byte once the sender of the counts is gone. At a
    /// count of 0 it answers `WouldBlock`, and with no count at hand its write waits.
    fn stalling() -> (LossLog, mpsc::Sender<usize>, Arc<Mutex<String>>) {
        let (room, counts) = mpsc::channel();
        let taken = Arc::new(Mutex::new(String::new()));
        let stream = Arc::clone(&taken);
        let log = LossLog::over(move |bytes| {
            let took = match counts.recv_timeout(LONG) {
                Ok(0) => return Err(WouldBlock.into()),
                Ok(count) => bytes.len().min(count),
                Err(mpsc::RecvTimeoutError::Disconnected) => bytes.len(),
                Err(mpsc::RecvTimeoutError::Timeout) => panic!("no count came"),
            };
            let text = std::str::from_utf8(&bytes[..took]).expect("a text");
            stream.lock().expect("the stream").push_str(text);
            Ok(took)
        });
        (log.expect("a thread"), room, taken)
    }

    /// The set hands its lines over while the stream takes nothing, and each key ends ahead of the stream's first byte.
    #[test]
    fn a_stream_that_stalls_gets_each_line_whole_and_once() {
        let ((log, room, taken), mut losses) = (stalling(), Losses::default());
        let keys = [event(1), Key::Wait(job())];
        for answer in [Holds(task(), AT), Mended, Holds(task(), AT), Mended] {
            losses.look(&|_| answer, keys.to_vec(), true);
            losses.tell(Path::new("/blobs"), |key, line| log.say(key, line));
        }
        for count in [10, 0, 20] {
            room.send(count).expect("the stream");
        }
        drop(room);
        let out = [(); 2].map(|()| log.out.recv_timeout(LONG));
        assert_eq!(out, keys.clone().map(Ok), "each key as its line is out");
        assert!(log.close(Instant::now() + LONG), "and nothing behind them");
        let Key::Event(event) = &keys[0] else {
            unreachable!("an event's key")
        };
        let lines = [
            format!("payload missing: event {event}"),
            format!("command missing: wait {}", job()),
        ];
        let lines = lines.map(|line| format!("tod serve: /blobs: {line}\n"));
        assert_eq!(*taken.lock().expect("the stream"), lines.concat());
    }

    #[test]
    fn a_stop_waits_for_the_lines_that_are_not_out_until_its_time_is_over() {
        for (time, out) in [(Duration::ZERO, false), (LONG, true)] {
            let (log, room, taken) = stalling();
            log.say(event(1), "a line".to_owned());
            let room = (!out).then_some(room);
            assert_eq!(log.close(Instant::now() + time), out);
            drop(room);
            let line = taken.lock().expect("the stream").clone();
            assert!(!out || line == "tod serve: a line\n", "{line}");
        }
    }
}
