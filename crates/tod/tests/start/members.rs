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
    let phases = vec![
        posts(&[(SECOND, bundle("b-1", 1)), (FIRST, bundle("a-2", 2))]),
        posts(&[(FIRST, bundle("a-1", 1)), (SECOND, bundle("b-2", 2))]),
        posts(&[(FIRST, bundle("a-2-again", 2))]),
        Box::new(move |door: &Door| *kept.lock().expect("the document") = door.health()),
    ];
    let counts = service.sessions(Some(BOTH), |_, own| own, phases);
    assert_eq!(counts, [5, 2, 2]);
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
    assert_eq!(own("a-2-again"), expected("repeat", ALPHA, &[ALPHA]));
    assert_eq!(lines.len(), 5);
    let health = shown.lock().expect("the document");
    assert_eq!(named(&health), [ALPHA, BETA]);
    assert_eq!(health.as_object().expect("an object").len(), 16);
    let sources = health["sources"].as_array().expect("the sources");
    let sources: Vec<_> = sources.iter().map(|row| &row["source"]).collect();
    assert_eq!(sources, ["triage", "intake"]);
    for (entry, name, accepted) in [(0, ALPHA, 3), (1, BETA, 2)] {
        let entry = projects(&health)[entry];
        assert_eq!(entry["source"], label(name));
        assert_eq!(entry["accepted"], accepted);
        assert_ne!(entry["state"], "unreadable", "{entry}");
    }
    drop(health);
    service.finish();
}

#[test]
fn the_document_ahead_of_a_gain_lists_what_the_root_holds_in_either_order_of_the_entries() {
    const TURNED: &str = "acme/beta:4000000000:second acme/alpha:5000000000:first";
    for (standing, held) in [
        (None, vec![]),
        (Some("acme/beta:4000000000:second"), vec![BETA]),
    ] {
        for projects in [BOTH, TURNED] {
            let service = Service::new("members-gain");
            if let Some(standing) = standing {
                service.served("fixed", standing, Vec::new());
            }
            let ahead = Arc::new(Mutex::new(None));
            let (kept, keys) = (Arc::clone(&ahead), support::keys());
            let door = Door::new(&keys);
            let stops = support::stops(move |stop| {
                if let Stop::Written(Status::Healthy) = stop {
                    *kept.lock().expect("the document") = Some(door.health());
                }
            });
            let client = Client::new(&keys);
            let behind = Box::new(|door: &Door| assert_eq!(named(&door.health()), [ALPHA, BETA]));
            let wait = configured::wait(&keys, vec![behind]);
            let mut host = support::host(&service.clock, wait, stops);
            host.on_launch = configured::child("fixed");
            let root = service.case.root();
            let status = configured::entry(root, host, &client.program(), names(projects));
            assert_eq!(status, 0);
            let ahead = ahead.lock().expect("the document").take();
            let ahead = ahead.expect("a document ahead of the settled write");
            assert_eq!(named(&ahead), held, "{projects}");
            assert_eq!(ahead.get("projects").is_some(), !held.is_empty());
            client.finish();
            service.finish();
        }
    }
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
