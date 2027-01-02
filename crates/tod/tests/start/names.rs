use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Cursor, ErrorKind, Write};
use std::os::unix::fs::MetadataExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use tod::link::{TurnEnd, write_answer, write_call, write_end, write_names};
use tod::peer::{Cause, Ended, HostSide, Hosting, run};
use tod_core::records::{CompartmentId, ScopeId, Serves, Task, Timestamp};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WakeContext};

use crate::agent::Act;
use crate::peer::{guarded, task};
use crate::peer_loop::{QUIET, Sessions};

const OWN: &str = "user:[4026531837]\nmnt:[4026531841]\nnet:[4026531840]\npid:[4026531836]\nroot:[66305:135778856]\nkeys:absent\nrun:bare\n";
const LINK: &str = "user:[4026532705]\nmnt:[4026532706]\nnet:[4026532709]\npid:[4026532711]\nroot:[66305:135778856]\nkeys:absent\nrun:bare\n";
const OUT_OF_FORM: [(usize, &str); 6] = [
    (1, "\n"),
    (0, "user:[]\n"),
    (0, "user:[04026532705]\n"),
    (0, "user:[+4026532705]\n"),
    (0, "user:4026532705\n"),
    (0, " user:[4026532705]\n"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Sent(RunRequest),
    Started,
    Wrote(Vec<u8>),
    WriteFailed,
    Ended,
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<Entry>>>);

impl Log {
    fn push(&self, entry: Entry) {
        let mut log = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match (log.last_mut(), entry) {
            (Some(Entry::Wrote(written)), Entry::Wrote(more)) => written.extend(more),
            (_, entry) => log.push(entry),
        }
    }
}

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.push(Entry::Wrote(bytes.to_vec()));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Host(Log, VecDeque<RunReply>);

impl HostSide for Host {
    fn send(&mut self, request: &RunRequest) -> io::Result<()> {
        self.0.push(Entry::Sent(request.clone()));
        Ok(())
    }

    fn reply(&mut self) -> io::Result<Option<RunReply>> {
        Ok(self.1.pop_front())
    }
}

struct ScriptedUnit {
    log: Log,
    own: Option<&'static str>,
    frames: Option<Vec<u8>>,
    reads: bool,
}

struct Answers {
    log: Log,
    read: bool,
}

impl Write for Answers {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.read {
            return self.log.write(bytes);
        }
        self.log.push(Entry::WriteFailed);
        Err(ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Hosting for ScriptedUnit {
    type Input = Answers;
    type Output = Cursor<Vec<u8>>;
    type Child = Log;

    fn own_names(&self) -> Option<io::Result<Vec<u8>>> {
        let own = self.own.map(|own| own.as_bytes().to_vec());
        Some(own.ok_or_else(|| ErrorKind::PermissionDenied.into()))
    }

    fn start(self) -> io::Result<(Answers, Cursor<Vec<u8>>, Log)> {
        self.log.push(Entry::Started);
        let frames = self.frames.ok_or(ErrorKind::NotFound)?;
        let answers = Answers {
            log: self.log.clone(),
            read: self.reads,
        };
        Ok((answers, Cursor::new(frames), self.log))
    }

    fn end(log: Log) -> io::Result<bool> {
        log.push(Entry::Ended);
        Ok(true)
    }
}

pub fn context() -> RunReply {
    let at = Timestamp::from_millis(5);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let row = Task::new(task(), Serves::Goal, scope, CompartmentId::of(scope), at);
    RunReply::WakeContext(WakeContext::new(row, vec![], vec![], vec![], vec![]))
}

fn frame(write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> Vec<u8> {
    let mut frame = Vec::new();
    write(&mut frame).expect("a frame");
    frame
}

fn names(names: &str) -> Vec<u8> {
    frame(|frame| write_names(frame, names.as_bytes()))
}

fn session() -> Vec<u8> {
    let end = |frame: &mut Vec<u8>| write_end(frame, TurnEnd::EndTurn, QUIET.as_bytes());
    [frame(|frame| write_call(frame, b"body")), frame(end)].concat()
}

fn hosted(own: Option<&'static str>, frames: Option<Vec<u8>>) -> (Ended, Vec<Entry>) {
    hosted_by(true, own, frames)
}

fn hosted_by(
    reads: bool,
    own: Option<&'static str>,
    frames: Option<Vec<u8>>,
) -> (Ended, Vec<Entry>) {
    let log = Log::default();
    let unit = ScriptedUnit {
        log: log.clone(),
        own,
        frames,
        reads,
    };
    let replies = [
        context(),
        RunReply::Model(b"answer".to_vec()),
        RunReply::Stepped,
    ];
    let ended = run(Host(log.clone(), replies.into()), Some(unit));
    let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
    (ended, log.clone())
}

fn unfinished(cause: Cause) -> Ended {
    Ended::NoResult(task(), cause)
}

fn opened(rest: &[Entry]) -> Vec<Entry> {
    let opened = [Entry::Sent(RunRequest::WakeContext), Entry::Started];
    [&opened, rest].concat()
}

#[test]
fn a_link_whose_four_names_differ_reads_one_empty_answer_and_then_its_session() {
    let found = hosted(Some(OWN), Some([names(LINK), session()].concat()));
    let written = |answer: &[u8]| Entry::Wrote(frame(|frame| write_answer(frame, answer)));
    let step = Step::new(vec![], vec![], vec![], StepEnd::Finish);
    let expected = opened(&[
        written(b""),
        Entry::Sent(RunRequest::ProviderCall(b"body".to_vec())),
        written(b"answer"),
        Entry::Ended,
        Entry::Sent(RunRequest::CommitStep(step)),
    ]);
    assert_eq!(found, (Ended::Stepped, expected));
}

#[test]
fn a_link_that_reads_no_answer_ends_with_no_step_and_no_request_behind_its_names() {
    let frames = [names(LINK), session()].concat();
    let found = hosted_by(false, Some(OWN), Some(frames));
    let expected = opened(&[Entry::WriteFailed, Entry::Ended]);
    assert_eq!(found, (unfinished(Cause::Unit), expected));
}

#[test]
fn a_refused_write_of_the_empty_answer_behind_four_other_names_ends_under_the_word_unit() {
    let frames = [names(LINK), session()].concat();
    let (ended, log) = hosted_by(false, Some(OWN), Some(frames));
    let line = format!("tod peer: task {} ended with no result: unit", task());
    assert_eq!(ended.line(), Some(line));
    assert_eq!(log, opened(&[Entry::WriteFailed, Entry::Ended]));
}

#[test]
fn an_equal_name_and_a_text_out_of_its_form_each_end_the_link_with_no_answer() {
    let lines: Vec<&str> = LINK.split_inclusive('\n').collect();
    let own: Vec<&str> = OWN.split_inclusive('\n').collect();
    let with = |at: usize, line: &str| {
        let mut lines = lines.clone();
        lines[at] = line;
        lines.concat()
    };
    let mut refused: Vec<String> = (0..4).map(|at| with(at, own[at])).collect();
    refused.extend(OUT_OF_FORM.map(|(at, line)| with(at, line)));
    refused.extend([
        [lines[1], lines[0], &lines[2..].concat()].concat(),
        [LINK, "uts:[9]\n"].concat(),
        [LINK, "\n"].concat(),
        lines[..3].concat(),
        lines[..4].concat(),
        lines[..5].concat(),
        [LINK, lines[4]].concat(),
        with(5, "keys:open\n"),
        with(6, "run:held\n"),
        LINK.trim_end().to_owned(),
        with(0, "user:[04026531837]\n"),
        with(0, "cgroup:[4026532705]\n"),
    ]);
    let ended = (unfinished(Cause::Unit), opened(&[Entry::Ended]));
    for link in refused {
        let frames = [names(&link), session()].concat();
        assert_eq!(hosted(Some(OWN), Some(frames)), ended, "{link:?}");
    }
    for own in [None, Some(""), Some("user:[1]\nmnt:[2]\nnet:[3]\n")] {
        let frames = [names(LINK), session()].concat();
        assert_eq!(hosted(own, Some(frames)), ended, "the peer's own: {own:?}");
    }
}

#[test]
fn a_link_on_another_root_than_the_expected_one_reads_no_answer() {
    let (names, behind) = LINK.split_once("root:[66305:135778856]").unwrap();
    let on = |device: u64, inode: u64| {
        let link = format!("{names}root:[{device}:{inode}]{behind}");
        hosted(Some(OWN), Some([self::names(&link), session()].concat()))
    };
    assert_eq!(on(66_305, 135_778_856).0, Ended::Stepped, "its own");
    let own = std::fs::metadata("/").expect("the peer's own `/`");
    for (device, inode) in [
        (own.dev(), own.ino()),
        (66_305, 135_778_857),
        (66_306, 135_778_856),
        (135_778_856, 66_305),
        (7, 9),
    ] {
        let ended = (unfinished(Cause::Unit), opened(&[Entry::Ended]));
        assert_eq!(on(device, inode), ended, "{device}:{inode}");
    }
}

#[test]
fn a_course_hears_one_failed_turn_for_a_session_refused_at_its_names_and_none_for_a_failed_start() {
    use tod::peer::{Course, Event, Move, run_course};

    struct Heard(Log, Vec<(Event, Vec<Entry>)>);

    impl Course for Heard {
        fn next(&mut self, event: Event) -> Move {
            let first = matches!(event, Event::Context(_));
            let log = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
            self.1.push((event, log.clone()));
            if first { Move::Session } else { Move::Exit }
        }

        fn call_cap(&self) -> Option<u32> {
            None
        }
    }

    let lines: Vec<&str> = LINK.split_inclusive('\n').collect();
    let own: Vec<&str> = OWN.split_inclusive('\n').collect();
    let equal = [&lines[..3], &own[3..]].concat().concat();
    let equal = Some([names(&equal), session()].concat());
    let other = || Some([names(LINK), session()].concat());
    let RunReply::WakeContext(woken) = context() else {
        panic!("the reply that holds a context");
    };
    let woken = (
        Event::Context(woken),
        vec![Entry::Sent(RunRequest::WakeContext)],
    );
    let line = format!("tod peer: task {} ended with no result: unit", task());
    let (waited, unwritten) = ([Entry::Ended], [Entry::WriteFailed, Entry::Ended]);
    for (reads, own, frames, rest) in [
        (true, None, other(), &waited[..]),
        (true, Some(OWN), Some(session()), &waited),
        (true, Some(OWN), Some(Vec::new()), &waited),
        (true, Some(OWN), equal, &waited),
        (false, Some(OWN), other(), &unwritten),
        (true, Some(OWN), None, &[]),
    ] {
        let log = Log::default();
        let behind = opened(rest);
        let failed = (Event::Ended(TurnEnd::Failed, Vec::new()), behind.clone());
        let heard = [Some(woken.clone()), frames.is_some().then_some(failed)];
        let heard: Vec<_> = heard.into_iter().flatten().collect();
        let unit = ScriptedUnit {
            log: log.clone(),
            own,
            frames,
            reads,
        };
        let mut course = Heard(log.clone(), Vec::new());
        let host = Host(log.clone(), [context()].into());
        let (ended, _) = run_course(host, Some(unit), &mut course);
        assert_eq!(course.1, heard, "{own:?} {reads} {rest:?}");
        assert_eq!(ended, unfinished(Cause::Unit), "{own:?} {reads} {rest:?}");
        assert_eq!(ended.line(), Some(line.clone()));
        let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(*log, behind, "{own:?} {reads} {rest:?}");
    }
}

#[test]
fn a_cap_counts_the_calls_behind_the_names_alone_and_cuts_no_session_ahead_of_their_compare() {
    use tod::peer::{Course, Event, Move, run_course};

    struct Capped(u32, Vec<Event>);

    impl Course for Capped {
        fn next(&mut self, event: Event) -> Move {
            let first = matches!(event, Event::Context(_));
            self.1.push(event);
            if first { Move::Session } else { Move::Exit }
        }

        fn call_cap(&self) -> Option<u32> {
            Some(self.0)
        }
    }

    let lines: Vec<&str> = LINK.split_inclusive('\n').collect();
    let own: Vec<&str> = OWN.split_inclusive('\n').collect();
    let equal = [&lines[..3], &own[3..]].concat().concat();
    let calls = |count: usize| frame(|frame| write_call(frame, b"body")).repeat(count);
    let served = |turns: usize| {
        let written = |answer: &[u8]| Entry::Wrote(frame(|frame| write_answer(frame, answer)));
        let asked = Entry::Sent(RunRequest::ProviderCall(b"body".to_vec()));
        let turns = (0..turns).flat_map(|_| [asked.clone(), written(b"answer")]);
        let ended = turns.chain([Entry::Ended]);
        [written(b"")].into_iter().chain(ended).collect::<Vec<_>>()
    };
    let RunReply::WakeContext(woken) = context() else {
        panic!("the reply that holds a context");
    };
    let cut = (Event::Cut, unfinished(Cause::Cut));
    let quiet = Event::Ended(TurnEnd::EndTurn, QUIET.as_bytes().to_vec());
    let ended = (quiet, unfinished(Cause::Turn(TurnEnd::EndTurn)));
    let failed = Event::Ended(TurnEnd::Failed, Vec::new());
    let refused = (failed, unfinished(Cause::Unit));
    let (same, spent) = (&*equal, [calls(1), session()].concat());
    for (cap, own, link, behind, turns, (event, end)) in [
        (2, Some(OWN), LINK, calls(3), Some(2), cut.clone()),
        (2, Some(OWN), LINK, spent, Some(2), ended),
        (0, Some(OWN), LINK, calls(1), Some(0), cut),
        (0, Some(OWN), same, calls(1), None, refused.clone()),
        (0, None, LINK, calls(1), None, refused),
    ] {
        let rest = turns.map_or_else(|| vec![Entry::Ended], served);
        let log = Log::default();
        let unit = ScriptedUnit {
            log: log.clone(),
            own,
            frames: Some([names(link), behind].concat()),
            reads: true,
        };
        let answer = RunReply::Model(b"answer".to_vec());
        let replies = [context(), answer.clone(), answer.clone(), answer];
        let mut course = Capped(cap, Vec::new());
        let (found, _) = run_course(Host(log.clone(), replies.into()), Some(unit), &mut course);
        let heard = [Event::Context(woken.clone()), event];
        assert_eq!(course.1, heard, "a cap of {cap}, {own:?}, {link:?}");
        assert_eq!(found, end, "a cap of {cap}, {own:?}, {link:?}");
        let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(*log, opened(&rest), "a cap of {cap}, {own:?}, {link:?}");
    }
}

struct LiveLink {
    words: Vec<OsString>,
    own: Vec<u8>,
}

impl Hosting for LiveLink {
    type Input = ChildStdin;
    type Output = ChildStdout;
    type Child = Child;

    fn own_names(&self) -> Option<io::Result<Vec<u8>>> {
        Some(Ok(self.own.clone()))
    }

    fn start(self) -> io::Result<(ChildStdin, ChildStdout, Child)> {
        let mut link = Command::new(env!("CARGO_BIN_EXE_tod"))
            .arg("link")
            .args(self.words)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = link.stdin.take().expect("a piped input");
        let output = link.stdout.take().expect("a piped output");
        Ok((input, output, link))
    }

    fn end(mut link: Child) -> io::Result<bool> {
        link.wait().map(|status| status.success())
    }
}

#[test]
fn the_built_link_runs_its_session_only_under_a_peer_with_four_other_names_that_names_its_root() {
    let shared = tod::link::names::own().expect("the names of this process");
    let made = std::fs::metadata("/").expect("the link's own `/`");
    let text = String::from_utf8(shared.clone()).expect("a text");
    let behind: String = text.split_inclusive('\n').skip(5).collect();
    let other = |inode: u64, behind: &str| {
        let names = "user:[1]\nmnt:[2]\nnet:[3]\npid:[4]";
        format!("{names}\nroot:[{}:{inode}]\n{behind}", made.dev()).into_bytes()
    };
    let inside = "keys:absent\nrun:bare\n";
    for (own, ended) in [
        (other(made.ino(), &behind), Ended::Stepped),
        (other(made.ino() + 1, &behind), unfinished(Cause::Unit)),
        (other(made.ino(), inside), unfinished(Cause::Unit)),
        (shared, unfinished(Cause::Unit)),
    ] {
        let acts = [Act::Result(QUIET.into()), Act::End("end_turn".into())];
        let sessions = Sessions::new("names-live", &acts);
        let words = sessions.words(task()).split_off(1);
        let link = LiveLink { words, own };
        let host = Host(Log::default(), [context(), RunReply::Stepped].into());
        let found = guarded("the peer's loop", move || run(host, Some(link)));
        assert_eq!(found, ended);
        sessions.finish();
    }
}

#[test]
fn another_first_frame_a_second_names_frame_and_a_unit_that_does_not_start_send_no_step() {
    let call = frame(|frame| write_call(frame, b"body"));
    let behind = [call, names(LINK), session()].concat();
    for frames in [session(), behind, Vec::new()] {
        let found = hosted(Some(OWN), Some(frames));
        let ended = (unfinished(Cause::Unit), opened(&[Entry::Ended]));
        assert_eq!(found, ended);
    }
    let twice = [names(LINK), names(LINK), session()].concat();
    let empty = Entry::Wrote(frame(|frame| write_answer(frame, b"")));
    let ended = (unfinished(Cause::Frame), opened(&[empty, Entry::Ended]));
    assert_eq!(hosted(Some(OWN), Some(twice)), ended);
    let unstarted = (unfinished(Cause::Unit), opened(&[]));
    assert_eq!(hosted(Some(OWN), None), unstarted);
}

#[test]
fn a_byte_behind_a_names_bracket_and_a_number_out_of_its_form_end_the_link_on_each_line() {
    let lines: Vec<&str> = LINK.split_inclusive('\n').collect();
    let own: Vec<&str> = OWN.split_inclusive('\n').collect();
    let ended = (unfinished(Cause::Unit), opened(&[Entry::Ended]));
    let forms = |line: &str| {
        let whole = line.trim_end();
        let (kind, number) = whole.split_once(":[").expect("a name of the literal");
        let number = number.trim_end_matches(']');
        [
            format!("{whole} \n"),
            format!("{whole}x\n"),
            format!("{whole}]\n"),
            format!("{whole}\r\n"),
            format!("{whole}\0\n"),
            format!("{kind}:[0{number}]\n"),
            format!("{kind}:[+{number}]\n"),
            format!("{kind}:[{number} ]\n"),
            format!("{kind}:[ {number}]\n"),
            format!("{kind}:[]\n"),
            format!("{kind}:[{number}\n"),
            format!("{kind}:{number}\n"),
            format!(" {whole}\n"),
            "\n".to_owned(),
        ]
    };
    let placed = |lines: &[&str], at: usize, form: &str| {
        let mut lines = lines.to_vec();
        lines[at] = form;
        lines.concat()
    };
    for at in 0..5 {
        for form in forms(lines[at]) {
            if OUT_OF_FORM.contains(&(at, &*form)) {
                continue;
            }
            let link = placed(&lines, at, &form);
            let frames = [names(&link), session()].concat();
            assert_eq!(hosted(Some(OWN), Some(frames)), ended, "{link:?}");
        }
        for form in forms(own[at]) {
            let own = placed(&own, at, &form);
            let frames = [names(LINK), session()].concat();
            let found = hosted(Some(own.clone().leak()), Some(frames));
            assert_eq!(found, ended, "the peer's own: {own:?}");
        }
    }
}
