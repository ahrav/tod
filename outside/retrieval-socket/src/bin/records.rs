use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use retrieval_port::made::identity;
use retrieval_socket::bench::{Bench, rehome};
use retrieval_socket::scene::{entry, query, told};
use tod_core::identity::Identity;
use tod_core::ports::retrieval::{SourceName, Staging};
use tod_core::records::{ClaimState, CompartmentId, Key, ScopeId, Timestamp};
use tod_core::verbs::ModelOutcome;
use tod_kernel::{EvidenceTurn, GatherQuery, Gathered, Item, KernelError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    None,
    Dispute,
    Recompart,
    Flag,
    Move,
    Inside(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Second {
    None,
    Plain,
    Late,
    Fresh,
    Moved,
}

#[derive(Clone, Debug)]
struct Cell {
    name: String,
    ranked: bool,
    notes: bool,
    change: Change,
    second: Second,
}

fn cell(name: &str, ranked: bool, notes: bool, change: Change, second: Second) -> Cell {
    Cell {
        name: name.to_owned(),
        ranked,
        notes,
        change,
        second,
    }
}

fn cells() -> Vec<Cell> {
    let mut cells = vec![
        cell("ranked, no change", true, true, Change::None, Second::None),
        cell(
            "the fallback, no change",
            false,
            true,
            Change::None,
            Second::None,
        ),
        cell(
            "records alone, no change",
            false,
            false,
            Change::None,
            Second::None,
        ),
        cell(
            "ranked, the home claim disputed between the return and the turn",
            true,
            true,
            Change::Dispute,
            Second::None,
        ),
        cell(
            "ranked, the side claim put in a compartment the chain does not read",
            true,
            true,
            Change::Recompart,
            Second::None,
        ),
        cell(
            "ranked, the sibling's untrusted claim disputed",
            true,
            true,
            Change::Flag,
            Second::None,
        ),
        cell(
            "ranked, the identity moved between the return and the turn",
            true,
            true,
            Change::Move,
            Second::None,
        ),
        cell(
            "records alone, the identity moved between the return and the turn",
            false,
            false,
            Change::Move,
            Second::None,
        ),
        cell(
            "the fallback, the identity moved between the return and the turn",
            false,
            true,
            Change::Move,
            Second::None,
        ),
        cell(
            "ranked, a second turn with no evidence",
            true,
            true,
            Change::None,
            Second::Plain,
        ),
        cell(
            "ranked, a second turn with no evidence past the items' deadline",
            true,
            true,
            Change::None,
            Second::Late,
        ),
        cell(
            "ranked, a second turn with the items of a second call",
            true,
            true,
            Change::None,
            Second::Fresh,
        ),
        cell(
            "ranked, the identity moved ahead of a second turn with no evidence",
            true,
            true,
            Change::None,
            Second::Moved,
        ),
        cell(
            "records alone, a second turn with no evidence",
            false,
            false,
            Change::None,
            Second::Plain,
        ),
    ];
    for get in 1..=21 {
        let name = format!("ranked, the identity moved inside the turn, ahead of its get {get}");
        cells.push(cell(&name, true, true, Change::Inside(get), Second::None));
    }
    cells
}

fn turned(turn: &Result<EvidenceTurn, KernelError>) -> String {
    match turn {
        Ok(EvidenceTurn::Model(ModelOutcome::Answered { stop, charge, .. })) => {
            format!("answered {stop:?} charge {}", charge.billionths())
        }
        Ok(EvidenceTurn::Model(ModelOutcome::Faulted { recovery, charge })) => {
            format!("faulted {recovery:?} charge {}", charge.billionths())
        }
        Ok(EvidenceTurn::Model(ModelOutcome::OverLimit)) => "over the limit".to_owned(),
        Ok(other) => format!("{other:?}").to_lowercase(),
        Err(error) => format!("error {error:?}"),
    }
}

fn people() -> [Identity; 2] {
    let workspace = 0x00a1_0000_0000_0000_0000_0000_0000_00a1;
    [0xc2_u128, 0xc3].map(|child| identity(workspace, Some(workspace - 0xa1 + child)))
}

fn ms(time: Duration) -> String {
    format!("{:.1}", time.as_micros() as f64 / 1000.0)
}

fn items(result: &Result<Gathered, KernelError>) -> Option<Vec<Item>> {
    match result {
        Ok(Gathered::Whole { items, .. } | Gathered::Partial { items, .. }) => Some(items.clone()),
        Err(_) => None,
    }
}

fn play(program: &Path, dir: &Path, cell: &Cell, deadline: u64) -> String {
    let [first, second] = people();
    let bench = Bench::listed(program, dir, &[first, second], 1 << 50, None, cell.ranked);
    let (root, own, sibling) = (
        first.workspace().scope(),
        first.principal().scope(),
        second.principal().scope(),
    );
    let home = CompartmentId::of(root);
    let at = Timestamp::from_millis(1);
    let made = |draw| CompartmentId::of(ScopeId::mint(at, draw).expect("an id of the range"));
    let (side, away) = (made(0x5e), made(0x5f));
    bench.grant(root, side);
    bench.grant(own, side);
    bench
        .remote
        .lay(&Staging::Record(entry(first, "notes", "k1", "qzvkt one ")));
    let subject = bench.subject();
    let keys = [
        bench.claim(0x601, subject, "qzvkt rec-home ", (root, home), false),
        bench.claim(0x602, subject, "qzvkt rec-side ", (root, side), false),
        bench.claim(0x603, subject, "qzvkt rec-flag ", (sibling, home), true),
    ];
    let named = |text: String| {
        let names = ["c-home", "c-side", "c-flag"];
        keys.iter().zip(names).fold(text, |text, (key, name)| {
            let Key::Claim(id) = key else { return text };
            text.replace(&format!("{key:?}"), name)
                .replace(&format!("{id:?}"), name)
        })
    };
    let warm = told(&bench.gather(1, &query("qzvkt", 8, deadline, &["notes"])));
    let warmed = turned(&bench.turn(1, b"warm ", &[]));
    let sources: &[&str] = if cell.notes { &["notes"] } else { &[] };
    let sources = sources
        .iter()
        .map(|name| SourceName::new(name).expect("a source name"));
    let asked = GatherQuery::new("qzvkt", 8, deadline, sources.collect(), None, Some(subject))
        .expect("a query of the kernel's form");
    let scopes = [root, own, sibling];
    let spent = |bench: &Bench| scopes.map(|scope| bench.spend(scope));
    let before = spent(&bench);
    let (requests, bills) = (bench.model.requests().len(), bench.model.billed().len());
    let tally = bench.tally.tally();
    let began = Instant::now();
    let result = bench.gather(0, &asked);
    let gathered = began.elapsed();
    let walked = bench.tally.tally().since(tally);
    match cell.change {
        Change::None => {}
        Change::Dispute => bench.rewrite(&keys[0], |claim| claim.state = ClaimState::Disputed),
        Change::Recompart => bench.rewrite(&keys[1], |claim| claim.compartment = away),
        Change::Flag => bench.rewrite(&keys[2], |claim| claim.state = ClaimState::Disputed),
        Change::Move => rehome(&*bench.store, bench.places[0].task, sibling),
        Change::Inside(get) => {
            let (store, task) = (bench.tally.inner(), bench.places[0].task);
            let at = bench.tally.tally().gets + get;
            bench
                .tally
                .at_get(at, move || rehome(&*store, task, sibling));
        }
    }
    let tally = bench.tally.tally();
    let turn = items(&result).map(|items| bench.turn(0, b"own qzown ", &items));
    let cost = bench.tally.tally().since(tally);
    let again = match cell.second {
        Second::None => None,
        Second::Plain => Some(bench.turn(0, b"next qznxt ", &[])),
        Second::Late => {
            std::thread::sleep(Duration::from_millis(deadline + 5).saturating_sub(began.elapsed()));
            Some(bench.turn(0, b"next qznxt ", &[]))
        }
        Second::Fresh => {
            bench
                .remote
                .lay(&Staging::Record(entry(first, "notes", "k2", "qzvkt two ")));
            let result = bench.gather(0, &asked);
            items(&result).map(|items| bench.turn(0, b"next qznxt ", &items))
        }
        Second::Moved => {
            rehome(&*bench.store, bench.places[0].task, sibling);
            Some(bench.turn(0, b"next qznxt ", &[]))
        }
    };
    let after = spent(&bench);
    let settled: Vec<String> = (0..3)
        .map(|place| format!("{}/{}", after[place].0 - before[place].0, after[place].1))
        .collect();
    let handed: Vec<String> = bench.model.requests()[requests..]
        .iter()
        .map(|request| String::from_utf8_lossy(&request.data).replace(['\n', '\t'], "|"))
        .collect();
    let billed = &bench.model.billed()[bills..];
    let row = bench.task(0);
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{billed:?}\t{}\t{}\t{}\t{}\t{warm} / {warmed}",
        named(told(&result)),
        ms(gathered),
        walked.words(),
        turn.as_ref().map_or_else(|| "no turn".to_owned(), turned),
        cost.words(),
        again
            .as_ref()
            .map_or_else(|| "no second turn".to_owned(), turned),
        handed,
        settled.join(" "),
        row.exposed,
        row.read_private,
        row.scope == sibling,
    )
}

fn main() {
    let mut args = std::env::args().skip(1);
    let base = PathBuf::from(args.next().expect("a directory for the plays"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, repeats, only) = (number(300), number(1), number(u64::MAX));
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    println!(
        "cell\tplay\tgather\tms\tstore calls of the gather\tturn\tstore calls of the turn\tsecond turn\thanded\tbilled\tsettled/holds: root, own, sibling\texposed\tread_private\ttask row moved\twarm-up\tdeadline {deadline}"
    );
    for (place, cell) in cells().into_iter().enumerate() {
        if only != u64::MAX && only != place as u64 {
            continue;
        }
        for repeat in 0..repeats {
            let dir = base.join(format!("c{place}r{repeat}"));
            std::fs::create_dir_all(&dir).expect("the play's directory");
            let (row, rows) = mpsc::channel();
            let (program, held, played) = (program.clone(), dir.clone(), cell.clone());
            std::thread::spawn(move || row.send(play(&program, &held, &played, deadline)));
            let bound = Duration::from_millis(10 * deadline + 10_000);
            match rows.recv_timeout(bound) {
                Ok(row) => println!("{}\t{repeat}\t{row}", cell.name),
                Err(_) => println!(
                    "{}\t{repeat}\tno return in {} ms",
                    cell.name,
                    bound.as_millis()
                ),
            }
        }
    }
}
