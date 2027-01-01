use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio, exit};
use std::sync::Arc;

use tod::serve::run::{Stepped, Woke};
use tod::triage::inputs::{Bundle, Delivered, INPUTS_MAX, Snapshot};
use tod::triage::judgment::{Delivery, Observed};
use tod_core::ports::failure_bundles::finding;
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryKey, DestinationId, EffectKind, EventId, EventStatus, Key,
    OperationId, OperationState, ScopeId, Serves, Task, TaskState, Timestamp,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::WakeContext;
use tod_kernel::PassKind;
use tod_runner_child::wire;

use crate::agent::Act;
use crate::configured::{self, Client, Door};
use crate::peer::{guarded, task};
use crate::peer_loop::{QUIET, Sessions, VARIABLE};
use crate::support::{self, Case, Log, START, StoreClock};

#[path = "last_words.rs"]
mod last_words;

const TOD: &str = env!("CARGO_BIN_EXE_tod");

/// The service starts `tod peer` from its own image, and the image of a service inside a case is this test binary.
extern "C" fn become_tod() {
    let mut words: Vec<OsString> = std::env::args_os().skip(1).collect();
    let arm = [words.first(), words.get(3)];
    if arm == [Some(&"peer".into()), Some(&"--inputs".into())] {
        if std::env::var_os(VARIABLE).is_some_and(|value| value == "1") {
            if cfg!(feature = "test-no-unit") {
                strip_unit(&mut words);
            }
            let _ = Command::new(TOD).args(words).exec();
        }
        exit(1);
    }
}

fn strip_unit(words: &mut Vec<OsString>) {
    let unit = ["--wrap", "--hide", "--cover", "--show"].map(OsString::from);
    while words.len() > 8 && unit.contains(&words[7]) {
        words.drain(7..9);
    }
}

#[used]
// SAFETY: the loader calls `become_tod` once before `main` through `.init_array`; it uses the C ABI and ignores the
// loader's arguments.
#[unsafe(link_section = ".init_array")]
static BECOME_TOD: extern "C" fn() = become_tod;

#[test]
fn the_stand_in_hands_the_built_peer_a_units_option_that_no_value_follows() {
    let prefix = [
        "peer",
        "s",
        "w",
        "--inputs",
        "/i/0123456789abcdef0123456789abcdef",
        "--errors",
        "/e/0123456789abcdef0123456789abcdef",
    ];
    let mut words = prefix.map(OsString::from).to_vec();
    words.extend(["--hide", "/h", "--wrap"].map(OsString::from));
    strip_unit(&mut words);
    assert_eq!(words, [&prefix[..], &["--wrap"]].concat());
}

fn line(task: impl std::fmt::Display, word: &str) -> String {
    format!("tod peer: task {task} ended with no result: {word}\n")
}

fn file(sessions: &Sessions) -> PathBuf {
    let name = task().to_string();
    sessions.settings.sessions.with_file_name(name)
}

fn errors(sessions: &Sessions) -> PathBuf {
    let dir = sessions.settings.sessions.with_file_name("errors");
    dir.join(task().to_string())
}

fn arm(sessions: &Sessions) -> Child {
    arm_under(sessions, Some("1"))
}

fn arm_under(sessions: &Sessions, variable: Option<&str>) -> Child {
    let mut words = sessions.words(task());
    let unit: &[&str] = if cfg!(feature = "test-no-unit") && variable == Some("1") {
        &[]
    } else {
        &["--wrap", "/w", "--hide", "/h", "--cover", "/c"]
    };
    let own = unit.iter().map(OsString::from);
    let own = own.chain(["--inputs".into(), file(sessions).into()]);
    let own = own.chain(["--errors".into(), errors(sessions).into()]);
    words.splice(3..3, own);
    let mut peer = Command::new(TOD);
    peer.args(words).env_clear();
    peer.envs(variable.map(|value| (VARIABLE, value)));
    peer.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    peer.spawn().expect("the built peer starts")
}

fn asked(peer: &mut Child) -> Option<RunRequest> {
    let output = peer.stdout.as_mut().expect("a piped output");
    wire::read_request(output).expect("a request or the output's end")
}

fn reply(peer: &mut Child, reply: &RunReply) {
    let frame = wire::reply_frame(reply).expect("the reply encodes");
    let input = peer.stdin.as_mut().expect("a piped input");
    input.write_all(&frame).expect("the peer reads its reply");
}

fn ended(peer: Child) -> (Option<i32>, String) {
    let ran = peer.wait_with_output().expect("the peer's exit");
    let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
    (ran.status.code(), errors)
}

fn padded(len: u64) -> Vec<u8> {
    let mut inputs = Snapshot::from(None).into_bytes();
    inputs.resize(usize::try_from(len).expect("a length"), b' ');
    inputs
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn an_inputs_file_that_does_not_read_inside_its_bound_ends_the_run_with_no_step_and_the_word_host()
{
    guarded("the built peer", || {
        let sessions = Sessions::new("arm-inputs", &[]);
        let refused = |what: &str| {
            let mut peer = arm(&sessions);
            assert_eq!(asked(&mut peer), None, "{what}");
            assert_eq!(ended(peer), (Some(1), line(task(), "host")), "{what}");
        };
        refused("an absent file");
        let write = |bytes: &[u8]| fs::write(file(&sessions), bytes).expect("the inputs file");
        write(&padded(INPUTS_MAX + 1));
        refused("a file of one byte more than the bound");
        write(b"[null,null");
        refused("a file that is cut");
        write(&padded(INPUTS_MAX));
        let mut peer = arm(&sessions);
        let first = asked(&mut peer);
        assert_eq!(first, Some(RunRequest::WakeContext), "a file at the bound");
        assert_eq!(ended(peer), (Some(1), line(task(), "host")));
        fs::remove_file(file(&sessions)).expect("the inputs file is removed");
        let made = Command::new("mkfifo").arg(file(&sessions)).status();
        assert!(made.expect("the program mkfifo").success());
        let mut peer = arm(&sessions);
        let writer = File::options().write(true).open(file(&sessions));
        let mut writer = writer.expect("the FIFO opens beside its reader");
        let past = writer.write_all(&padded(INPUTS_MAX + 1));
        past.expect("the peer reads one byte past the bound");
        assert_eq!(asked(&mut peer), None, "a file that does not end");
        assert_eq!(ended(peer), (Some(1), line(task(), "host")));
        drop(writer);
        sessions.finish();
    });
}

fn bundled() -> (WakeContext, Snapshot, OperationId) {
    let at = Timestamp::from_millis(5);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let (home, event) = (CompartmentId::of(scope), EventId::mint(at, 1));
    let event = event.expect("a time inside the id range");
    let observed = Observed {
        build: "b".to_owned(),
        seed: 7,
        invariant: "i".to_owned(),
    };
    let finding = finding("b", 7, "i").expect("a finding");
    let serves = Serves::Finding(finding);
    let row = Task::new(task(), serves, scope, home, at);
    let context = WakeContext::new(row, vec![], vec![], vec![], vec![event]);
    let delivery = Delivery {
        key: DeliveryKey::new("d-1").expect("a key"),
        event,
        payload: ContentHash::of(b"payload"),
    };
    let bundle = Some(Bundle { finding, observed });
    let report = EffectKind::new("report").expect("a kind");
    let to = DestinationId::new("private").expect("a destination");
    let report = OperationId::derive(home, task(), serves, &report, &to);
    let inputs = Some(Delivered { delivery, bundle });
    (context, inputs.into(), report)
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_session_past_the_call_cap_ends_with_no_step_and_the_one_line_of_the_word_cut() {
    guarded("the built peer", || {
        let post = Act::Post {
            body: "body".to_owned(),
            answer: "answer".to_owned(),
        };
        let sessions = Sessions::new("arm-cut", &vec![post; 33]);
        let (context, inputs, report) = bundled();
        fs::write(file(&sessions), inputs.into_bytes()).expect("the inputs file");
        let mut peer = arm(&sessions);
        assert_eq!(asked(&mut peer), Some(RunRequest::WakeContext));
        reply(&mut peer, &RunReply::WakeContext(context));
        let held = RunRequest::Read(Key::Operation(report));
        assert_eq!(asked(&mut peer), Some(held));
        reply(&mut peer, &RunReply::Refused(RunRefusal::Denied));
        for call in 1..=32 {
            let body = RunRequest::ProviderCall(b"body".to_vec());
            assert_eq!(asked(&mut peer), Some(body), "call {call}");
            reply(&mut peer, &RunReply::Model(b"answer".to_vec()));
        }
        assert_eq!(asked(&mut peer), None, "no call behind the cap and no step");
        assert_eq!(ended(peer), (Some(1), line(task(), "cut")));
        sessions.finish();
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_judgment_that_stands_unconfirmed_ends_the_run_with_no_step_and_the_word_host() {
    guarded("the built peer", || {
        let acts = [
            Act::Result(QUIET.to_owned()),
            Act::End("end_turn".to_owned()),
        ];
        let sessions = Sessions::new("arm-unconfirmed", &acts);
        let (context, inputs, _) = bundled();
        let (home, serves) = (context.task.compartment, context.task.serves);
        fs::write(file(&sessions), inputs.into_bytes()).expect("the inputs file");
        let mut peer = arm(&sessions);
        assert_eq!(asked(&mut peer), Some(RunRequest::WakeContext));
        reply(&mut peer, &RunReply::WakeContext(context));
        assert!(matches!(asked(&mut peer), Some(RunRequest::Read(_))));
        reply(&mut peer, &RunReply::Refused(RunRefusal::Denied));
        let Some(RunRequest::RequestEffect(effect)) = asked(&mut peer) else {
            panic!("the session's judgment is requested");
        };
        let own = OperationId::derive(home, task(), serves, &effect.kind, &effect.destination);
        reply(&mut peer, &RunReply::Effect(own, OperationState::Unknown));
        assert_eq!(asked(&mut peer), None, "no step");
        assert_eq!(ended(peer), (Some(1), line(task(), "host")));
        sessions.finish();
    });
}

#[test]
fn the_triage_arm_starts_no_program_outside_a_unit_that_does_not_start_and_ends_with_the_word_unit()
{
    guarded("the built peer", || {
        let acts = [
            Act::Result(QUIET.to_owned()),
            Act::End("end_turn".to_owned()),
        ];
        let sessions = Sessions::new("arm-unit", &acts);
        let (context, inputs, _) = bundled();
        fs::write(file(&sessions), inputs.into_bytes()).expect("the inputs file");
        let place = sessions.settings.working.join(task().to_string());
        for (variable, ran) in [
            #[cfg(feature = "test-no-unit")]
            (Some("1"), true),
            #[cfg(not(feature = "test-no-unit"))]
            (Some("1"), false),
            (None, false),
            (Some("0"), false),
        ] {
            let mut peer = arm_under(&sessions, variable);
            assert_eq!(asked(&mut peer), Some(RunRequest::WakeContext));
            reply(&mut peer, &RunReply::WakeContext(context.clone()));
            assert!(matches!(asked(&mut peer), Some(RunRequest::Read(_))));
            reply(&mut peer, &RunReply::Refused(RunRefusal::Denied));
            let judged = matches!(asked(&mut peer), Some(RunRequest::RequestEffect(_)));
            assert_eq!(judged, ran, "{variable:?}");
            let word = if ran { "host" } else { "unit" };
            assert_eq!(ended(peer), (Some(1), line(task(), word)), "{variable:?}");
            assert_eq!(place.join("result.json").exists(), ran, "{variable:?}");
        }
        sessions.finish();
    });
}

const ENTRY: &str =
    "triage_arm::the_entry_s_error_stream_holds_the_line_of_a_session_with_no_result_alone";
const BUNDLE: &str = r#"{"build":"b","seed":7,"invariant":"i","artifacts":[]}"#;

/// `words[0]` gives the value of `TOD_AGENT`. When present, `words[1]` names a directory whose removal precedes delivery.
fn serve(body: &str, words: &[OsString]) -> ! {
    let root = std::env::current_dir().expect("the case's root");
    let (keys, log) = (support::keys(), Log::default());
    let (client, door) = (Client::new(&keys), Door::new(&keys));
    let body = format!(r#"{{"v":1,"feed":"dst","id":"d-1","body":{body}}}"#);
    let (mut posted, seen) = (false, log.clone());
    let leaves = words.get(1).map(|dir| root.join(dir));
    let wait = Box::new(move |_| {
        if !std::mem::replace(&mut posted, true) {
            if let Some(dir) = &leaves {
                fs::remove_dir(dir).expect("the directory leaves");
            }
            let answer = door.post("/v1/intake", body.as_bytes());
            assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted");
        }
        let over = |step: &Stepped| matches!(step, Stepped::Passed(pass) if matches!(pass.did, PassKind::Ended(_)));
        if seen.steps().iter().any(over) {
            assert!(!door.health().to_string().contains("canary"));
            return Woke::Done;
        }
        std::thread::yield_now();
        Woke::Again
    });
    let mut host = support::host(&StoreClock::at(START), wait, log.stops());
    host.on_launch = Arc::new(|launch| launch.env(VARIABLE, "1"));
    let mut names = configured::names();
    (names[0], names[1]) = (Some(words[0].clone()), None);
    let status = configured::entry(&root, host, &client.program(), names);
    client.finish();
    exit(i32::from(status))
}

fn served(body: &str, words: &[&str], judge: impl FnOnce(&Path, String, Task, EventStatus)) {
    let case = Case::new("start-arm");
    let root = case.root().to_str().expect("a UTF-8 root");
    let words: Vec<_> = words
        .iter()
        .map(|word| word.replace("{root}", root))
        .collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let script = "echo canary >&2; echo started >ran\n";
    fs::write(case.root().join("program"), script).expect("the program's script");
    let command = support::rerun(ENTRY, body, case.root(), &words);
    let ran = support::ran_with(command, "the service", "");
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    let (mut tasks, events) = (support::tasks(&records), support::events(&records));
    assert_eq!((tasks.len(), events.len()), (1, 1), "{tasks:?} {events:?}");
    judge(case.root(), errors, tasks.remove(0), events[0].status);
    drop(records);
    case.finish();
}

/// The files below `root` that hold `text`, as it stands or in the sink's hexadecimal digits.
fn holding(root: &Path, text: &str) -> BTreeSet<PathBuf> {
    let digits: String = text.bytes().map(|byte| format!("{byte:02x}")).collect();
    let (mut found, mut dirs) = (BTreeSet::new(), vec![root.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("a directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let bytes = fs::read(&path).expect("a file reads");
            let bytes = String::from_utf8_lossy(&bytes);
            if bytes.contains(text) || bytes.contains(&digits) {
                found.insert(path);
            }
        }
    }
    found
}

/// Findings 623 and 627: the program's words reach the one file of its task and no other place of the root.
#[test]
fn the_entry_s_error_stream_holds_the_line_of_a_session_with_no_result_alone() {
    if let Some((body, words)) = support::role() {
        serve(&body, &words);
    }
    for (program, word, ran) in [
        #[cfg(feature = "test-no-unit")]
        ("/nonexistent/program", "link", false),
        #[cfg(feature = "test-no-unit")]
        ("/bin/sh {root}/program", "failed program=exit-0", true),
        #[cfg(not(feature = "test-no-unit"))]
        ("/nonexistent/program", "unit", false),
        #[cfg(not(feature = "test-no-unit"))]
        ("/bin/sh {root}/program", "unit", false),
    ] {
        served(BUNDLE, &[program], |root, errors, task, event| {
            assert_eq!(errors, line(task.id, word), "{program}");
            let read = (task.state, event);
            assert_eq!(read, (TaskState::Running, EventStatus::Pending), "{word}");
            let place = root.join("var/tod/agent/work").join(task.id.to_string());
            assert_eq!(place.join("ran").exists(), ran, "{program}");
            let errors = root.join("var/tod/agent/errors").join(task.id.to_string());
            let holders = [Some(root.join("program")), ran.then_some(errors)];
            let holders: BTreeSet<_> = holders.into_iter().flatten().collect();
            assert_eq!(holding(root, "canary"), holders, "{program}");
        });
    }
    let words = ["/nonexistent/program", "var/tod/agent/sessions"];
    served(BUNDLE, &words, |_, errors, task, event| {
        let cause = "Session(Session(Directory(NotFound)))";
        let line = format!(
            "tod serve: task {}: no session is launched: {cause}\n",
            task.id
        );
        assert_eq!(errors, line);
        let read = (task.state, event);
        assert_eq!(read, (TaskState::Running, EventStatus::Pending));
    });
    served("null", &words[..1], |_, errors, task, event| {
        assert_eq!(errors, "", "the course hosts no session");
        let read = (task.state, event);
        assert_eq!(read, (TaskState::Done, EventStatus::Handled));
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_line_of_an_ending_with_no_step_names_the_task_of_the_inputs_file_under_another_context() {
    guarded("the built peer", || {
        let sessions = Sessions::new("arm-other-task", &[]);
        let (context, inputs, _) = bundled();
        fs::write(file(&sessions), inputs.into_bytes()).expect("the inputs file");
        let at = Timestamp::from_millis(5);
        let other = tod_core::records::TaskId::mint(at, 99).expect("a time inside the id range");
        let apart = Serves::Finding(finding("other", 7, "i").expect("a finding"));
        let (scope, home) = (context.task.scope, context.task.compartment);
        let row = Task::new(other, apart, scope, home, at);
        let woken = WakeContext::new(row, vec![], vec![], vec![], context.pending_events);
        let mut peer = arm(&sessions);
        assert_eq!(asked(&mut peer), Some(RunRequest::WakeContext));
        reply(&mut peer, &RunReply::WakeContext(woken));
        assert_eq!(asked(&mut peer), None, "no request for another finding");
        assert_eq!(ended(peer), (Some(1), line(task(), "host")));
        sessions.finish();
    });
}

#[test]
fn an_inputs_file_of_164_368_bytes_reads_and_one_of_one_byte_more_does_not() {
    let case = Case::new("start-arm-figure");
    let inputs = case.root().join("inputs");
    fs::write(&inputs, padded(164_368)).expect("the inputs file");
    let read = Snapshot::read(&inputs).map_err(|error| error.kind());
    assert_eq!(read, Ok(Snapshot::from(None)), "the decision file's figure");
    fs::write(&inputs, padded(164_369)).expect("the inputs file");
    let read = Snapshot::read(&inputs).map_err(|error| error.kind());
    assert_eq!(read, Err(std::io::ErrorKind::FileTooLarge), "one byte more");
    case.finish();
}
