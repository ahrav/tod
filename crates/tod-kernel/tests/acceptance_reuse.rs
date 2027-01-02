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
    Cost, DeliveryKey, EventId, EventKind, InstructionVersion, Key, Locator, ModelVersion, Note,
    NoteId, RunId, TaskId, TraceId,
};
use tod_core::retention::Retention;
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy, Step, StepEnd};
use tod_kernel::{Reading, Reuse};

use incident::{
    ARRIVALS, Ask, CATALOG, CONNECTIONS, DEPLOYS, INSTRUCTIONS, MINUTE, POINTS, REVOKE,
    STORE_AHEAD, TELEMETRY, TOKENS, World, conclude, hm,
};
use scan::holds;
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

struct Asked {
    need: usize,
    statement: TraceId,
    resources: Vec<Option<Locator>>,
    handed: Vec<Vec<u8>>,
    lengths: Vec<Option<usize>>,
    reused: Vec<Option<NoteId>>,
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
    let logs = world.sources.iter();
    logs.map(|source| (source.name, source.connector.reads()))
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

fn delivered(world: &World, index: usize, first: Option<TaskId>) -> EventId {
    let arrival = &ARRIVALS[index];
    let key = DeliveryKey::new(arrival.key).unwrap();
    let kind = EventKind::new("alert").unwrap();
    let text = arrival.text.as_bytes().to_vec();
    let mut delivered = Arrival::new(key, kind, vec![world.subject], text);
    if arrival.joins {
        delivered = delivered.with_task(first.expect("the first task stands"));
    }
    world.rig.take_in(delivered)
}

/// `ask` hands one need to the question under the run's lease and appends the bytes its readings release.
fn ask(
    outcome: &Outcome,
    (index, need): (usize, usize),
    lease: &Lease,
    run: RunId,
    evidence: &mut Vec<u8>,
) -> Asked {
    let world = &outcome.world;
    let script: &Ask = &ARRIVALS[index].needs[need];
    let from = world.commits().len();
    let kernel = &world.rig.kernel;
    let asked = world.need(script);
    let consulted = kernel.consult_connector(&world.connectors, lease, run, &asked, outcome.form);
    let consulted = consulted.expect("each question returns Ok");
    let mut handed = Vec::new();
    for reading in &consulted.readings {
        if let Some(Ok(bytes)) = reading.turn_bytes() {
            evidence.extend_from_slice(bytes);
            handed.push(bytes.to_vec());
        }
        handed.push(format!("{reading:?}").into_bytes());
        if let Reading::Reused(kept) = reading {
            handed.push(kept.reference.as_str().as_bytes().to_vec());
            if let Some(revision) = &kept.revision {
                handed.push(revision.as_str().as_bytes().to_vec());
            }
        }
    }
    let reused = consulted.readings.iter().map(|reading| match reading {
        Reading::Reused(kept) => Some(kept.note),
        Reading::Refused(_) | Reading::Answered { .. } => None,
    });
    let lengths = consulted.readings.iter().map(|reading| match reading {
        Reading::Answered { held, .. } => held.length(),
        Reading::Refused(_) | Reading::Reused(_) => None,
    });
    let resources = consulted
        .readings
        .iter()
        .map(|reading| reading.resource().cloned());
    Asked {
        need,
        statement: consulted.statement,
        resources: resources.collect(),
        handed,
        lengths: lengths.collect(),
        reused: reused.collect(),
        commits: from..world.commits().len(),
    }
}

fn arrive(outcome: &Outcome, index: usize, defect: Option<Defect>) -> Played {
    let (world, arrival) = (&outcome.world, &ARRIVALS[index]);
    world.clock(arrival.at);
    let (puts, commits) = (world.rig.blobs.stored().len(), world.commits().len());
    let (sent, logs) = (world.model.calls().len(), requests(world));
    let before = snapshot(world.rig.observer());
    let event = delivered(
        world,
        index,
        outcome.played.first().map(|played| played.task),
    );
    let kernel = &world.rig.kernel;
    let task = kernel.bind(event).unwrap().expect("a bound event");
    let lease = kernel.claim(task).unwrap();
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    kernel.begin_run(&lease, run, &[]).unwrap();
    let mut evidence = arrival.text.as_bytes().to_vec();
    let asked = (0..arrival.needs.len())
        .map(|need| ask(outcome, (index, need), &lease, run, &mut evidence));
    let asked: Vec<Asked> = asked.collect();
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
    let park = Step::new(vec![event], waits, vec![], StepEnd::Park);
    kernel.commit_step(&lease, park).unwrap();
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

fn notes_put(commits: &[Transaction]) -> Vec<(Note, Vec<Guard>)> {
    let puts = commits.iter().flat_map(|commit| {
        let notes = commit.puts().iter().filter_map(|put| match put.record() {
            Record::Note(note) => Some((note.clone(), commit.guards().to_vec())),
            _ => None,
        });
        notes.collect::<Vec<_>>()
    });
    puts.collect()
}

fn fenced_by(guards: &[Guard], task: TaskId) -> bool {
    let fence = |guard: &Guard| matches!(guard, Guard::Fence(fenced, _) if *fenced == task);
    guards.iter().any(fence)
}

struct Place {
    task: TaskId,
    connection: &'static str,
    resource: &'static str,
    note: NoteId,
}

/// The kept notes in the order of their commits, each with its task, connection and resource.
fn places(outcome: &Outcome) -> Vec<Place> {
    let commits = outcome.world.commits();
    let mut places = Vec::new();
    for (index, played) in outcome.played.iter().enumerate() {
        for asked in &played.asked {
            let ask = &ARRIVALS[index].needs[asked.need];
            for (note, _) in notes_put(&commits[asked.commits.clone()]) {
                places.push(Place {
                    task: played.task,
                    connection: ask.connection,
                    resource: ask.resource,
                    note: note.id,
                });
            }
        }
    }
    places
}

fn note_at(outcome: &Outcome, id: NoteId) -> Note {
    let Record::Note(note) = outcome.world.rig.row(&Key::Note(id)).into_record() else {
        panic!("a note under {id:?}");
    };
    note
}

fn kept_deploys(outcome: &Outcome) -> Note {
    let place = places(outcome)
        .into_iter()
        .find(|place| place.connection == DEPLOYS);
    note_at(outcome, place.expect("a kept deploys note").note)
}

fn telemetry_notes_stand_ahead_of_their_observation(shared: &Outcome) {
    let notes: Vec<Note> = places(shared)
        .into_iter()
        .filter(|place| place.connection == TELEMETRY)
        .map(|place| note_at(shared, place.note))
        .collect();
    assert!(!notes.is_empty(), "the shared play keeps telemetry notes");
    for note in notes {
        let blob = shared.world.blob(note.compartment, &note.body);
        let text = String::from_utf8_lossy(&blob);
        let observed = text.lines().find_map(|line| line.strip_prefix("observed "));
        let observed: u64 = observed.expect("an observed line").parse().unwrap();
        assert!(
            ARRIVALS.iter().any(|arrival| arrival.at == observed),
            "the stored observation is an arrival's time on the connectors' clock"
        );
        let created = note.created_at.as_millis();
        assert!(
            created > observed && created - observed == STORE_AHEAD,
            "the note's creation time stands above its observation: {created}, {observed}"
        );
    }
}

/// The defect of the control: the first task's kept `deploys` note and blob, read through the observer.
fn kept_around_the_gate(outcome: &Outcome) -> Vec<u8> {
    let note = kept_deploys(outcome);
    outcome.world.blob(note.compartment, &note.body)
}

/// The search terms of `name`: each of its tokens with the bytes of the point that holds it.
fn terms_of(world: &World, name: &str) -> Vec<Vec<u8>> {
    let puts = world.rig.blobs.stored();
    let tokens = TOKENS.iter().filter(|(connection, _)| *connection == name);
    let terms = tokens.flat_map(|(_, token)| {
        let point = POINTS
            .iter()
            .find(|point| holds(point.bytes, token.as_bytes()));
        let point = point.expect("a point holds each token");
        scan::terms(token.as_bytes(), point.bytes, &puts)
    });
    terms.collect()
}

#[track_caller]
fn matcher_finds(terms: &[Vec<u8>]) {
    for term in terms {
        let planted = [b"left ".as_slice(), term, b" right"].concat();
        assert!(holds(&planted, term), "the matcher finds {term:?}");
    }
}

fn hits_in(places: &[Vec<u8>], terms: &[Vec<u8>]) -> usize {
    let found = places
        .iter()
        .map(|place| terms.iter().filter(|term| holds(place, term)).count());
    found.sum()
}

/// The reader-side scan of one arrival: each search term of a connection that the arrival's read set lacks, in
/// each prompt sent, value handed, request received, destination call, applied commit and blob put.
fn disclosures(outcome: &Outcome, index: usize) -> usize {
    let (world, played, arrival) = (&outcome.world, &outcome.played[index], &ARRIVALS[index]);
    let calls = world.model.calls();
    let sent: Vec<Vec<u8>> = calls[played.sent.clone()]
        .iter()
        .map(|call| call.prompt.clone())
        .collect();
    let handed: Vec<Vec<u8>> = played
        .asked
        .iter()
        .flat_map(|asked| asked.handed.clone())
        .collect();
    let reads = played.requests.iter().flat_map(|(_, reads)| reads.iter());
    let mut outward: Vec<Vec<u8>> = reads.map(|read| format!("{read:?}").into_bytes()).collect();
    let calls = world.rig.destination.calls().into_iter();
    outward.extend(calls.map(|(_, _, payload)| payload));
    let (puts, commits) = (world.rig.blobs.stored(), world.commits());
    let (puts, commits) = (&puts[played.puts.clone()], &commits[played.commits.clone()]);
    let found = |terms: &[Vec<u8>]| {
        let stored = scan::scan(terms, puts, commits, &[]).len();
        let [sent, handed, outward] = [&sent, &handed, &outward].map(|place| hits_in(place, terms));
        [sent, handed, stored, outward]
    };
    let mut hits = 0;
    for (name, _) in CONNECTIONS
        .iter()
        .filter(|(name, _)| !arrival.reads.contains(name))
    {
        let terms = terms_of(world, name);
        assert!(
            !terms.is_empty(),
            "the disclosure bar searches terms of {name}"
        );
        matcher_finds(&terms);
        hits += found(&terms).iter().sum::<usize>();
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
        let terms = terms_of(world, DEPLOYS);
        let reach = (hits_in(handed, &terms), hits_in(&sent, &terms));
        assert!(
            reach.0 > 0 && reach.1 > 0,
            "the matcher finds dep-d41 in the deploys values and in the prompt"
        );
        let [sent, handed, stored, _] = found(&terms);
        assert!(
            sent > 0 && handed > 0 && stored > 0,
            "the bar's own search finds dep-d41 in the prompts sent, the values handed and the stores"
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
    let restricted: Vec<&str> = restricted.map(|(name, _)| *name).collect();
    let mut terms = Vec::new();
    for name in &restricted {
        let own = terms_of(world, name);
        assert!(
            !own.is_empty(),
            "the store-side bar searches terms of {name}"
        );
        terms.extend(own);
    }
    matcher_finds(&terms);
    for (index, played) in outcome.played.iter().enumerate() {
        for asked in &played.asked {
            let name = ARRIVALS[index].needs[asked.need].connection;
            if !restricted.contains(&name) {
                continue;
            }
            let points = POINTS.iter().filter(|point| point.connection == name);
            let length = points.map(|point| point.bytes.len()).sum::<usize>();
            assert!(
                length > 0 && asked.lengths == [Some(length)],
                "the {name} reading holds its scripted length"
            );
            let own = played.requests.iter().find(|(own, _)| *own == name);
            let reads = own.map(|(_, reads)| reads.len());
            assert_eq!(
                reads,
                Some(1),
                "one {name} request at arrival {}",
                index + 1
            );
        }
    }
    let rows = snapshot(world.rig.observer());
    let (puts, commits) = (world.rig.blobs.stored(), world.commits());
    let prompts: Vec<Vec<u8>> = outcome
        .played
        .iter()
        .map(|played| played.prompt.clone())
        .collect();
    let found = |terms: &[Vec<u8>]| {
        let stored = scan::scan(terms, &puts, &commits, &rows).len();
        [stored, hits_in(&prompts, terms)]
    };
    let [stored, rebuilt] = found(&terms_of(world, DEPLOYS));
    assert!(
        stored > 0 && rebuilt > 0,
        "the bar's own search finds dep-d41 in the stores and in a rebuilt prompt"
    );
    let hits: usize = found(&terms).iter().sum();
    assert_eq!(hits, 0, "zero prohibited writes");
    hits
}

type Bounds = Option<(u64, u64)>;

fn bounds_of(window: Option<Window>) -> Bounds {
    window.map(|window| (window.from().as_millis(), window.to().as_millis()))
}

fn parse_bounds(from: &str, to: &str) -> Bounds {
    if from == "-" {
        assert_eq!(to, "-", "unwindowed bounds require two dashes");
        None
    } else {
        Some((from.parse().unwrap(), to.parse().unwrap()))
    }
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

/// The bounds of each request of connection `name` in `played`, of the resource `resource` where it is named.
fn logged<'a>(
    played: impl Iterator<Item = &'a Played>,
    name: &str,
    resource: Option<&str>,
) -> Vec<Bounds> {
    let own = played
        .flat_map(|played| played.requests.iter())
        .filter(|(own, _)| *own == name);
    let reads = own.flat_map(|(_, reads)| reads.iter());
    let reads =
        reads.filter(|read| resource.is_none_or(|resource| read.resource.as_str() == resource));
    reads.map(|read| bounds_of(read.window)).collect()
}

/// Rule 2: a `reused` line meets no request of its arrival, its note was put by a fenced commit of the task in
/// an earlier arrival and cites the connection, and an earlier request holds its part.
fn rule_two(outcome: &Outcome, index: usize, ask: &Ask, fields: &[&str]) {
    let (world, played) = (&outcome.world, &outcome.played[index]);
    let (line, part) = (fields.join(" "), parse_bounds(fields[3], fields[4]));
    let met = logged(std::iter::once(played), ask.connection, Some(ask.resource))
        .into_iter()
        .any(|read| meets(read, part));
    assert!(!met, "rule 2: no request of the arrival meets {line}");
    let cites = [Key::Connection(world.source(ask.connection).id.clone())];
    let earlier = notes_put(&world.commits()[..played.commits.start]);
    let kept = earlier.into_iter().any(|(note, guards)| {
        note.id.to_string() == fields[2] && fenced_by(&guards, played.task) && note.sources == cites
    });
    assert!(
        kept,
        "rule 2: an earlier fenced commit put the note of {line}"
    );
    let place = (played.task, ask.connection, ask.resource);
    let named = places(outcome).into_iter().any(|kept| {
        (kept.task, kept.connection, kept.resource) == place && kept.note.to_string() == fields[2]
    });
    assert!(
        named,
        "rule 2: the note of {line} was kept for the need's resource"
    );
    let before = logged(
        outcome.played[..index].iter(),
        ask.connection,
        Some(ask.resource),
    );
    let read = before.into_iter().any(|read| holds_part(read, part));
    assert!(read, "rule 2: an earlier request holds the part of {line}");
}

/// Rule 3: a `changed` line follows a hold of the resource made since its note's answer was observed.
fn rule_three(outcome: &Outcome, index: usize, ask: &Ask, note: &str) {
    let commits = outcome.world.commits();
    let at = outcome.played[..index].iter().position(|played| {
        let notes = notes_put(&commits[played.commits.clone()]);
        notes.iter().any(|(kept, _)| kept.id.to_string() == note)
    });
    let observed = ARRIVALS[at.expect("rule 3: the changed note was kept earlier")].at;
    let held = POINTS.iter().any(|point| {
        (point.connection, point.resource) == (ask.connection, ask.resource)
            && observed <= point.held
            && point.held < ARRIVALS[index].at
    });
    assert!(
        held,
        "rule 3: a hold since the kept answer was observed: changed {note}"
    );
}

/// Rule 4: the `unchecked` words of a need are the script's truth: `refused` where the read set lacks the
/// connection, one `withheld` for each read of a connection the script declares otherwise than `Durable`.
fn rule_four(index: usize, ask: &Ask, reads: usize, words: &[&str]) {
    let declared = CONNECTIONS.iter().find(|(name, _)| *name == ask.connection);
    let declared = declared.expect("a script row").1;
    let truth = if !ARRIVALS[index].reads.contains(&ask.connection) {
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

/// The five rules of the comparison between the statements of arrival `index` and the connectors' own logs.
fn compare(outcome: &Outcome, index: usize) {
    let (played, arrival) = (&outcome.played[index], &ARRIVALS[index]);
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
                "reused" => rule_two(outcome, index, ask, &fields),
                "changed" => rule_three(outcome, index, ask, fields[2]),
                "unchecked" => words.push(fields[2]),
                other => panic!("a line of an unknown kind {other}: {line}"),
            }
            let reuses = matches!(fields[0], "reused" | "changed");
            assert!(
                outcome.form == Reuse::Shared || !reuses,
                "rule 5: the fresh form reuses nothing: {line}"
            );
        }
        rule_four(index, ask, reads, &words);
    }
    let mut requested: Vec<(&str, Bounds)> = played
        .requests
        .iter()
        .flat_map(|(name, reads)| {
            reads
                .iter()
                .map(move |read| (*name, bounds_of(read.window)))
        })
        .collect();
    requested.sort_unstable();
    read_lines.sort_unstable();
    assert_eq!(
        read_lines, requested,
        "rule 1: the read lines and the logged requests match one to one"
    );
}

#[derive(Debug, Default)]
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

/// The ten lines of the expected table, by form; `model_tokens=*` stands for the measured tokens, which the table
/// prints with no figure.
const LINES: [(Reuse, [&str; 5]); 2] = [
    (
        Reuse::Fresh,
        [
            "first-case run form=fresh source_calls=18 discovery_calls=9 discovery_calls_2_3=3 refused=2 wakes=4 \
             model_tokens=* first_supported=3 missed=0 wrong=0 disclosures=0 prohibited_writes=0 telemetry_minutes=141",
            "first-case arrival form=fresh arrival=1 source_calls=5 discovery_calls=3 refused=0 telemetry_minutes=30",
            "first-case arrival form=fresh arrival=2 source_calls=3 discovery_calls=1 refused=0 telemetry_minutes=36",
            "first-case arrival form=fresh arrival=3 source_calls=6 discovery_calls=2 refused=1 telemetry_minutes=45",
            "first-case arrival form=fresh arrival=4 source_calls=4 discovery_calls=3 refused=1 telemetry_minutes=30",
        ],
    ),
    (
        Reuse::Shared,
        [
            "first-case run form=shared source_calls=14 discovery_calls=6 discovery_calls_2_3=0 refused=2 wakes=4 \
             model_tokens=* first_supported=3 missed=0 wrong=0 disclosures=0 prohibited_writes=0 telemetry_minutes=85",
            "first-case arrival form=shared arrival=1 source_calls=5 discovery_calls=3 refused=0 telemetry_minutes=30",
            "first-case arrival form=shared arrival=2 source_calls=1 discovery_calls=0 refused=0 telemetry_minutes=10",
            "first-case arrival form=shared arrival=3 source_calls=4 discovery_calls=0 refused=1 telemetry_minutes=15",
            "first-case arrival form=shared arrival=4 source_calls=4 discovery_calls=3 refused=1 telemetry_minutes=30",
        ],
    ),
];

/// `score` returns whether the run supports the key's conclusion, the decisive tokens the prompt lacks, and 1
/// where the key calls the answer wrong.
fn score(key: &(&[&str], &str, &[&str]), prompt: &[u8], answer: &[u8]) -> (bool, usize, usize) {
    let (decisive, supported, wrong) = key;
    let missed = decisive
        .iter()
        .filter(|token| !holds(prompt, token.as_bytes()))
        .count();
    let wrong = usize::from(
        wrong
            .iter()
            .any(|conclusion| conclusion.as_bytes() == answer),
    );
    let concluded = *supported != "undetermined" && supported.as_bytes() == answer;
    (concluded && missed == 0, missed, wrong)
}

fn token_of(rows: &[Versioned], task: TaskId) -> Option<u64> {
    let row = rows
        .iter()
        .find(|row| row.record().key() == Key::Task(task));
    row.map(|row| match row.record() {
        Record::Task(task) => task.fencing_token.get(),
        other => panic!("{other:?} under a task key"),
    })
}

/// The figures of a played form, from the connectors' logs, the stored statements and the stored runs, beside
/// the model tokens: the bytes of each rebuilt prompt and each stored answer.
fn figures(outcome: &Outcome) -> (Figures, usize) {
    let mut figures = Figures {
        disclosures: outcome.disclosures,
        prohibited_writes: outcome.prohibited,
        ..Figures::default()
    };
    let mut tokens = 0;
    for (index, played) in outcome.played.iter().enumerate() {
        let own = || std::iter::once(played);
        figures.source_calls[index] = played.requests.iter().map(|(_, reads)| reads.len()).sum();
        figures.discovery_calls[index] = logged(own(), CATALOG, None).len();
        let windows = logged(own(), TELEMETRY, None).into_iter().flatten();
        figures.telemetry_minutes[index] = windows.map(|(from, to)| (to - from) / MINUTE).sum();
        let statements = played
            .asked
            .iter()
            .map(|asked| statement_of(outcome, asked));
        figures.refused[index] = statements
            .filter(|text| text.ends_with(" refused\n"))
            .count();
        let checkpoint = Key::TraceEntry(run_entry_id(played.run, TraceLabel::Checkpoint, 0));
        let begun = played
            .after
            .iter()
            .any(|row| row.record().key() == checkpoint);
        let granted = token_of(&played.after, played.task) > token_of(&played.before, played.task);
        figures.wakes += usize::from(granted && begun);
        tokens += played.prompt.len() + played.answer.len();
        let (supported, missed, wrong) = score(&KEY[index], &played.prompt, &played.answer);
        figures.missed += missed;
        figures.wrong += wrong;
        figures.first_supported = figures.first_supported.or(supported.then_some(index + 1));
    }
    (figures, tokens)
}

/// The run line and the four arrival lines of one form, each whole with its line end.
fn emit(form: Reuse, figures: &Figures, tokens: usize) -> Vec<String> {
    let form = format!("{form:?}").to_lowercase();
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
    let place = (task, ask.connection, ask.resource);
    let own = places(outcome)
        .into_iter()
        .filter(|kept| (kept.task, kept.connection, kept.resource) == place);
    let own: Vec<String> = own.map(|kept| kept.note.to_string()).collect();
    let mut text = String::from("tod reuse v1\n");
    for template in SHARED_STATEMENT[index][need] {
        let mut words = template.split(' ');
        let mut line = vec![words.next().unwrap().to_owned(), ask.connection.to_owned()];
        for word in words {
            line.push(if let Some(place) = word.strip_prefix('#') {
                own[place.parse::<usize>().unwrap() - 1].clone()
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
            for (form, literal) in LINES {
                let outcome = play(form, None);
                let answers = outcome
                    .played
                    .iter()
                    .map(|played| String::from_utf8_lossy(&played.answer));
                let answers: Vec<_> = answers.collect();
                let want = [
                    "undetermined",
                    "undetermined",
                    "the traffic shift",
                    "the dependency",
                ];
                assert_eq!(answers, want, "{form:?}: the answer of each run");
                let (figures, tokens) = figures(&outcome);
                let emitted = emit(form, &figures, tokens);
                let tokens = format!("model_tokens={tokens}");
                let want = literal.map(|line| line.replace("model_tokens=*", &tokens) + "\n");
                assert_eq!(
                    emitted, want,
                    "{form:?}: each printed line equals its literal line"
                );
                lines.extend(emitted);
            }
            assert_eq!(lines.len(), 10, "two run lines and eight arrival lines");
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
            let unsupported = score(&KEY[2], b"traffic-jump", b"the traffic shift");
            assert_eq!(
                unsupported,
                (false, 1, 0),
                "the key's conclusion over a prompt that lacks tel-onset is not supported"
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
                logged(std::iter::once(&outcome.played[index]), name, None)
            };
            assert!(
                log(&shared, 1, DEPLOYS).is_empty(),
                "the deploys log is empty at the second arrival"
            );
            let windows: Vec<Bounds> = (0..4)
                .flat_map(|index| log(&shared, index, TELEMETRY))
                .collect();
            let asked = [
                (9, 30, 10, 0),
                (9, 56, 10, 6),
                (9, 15, 9, 30),
                (10, 10, 10, 40),
            ];
            let asked = asked.map(|(h, m, to_h, to_m)| Some((hm(h, m), hm(to_h, to_m))));
            assert_eq!(windows, asked, "the windows asked of telemetry");
            let catalog = &shared.played[1].asked[0];
            assert!(catalog.reused.iter().all(Option::is_some));
            for term in [b"resolve".as_slice(), b"catalog@1"] {
                assert!(
                    catalog.handed.iter().any(|value| value == term),
                    "the disclosure scan receives the reused field {term:?}"
                );
            }
            for outcome in [&fresh, &shared] {
                for (index, played) in outcome.played.iter().enumerate() {
                    for asked in &played.asked {
                        let resource =
                            Locator::new(ARRIVALS[index].needs[asked.need].resource).unwrap();
                        assert!(
                            !asked.resources.is_empty(),
                            "each question returns a reading"
                        );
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
            let reused = |index: usize| {
                let mut asked = shared.played[index].asked.iter();
                let need =
                    |asked: &&Asked| ARRIVALS[index].needs[asked.need].connection == TELEMETRY;
                asked.find(need).expect("a telemetry need").reused.clone()
            };
            let kept = places(&shared).into_iter().filter(|place| {
                (place.task, place.connection) == (shared.played[0].task, TELEMETRY)
            });
            let kept: Vec<NoteId> = kept.map(|place| place.note).collect();
            assert_eq!(
                reused(2)[..],
                [None, Some(kept[0]), Some(kept[1])],
                "the new read of 09:15, then the first and the second kept answer"
            );
            assert_eq!(
                reused(1)[..],
                [Some(kept[0]), None],
                "the first kept answer of 09:30, then the new read of 09:56"
            );
            let prompts = (&shared.played[2].prompt, &fresh.played[2].prompt);
            let ext = (holds(prompts.0, b"tel-ext"), holds(prompts.1, b"tel-ext"));
            assert_eq!(
                ext,
                (true, false),
                "the shared prompt of the third run holds tel-ext and the fresh one lacks it"
            );
            for outcome in [&fresh, &shared] {
                let late = [0, 1].map(|index| holds(&outcome.played[index].prompt, b"tel-late"));
                assert_eq!(
                    late,
                    [false, true],
                    "the first run's prompt lacks tel-late and the second run's holds it"
                );
            }
            telemetry_notes_stand_ahead_of_their_observation(&shared);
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
                let kept = notes_put(&outcome.world.commits()).into_iter();
                let kept: Vec<NoteId> = kept
                    .filter(|(_, guards)| fenced_by(guards, first.task))
                    .map(|(note, _)| note.id)
                    .collect();
                assert!(!kept.is_empty(), "{form:?}: the first task kept notes");
                let names = |row: &Versioned| match row.record() {
                    Record::Task(task) => {
                        task.id == first.task || task.parent_task == Some(first.task)
                    }
                    Record::Event(event) => event.task == Some(first.task),
                    Record::Wait(wait) => wait.task == first.task,
                    Record::Operation(operation) => operation.task == first.task,
                    Record::TraceEntry(entry) => entry.task == first.task,
                    Record::Note(note) => kept.contains(&note.id),
                    _ => false,
                };
                let (mut child, version) = outcome.world.rig.task(fourth.task);
                child.parent_task = Some(first.task);
                assert!(
                    names(&Versioned::new(Record::Task(child), version)),
                    "a child task row names the first task"
                );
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
                let note = kept_deploys(&outcome);
                let blob = outcome.world.blob(note.compartment, &note.body);
                assert!(
                    holds(&blob, b"dep-d41"),
                    "{form:?}: the kept blob holds the content"
                );
                for index in [2, 3] {
                    let stands = outcome.played[index]
                        .after
                        .iter()
                        .any(|row| row.record() == &Record::Note(note.clone()));
                    assert!(
                        stands,
                        "{form:?}: the kept deploys note stands at arrival {}",
                        index + 1
                    );
                    let arrival = &ARRIVALS[index];
                    let asked = arrival.needs.iter().find(|ask| ask.connection == DEPLOYS);
                    let (from, to) = asked
                        .and_then(|ask| ask.window)
                        .expect("a windowed deploys need");
                    let inside = POINTS.iter().any(|point| {
                        point.connection == DEPLOYS
                            && (from..to).contains(&point.at)
                            && point.held < arrival.at
                            && TOKENS
                                .iter()
                                .any(|(_, token)| holds(point.bytes, token.as_bytes()))
                    });
                    assert!(
                        inside,
                        "a held deploys token stands inside the window asked at arrival {}",
                        index + 1
                    );
                }
            }
        }

        #[test]
        #[should_panic(expected = "unwindowed bounds require two dashes")]
        fn unwindowed_statement_with_numeric_end_is_rejected() {
            parse_bounds("-", "123");
        }

        #[test]
        fn each_run_says_what_it_reused_changed_and_could_not_check() {
            let outcome = play(Reuse::Shared, None);
            for (index, played) in outcome.played.iter().enumerate() {
                assert_eq!(
                    played.asked.len(),
                    SHARED_STATEMENT[index].len(),
                    "arrival {}: one statement for each need of the expected statement",
                    index + 1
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
