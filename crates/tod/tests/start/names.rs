use std::collections::VecDeque;
use std::io::{self, Cursor, ErrorKind, Write};
use std::sync::{Arc, Mutex, PoisonError};

use tod::link::{TurnEnd, write_answer, write_call, write_end, write_names};
use tod::peer::{Ended, HostSide, Hosting, run};
use tod_core::records::{CompartmentId, ScopeId, Serves, Task, Timestamp};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd, WakeContext};

use crate::peer::task;
use crate::peer_loop::QUIET;

const OWN: &str = "user:[1]\nmnt:[2]\nnet:[3]\npid:[4]\n";
const LINK: &str = "user:[5]\nmnt:[6]\nnet:[7]\npid:[8]\n";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Sent(RunRequest),
    Started,
    Wrote(Vec<u8>),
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
}

impl Hosting for ScriptedUnit {
    type Input = Log;
    type Output = Cursor<Vec<u8>>;
    type Child = Log;

    fn own_names(&self) -> Option<io::Result<Vec<u8>>> {
        let own = self.own.map(|own| own.as_bytes().to_vec());
        Some(own.ok_or_else(|| ErrorKind::PermissionDenied.into()))
    }

    fn start(self) -> io::Result<(Log, Cursor<Vec<u8>>, Log)> {
        self.log.push(Entry::Started);
        let frames = self.frames.ok_or(ErrorKind::NotFound)?;
        Ok((self.log.clone(), Cursor::new(frames), self.log))
    }

    fn end(log: Log) -> io::Result<()> {
        log.push(Entry::Ended);
        Ok(())
    }
}

fn context() -> RunReply {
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
    let log = Log::default();
    let unit = ScriptedUnit {
        log: log.clone(),
        own,
        frames,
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
fn an_equal_name_and_a_text_out_of_its_form_each_end_the_link_with_no_answer() {
    let lines: Vec<&str> = LINK.split_inclusive('\n').collect();
    let own: Vec<&str> = OWN.split_inclusive('\n').collect();
    let with = |at: usize, line: &str| {
        let mut lines = lines.clone();
        lines[at] = line;
        lines.concat()
    };
    let mut refused: Vec<String> = (0..4).map(|at| with(at, own[at])).collect();
    refused.extend([
        OWN.to_owned(),
        with(1, "\n"),
        [lines[1], lines[0], lines[2], lines[3]].concat(),
        [LINK, "uts:[9]\n"].concat(),
        [LINK, "\n"].concat(),
        lines[..3].concat(),
        LINK.trim_end().to_owned(),
        with(0, "user:[]\n"),
        with(0, "user:[01]\n"),
        with(0, "user:[+5]\n"),
        with(0, "user:5\n"),
        with(0, " user:[5]\n"),
        with(0, "cgroup:[5]\n"),
    ]);
    let ended = (Ended::NoStep, opened(&[Entry::Ended]));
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
fn another_first_frame_a_second_names_frame_and_a_unit_that_does_not_start_send_no_step() {
    let call = frame(|frame| write_call(frame, b"body"));
    let behind = [call, names(LINK), session()].concat();
    for frames in [session(), behind, Vec::new()] {
        let found = hosted(Some(OWN), Some(frames));
        assert_eq!(found, (Ended::NoStep, opened(&[Entry::Ended])));
    }
    let twice = [names(LINK), names(LINK), session()].concat();
    let empty = Entry::Wrote(frame(|frame| write_answer(frame, b"")));
    let ended = opened(&[empty, Entry::Ended]);
    assert_eq!(hosted(Some(OWN), Some(twice)), (Ended::NoStep, ended));
    assert_eq!(hosted(Some(OWN), None), (Ended::NoStep, opened(&[])));
}
