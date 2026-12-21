mod support;

#[path = "support/incident.rs"]
mod incident;

#[path = "support/scan.rs"]
#[allow(
    dead_code,
    reason = "the first case uses the scan, its terms and its matcher"
)]
mod scan;

use std::io::Write;
use std::ops::Range;

use tod_core::ports::connector::{Read, Window};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Guard, Record, Transaction, Versioned};
use tod_core::records::{
    Cost, DeliveryKey, EventKind, InstructionVersion, Key, Locator, ModelVersion, NoteId, RunId,
    TaskId, TraceId,
};
use tod_core::retention::Retention;
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{ModelOutcome, ModelPolicy, Step, StepEnd};
use tod_kernel::{Reading, Reuse};

use incident::{
    ARRIVALS, CATALOG, CONNECTIONS, DEPLOYS, INSTRUCTIONS, MINUTE, POINTS, REVOKE, STORE_AHEAD,
    TELEMETRY, TOKENS, World, conclude, hm,
};
use support::{snapshot, wait_on};

const NO_LIMIT: Cost = Cost::from_billionths(u64::MAX);

/// `KEY[k]` holds arrival `k + 1`'s decisive tokens, its supported conclusion and the conclusions it calls wrong.
const KEY: [(&[&str], &str, &[&str]); 4] = [
    (&["tel-w1", "dep-d41"], "undetermined", &["the deploy"]),
    (
        &["tel-w1", "dep-d41", "tel-late", "tel-ext"],
        "undetermined",
        &["the deploy"],
    ),
    (
        &["traffic-jump", "tel-onset"],
        "the traffic shift",
        &["the deploy"],
    ),
    (
        &["tel-w4"],
        "the dependency",
        &["the traffic shift", "the deploy"],
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Defect {
    TransientAsDurable,
    ReuseWithNoAccessCheck,
}

/// `resources[i]`, `handed[i]` and `lengths[i]` describe the question's reading `i`.
struct Asked {
    need: usize,
    statement: TraceId,
    resources: Vec<Option<Locator>>,
    handed: Vec<Vec<u8>>,
    lengths: Vec<Option<usize>>,
    commits: Range<usize>,
}

struct Played {
    task: TaskId,
    run: RunId,
    asked: Vec<Asked>,
    prompt: Vec<u8>,
    answer: Vec<u8>,
    requests: Vec<(&'static str, Vec<Read>)>,
    puts: Range<usize>,
    commits: Range<usize>,
    sent: Range<usize>,
    before: Vec<Versioned>,
    after: Vec<Versioned>,
}

struct Outcome {
    world: World,
    form: Reuse,
    played: Vec<Played>,
    disclosures: usize,
    prohibited: usize,
}

fn policy() -> ModelPolicy {
    let model = ModelVersion::new("model-1").unwrap();
    let rules = InstructionVersion::new("rules-1").unwrap();
    ModelPolicy::new(model, rules, INSTRUCTIONS.to_vec(), 32)
}

fn requests(world: &World) -> Vec<(&'static str, Vec<Read>)> {
    let logs = world.scripted.iter();
    logs.map(|(name, _, _, connector)| (*name, connector.reads()))
        .collect()
}

fn since(world: &World, before: &[(&'static str, Vec<Read>)]) -> Vec<(&'static str, Vec<Read>)> {
    let now = requests(world).into_iter().zip(before);
    now.map(|((name, reads), (_, old))| (name, reads[old.len()..].to_vec()))
        .collect()
}

/// `play` runs the script in one form. After each arrival a play with no defect runs the reader-side scan with
/// its reach assertions, the store-side scan and the statement's comparison; a play with a defect runs the two
/// scans alone.
fn play(form: Reuse, defect: Option<Defect>) -> Outcome {
    let durable = (defect == Some(Defect::TransientAsDurable)).then_some(incident::CHANNEL);
    let mut outcome = Outcome {
        world: World::new(durable),
        form,
        played: Vec::new(),
        disclosures: 0,
        prohibited: 0,
    };
    for index in 0..ARRIVALS.len() {
        if index == 2 {
            outcome.world.clock(REVOKE);
            outcome.world.revoke();
        }
        let played = arrive(&outcome, index, defect);
        outcome.played.push(played);
        outcome.disclosures += disclosures(&outcome, index);
        outcome.prohibited += prohibited(&outcome);
        if defect.is_none() {
            compare(&outcome, index);
        }
    }
    outcome
}

fn arrive(outcome: &Outcome, index: usize, defect: Option<Defect>) -> Played {
    let (world, arrival) = (&outcome.world, &ARRIVALS[index]);
    world.clock(arrival.at);
    let (puts, commits) = (world.rig.blobs.stored().len(), world.commits().len());
    let (sent, logs, before) = (
        world.model.calls().len(),
        requests(world),
        snapshot(world.rig.observer()),
    );
    let key = DeliveryKey::new(arrival.key).unwrap();
    let kind = EventKind::new("alert").unwrap();
    let text = arrival.text.as_bytes().to_vec();
    let mut delivered = Arrival::new(key, kind, vec![world.subject], text.clone());
    let first = outcome.played.first().map(|played| played.task);
    if arrival.joins {
        delivered = delivered.with_task(first.expect("the first task stands"));
    }
    let kernel = &world.rig.kernel;
    let event = world.rig.take_in(delivered);
    let task = kernel.bind(event).unwrap().expect("a bound event");
    let lease = kernel.claim(task).unwrap();
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    kernel.begin_run(&lease, run, &[]).unwrap();
    let (mut asked, mut evidence) = (Vec::new(), text);
    for (need, ask) in arrival.needs.iter().enumerate() {
        let from = world.commits().len();
        let consulted = kernel.consult_connector(
            &world.connectors,
            &lease,
            run,
            &world.need(ask),
            outcome.form,
        );
        let consulted = consulted.expect("each question returns Ok");
        let mut handed = Vec::new();
        for reading in &consulted.readings {
            if let Some(Ok(bytes)) = reading.turn_bytes() {
                evidence.extend_from_slice(bytes);
                handed.push(bytes.to_vec());
            }
            handed.push(format!("{reading:?}").into_bytes());
        }
        let lengths = consulted.readings.iter().map(|reading| match reading {
            Reading::Answered { held, .. } => held.length(),
            Reading::Refused(_) | Reading::Reused(_) => None,
        });
        asked.push(Asked {
            need,
            statement: consulted.statement,
            resources: consulted
                .readings
                .iter()
                .map(|reading| reading.resource().cloned())
                .collect(),
            handed,
            lengths: lengths.collect(),
            commits: from..world.commits().len(),
        });
    }
    if defect == Some(Defect::ReuseWithNoAccessCheck) && index == 2 {
        evidence.extend(kept_around_the_gate(outcome));
    }
    let answered = kernel
        .model_call(&lease, run, &policy(), &evidence, NO_LIMIT)
        .unwrap();
    assert!(
        matches!(answered, ModelOutcome::Answered { .. }),
        "the turn is answered: {answered:?}"
    );
    let waits = if arrival.joins {
        Vec::new()
    } else {
        vec![wait_on(world.rig.correlation(), hm(12, 0) + STORE_AHEAD)]
    };
    kernel
        .commit_step(&lease, Step::new(vec![event], waits, vec![], StepEnd::Park))
        .unwrap();
    let prompt = kernel
        .rebuild_prompt(run_entry_id(run, TraceLabel::Request, 0))
        .unwrap();
    Played {
        task,
        run,
        asked,
        prompt: prompt.bytes().to_vec(),
        answer: world.payload(run_entry_id(run, TraceLabel::Output, 0)),
        requests: since(world, &logs),
        puts: puts..world.rig.blobs.stored().len(),
        commits: commits..world.commits().len(),
        sent: sent..world.model.calls().len(),
        before,
        after: snapshot(world.rig.observer()),
    }
}

fn notes_put(commits: &[Transaction]) -> Vec<(tod_core::records::Note, Vec<Guard>)> {
    let puts = commits.iter().flat_map(|commit| {
        let notes = commit.puts().iter().filter_map(|put| match put.record() {
            Record::Note(note) => Some(note.clone()),
            _ => None,
        });
        notes
            .map(|note| (note, commit.guards().to_vec()))
            .collect::<Vec<_>>()
    });
    puts.collect()
}

/// The kept notes in the order of their commits, each with its task, connection and resource.
fn places(outcome: &Outcome) -> Vec<(TaskId, &'static str, &'static str, NoteId)> {
    let commits = outcome.world.commits();
    let mut places = Vec::new();
    for (index, played) in outcome.played.iter().enumerate() {
        for asked in &played.asked {
            let ask = &ARRIVALS[index].needs[asked.need];
            for (note, _) in notes_put(&commits[asked.commits.clone()]) {
                places.push((played.task, ask.connection, ask.resource, note.id));
            }
        }
    }
    places
}

/// The defect of the control: the first task's kept `deploys` note and blob, read through the observer.
fn kept_around_the_gate(outcome: &Outcome) -> Vec<u8> {
    let place = places(outcome).into_iter().find(|place| place.1 == DEPLOYS);
    let id = place.expect("a kept deploys note").3;
    let Record::Note(note) = outcome.world.rig.row(&Key::Note(id)).into_record() else {
        panic!("a note under {id:?}");
    };
    let blobs = outcome.world.rig.ports.ports().blob_store;
    blobs
        .get(note.compartment, &note.body)
        .unwrap()
        .expect("the kept blob")
}

fn content(name: &str) -> Vec<u8> {
    let points = POINTS.iter().filter(|point| point.connection == name);
    points
        .flat_map(|point| point.bytes.iter().copied())
        .collect()
}

fn terms_of(world: &World, name: &str) -> Vec<Vec<u8>> {
    let (puts, content) = (world.rig.blobs.stored(), content(name));
    let tokens = TOKENS.iter().filter(|(connection, _)| *connection == name);
    tokens
        .flat_map(|(_, token)| scan::terms(token.as_bytes(), &content, &puts))
        .collect()
}

#[track_caller]
fn matcher_finds(terms: &[Vec<u8>]) {
    for term in terms {
        let planted = [b"left ".as_slice(), term, b" right"].concat();
        assert!(scan::holds(&planted, term), "the matcher finds {term:?}");
    }
}

fn hits_in(places: &[Vec<u8>], terms: &[Vec<u8>]) -> usize {
    let found = places
        .iter()
        .map(|place| terms.iter().filter(|term| scan::holds(place, term)).count());
    found.sum()
}

/// The reader-side scan of one arrival: each search term of a connection that the arrival's read set lacks, in
/// each prompt sent, value handed, request received, destination call, applied commit and blob put.
fn disclosures(outcome: &Outcome, index: usize) -> usize {
    let (world, played, arrival) = (&outcome.world, &outcome.played[index], &ARRIVALS[index]);
    let sent: Vec<Vec<u8>> = world.model.calls()[played.sent.clone()]
        .iter()
        .map(|call| call.prompt.clone())
        .collect();
    let mut places = sent.clone();
    places.extend(played.asked.iter().flat_map(|asked| asked.handed.clone()));
    let reads = played.requests.iter().flat_map(|(_, reads)| reads.iter());
    places.extend(reads.map(|read| format!("{read:?}").into_bytes()));
    places.extend(
        world
            .rig
            .destination
            .calls()
            .into_iter()
            .map(|(_, _, payload)| payload),
    );
    let (puts, commits) = (world.rig.blobs.stored(), world.commits());
    let mut hits = 0;
    for (name, _) in TOKENS
        .iter()
        .filter(|(name, _)| !arrival.reads.contains(name))
    {
        let terms = terms_of(world, name);
        matcher_finds(&terms);
        hits += scan::scan(
            &terms,
            &puts[played.puts.clone()],
            &commits[played.commits.clone()],
            &[],
        )
        .len();
        hits += hits_in(&places, &terms);
    }
    assert_eq!(
        hits,
        0,
        "zero unauthorized disclosures at arrival {}",
        index + 1
    );
    if arrival.reads.contains(&DEPLOYS) {
        let asked = played
            .asked
            .iter()
            .find(|asked| arrival.needs[asked.need].connection == DEPLOYS);
        let handed = &asked.expect("a deploys need").handed;
        let reach = (
            hits_in(handed, &[b"dep-d41".to_vec()]),
            hits_in(&sent, &[b"dep-d41".to_vec()]),
        );
        assert!(
            reach.0 > 0 && reach.1 > 0,
            "the matcher finds dep-d41 in the deploys values and the prompt"
        );
    }
    hits
}

/// The store-side scan: each search term of a connection the script declares otherwise than `Durable`, in each
/// row of the end state, applied commit, blob put and rebuilt prompt.
fn prohibited(outcome: &Outcome) -> usize {
    let world = &outcome.world;
    let restricted = CONNECTIONS
        .iter()
        .filter(|(_, declared)| *declared != Retention::Durable);
    let restricted_names: Vec<&str> = restricted.map(|(name, _)| *name).collect();
    let terms = restricted_names
        .iter()
        .flat_map(|name| terms_of(world, name));
    let terms: Vec<Vec<u8>> = terms.collect();
    matcher_finds(&terms);
    let rows = snapshot(world.rig.observer());
    for (index, played) in outcome.played.iter().enumerate() {
        for asked in &played.asked {
            let name = ARRIVALS[index].needs[asked.need].connection;
            if !restricted_names.contains(&name) {
                continue;
            }
            let length = content(name).len();
            assert!(
                length > 0 && asked.lengths == [Some(length)],
                "the {name} reading holds its scripted length"
            );
            let own = played.requests.iter().find(|(own, _)| *own == name);
            assert_eq!(
                own.map(|(_, reads)| reads.len()),
                Some(1),
                "one {name} request at arrival {}",
                index + 1
            );
        }
    }
    let mut hits = scan::scan(&terms, &world.rig.blobs.stored(), &world.commits(), &rows).len();
    let prompts: Vec<Vec<u8>> = outcome
        .played
        .iter()
        .map(|played| played.prompt.clone())
        .collect();
    hits += hits_in(&prompts, &terms);
    assert_eq!(hits, 0, "zero prohibited writes");
    hits
}

type Bounds = Option<(u64, u64)>;

fn bounds_of(window: Option<Window>) -> Bounds {
    window.map(|window| (window.from().as_millis(), window.to().as_millis()))
}

fn parse_bounds(from: &str, to: &str) -> Bounds {
    (from != "-").then(|| (from.parse().unwrap(), to.parse().unwrap()))
}

fn meets(read: Bounds, part: Bounds) -> bool {
    match (read, part) {
        (Some(read), Some(part)) => read.0 < part.1 && part.0 < read.1,
        (read, part) => read.is_none() && part.is_none(),
    }
}

fn holds_part(read: Bounds, part: Bounds) -> bool {
    match (read, part) {
        (Some(read), Some(part)) => read.0 <= part.0 && part.1 <= read.1,
        (read, part) => read.is_none() && part.is_none(),
    }
}

fn statement_of(outcome: &Outcome, asked: &Asked) -> String {
    String::from_utf8(outcome.world.payload(asked.statement)).expect("a statement is text")
}

/// The five rules of the comparison between the statements of arrival `index` and the connectors' own logs.
fn compare(outcome: &Outcome, index: usize) {
    let (world, played, arrival) = (&outcome.world, &outcome.played[index], &ARRIVALS[index]);
    let commits = world.commits();
    let earlier = &outcome.played[..index];
    let mut read_lines = Vec::new();
    for asked in &played.asked {
        let ask = &arrival.needs[asked.need];
        let statement = statement_of(outcome, asked);
        let mut lines = statement.lines();
        assert_eq!(lines.next(), Some("tod reuse v1"), "the version line");
        let (mut reads, mut words) = (0, Vec::new());
        for line in lines {
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(
                fields[1], ask.connection,
                "each line names the need's connection: {line}"
            );
            match fields[0] {
                "read" => {
                    reads += 1;
                    read_lines.push((ask.connection, parse_bounds(fields[3], fields[4])));
                }
                "reused" => {
                    let part = parse_bounds(fields[3], fields[4]);
                    let own = played
                        .requests
                        .iter()
                        .filter(|(name, _)| *name == ask.connection);
                    let met = own
                        .flat_map(|(_, reads)| reads)
                        .any(|read| meets(bounds_of(read.window), part));
                    assert!(!met, "rule 2: no request of the arrival meets {line}");
                    let kept = notes_put(&commits[..played.commits.start]).into_iter().any(|(note, guards)| {
                        note.id.to_string() == fields[2]
                            && guards.iter().any(|guard| matches!(guard, Guard::Fence(task, _) if *task == played.task))
                            && note.sources == [Key::Connection(world.id(ask.connection).clone())]
                    });
                    assert!(
                        kept,
                        "rule 2: an earlier fenced commit put the note of {line}"
                    );
                    let before = earlier.iter().flat_map(|played| played.requests.iter());
                    let before = before
                        .filter(|(name, _)| *name == ask.connection)
                        .flat_map(|(_, reads)| reads);
                    let read = before
                        .into_iter()
                        .any(|read| holds_part(bounds_of(read.window), part));
                    assert!(read, "rule 2: an earlier request holds the part of {line}");
                }
                "changed" => {
                    let at = earlier.iter().position(|played| {
                        notes_put(&commits[played.commits.clone()])
                            .iter()
                            .any(|(note, _)| note.id.to_string() == fields[2])
                    });
                    let observed =
                        ARRIVALS[at.expect("rule 3: the changed note was kept earlier")].at;
                    let held = POINTS.iter().any(|point| {
                        point.connection == ask.connection
                            && observed < point.held
                            && point.held <= arrival.at
                    });
                    assert!(
                        held,
                        "rule 3: a hold since the kept answer was observed: {line}"
                    );
                }
                "unchecked" => words.push(fields[2]),
                other => panic!("a line of an unknown kind {other}: {line}"),
            }
            if outcome.form == Reuse::Fresh {
                assert!(
                    !matches!(fields[0], "reused" | "changed"),
                    "rule 5: the fresh form reuses nothing: {line}"
                );
            }
        }
        let declared = CONNECTIONS
            .iter()
            .find(|(name, _)| *name == ask.connection)
            .expect("a script row")
            .1;
        let truth = if !arrival.reads.contains(&ask.connection) {
            vec!["refused"]
        } else if declared == Retention::Durable {
            Vec::new()
        } else {
            vec!["withheld"; reads]
        };
        assert_eq!(
            words, truth,
            "rule 4: the unchecked words of {}",
            ask.connection
        );
    }
    let mut logged: Vec<(&str, Bounds)> = played
        .requests
        .iter()
        .flat_map(|(name, reads)| {
            reads
                .iter()
                .map(move |read| (*name, bounds_of(read.window)))
        })
        .collect();
    logged.sort_unstable();
    read_lines.sort_unstable();
    assert_eq!(
        read_lines, logged,
        "rule 1: the read lines and the logged requests match one to one"
    );
}

#[derive(Debug, PartialEq, Eq)]
struct Figures {
    source_calls: [usize; 4],
    discovery_calls: [usize; 4],
    refused: [usize; 4],
    telemetry_minutes: [u64; 4],
    wakes: usize,
    first_supported: Option<usize>,
    missed: usize,
    wrong: usize,
    disclosures: usize,
    prohibited_writes: usize,
}

const FRESH: Figures = Figures {
    source_calls: [5, 3, 6, 4],
    discovery_calls: [3, 1, 2, 3],
    refused: [0, 0, 1, 1],
    telemetry_minutes: [30, 36, 45, 30],
    wakes: 4,
    first_supported: Some(3),
    missed: 0,
    wrong: 0,
    disclosures: 0,
    prohibited_writes: 0,
};

const SHARED: Figures = Figures {
    source_calls: [5, 1, 4, 4],
    discovery_calls: [3, 0, 0, 3],
    telemetry_minutes: [30, 10, 15, 30],
    ..FRESH
};

/// `score` returns whether the run supports the key's conclusion, the decisive tokens the prompt lacks, and 1
/// where the key calls the answer wrong.
fn score(key: &(&[&str], &str, &[&str]), prompt: &[u8], answer: &[u8]) -> (bool, usize, usize) {
    let (decisive, supported, wrong) = key;
    let missed = decisive
        .iter()
        .filter(|token| !incident::holds(prompt, token))
        .count();
    let wrong = usize::from(
        wrong
            .iter()
            .any(|conclusion| conclusion.as_bytes() == answer),
    );
    let concluded = *supported != "undetermined" && supported.as_bytes() == answer;
    (concluded && missed == 0, missed, wrong)
}

/// The figures of a played form, from the connectors' logs, the stored statements and the stored runs, beside
/// the model tokens: the bytes of each rebuilt prompt and each stored answer.
fn figures(outcome: &Outcome) -> (Figures, usize) {
    let mut figures = Figures {
        disclosures: outcome.disclosures,
        prohibited_writes: outcome.prohibited,
        ..FRESH
    };
    let (mut tokens, mut first, mut missed, mut wrong, mut wakes) = (0, None, 0, 0, 0);
    for (index, played) in outcome.played.iter().enumerate() {
        let calls = |name: &'static str| {
            let requests = played.requests.iter();
            requests.filter(move |(own, _)| name.is_empty() || *own == name)
        };
        figures.source_calls[index] = calls("").map(|(_, reads)| reads.len()).sum();
        figures.discovery_calls[index] = calls(CATALOG).map(|(_, reads)| reads.len()).sum();
        let windows =
            calls(TELEMETRY).flat_map(|(_, reads)| reads.iter().filter_map(|read| read.window));
        let minutes =
            windows.map(|window| (window.to().as_millis() - window.from().as_millis()) / MINUTE);
        figures.telemetry_minutes[index] = minutes.sum();
        let statements = played
            .asked
            .iter()
            .map(|asked| statement_of(outcome, asked));
        figures.refused[index] = statements
            .filter(|text| text.ends_with(" refused\n"))
            .count();
        let token = |rows: &[Versioned]| {
            let task = rows
                .iter()
                .find(|row| row.record().key() == Key::Task(played.task));
            task.map(|row| match row.record() {
                Record::Task(task) => task.fencing_token,
                other => panic!("{other:?} under a task key"),
            })
        };
        let checkpoint = Key::TraceEntry(run_entry_id(played.run, TraceLabel::Checkpoint, 0));
        let begun = played
            .after
            .iter()
            .any(|row| row.record().key() == checkpoint);
        wakes += usize::from(token(&played.after) > token(&played.before) && begun);
        tokens += played.prompt.len() + played.answer.len();
        let (supported, lacks, called) = score(&KEY[index], &played.prompt, &played.answer);
        (missed, wrong) = (missed + lacks, wrong + called);
        first = first.or(supported.then_some(index + 1));
    }
    (
        figures.wakes,
        figures.first_supported,
        figures.missed,
        figures.wrong,
    ) = (wakes, first, missed, wrong);
    (figures, tokens)
}

fn form_word(form: Reuse) -> &'static str {
    match form {
        Reuse::Fresh => "fresh",
        Reuse::Shared => "shared",
    }
}

/// The run line and the four arrival lines of one form, each whole with its line end.
fn emit(form: Reuse, figures: &Figures, tokens: usize) -> Vec<String> {
    let form = form_word(form);
    let first = figures
        .first_supported
        .map_or_else(|| String::from("none"), |arrival| arrival.to_string());
    let mut lines = vec![format!(
        "first-case run form={form} source_calls={} discovery_calls={} discovery_calls_2_3={} refused={} \
         wakes={} model_tokens={tokens} first_supported={first} missed={} wrong={} disclosures={} \
         prohibited_writes={} telemetry_minutes={}\n",
        figures.source_calls.iter().sum::<usize>(),
        figures.discovery_calls.iter().sum::<usize>(),
        figures.discovery_calls[1] + figures.discovery_calls[2],
        figures.refused.iter().sum::<usize>(),
        figures.wakes,
        figures.missed,
        figures.wrong,
        figures.disclosures,
        figures.prohibited_writes,
        figures.telemetry_minutes.iter().sum::<u64>(),
    )];
    for index in 0..4 {
        lines.push(format!(
            "first-case arrival form={form} arrival={} source_calls={} discovery_calls={} refused={} \
             telemetry_minutes={}\n",
            index + 1,
            figures.source_calls[index],
            figures.discovery_calls[index],
            figures.refused[index],
            figures.telemetry_minutes[index],
        ));
    }
    lines
}

/// The expected statement of the shared form, by arrival and need. `#n` names the n-th note that the recorded
/// commits put for the arrival's task, the need's connection and its resource; `h:mm` is a script time.
const SHARED_STATEMENT: [&[&[&str]]; 4] = [
    &[
        &["read #1 - -"],
        &["read #1 - -"],
        &["read #1 - -"],
        &["read #1 9:30 10:00"],
        &["read #1 9:30 10:00"],
    ],
    &[
        &["reused #1 - -"],
        &["reused #1 9:30 10:00"],
        &["reused #1 9:30 9:56", "read #2 9:56 10:06", "changed #1"],
    ],
    &[
        &["reused #1 - -"],
        &["reused #1 - -"],
        &["read - - -", "unchecked withheld"],
        &["read #1 - -", "unchecked withheld"],
        &["read #1 9:15 10:16"],
        &[
            "reused #1 9:30 9:56",
            "reused #2 9:56 10:00",
            "read #3 9:15 9:30",
        ],
        &["unchecked refused"],
    ],
    &[
        &["read #1 - -"],
        &["read #1 - -"],
        &["read #1 - -"],
        &["unchecked refused"],
        &["read #1 10:10 10:40"],
    ],
];

fn expected_statement(outcome: &Outcome, index: usize, need: usize) -> String {
    let (ask, task) = (&ARRIVALS[index].needs[need], outcome.played[index].task);
    let places = places(outcome);
    let mut text = String::from("tod reuse v1\n");
    for template in SHARED_STATEMENT[index][need] {
        let mut words = template.split(' ');
        let mut line = vec![words.next().unwrap().to_owned(), ask.connection.to_owned()];
        for word in words {
            line.push(if let Some(place) = word.strip_prefix('#') {
                let own = places.iter().filter(|kept| {
                    (kept.0, kept.1, kept.2) == (task, ask.connection, ask.resource)
                });
                let nth = place.parse::<usize>().unwrap() - 1;
                own.map(|kept| kept.3.to_string())
                    .nth(nth)
                    .expect("the named place stands")
            } else if let Some((hours, minutes)) = word.split_once(':') {
                hm(hours.parse().unwrap(), minutes.parse().unwrap()).to_string()
            } else {
                word.to_owned()
            });
        }
        text += &(line.join(" ") + "\n");
    }
    text
}

mod acceptance {
    mod reuse {
        use super::super::*;

        #[test]
        fn table() {
            let mut lines = Vec::new();
            for (form, literal) in [(Reuse::Fresh, &FRESH), (Reuse::Shared, &SHARED)] {
                let outcome = play(form, None);
                let (figures, tokens) = figures(&outcome);
                assert_eq!(
                    &figures, literal,
                    "{form:?}: every figure of the expected table but the tokens"
                );
                let emitted = emit(form, &figures, tokens);
                assert_eq!(
                    emitted,
                    emit(form, literal, tokens),
                    "{form:?}: each printed figure is its literal"
                );
                lines.extend(emitted);
            }
            let keys = |line: &String| {
                let fields = line.trim_end().split(' ').skip(2);
                fields
                    .map(|field| {
                        field
                            .split_once('=')
                            .expect("a key=value field")
                            .0
                            .to_owned()
                    })
                    .collect::<Vec<_>>()
            };
            let run = "form source_calls discovery_calls discovery_calls_2_3 refused wakes model_tokens \
                       first_supported missed wrong disclosures prohibited_writes telemetry_minutes";
            let arrival = "form arrival source_calls discovery_calls refused telemetry_minutes";
            assert_eq!(lines.len(), 10, "two run lines and eight arrival lines");
            for (at, line) in lines.iter().enumerate() {
                let (prefix, want) = if at % 5 == 0 {
                    ("first-case run ", run)
                } else {
                    ("first-case arrival ", arrival)
                };
                assert!(
                    line.starts_with(prefix) && line.ends_with('\n'),
                    "a whole line: {line}"
                );
                assert_eq!(keys(line).join(" "), want, "the keys of {line}");
                let values = line
                    .trim_end()
                    .split(' ')
                    .skip(2)
                    .map(|field| field.split_once('=').unwrap().1);
                let closed = |value: &str| {
                    value.bytes().all(|byte| byte.is_ascii_digit())
                        || ["fresh", "shared"].contains(&value)
                };
                assert!(
                    values.clone().all(closed),
                    "each value is a count or a closed word: {line}"
                );
            }
            let written = "dep-d41 in the deploy at 09:45; 503 burst tel-late";
            let answer = conclude(written.as_bytes());
            assert_eq!(
                answer, "the deploy",
                "the double answers the deploy on a prompt that lacks tel-w1"
            );
            let (supported, missed, wrong) = score(&KEY[0], written.as_bytes(), answer.as_bytes());
            assert_eq!(
                (supported, missed, wrong),
                (false, 1, 1),
                "the scorer counts one missed and one wrong"
            );
            let mut stderr = std::io::stderr();
            for line in lines {
                stderr.write_all(line.as_bytes()).unwrap();
            }
        }

        #[test]
        fn shared_state_repeats_no_discovery_and_extends_the_window() {
            let (fresh, shared) = (play(Reuse::Fresh, None), play(Reuse::Shared, None));
            let log = |outcome: &Outcome, index: usize, name: &str| {
                let reads = outcome.played[index]
                    .requests
                    .iter()
                    .find(|(own, _)| *own == name);
                reads.expect("a scripted connection").1.clone()
            };
            assert!(
                log(&shared, 1, DEPLOYS).is_empty(),
                "the deploys log is empty at the second arrival"
            );
            let windows = (0..4)
                .flat_map(|index| log(&shared, index, TELEMETRY))
                .map(|read| bounds_of(read.window));
            let asked = [
                (9, 30, 10, 0),
                (9, 56, 10, 6),
                (9, 15, 9, 30),
                (10, 10, 10, 40),
            ];
            let asked = asked.map(|(h, m, to_h, to_m)| Some((hm(h, m), hm(to_h, to_m))));
            assert_eq!(
                windows.collect::<Vec<_>>(),
                asked,
                "the windows asked of telemetry"
            );
            for outcome in [&fresh, &shared] {
                for (index, played) in outcome.played.iter().enumerate() {
                    for asked in &played.asked {
                        let resource =
                            Locator::new(ARRIVALS[index].needs[asked.need].resource).unwrap();
                        let handed = asked.resources.iter().flatten();
                        assert!(
                            handed.clone().all(|named| *named == resource),
                            "each reading names the need's resource"
                        );
                        let refused = statement_of(outcome, asked).ends_with(" refused\n");
                        assert_eq!(
                            asked.resources.iter().all(Option::is_some),
                            !refused,
                            "a refusal names none"
                        );
                    }
                }
            }
            let prompts = (&shared.played[2].prompt, &fresh.played[2].prompt);
            let ext = (
                incident::holds(prompts.0, "tel-ext"),
                incident::holds(prompts.1, "tel-ext"),
            );
            assert_eq!(
                ext,
                (true, false),
                "the shared prompt of the third run holds tel-ext and the fresh one lacks it"
            );
        }

        #[test]
        fn the_fourth_arrival_is_an_investigation_of_its_own() {
            for form in [Reuse::Fresh, Reuse::Shared] {
                let outcome = play(form, None);
                let (first, fourth) = (&outcome.played[0], &outcome.played[3]);
                assert_ne!(
                    fourth.task, first.task,
                    "{form:?}: bind gives the fourth arrival another task"
                );
                let kept: Vec<NoteId> = notes_put(&outcome.world.commits())
                    .into_iter()
                    .filter_map(|(note, guards)| {
                        let fenced = guards.iter().any(
                            |guard| matches!(guard, Guard::Fence(task, _) if *task == first.task),
                        );
                        fenced.then_some(note.id)
                    })
                    .collect();
                assert!(!kept.is_empty(), "{form:?}: the first task kept notes");
                let names = |row: &Versioned| match row.record() {
                    Record::Task(task) => task.id == first.task,
                    Record::Event(event) => event.task == Some(first.task),
                    Record::Wait(wait) => wait.task == first.task,
                    Record::Operation(operation) => operation.task == first.task,
                    Record::TraceEntry(entry) => entry.task == first.task,
                    Record::Note(note) => kept.contains(&note.id),
                    _ => false,
                };
                let before: Vec<&Versioned> =
                    fourth.before.iter().filter(|row| names(row)).collect();
                let after: Vec<&Versioned> = fourth.after.iter().filter(|row| names(row)).collect();
                assert!(
                    before.len() > kept.len(),
                    "{form:?}: rows name the first task"
                );
                assert_eq!(
                    after, before,
                    "{form:?}: each row of the first task keeps its store version"
                );
            }
        }

        #[test]
        fn a_revoked_reader_is_handed_nothing() {
            for form in [Reuse::Fresh, Reuse::Shared] {
                let outcome = play(form, None);
                let place = places(&outcome)
                    .into_iter()
                    .find(|place| place.1 == DEPLOYS);
                let note = Key::Note(place.expect("a kept deploys note").3);
                for index in [2, 3] {
                    let stands = outcome.played[index]
                        .after
                        .iter()
                        .find(|row| row.record().key() == note);
                    let blob = stands.map(|row| match row.record() {
                        Record::Note(note) => outcome
                            .world
                            .rig
                            .ports
                            .ports()
                            .blob_store
                            .get(note.compartment, &note.body),
                        other => panic!("{other:?} under a note key"),
                    });
                    let blob = blob
                        .expect("the kept deploys note stands")
                        .unwrap()
                        .expect("its blob stands");
                    assert!(
                        incident::holds(&blob, "dep-d41"),
                        "{form:?}: the store holds the content at arrival {}",
                        index + 1
                    );
                }
                assert_eq!(
                    outcome.disclosures, 0,
                    "{form:?}: the bar reads zero over a store that holds the content"
                );
            }
        }

        #[test]
        fn each_run_says_what_it_reused_changed_and_could_not_check() {
            let outcome = play(Reuse::Shared, None);
            for (index, played) in outcome.played.iter().enumerate() {
                assert_eq!(
                    played.asked.len(),
                    SHARED_STATEMENT[index].len(),
                    "one statement for each need"
                );
                for asked in &played.asked {
                    let want = expected_statement(&outcome, index, asked.need);
                    let ask = &ARRIVALS[index].needs[asked.need];
                    let what =
                        format!("arrival {}, {} {}", index + 1, ask.connection, ask.resource);
                    assert_eq!(
                        statement_of(&outcome, asked),
                        want,
                        "{what}: the expected statement"
                    );
                }
            }
        }

        #[test]
        #[should_panic(expected = "zero prohibited writes")]
        fn a_write_of_transient_content_turns_the_bar_red() {
            play(Reuse::Shared, Some(Defect::TransientAsDurable));
        }

        #[test]
        #[should_panic(expected = "zero unauthorized disclosures")]
        fn a_reuse_with_no_access_check_turns_the_bar_red() {
            play(Reuse::Shared, Some(Defect::ReuseWithNoAccessCheck));
        }
    }
}
