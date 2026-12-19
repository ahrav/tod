use retrieval_wire::ends::{
    AGAIN, AS_DENIED, ENDINGS, FORMS, RESUMES, RESUMES_AGAIN, STATED, an_end_reads_as_a_denial,
};
use retrieval_wire::files::Crash;
use retrieval_wire::lives::{crash_rows, race};
use retrieval_wire::onfile::{Laid, Row, row, rows, two_alive};
use retrieval_wire::restart::{learned, play, rows_for, twice};
use retrieval_wire::scenes::RULED;
use retrieval_wire::sides::Sides;
use retrieval_wire::start::{Op, WAYS, Way};
use retrieval_wire::wrong::{
    BOTH, MINTED, MINTED_BOUND, OWN_LOCAL, RESUMES_LOCAL, RESUMES_REVISIONS,
};

fn before(op: Option<Op>) -> &'static str {
    op.map_or("the start ends whole", Op::name)
}

fn number(number: Option<u64>) -> String {
    number.map_or("-".to_owned(), |number| number.to_string())
}

fn crashes() {
    println!(
        "crash\tway\tcrash\tthe second life stops before\tsecond\tthird\tthe third life starts under"
    );
    for row in crash_rows() {
        let (way, kind) = (row.way.name(), row.kind.name());
        let (second, third) = (number(row.second), number(row.third));
        let (stop, outcome) = (before(row.before), row.outcome());
        println!("crash\t{way}\t{kind}\t{stop}\t{second}\t{third}\t{outcome}");
    }
    for way in WAYS {
        for kind in [Crash::Death, Crash::Power] {
            let of = |row: &&retrieval_wire::lives::CrashRow| row.way == way && row.kind == kind;
            let rows = crash_rows();
            let rows: Vec<_> = rows.iter().filter(of).collect();
            let count = |name: &str| rows.iter().filter(|row| row.outcome() == name).count();
            println!(
                "crashes\t{}\t{}\trows {}\ta new number {}\tthe first life's {}\tthe second life's {}\tno start {}",
                way.name(),
                kind.name(),
                rows.len(),
                count("a new number"),
                count("the first life's number"),
                count("the second life's number"),
                count("no start")
            );
        }
    }
}

fn races() {
    println!("race\tway\torders of two starts\tboth under one number\tone or both not started");
    for way in WAYS {
        let race = race(way);
        let (orders, same, unstarted) = (race.orders, race.same, race.unstarted);
        println!("race\t{}\t{orders}\t{same}\t{unstarted}", way.name());
    }
}

fn print(tag: &str, consumer: &str, row: &Row) {
    let Laid { way, kind, at, .. } = row.laid;
    let (first, second) = (row.first, number(row.second));
    let (verdict, items, learned) = (row.verdict, row.items, &row.learned);
    println!(
        "{tag}\t{}\t{}\t{}\t{}\t{consumer}\t{first}\t{second}\t{verdict}\t{items}\t{learned}",
        way.name(),
        kind.name(),
        before(row.before),
        at.name()
    );
}

fn files() {
    println!(
        "file\tway\tcrash\ta life between stops before\tat the restart\tconsumer\tfirst\tsecond\tverdict\titems\tthe second principal learns"
    );
    let rows = rows(RULED);
    for row in &rows {
        print("file", RULED.name, row);
    }
    sums(RULED.name, &rows);
    sums(BOTH.name, &retrieval_wire::onfile::rows(BOTH));
    for player in [OWN_LOCAL, RESUMES_REVISIONS, RESUMES_LOCAL] {
        let rows = rows_for(&[player]);
        let learns = |row: &&retrieval_wire::restart::Row| row.learned != "nothing";
        let content = |row: &&retrieval_wire::restart::Row| row.learned.starts_with("the content");
        println!(
            "local\t{}\trows {}\tlearn {}\tlearn content {}",
            player.name,
            rows.len(),
            rows.iter().filter(learns).count(),
            rows.iter().filter(content).count()
        );
    }
}

fn minted() {
    println!(
        "minted\tconsumer\tat the restart\titems\tthe second principal learns\trequest ids the provider received twice"
    );
    for player in MINTED.into_iter().chain(MINTED_BOUND) {
        for at in FORMS {
            let with = play(Sides::FIRST, player, true, at);
            let without = play(Sides::FIRST, player, false, at);
            let items = match &with.verdict {
                retrieval_wire::step::Verdict::Go(evidence) => evidence.items.len(),
                _ => 0,
            };
            let (name, learned) = (player.name, learned(&with, &without));
            let twice = twice(Sides::FIRST, player, at);
            println!("minted\t{name}\t{}\t{items}\t{learned}\t{twice}", at.name());
        }
        let rows = rows_for(&[player]);
        let learns = rows.iter().filter(|row| row.learned != "nothing").count();
        let alive = two_alive(Sides::FIRST, player, false);
        println!(
            "minted rows\t{}\trows {}\tlearn {learns}\ttwo alive at once: items {}, words {:?}",
            player.name,
            rows.len(),
            alive.items,
            alive.tags
        );
    }
}

fn sums(consumer: &str, rows: &[Row]) {
    for way in WAYS {
        for kind in [Crash::Death, Crash::Power] {
            let of = |row: &&Row| row.laid.way == way && row.laid.kind == kind;
            let rows: Vec<&Row> = rows.iter().filter(of).collect();
            let count = |holds: fn(&Row) -> bool| rows.iter().filter(|row| holds(row)).count();
            println!(
                "files\t{consumer}\t{}\t{}\trows {}\thold {}\ta number twice {}\tno start {}\tlearns {}",
                way.name(),
                kind.name(),
                rows.len(),
                count(Row::holds),
                count(Row::repeats),
                count(|row| row.second.is_none()),
                count(|row| row.learned != "nothing")
            );
        }
    }
}

fn main() {
    crashes();
    races();
    files();
    minted();
    ends();
}

fn ends() {
    println!("end\tprovider\tconsumer\tscene\tverdict\titems\twanted\twords\tbinds\tfinds\treads");
    for (provider, sides) in [
        ("states the end", STATED),
        ("answers as a denial", AS_DENIED),
    ] {
        for player in [RULED, AGAIN] {
            for ending in &ENDINGS {
                let ended = retrieval_wire::ends::play(sides, player, ending);
                let handed = &ended.handed;
                let (verdict, items, wanted) = (handed.verdict, handed.items, handed.wanted);
                let (binds, finds, reads) = (ended.binds, handed.finds, handed.reads);
                let (consumer, scene, words) = (player.name, ending.name, &handed.tags);
                println!(
                    "end\t{provider}\t{consumer}\t{scene}\t{verdict}\t{items}\t{wanted}\t{words:?}\t{binds}\t{finds}\t{reads}"
                );
            }
        }
        let same = an_end_reads_as_a_denial(sides);
        println!(
            "twin\t{provider}\tan end and a denial of every source give equal replies\t{same}"
        );
        for player in [RESUMES, RESUMES_AGAIN, RULED, AGAIN] {
            for ends in [false, true] {
                for at in FORMS {
                    let laid = Laid {
                        sides,
                        way: Way::Synced,
                        kind: Crash::Death,
                        middle: None,
                        at,
                        ends,
                    };
                    let tag = if ends { "ends" } else { "stays" };
                    print(
                        &format!("resumed\t{provider}\t{tag}"),
                        player.name,
                        &row(laid, player),
                    );
                }
            }
        }
    }
    for same in [false, true] {
        let handed = two_alive(Sides::FIRST, RULED, same);
        let (verdict, items, words) = (handed.verdict, handed.items, &handed.tags);
        println!("alive\tone number {same}\t{verdict}\t{items}\t{words:?}");
    }
}
