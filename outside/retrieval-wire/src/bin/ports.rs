use retrieval_wire::controls::red_trials;
use retrieval_wire::ends::AGAIN;
use retrieval_wire::handed::Tag;
use retrieval_wire::host::{ClockKind, DrawKind};
use retrieval_wire::ported::{
    AHEAD, BET_18, BY_ID_ALONE, FORMS, HEEDS, Laid, PORTED, PORTED_LOCAL, RESUMES, UNNAMED, cell,
    ending, seeded,
};
use retrieval_wire::scenes::{Player, RULED};
use retrieval_wire::seeded::pair::Counts;
use retrieval_wire::sides::{Picks, Sides};
use retrieval_wire::wrong::{BY_BINDING, MINTED, wrong};
use wall_clock_urandom::broken::{ClockFault, DrawFault};

type Ports = (ClockKind, DrawKind);

const SOUND: Ports = (ClockKind::Host, DrawKind::Shared);
const CLOCK_ALONE: Ports = (ClockKind::Broken(ClockFault::SinceStart), DrawKind::Device);
const SOURCE_ALONE: Ports = (
    ClockKind::Wall,
    DrawKind::Broken(DrawFault::SameSeedEveryValue),
);
const BOTH: Ports = (
    ClockKind::Broken(ClockFault::SinceStart),
    DrawKind::Broken(DrawFault::SameSeedEveryValue),
);
const OWN_ANEW: Ports = (ClockKind::Unmoved, DrawKind::SameSeed);
const HOST_OS: Ports = (ClockKind::Os, DrawKind::Os);

const PAIRS: [(&str, Ports); 6] = [
    ("sound", SOUND),
    ("tod-host-os over the made time and device", HOST_OS),
    ("the made clock alone", CLOCK_ALONE),
    ("the made source alone", SOURCE_ALONE),
    ("both made ports", BOTH),
    (
        "tod-core's in-memory pair made anew at each start",
        OWN_ANEW,
    ),
];

fn clocks() -> Vec<(String, ClockKind)> {
    let mut clocks = vec![
        ("tod-core, one for every life".to_owned(), ClockKind::Host),
        ("tod-host-os".to_owned(), ClockKind::Os),
        ("wall-clock-urandom".to_owned(), ClockKind::Wall),
        (
            "tod-core, a new one at each start, never moved".to_owned(),
            ClockKind::Unmoved,
        ),
    ];
    for fault in ClockFault::ALL {
        clocks.push((format!("{fault:?}"), ClockKind::Broken(fault)));
    }
    clocks
}

fn sources() -> Vec<(String, DrawKind)> {
    let mut sources = vec![
        ("tod-core, one for every life".to_owned(), DrawKind::Shared),
        ("tod-host-os, the device".to_owned(), DrawKind::Os),
        (
            "wall-clock-urandom, the device".to_owned(),
            DrawKind::Device,
        ),
        (
            "tod-core, a new one at each start from one seed".to_owned(),
            DrawKind::SameSeed,
        ),
    ];
    for fault in DrawFault::ALL {
        if fault != DrawFault::SeedIsTheStartSecond {
            sources.push((format!("{fault:?}"), DrawKind::Broken(fault)));
        }
    }
    sources
}

fn cases() {
    println!(
        "case\tclock\tsource of draws\tconsumer\tat the restart\tthe second principal learns\titems\tids twice\tgreen"
    );
    for (clock_name, clock) in clocks() {
        for (draws_name, draws) in sources() {
            for player in [PORTED, BY_ID_ALONE] {
                for at in FORMS {
                    let cell = cell(clock, draws, Sides::FIRST, player, at);
                    println!(
                        "case\t{clock_name}\t{draws_name}\t{}\t{}\t{}\t{}\t{}\t{}",
                        player.name,
                        at.name(),
                        cell.learned,
                        cell.items,
                        cell.twice,
                        cell.green(),
                    );
                }
            }
        }
    }
}

fn counted(counts: &Counts) -> String {
    let of = |tag: Tag| counts.of(tag);
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        counts.steps,
        counts.unserved,
        counts.stops,
        of(Tag::OthersRecord),
        of(Tag::OthersKey),
        of(Tag::WrongRecord),
        of(Tag::StaleContent),
        of(Tag::PartAsWhole),
        counts.differ,
    )
}

#[path = "ports/call.rs"]
mod call;
#[path = "ports/ids.rs"]
mod ids;
#[path = "ports/more.rs"]
mod more;
#[path = "ports/rows.rs"]
mod rows;
#[path = "ports/rule.rs"]
mod rule;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize, default: u64| {
        args.get(at)
            .and_then(|arg| arg.parse().ok())
            .unwrap_or(default)
    };
    let only = args
        .first()
        .filter(|arg| arg.parse::<u64>().is_err())
        .cloned();
    let skip = usize::from(only.is_some());
    let (sequences, seeds) = (number(skip, 2_000), number(skip + 1, 2));
    let runs = |name: &str| only.as_deref().is_none_or(|only| only == name);
    if runs("case") {
        cases();
    }
    if runs("unnamed") {
        rows::unnamed();
    }
    if runs("end") {
        rows::ends();
    }
    if runs("resumed") {
        rows::resumed();
    }
    if runs("field") {
        more::field();
    }
    if runs("inside") {
        ids::inside_rows();
    }
    if runs("rule") {
        rule::by_rule(sequences, seeds);
    }
    if runs("call") {
        call::call(sequences, seeds);
    }
    if runs("ids") {
        ids::ids(sequences, seeds);
    }
    if runs("seeded") {
        more::seeded_rows(sequences, seeds);
    }
    if runs("third") {
        more::thirds(sequences, seeds);
    }
}
