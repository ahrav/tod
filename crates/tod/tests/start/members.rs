use tod::serve::health::HealthFile;
use tod::serve::run::Stepper;
use tod_core::records::{Alias, AliasSet};

use super::*;

fn judgments(lines: &[String]) -> Vec<Value> {
    let read = |line: &String| serde_json::from_str(line).expect("a judgment");
    lines.iter().map(read).collect()
}

fn projects(health: &Value) -> Vec<&Value> {
    health["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .collect()
}

fn named(health: &Value) -> Vec<&str> {
    projects(health)
        .into_iter()
        .map(|entry| entry["name"].as_str().expect("a name"))
        .collect()
}

#[test]
fn a_bundle_cites_its_path_s_project_and_a_repeat_also_the_project_of_the_report_that_it_names() {
    let service = Service::new("members-lines");
    let shown = Arc::new(Mutex::new(Value::Null));
    let kept = Arc::clone(&shown);
    let texts = r#""invariant":"acme/beta","home":"acme/beta","cited":["acme/beta"]"#;
    let body = format!(r#"{{"build":"acme/beta","seed":3,"artifacts":[],{texts}}}"#);
    let texts = envelope("dst", "texts", &body);
    let phases = vec![
        posts(&[(SECOND, bundle("b-1", 1)), (FIRST, bundle("a-2", 2))]),
        posts(&[(FIRST, bundle("a-1", 1)), (SECOND, bundle("b-2", 2))]),
        posts(&[(FIRST, bundle("acme/beta", 2)), (FIRST, texts)]),
        Box::new(move |door: &Door| *kept.lock().expect("the document") = door.health()),
    ];
    let counts = service.sessions(Some(BOTH), |_, own| own, phases);
    assert_eq!(counts, [6, 3, 3]);
    let lines = judgments(&service.lines());
    let own = |key: &str| {
        let mut own = lines.iter().filter(|line| line["delivery"]["key"] == key);
        let (line, further) = (own.next().expect("the delivery's line"), own.next());
        assert_eq!(further, None, "one line of {key}");
        (
            line["verdict"].clone(),
            line["home"].clone(),
            line["cited"].clone(),
        )
    };
    let expected = |verdict: &str, home: &str, cited: &[&str]| {
        (Value::from(verdict), Value::from(home), Value::from(cited))
    };
    assert_eq!(own("b-1"), expected("new", BETA, &[BETA]));
    assert_eq!(own("a-2"), expected("new", ALPHA, &[ALPHA]));
    assert_eq!(own("a-1"), expected("repeat", ALPHA, &[ALPHA, BETA]));
    assert_eq!(own("b-2"), expected("repeat", BETA, &[ALPHA, BETA]));
    assert_eq!(own("acme/beta"), expected("repeat", ALPHA, &[ALPHA]));
    assert_eq!(own("texts"), expected("new", ALPHA, &[ALPHA]));
    assert_eq!(lines.len(), 6);
    let health = shown.lock().expect("the document");
    assert_eq!(named(&health), [ALPHA, BETA]);
    assert_eq!(health.as_object().expect("an object").len(), 16);
    let sources = health["sources"].as_array().expect("the sources");
    let sources: Vec<_> = sources.iter().map(|row| &row["source"]).collect();
    assert_eq!(sources, ["triage", "intake"]);
    for (entry, name, accepted) in [(0, ALPHA, 4), (1, BETA, 2)] {
        let entry = projects(&health)[entry];
        assert_eq!(entry["source"], label(name));
        assert_eq!(entry["accepted"], accepted);
        assert_ne!(entry["state"], "unreadable", "{entry}");
    }
    drop(health);
    service.finish();
}

#[test]
fn the_first_document_of_a_start_that_gains_a_project_lists_what_the_root_held() {
    const TURNED: &str = "acme/beta:4000000000:second acme/alpha:5000000000:first";
    let service = Service::new("members-gain");
    service.served("fixed", "acme/beta:4000000000:second", Vec::new());
    let ahead = || {
        let (ahead, keys) = (Arc::new(Mutex::new(Value::Null)), support::keys());
        let (kept, door) = (Arc::clone(&ahead), Door::new(&keys));
        let stops = support::stops(move |stop| {
            if let Stop::Written(Status::Healthy) = stop {
                *kept.lock().expect("the document") = door.health();
            }
        });
        let behind: Phase<'static> = Box::new(|door| {
            assert_eq!(named(&door.health()), [ALPHA, BETA]);
        });
        let (client, wait) = (Client::new(&keys), configured::wait(&keys, vec![behind]));
        let mut host = support::host(&service.clock, wait, stops);
        host.on_launch = configured::child("fixed");
        let root = service.case.root();
        let status = configured::entry(root, host, &client.program(), names(TURNED));
        assert_eq!(status, 0);
        client.finish();
        let ahead = ahead.lock().expect("the document");
        named(&ahead)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(ahead(), [BETA], "ahead of the gain");
    assert_eq!(ahead(), [ALPHA, BETA], "over both, with nothing to gain");
    service.finish();
}

#[test]
fn a_failed_append_of_a_project_shows_in_its_own_entry_of_the_document() {
    let service = Service::new("members-append");
    let (layout, stepped) = (service.case.layout(), service.clock.clone());
    let shown = |door: &Door| {
        let health = door.health();
        let row = |entry: &Value| {
            let members = ["state", "append_failure_kind", "append_failure_age_ms"];
            members.map(|name| entry[name].clone())
        };
        let sources = health["sources"].as_array().expect("the sources").iter();
        sources
            .chain(projects(&health))
            .map(row)
            .collect::<Vec<_>>()
    };
    let sound = || [Value::from("quiet"), Value::Null, Value::Null];
    let phases: Vec<Phase<'static>> = vec![
        Box::new(move |door| {
            let ceiling = i64::try_from((START << 20) + (1 << 20)).expect("a position");
            let planted = support::spool_file(&layout).execute(
                "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
                rusqlite::params![label(BETA).as_bytes(), ceiling],
            );
            planted.expect("a source at its ceiling");
            let answer = door.post(SECOND, envelope("dst", "a", "null").as_bytes());
            assert_eq!(answer, support::UNAVAILABLE);
        }),
        Box::new(move |_| stepped.advance(7)),
        Box::new(move |door| {
            let failed = ["unreadable".into(), "refused".into(), 7.into()];
            assert_eq!(shown(door), [sound(), sound(), sound(), failed]);
        }),
    ];
    service.served("fixed", BOTH, phases);
    service.finish();
}

#[test]
fn a_start_whose_first_listing_does_not_read_ends_there_and_no_document_of_it_holds_projects() {
    const UNSOUND: &str = "a project of TOD_PROJECTS holds a scope or a cursor that no gain under \
        the triage root writes";
    let service = Service::new("members-unlisted");
    service.served("fixed", BOTH, Vec::new());
    let mut scope = service.scope(&label(ALPHA));
    let aliases = [ALPHA, "acme/other"].map(|name| Alias::new(name).expect("an alias"));
    scope.aliases = AliasSet::new(aliases).expect("two aliases");
    put(&service.records(), Record::Scope(scope));
    let layout = service.case.layout();

    let role = "none|acme/alpha:5000000000 acme/beta:4000000000";
    let ran = support::spawn("projects::child", role, service.case.root(), &support::LINE);
    let records = layout.data().join(tod::stores::RECORDS);
    let line = format!("tod serve: stores: {}: {UNSOUND}\n", records.display());
    assert_eq!(String::from_utf8(ran.stderr).expect("UTF-8"), line);
    assert_eq!(ran.status.code(), Some(1));
    let out = String::from_utf8(ran.stdout).expect("UTF-8");
    assert!(!out.contains(tod::serve::STARTED), "{out}");
    assert_eq!(support::status(&layout), support::unhealthy("stores"));

    let ports = support::operator_ports(&layout, &service.clock);
    let (clock, runner) = (ports.clock.clone(), Arc::new(tod::serve::peer::runner()));
    let sources = [ALPHA, BETA].map(|name| source(&label(name)));
    let stepper = Stepper::for_projects(ports, runner, None, sources.into());
    let mut stepper = stepper.expect("a stepper");
    assert_eq!(stepper.list_projects(), Err(UNSOUND));
    let line = tod::serve::args::parse(support::line()).expect("the service's line");
    let health = HealthFile::new(&layout, line.region().clone(), clock, support::no_stops());
    let board = support::board(&stepper, &health, &Arc::new(service.spool()));
    let document: Value = serde_json::from_slice(&board.shown.bytes()).expect("a document");
    assert_eq!(document.get("projects"), None, "{document}");
    drop((board, stepper));
    service.finish();
}
