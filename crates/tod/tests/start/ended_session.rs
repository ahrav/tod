use std::fs::{self, File};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};

use tod::link::DOCUMENT_MAX;
use tod::triage::session;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::TaskId;
use tod_runner_child::Launch;

use super::*;
use crate::agent::{self, Act, Report};
use crate::peer_loop::{Sessions, VARIABLE};

/// A bound of the passes that a case steps for one event, so a build in which the event never comes fails the case.
const PASSES: u32 = 1 << 15;

fn beside(settings: &Settings, name: &str) -> PathBuf {
    settings.sessions.with_file_name(name)
}

/// The built peer with the triage course. Its error stream is the file `line`.
pub fn launch(
    settings: &Settings,
    stores: (&dyn RecordStore, &dyn BlobStore),
    id: TaskId,
) -> Launch {
    let (mut words, inputs) = session::launch(settings, stores.0, stores.1, id).expect("a launch");
    let id = id.to_string();
    let (file, errors) = (beside(settings, &id), beside(settings, "errors").join(id));
    fs::write(&file, inputs.into_bytes()).expect("the inputs file");
    let own = ["--inputs", "--errors"].into_iter().zip([file, errors]);
    words.splice(
        3..3,
        own.flat_map(|(word, file)| [word.into(), file.into()]),
    );
    let line = beside(settings, "line");
    let script = format!("exec \"$0\" \"$@\" 2>'{}'", line.display());
    let launch = Launch::new("/bin/sh").env(VARIABLE, "1");
    let launch = launch.arg("-c").arg(script).arg(env!("CARGO_BIN_EXE_tod"));
    words.into_iter().fold(launch, Launch::arg)
}

impl World {
    fn reads(&mut self, mut until: impl FnMut(&PassKind) -> bool) -> bool {
        (0..PASSES).any(|_| {
            std::thread::yield_now();
            until(&self.did())
        })
    }

    /// Steps each 5,000 ms up to the first one with room, and returns what that pass did.
    fn window(&mut self) -> PassKind {
        let steps = (10_000..=WINDOW_MS).step_by(5_000);
        steps.map(|at| self.at(at)).last().expect("a step")
    }
}

/// A session whose first call filled the window and whose second call waits. A second project's bundle stands behind it.
/// Behind the program's end its shell writes the last words and ends with status 3.
fn waiting(name: &str, acts: &[Act]) -> (World, Sessions, Report) {
    let (body, answer) = (BODY.to_owned(), ANSWER.to_owned());
    let calls = [Act::Post { body, answer }, Act::Send(BODY.to_owned())];
    let mut sessions = Sessions::new(name, &[&calls, acts].concat());
    let settings = &mut sessions.settings;
    let line = settings.program[2].replacen("exec ", "", 1);
    settings.program[2] = format!("mkfifo gate\n{line}\necho the last words >&2\nexit 3");
    fs::create_dir(beside(settings, "errors")).expect("the directory `errors`");
    let mut world = World::hosting(name, UNITS, &[], Some(settings.clone()));
    let bundle = tod::triage::route::route(BUNDLE.as_bytes()).expect("a routed post");
    let post = |world: &World, source| {
        let source = SourceId::new(source).expect("a source");
        let posted = world.wired.producer.append(&source, &bundle.arrival);
        posted.expect("the append");
    };
    post(&world, "triage");
    let waits = world.waits.clone();
    let held = world.reads(|_| waits.load(Ordering::SeqCst));
    assert!(held, "a call waits");
    post(&world, BETA);
    assert_eq!(world.at(5_000), PassKind::Quiet);
    let tasks = world.tasks();
    assert_eq!(tasks.len(), 2, "the bundle stands behind the session");
    let report = agent::read_report(&settings.working.join(tasks[0].id.to_string()));
    (world, sessions, report)
}

/// Kills `pid` by a handle on it. Ahead of the signal the three processes of `report` stand behind the handle, each by its
/// start time and its parent, so the handle is on the process that the report names.
fn killed(report: &Report, pid: u32) -> bool {
    // SAFETY: `pidfd_open` takes a process id and no flag.
    let handle = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    let handle = i32::try_from(handle).expect("a descriptor");
    assert!(handle >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: The call above returned this descriptor, and nothing else owns it.
    let handle = unsafe { OwnedFd::from_raw_fd(handle) };
    let ((parent, parent_started), (above, above_started)) = (report.parent, report.grandparent);
    assert_eq!(agent::process(report.pid), (parent, report.started));
    assert_eq!(agent::process(parent), (above, parent_started));
    assert_eq!(agent::process(above).1, above_started);
    let (send, none) = (
        libc::SYS_pidfd_send_signal,
        std::ptr::null::<libc::siginfo_t>(),
    );
    // SAFETY: `handle` is open, and a null `siginfo_t` asks for the one that `kill` would give.
    unsafe { libc::syscall(send, handle.as_raw_fd(), libc::SIGKILL, none, 0) == 0 }
}

/// A process of the session is killed while the call waits. The window's end then gives its room to the neighbor. The
/// program's last words stand in the file of the task where its own end is told.
fn ends(process: fn(&Report) -> u32, word: &str) {
    let (mut world, sessions, report) = waiting("start-ended", &[]);
    let marks = world.marks();
    assert!(killed(&report, process(&report)), "a signal");
    let gone = world.reads(|did| *did == GONE);
    let stands = world.marks() == marks;
    let found = (gone, stands, world.window(), world.marks().2);
    assert_eq!(found, (true, true, PassKind::Claimed, 1), "{word}");
    let tasks = world.tasks();
    let grants = |task: &Task| (task.fencing_token.get(), task.grants_since_step);
    let grants: Vec<_> = tasks.iter().map(grants).collect();
    assert_eq!(grants, [(1, 1); 2], "the ended session's grant counts");
    let (id, beside) = (tasks[0].id, |name| beside(&sessions.settings, name));
    let line = fs::read_to_string(beside("line")).expect("the peer's line");
    let expected = format!("tod peer: task {id} ended with no result: {word}\n");
    assert_eq!(line, expected);
    let words = fs::read(beside("errors").join(id.to_string()));
    let words = words.is_ok_and(|words| words.ends_with(b"the last words\n"));
    assert_eq!(words, word.starts_with("failed"), "{word}");
    world.finish(0);
    sessions.finish();
}

/// Finding C4 of the review of pull request 761: the call of a session that had died was made and paid.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn no_call_of_a_killed_link_is_made_and_the_neighbor_has_the_next_grant() {
    ends(|report| report.grandparent.0, "link");
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_program_that_fails_while_its_call_waits_ends_by_its_status_with_its_last_words() {
    ends(|report| report.pid, "failed program=exit-3");
}

/// The end frame is longer than its pipe, so the link ends once the peer has read the frame.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_whole_turn_that_ends_while_its_call_waits_brings_one_report_behind_the_call() {
    let mut document = r#"{"act":"new","cause":"a guess"}"#.to_owned();
    document.extend(std::iter::repeat_n(' ', DOCUMENT_MAX - document.len()));
    let (result, end) = (Act::Result(document), Act::End("end_turn".to_owned()));
    let (pipe, _) = std::io::pipe().expect("a pipe as the link's output is one");
    // SAFETY: `F_GETPIPE_SZ` takes no argument, and `pipe` is open.
    let holds = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_GETPIPE_SZ) };
    assert!(holds < DOCUMENT_MAX as i32 + 6, "the pipe holds the frame");
    let (mut world, sessions, report) = waiting("start-whole", &[Act::Wait, result, end]);
    let marks = world.marks();
    let gate = Path::new(&report.dir).join("gate");
    let gate = File::options().write(true).open(gate);
    drop(gate.expect("the program at its gate"));
    let (link, _) = report.grandparent;
    let read = world.reads(|_| support::process_state(link) == 'Z');
    let found = (read, world.marks() == marks, world.window());
    assert_eq!(found, (true, true, CALLED), "the call waits on and is made");
    assert_eq!(world.marks().2, 2);
    assert!(world.reads(|did| *did == FINISHED));
    let saved = support::hex(br#""suspected_cause":"a guess""#);
    assert!(world.finish(1).contains(&saved), "the saved document");
    sessions.finish();
}
