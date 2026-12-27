use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tod::cli::{self, Line};
use tod::link::shape::shaped;
use tod::serve::agent;
use tod::serve::launch::{Launcher, Unlaunched};
use tod::serve::layout::Layout;
use tod::stores::{self, Unlocked};
use tod::triage::inputs::{Bundle, Delivered, Outcome, Snapshot};
use tod::triage::judgment::{Delivery, Observed, Replay};
use tod_core::message::OWNER;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
use tod_core::ports::failure_bundles::finding;
use tod_core::ports::model_access::{ModelFault, ProviderRequest};
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordStore, Transaction,
};
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, ModelVersion,
    Operation, OperationId, Scope, ScopeId, Serves, SourceId, Task, TaskId, Timestamp, Trigger,
    Wait, WaitState,
};
use tod_runner_child::Launch;

use crate::configured::{self, ANSWER, Client, MODEL};
use crate::support::{self, Case};

const GOAL: &[u8] = include_bytes!("../../goal/triage.md");
const AT: Timestamp = Timestamp::from_millis(5);
/// The payload holds a locator, two unknown members and spaces that no typed value keeps.
const STORED: &str = "{ \"v\":1, \"feed\":\"dst\",\"id\":\"d-1\", \"extra\": [1],\n \"body\" : {\"seed\": \"300\" ,\
    \"invariant\":\"i\\u0022 2\",\"artifacts\":[\"https://signed.example/?key=canary\"],\
    \"note\":\"canary\",\"build\":\"b 7\"}}";
const TYPED: &str = r#"{"build":"b 7","seed":300,"invariant":"i\" 2"}"#;
const EMPTY: &str = r#"{"v":1,"feed":"dst","id":"d-1","body":null}"#;

fn id(name: &str) -> DestinationId {
    DestinationId::new(name).expect("a destination")
}

fn task() -> TaskId {
    TaskId::mint(AT, 7).expect("a time inside the id range")
}

pub fn put(records: &dyn RecordStore, record: Record) {
    let put = Transaction::new().put(record, Expect::Absent);
    records.commit(put).expect("a new row");
}

struct Service(Case);

impl Service {
    fn new(name: &str) -> Self {
        let case = Case::new(name);
        let layout = case.layout();
        layout.make().expect("the service's directories");
        layout.make_agent().expect("the agent's directories");
        Self(case)
    }

    fn launcher(&self, layout: &Layout, publish: &[&str], payload: &str) -> Launcher {
        self.launcher_of(configured::names(), layout, publish, payload)
    }

    fn launcher_of(
        &self,
        names: agent::Names,
        layout: &Layout,
        publish: &[&str],
        payload: &str,
    ) -> Launcher {
        let agent = agent::judged(names).expect("the names stand");
        let agent = agent.expect("a configured service");
        let (records, blobs) = stored(publish, payload);
        let launcher = Launcher::new(&agent, layout, Arc::new(records), Arc::new(blobs));
        launcher.expect("the root resolves")
    }

    fn agent(&self) -> PathBuf {
        self.0.root().join("var/tod/agent")
    }

    fn places(&self) -> [PathBuf; 3] {
        let name = task().to_string();
        ["sessions", "work", "inputs"].map(|part| self.agent().join(part).join(&name))
    }

    fn finish(self) {
        self.0.finish();
    }
}

fn stored(publish: &[&str], payload: &str) -> (InMemoryRecordStore, InMemoryBlobStore) {
    let (records, blobs) = (InMemoryRecordStore::new(), InMemoryBlobStore::new());
    let scope = ScopeId::mint(AT, 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let own = Authority::empty().with_read(home);
    let own = publish.iter().fold(own, |own, to| own.with_publish(id(to)));
    let budget = Budget::capped_at(Cost::from_billionths(1));
    put(
        &records,
        Record::Scope(Scope::new(scope, own, budget, home, AT)),
    );
    let serves = if payload == EMPTY {
        Serves::Goal
    } else {
        Serves::Finding(finding("b 7", 300, "i\" 2").expect("a finding"))
    };
    put(
        &records,
        Record::Task(Task::new(task(), serves, scope, home, AT)),
    );
    let hash = blobs.put(home, payload.as_bytes()).expect("a stored blob");
    let source = SourceId::new("triage").expect("a source");
    let key = DeliveryId::new(source, DeliveryKey::new("d-1").expect("a key"));
    let kind = EventKind::new("feed.dst").expect("a kind");
    let event = EventId::mint(AT, 1).expect("a time inside the id range");
    let mut event = Event::new(event, key, kind, hash, scope, home, AT);
    event.task = Some(task());
    put(&records, Record::Event(event));
    (records, blobs)
}

fn names(dir: &Path) -> Vec<String> {
    let listed = support::listing(dir).into_iter();
    listed.map(|(name, _)| name).collect()
}

fn mode(path: &Path) -> u32 {
    let found = fs::symlink_metadata(path).expect("the path stands");
    found.permissions().mode() & 0o777
}

fn delivered(payload: &str, bundle: Option<Bundle>) -> Snapshot {
    let delivery = Delivery {
        key: DeliveryKey::new("d-1").expect("a key"),
        event: EventId::mint(AT, 1).expect("a time inside the id range"),
        payload: ContentHash::of(payload.as_bytes()),
    };
    Some(Delivered { delivery, bundle }).into()
}

#[test]
fn a_task_whose_scope_publishes_to_another_set_than_the_private_sink_is_not_launched() {
    let service = Service::new("start-launch-publish");
    let layout = service.0.layout();
    let refused = |publish: &[&str], destination: &str| {
        let mut launcher = service.launcher(&layout, publish, STORED);
        launcher.destination = id(destination);
        assert_eq!(launcher.launch(task()), Err(Unlaunched::Publish));
        let made = service.places().map(|place| place.exists());
        assert_eq!(made, [false; 3], "{publish:?}");
    };
    refused(&["reports"], "private");
    refused(&["private", "reports"], "private");
    refused(&[], "private");
    refused(&[OWNER], "private");
    refused(&[OWNER], OWNER);
    let launcher = service.launcher(&layout, &["private"], STORED);
    let unknown = TaskId::mint(AT, 8).expect("a time inside the id range");
    assert_eq!(launcher.launch(unknown), Err(Unlaunched::Publish));
    let error = PortError::from(Unlaunched::Publish);
    assert_eq!(error.kind(), PortErrorKind::Unavailable);
    assert!(launcher.launch(task()).is_ok(), "the private sink alone");
    service.finish();
}

fn words(service: &Service, program: &str, show: &str) -> Vec<OsString> {
    let [session, work, inputs] = service.places();
    let data = service.0.root().join("var/tod/data");
    let mut words: Vec<OsString> = vec!["peer".into(), session.into(), work.into()];
    words.extend(["--inputs".into(), inputs.into()]);
    words.extend(["--wrap", "/usr/bin/wrap", "--wrap", "--user"].map(OsString::from));
    words.extend(["--hide".into(), data.into()]);
    words.extend(["--cover".into(), service.agent().into()]);
    words.extend(["--show", show].map(OsString::from));
    words.extend(["--output-limit", "2000"].map(OsString::from));
    words.extend(["LANG=C", "PORT={port}", "--"].map(OsString::from));
    words.extend([program, "run", "--port", "{port}"].map(OsString::from));
    words
}

fn expected(service: &Service) -> Launch {
    launched(service, words(service, "/opt/agent", "/opt/agent"))
}

fn launched(service: &Service, words: Vec<OsString>) -> Launch {
    let made = fs::symlink_metadata(service.0.root()).expect("the case's root");
    let launch = Launch::new("/proc/self/exe").host_errors();
    let launch = launch.env("XDG_RUNTIME_DIR", format!("/run/user/{}", made.uid()));
    words.into_iter().fold(launch, Launch::arg)
}

#[test]
fn a_bundle_s_task_is_handed_the_prompt_and_three_typed_values_beside_an_empty_working_place() {
    // SAFETY: `umask` takes one integer and touches no memory of this process.
    unsafe { libc::umask(0o022) };
    let service = Service::new("start-launch-bundle");
    let launcher = service.launcher(&service.0.layout(), &["private"], STORED);
    let [session, work, inputs] = service.places();
    let bundle = Bundle {
        finding: finding("b 7", 300, "i\" 2").expect("a finding"),
        observed: Observed {
            build: "b 7".to_owned(),
            seed: 300,
            invariant: "i\" 2".to_owned(),
        },
    };
    for start in ["the first", "a later"] {
        let launch = launcher.launch(task()).expect("a launch");
        assert_eq!(launch, expected(&service), "{start}");
        assert_eq!(names(&session), ["bundle.json", "prompt.md"], "{start}");
        let typed = fs::read_to_string(session.join("bundle.json"));
        assert_eq!(typed.expect("the typed bundle"), TYPED, "{start}");
        let line = format!("{}\n", session.join("bundle.json").display());
        let prompt = fs::read(session.join("prompt.md")).expect("the prompt");
        assert_eq!(prompt, [GOAL, line.as_bytes()].concat(), "{start}");
        assert_eq!(names(&work), Vec::<String>::new(), "{start}");
        assert_eq!(mode(&inputs), 0o600, "{start}");
        let read = Snapshot::read(&inputs).expect("the inputs read");
        let whole = delivered(STORED, Some(bundle.clone()));
        assert_eq!(read, whole, "{start}");
    }
    service.finish();
}

#[test]
fn a_task_of_an_empty_delivery_is_handed_the_goal_file_alone() {
    let service = Service::new("start-launch-empty");
    let launcher = service.launcher(&service.0.layout(), &["private"], EMPTY);
    let [session, work, inputs] = service.places();
    let launch = launcher.launch(task()).expect("a launch");
    assert_eq!(launch, expected(&service));
    assert_eq!(names(&session), ["prompt.md"]);
    let prompt = fs::read(session.join("prompt.md"));
    assert_eq!(prompt.expect("the prompt"), GOAL);
    assert_eq!(names(&work), Vec::<String>::new());
    let read = Snapshot::read(&inputs).expect("the inputs read");
    assert_eq!(read, delivered(EMPTY, None));
    service.finish();
}

#[test]
fn the_words_of_a_launch_give_the_link_the_output_limit_and_the_configured_pairs() {
    let service = Service::new("start-launch-words");
    let line = cli::line(words(&service, "/opt/agent", "/opt/agent"));
    let Ok(Line::PeerForTriage(own, unit, inputs)) = line else {
        panic!("the words of the triage arm: {line:?}");
    };
    let [_, _, file] = service.places();
    assert_eq!((inputs.file, inputs.task), (file, task()));
    assert_eq!(unit.wrap, ["/usr/bin/wrap", "--user"]);
    let line = cli::line(["link".into()].into_iter().chain(own));
    let Ok(Line::Link(link)) = line else {
        panic!("the words of the link: {line:?}");
    };
    assert_eq!(link.limit.map(u32::from), Some(2_000));
    let pairs = [("LANG", "C"), ("PORT", "{port}")];
    let pairs = pairs.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(link.pairs, pairs);
    service.finish();
}

#[test]
fn an_entry_that_no_launch_wrote_fails_the_launch_and_stays_with_what_it_leads_to() {
    let service = Service::new("start-launch-planted");
    let launcher = service.launcher(&service.0.layout(), &["private"], STORED);
    let [session, work, _] = service.places();
    let outside = service.0.root().join("outside");
    fs::create_dir(&outside).expect("a directory outside the session");
    fs::write(outside.join("prompt.md"), "kept").expect("a file outside the session");
    let failed = |kind, at: &Path| {
        let launch = launcher.launch(task());
        assert_eq!(launch, Err(Unlaunched::Files(kind)), "{}", at.display());
        assert!(fs::symlink_metadata(at).is_ok(), "{}", at.display());
        let kept = fs::read_to_string(outside.join("prompt.md"));
        assert_eq!(kept.expect("the file outside"), "kept");
    };
    for dir in [&session, &work] {
        launcher.launch(task()).expect("a launch");
        let planted = dir.join("planted");
        symlink(&outside, &planted).expect("a link in the session's tree");
        failed(ErrorKind::DirectoryNotEmpty, &planted);
        fs::remove_file(&planted).expect("the link is removed");
        launcher.launch(task()).expect("a launch");
        fs::remove_dir_all(dir).expect("the task's directory is removed");
        symlink(&outside, dir).expect("a link in the directory's place");
        failed(ErrorKind::NotADirectory, dir);
        fs::remove_file(dir).expect("the link is removed");
    }
    launcher.launch(task()).expect("a launch");
    service.finish();
}

#[test]
fn a_root_and_a_program_behind_a_link_are_handed_to_the_unit_by_the_paths_they_lead_to() {
    let service = Service::new("start-launch-linked");
    let link = service.0.root().join("link");
    symlink(service.0.root(), &link).expect("a link to the root");
    let layout = Layout::new(&link).expect("the root behind the link");
    assert!(layout.tod().starts_with(&link), "the link is kept");
    let launcher = service.launcher(&layout, &["private"], EMPTY);
    let launch = launcher.launch(task()).expect("a launch");
    assert_eq!(launch, expected(&service));
    let [installed, program] = ["installed", "program"].map(|name| service.0.root().join(name));
    fs::write(&installed, "").expect("the installed program");
    symlink(&installed, &program).expect("a link to the program");
    let [installed, program] = [installed, program].map(|path| path.display().to_string());
    let mut names = configured::names();
    names[0] = Some(format!("{program} run --port {{port}}").into());
    let launcher = service.launcher_of(names, &layout, &["private"], EMPTY);
    let launch = launcher.launch(task()).expect("a launch");
    let words = words(&service, &program, &installed);
    assert_eq!(launch, launched(&service, words));
    service.finish();
}

#[test]
fn a_configured_start_alone_makes_the_agent_s_directories_and_judges_each_as_its_own() {
    // SAFETY: `umask` takes one integer and touches no memory of this process.
    unsafe { libc::umask(0o022) };
    configured::close_inherited();
    let case = Case::new("start-agent-made");
    let start = |names| configured::wired(&case, names, configured::child("fixed"));
    assert!(start(configured::names()).is_some(), "a first start");
    let agent = case.root().join("var/tod/agent");
    assert_eq!(names(&agent), ["inputs", "sessions", "work"]);
    for dir in ["", "inputs", "sessions", "work"].map(|part| agent.join(part)) {
        assert_eq!(mode(&dir), 0o700, "{}", dir.display());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("a wider mode");
        assert!(
            start(configured::names()).is_none(),
            "{} is open",
            dir.display()
        );
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores")
        );
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("the own mode");
    }
    let data = case.root().join("var/tod/data");
    fs::rename(&data, case.root().join("aside")).expect("the data directory leaves");
    let unconfigured = start(agent::Names::default());
    assert!(
        unconfigured.is_none(),
        "an entry that its start never makes"
    );
    assert!(start(configured::names()).is_some(), "a fresh root");
    case.finish();
    let case = Case::new("start-agent-absent");
    let launch = configured::child("fixed");
    let wired = configured::wired(&case, agent::Names::default(), launch);
    let wired = wired.expect("an unconfigured root wires");
    assert!(!case.root().join("var/tod/agent").exists());
    drop(wired);
    case.finish();
}

#[test]
fn a_value_that_holds_a_nul_byte_or_the_test_variables_name_is_outside_its_form() {
    let keys = ["TOD_AGENT", "TOD_AGENT_ENV", "TOD_UNIT_WRAP"];
    for (at, key) in keys.into_iter().enumerate() {
        for held in ["\0", "TOD_SESSION_TEST_NO_UNIT=1"] {
            let mut names = configured::names();
            let mut value = names[at].take().expect("a value");
            value.push(" A=");
            value.push(held);
            names[at] = Some(value);
            let line = format!("agent: {key}: outside its form");
            assert_eq!(agent::judged(names), Err(line), "{held:?}");
        }
    }
}

#[test]
fn a_body_that_the_link_shapes_passes_the_adapter_s_check_and_is_refused_unshaped() {
    const POSTED: &str = r#"{"model":"other","max_tokens":9000,"stream":true,"messages":[{"role":"user","content":"one"}]}"#;
    let case = Case::new("start-forms");
    let client = Client::new(&support::keys());
    let mut names = configured::names();
    names[6] = Some("100000".into());
    let agent = agent::judged(names).expect("the names stand");
    let agent = agent.expect("a configured service");
    let clock = Arc::new(tod_host_os::OsClock::system());
    configured::close_inherited();
    let made = agent.made(|_| unreachable!(), client.program(), case.root(), clock);
    let model_access = made.expect("the site makes its values").model_access;
    let model = ModelVersion::new(MODEL).expect("a model");
    let forward = |draw, body: &[u8]| {
        let id = CorrelationId::mint(AT, draw).expect("a time inside the id range");
        let request = ProviderRequest {
            body,
            model: &model,
            max_output: agent::MAX_OUTPUT,
        };
        let answer = model_access.forward(id, &request);
        answer
            .map(|answer| answer.output)
            .map_err(|error| (error.fault(), error.detail().to_owned()))
    };
    let limit = NonZeroU32::new(agent::MAX_OUTPUT).expect("a limit above 0");
    let body = shaped(POSTED.as_bytes(), limit)
        .expect("a body in its form")
        .body;
    assert_eq!(forward(1, &body), Ok(ANSWER.as_bytes().to_vec()));
    let refused = (
        ModelFault::Invalid,
        "the body is outside the form".to_owned(),
    );
    assert_eq!(forward(2, POSTED.as_bytes()), Err(refused));
    let sent = client.read("bodies");
    assert_eq!(sent.as_bytes(), body, "the shaped body alone is sent");
    client.finish();
    case.finish();
}

#[test]
fn a_stored_judgment_and_a_replay_s_outcome_are_handed_to_the_peer() {
    let service = Service::new("start-launch-reads");
    let (records, blobs) = stored(&["private"], STORED);
    let scope = ScopeId::mint(AT, 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let blob = |bytes: &[u8]| blobs.put(home, bytes).expect("a stored blob");
    let serves = Serves::Finding(finding("b 7", 300, "i\" 2").expect("a finding"));
    let report = EffectKind::new("report").expect("a kind");
    let own = OperationId::derive(home, task(), serves, &report, &id("private"));
    let hash = blob(b"judged");
    let judged = Operation::new(own, task(), hash, id("private"), scope, home, AT);
    put(&records, Record::Operation(judged));
    let job = CorrelationId::mint(AT, 1).expect("a time inside the id range");
    let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let mut wait = Wait::new(job, task(), on, AT, rule, scope, home, AT);
    wait.state = WaitState::Completed;
    put(&records, Record::Wait(wait));
    let source = SourceId::new("triage").expect("a source");
    let key = DeliveryId::new(source, DeliveryKey::new("job").expect("a key"));
    let kind = EventKind::new("tool.completed").expect("a kind");
    let event = EventId::mint(AT, 2).expect("a time inside the id range");
    let mut completion = Event::new(event, key, kind, blob(b"exited 3"), scope, home, AT);
    completion.task = Some(task());
    (completion.correlation_id, completion.status) = (Some(job), EventStatus::Handled);
    put(&records, Record::Event(completion));
    let agent = agent::judged(configured::names()).expect("the names stand");
    let agent = agent.expect("a configured service");
    let layout = service.0.layout();
    let launcher = Launcher::new(&agent, &layout, Arc::new(records), Arc::new(blobs));
    let launcher = launcher.expect("the root resolves");
    assert_eq!(launcher.launch(task()), Ok(expected(&service)));
    let [_, _, inputs] = service.places();
    let read = Snapshot::read(&inputs).expect("the inputs read");
    assert_eq!(read.intended(), Some(&(own, b"judged".to_vec())));
    let exited = Outcome::Exited(Replay {
        job,
        event,
        exit: 3,
    });
    assert_eq!(read.replay(), Some(&exited));
    service.finish();
}

struct AtDrop(PathBuf, Arc<Mutex<Option<Result<(), Unlocked>>>>);

impl Drop for AtDrop {
    fn drop(&mut self) {
        let read = stores::lock(&self.0).map(drop);
        *self.1.lock().expect("the case's reading") = Some(read);
    }
}

#[test]
fn the_launch_function_leaves_a_wired_service_while_the_data_directory_s_lease_is_held() {
    configured::close_inherited();
    let (case, read) = (Case::new("start-launch-lease"), Arc::default());
    let at_drop = AtDrop(case.layout().data().to_path_buf(), Arc::clone(&read));
    let launch: agent::OnLaunch = Arc::new(move |launch| {
        let _ = &at_drop;
        launch
    });
    let wired = configured::wired(&case, configured::names(), launch);
    let wired = wired.expect("a configured root wires");
    assert_eq!(*read.lock().expect("the case's reading"), None);
    drop(wired);
    let read = read.lock().expect("the case's reading").take();
    assert_eq!(read, Some(Err(Unlocked::Held)));
    case.finish();
}

#[test]
fn the_production_host_hands_each_launch_on_unchanged() {
    let service = Service::new("start-launch-host");
    let host = tod::serve::Host::system().expect("the production host");
    assert_eq!((host.on_launch)(expected(&service)), expected(&service));
    service.finish();
}
