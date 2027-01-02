use std::{collections::BTreeMap, fs, net::SocketAddr, process::Stdio, time::Instant};
use std::{path::Path, process::Command};

use tod::serve::agent::{Names, ruled};
use tod::serve::layout::SINK;
use tod_core::ports::{failure_bundles::finding, record_store::*};
use tod_core::records::*;

use super::service::kept_files::{Laid, close_keeping, run_keeping, step_back};
use super::support::{twelve::*, *};

/// `SHOWN` holds the seed's place twice, two words that stand in a bundle and a name that the agent's values may not hold.
const SHOWN: &str = "env -u TOD_SESSION_TEST_NO_UNIT run {build} --seed {seed} {invariant} {seed}";

/// The first report of the delivery `key` in the form of `judgments`, with `replay` behind the member `by`.
fn report(key: &str, of: Of, replay: &str) -> String {
    let payload = hex(ContentHash::of(bundle(key, of).as_bytes()).as_bytes());
    let (build, seed, invariant) = of;
    let own = finding(build, seed, invariant).expect("a finding");
    format!(
        r#"{{"verdict":"new","v":1,"delivery":{{"key":"{key}","event":"","payload":"{payload}"}},"finding":"{own}","observed":{{"build":"{build}","seed":{seed},"invariant":"{invariant}"}},"reproduction":null,"suspected_cause":null,"by":"rule"{replay}}}"#
    )
}

/// `built` is `tod serve` of the built binary under `names`, in a mount namespace of its own where the stand-in lies at
/// the path of the platform's client.
fn built(root: &Path, stand_in: &StandIn, names: &Names) -> Command {
    const MOUNTED: &str = r#"mount -n --bind "$0" /usr/bin/aws && echo mounted && exec "$@""#;
    let mut start = Command::new("unshare");
    start.args(["--user", "--map-root-user", "--mount", "sh", "-c", MOUNTED]);
    start.arg(stand_in.program()).arg(env!("CARGO_BIN_EXE_tod"));
    start.arg("serve").args(LINE).current_dir(root);
    let tls = ["TOD_TLS_KEY", "TOD_TLS_CERT", "TOD_FRONT_CERT"].into_iter();
    start.envs(tls.zip([KEY, CHAIN, ANCHOR]));
    name(&mut start, names);
    start
}

struct Up(Child, SocketAddr, Keys, StandIn);

impl Up {
    fn start(case: &Case, names: &Names) -> Option<Self> {
        let (keys, mut stand_in) = (keys(), StandIn::new());
        stand_in.serve(&keys);
        let mut start = built(case.root(), &stand_in, names);
        start.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = Child::start(start, "built");
        if child.read_line(OUT, "mounted").is_err() {
            waived("client-mount", "no stand-in mounts at the client's path");
            return None;
        }
        let address = child.address().expect("the start line");
        Some(Self(child, address, keys, stand_in))
    }

    /// Posts `bodies` and returns once the sink holds `count` lines and no delivery is pending.
    fn judges(&mut self, case: &Case, bodies: impl Iterator<Item = String>, count: usize) {
        let (at, client) = (self.1, client(&self.2, true));
        for body in bodies {
            let answer = exchange(at, &client, &post("/v1/intake", body.as_bytes()));
            assert_eq!(parts(&answer).0, "HTTP/1.1 202 Accepted");
        }
        let sink = case.layout().data().join(SINK);
        self.0.until("the last task's end", || {
            let text = fs::read_to_string(&sink).expect("the sink");
            let health = document(&exchange(at, &client, &admitted()));
            let rests = health["sources"][0]["pending"] == 0 && health["leases_held"] == 0;
            text.matches('\n').count() == count && rests
        });
    }

    /// The live children of the process, a space and the minor faults of the children that it waited for.
    fn children(&self) -> String {
        let of = Path::new("/proc").join(self.0.id().to_string());
        let threads = fs::read_dir(of.join("task")).expect("the threads");
        let own = threads.map(|thread| fs::read_to_string(thread?.path().join("children")));
        let live: String = own.collect::<Result<_, _>>().expect("the children");
        let stat = fs::read_to_string(of.join("stat")).expect("the process's stat");
        let (_, fields) = stat.rsplit_once(')').expect("the command's end");
        let waited = fields.split_whitespace().nth(8).expect("cminflt");
        format!("{live} {waited}")
    }

    /// The service ends at status 0 behind a stop signal, and its client was started for the three references alone.
    fn stop(mut self) -> Ran {
        assert!(self.0.signal(SIGTERM));
        let ran = self.0.ended();
        assert!(ran.status.success(), "{ran:?}");
        assert_eq!(self.3.order(), [KEY, CHAIN, ANCHOR]);
        ran
    }
}

#[test]
fn the_built_binary_reports_each_key_once_and_starts_nothing() {
    let (case, names) = (Case::new("rule-built"), by_rule(None, Some(SHOWN)));
    let Some(mut up) = Up::start(&case, &names) else {
        return case.finish();
    };
    let (begun, sent) = (up.children(), twelve([""; 2]));
    assert!(begun.starts_with(' ') && begun != " 0", "{begun}");
    for (part, count) in [(&sent[..5], 5), (&sent[5..], 12)] {
        up.judges(&case, part.iter().map(|(_, body)| body.clone()), count);
    }
    assert_eq!(up.children(), begun, "no child behind the start");
    assert!(up.stop().stderr.is_empty());
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    let records = open_records(&layout, &clock);
    ended(&records, 12);
    unstarted(&records, &layout);
    let judged = judgments(&records, &layout);
    stands(&judged);
    for (at, of) in KEYS.into_iter().enumerate() {
        let line = SHOWN.replace("{seed}", &of.1.to_string());
        let own = report(&at.to_string(), of, &format!(r#","replay":"{line}""#));
        assert_eq!(judged[&at.to_string()], own);
    }
    drop(records);
    case.finish();
}

#[test]
fn each_of_86_bundles_posted_with_no_wait_for_a_judgment_is_reported() {
    let (case, names) = (Case::new("rule-burst"), by_rule(None, None));
    let Some(mut up) = Up::start(&case, &names) else {
        return case.finish();
    };
    let own = |seed: u64| (seed.to_string(), ("b", seed, "i"));
    let (bodies, begun) = ((0..86).map(own), Instant::now());
    up.judges(&case, bodies.map(|(key, of)| bundle(&key, of)), 86);
    println!("{:?} from the first post to the last end", begun.elapsed());
    up.stop();
    let records = open_records(&case.layout(), &StoreClock::at(START));
    let told = |(key, of): (String, Of)| (key.clone(), report(&key, of, ""));
    let expected: BTreeMap<_, _> = (0..86).map(own).map(told).collect();
    assert_eq!(judgments(&records, &case.layout()), expected);
    drop(records);
    case.finish();
}

#[test]
fn a_setting_that_the_rule_does_not_take_ends_the_start_with_one_line_ahead_of_any_path() {
    let with = |at: usize, value: Option<&str>| {
        let mut names = by_rule(None, None);
        names[at] = value.map(Into::into);
        names
    };
    let long = format!("{{seed}}{}", "x".repeat(507));
    let lines = ["run --seed 7", "{seed}\n", "{seed} \u{e9}", &long];
    let forms = [(10, "agent"), (10, ""), (4, "0"), (9, "acme")].into_iter();
    for (at, text) in forms.chain(lines.map(|line| (11, line))) {
        let found = format!("{}: outside its form", NAMES[at]);
        refused_start(&with(at, Some(text)), &found);
    }
    for at in (0..9).filter(|at| *at != 4) {
        let found = format!("TOD_TRIAGE: beside {}", NAMES[at]);
        refused_start(&with(at, Some("")), &found);
        refused_start(&with(at, Some("set")), &found);
    }
    let mut alone = Names::default();
    alone[11] = Some(SHOWN.into());
    refused_start(&alone, "TOD_REPLAY: without TOD_TRIAGE");
    refused_start(&with(4, None), "TOD_SPEND_CAP: absent");
    assert!(ruled(&with(11, Some(&long[..512]))).is_ok());
}

/// The sink holds a part line and the record store's log holds frames at each refused start. A start over an open wait
/// has no key reference.
#[test]
fn a_root_that_the_rule_cannot_serve_is_refused_with_its_line_and_each_file_kept() {
    let (case, project) = (Case::new("rule-refused"), Some("acme/alpha:5"));
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    let records = layout.data().join(tod::stores::RECORDS);
    let main = records.join(tod_store_sqlite::FILE_NAME);
    let refused = |names: &Names, key: bool, found: &str| {
        run_keeping(&main, "UPDATE meta SET id = id");
        let line = format!("stores: {}: {found}", records.display());
        Laid::of(&case).refuses_two_starts(&case, &line, || {
            let stand_in = StandIn::serving(&keys());
            let mut start = built(case.root(), &stand_in, names);
            if !key {
                start.env_remove("TOD_TLS_KEY");
            }
            ran_with(start, "refused", "")
        });
    };
    let Some(up) = Up::start(&case, &by_rule(project, None)) else {
        return case.finish();
    };
    up.stop();
    fs::write(layout.data().join(SINK), br#"{"key":"torn"#).expect("a part line");
    let mut other = by_rule(project, None);
    other[4] = Some("8".into());
    let found = "TOD_SPEND_CAP is unset or differs from the stored triage cap, 9000000000";
    refused(&other, true, found);
    let found = "TOD_PROJECTS lacks acme/alpha:5, which the root holds";
    refused(&by_rule(None, None), true, found);

    let store = open_records(&layout, &clock);
    let own = rows(&store, RecordKind::Scope).into_iter();
    let mut own = own.filter_map(|row| match row {
        Record::Scope(scope) => scope.parent.map(|_| (scope.id, scope.compartment)),
        _ => None,
    });
    let (own, home) = own.next().expect("the project's scope");
    let at = Timestamp::from_millis(START);
    let task = TaskId::mint(at, 7).expect("an id");
    let job = CorrelationId::mint(at, 8).expect("an id");
    let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let mut wait = Wait::new(job, task, on, at, rule, own, home, at);
    let row = Record::Task(Task::new(task, Serves::Goal, own, home, at));
    let held = Transaction::new().put(row, Expect::Absent);
    let held = held.put(Record::Wait(wait.clone()), Expect::Absent);
    store.commit(held).expect("a task behind an open wait");
    close_keeping(&records, store);
    fs::remove_dir_all(layout.client()).expect("the client's home goes");
    let more = by_rule(Some("acme/alpha:5 acme/beta:1:second"), None);
    let (stood, kind) = (Laid::of(&case), RecordKind::Wait.code());
    let damage = format!("UPDATE record SET body = x'00' WHERE kind = {kind}");
    assert_eq!(run_keeping(&main, &damage), 1);
    refused(&more, false, "the open waits did not read");
    stood.lay();
    let found = format!(
        "task {task} holds an open wait, which TOD_TRIAGE=rule does not carry: the root goes on with the agent until that wait has ended"
    );
    refused(&more, false, &found);
    step_back(&main);
    refused(&more, false, &found);
    assert!(!layout.client().exists());

    wait.state = WaitState::Cancelled;
    let ended = Transaction::new().put(Record::Wait(wait), Expect::Version(1));
    let ended = open_records(&layout, &clock).commit(ended);
    ended.expect("the wait's end");
    let mut up = Up::start(&case, &by_rule(project, None)).expect("a root that serves");
    let line = format!("tod serve: task {task} ended with no result: host");
    up.0.line(ERR, &line);
    up.stop();
    case.finish();
}
