use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use retrieval_wire::live::Lay;

#[path = "died/child.rs"]
mod child;
#[path = "died/play.rs"]
mod play;

use play::{Death, Play, play, stand};

const STAGES: [&str; 7] = [
    "ahead of the first request",
    "behind the first request, ahead of the put",
    "at the put",
    "behind the put, ahead of the result",
    "behind the result, ahead of the hand-on",
    "behind the hand-on",
    "lived",
];

const PLACES: [&str; 8] = [
    "start", "bind", "read 1", "put", "kept", "read 5", "result", "handed",
];

fn stage(play: &Play) -> usize {
    let has = |place: &str| play.marks.iter().any(|mark| mark == place);
    match () {
        () if play.code == Some(0) => 6,
        () if has("handed") => 5,
        () if has("result") => 4,
        () if has("kept") => 3,
        () if has("put") => 2,
        () if has("bind") => 1,
        () => 0,
    }
}

struct Whole {
    items: usize,
    contents: Vec<String>,
    span: Duration,
}

fn items(out: &[u8]) -> Vec<Vec<String>> {
    let text = String::from_utf8_lossy(out);
    let item = |line: &str| line.split('\t').map(str::to_owned).collect::<Vec<_>>();
    let lines = text.lines().filter(|line| line.starts_with("item\t"));
    lines.map(item).collect()
}

#[derive(Default)]
struct Tally {
    plays: u64,
    exposed: u64,
    read_private: u64,
    out: [u64; 3],
    inside: BTreeMap<String, u64>,
    at_expiry: BTreeMap<String, u64>,
    behind: BTreeMap<String, u64>,
    facts_kept: u64,
    call_whole: u64,
    call_exposed: u64,
    bound: BTreeMap<String, u64>,
    hits: u64,
    faults: BTreeMap<&'static str, u64>,
    traces: Vec<String>,
}

fn note(map: &mut BTreeMap<String, u64>, kind: &str) {
    *map.entry(kind.to_owned()).or_default() += 1;
}

fn kinds<K: std::fmt::Display>(map: &BTreeMap<K, u64>) -> String {
    let each: Vec<String> = map.iter().map(|(kind, n)| format!("{kind} {n}")).collect();
    match each.is_empty() {
        true => "none".to_owned(),
        false => each.join(", "),
    }
}

impl Tally {
    fn judge(&mut self, play: &Play, whole: &Whole, same: bool) {
        self.plays += 1;
        let cell = |at: usize| play.found.get(at).map_or("", String::as_str);
        let mut faults = Vec::new();
        if play.found.is_empty() {
            faults.push("the next holder failed");
        }
        let (exposed, read_private) = (cell(1) == "true", cell(2) == "true");
        self.exposed += u64::from(exposed);
        self.read_private += u64::from(read_private);
        let handed = items(&play.out);
        let ended = play.out.ends_with(b"end\n");
        let out = match (play.out.is_empty(), ended) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 2,
        };
        self.out[out] += 1;
        let has = |place: &str| play.marks.iter().any(|mark| mark == place);
        let provider = handed
            .iter()
            .any(|item| item.get(1).is_some_and(|at| at != "own"));
        if out == 2 {
            faults.push("a part of a result left the caller");
        }
        if provider && !exposed {
            faults.push("evidence left the caller and the row holds no exposed");
        }
        if has("kept") && !exposed {
            faults.push("the put returned and the row holds no exposed");
        }
        if exposed && !has("put") {
            faults.push("the row holds exposed and the trail holds no put");
        }
        note(&mut self.inside, cell(8));
        note(&mut self.at_expiry, cell(9));
        note(&mut self.behind, cell(10));
        if !same && (cell(8) != "LeaseHeld" || cell(9) != "LeaseHeld") {
            faults.push("the second worker took the task inside the term");
        }
        let granted = if same { cell(8) } else { cell(10) };
        if !granted.starts_with("granted token") {
            faults.push("no grant behind the term");
        }
        let kept = (cell(1), cell(2)) == (cell(11), cell(12));
        self.facts_kept += u64::from(kept);
        if !kept {
            faults.push("the take changed a fact");
        }
        let call_whole = cell(18) == "go" && cell(19) == whole.items.to_string();
        self.call_whole += u64::from(call_whole);
        self.call_exposed += u64::from(cell(21) == "true");
        if !call_whole || cell(21) != "true" {
            faults.push("the next holder's own call is unlike the whole call");
        }
        note(&mut self.bound, &format!("{} then {}", cell(28), cell(29)));
        self.hits += play.hits as u64;
        if play.hits > 0 {
            faults.push("a provider's content stands in a file of the store");
        }
        for fault in &faults {
            *self.faults.entry(fault).or_default() += 1;
        }
        let every = std::env::var_os("DIED_TRACE").is_some();
        if every || (!faults.is_empty() && self.traces.len() < 3) {
            self.traces.push(format!(
                "faults {faults:?}\tmarks {}\tsignal {:?}\tcode {:?}\tout {} bytes\tfound {}\tnext error {}\tfiles {}",
                play.marks.join(","),
                play.signal,
                play.code,
                play.out.len(),
                play.found.join("|"),
                play.next_error,
                play.files.join(",")
            ));
        }
    }
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound.max(1)
    }
}

struct Run {
    root: PathBuf,
    made: u64,
}

impl Run {
    fn dir(&mut self) -> PathBuf {
        self.made += 1;
        let name = format!("died-{}-{}", std::process::id(), self.made);
        self.root.join(name)
    }

    fn whole(&mut self, lay: Lay) -> Whole {
        let mut spans = Vec::new();
        let mut first = None;
        for _ in 0..5 {
            let lived = play(&self.dir(), lay, &Death::Lives, false, &[]);
            spans.push(lived.span.unwrap_or_default());
            first.get_or_insert(lived);
        }
        spans.sort_unstable();
        let handed = items(&first.map(|play| play.out).unwrap_or_default());
        let provider = handed.iter().filter(|item| item[1] != "own");
        Whole {
            items: handed.len(),
            contents: provider.filter_map(|item| item.get(4).cloned()).collect(),
            span: spans[spans.len() / 2],
        }
    }
}

fn print(lay: Lay, death: &str, who: &str, stage: &str, tally: &Tally) {
    println!(
        "died\t{}\t{}\t{}\t{death}\t{who}\t{stage}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        lay.kept,
        stand(lay),
        lay.pause_micros,
        tally.plays,
        tally.exposed,
        tally.read_private,
        tally.out[0],
        tally.out[1],
        tally.out[2],
        kinds(&tally.inside),
        kinds(&tally.at_expiry),
        kinds(&tally.behind),
        tally.facts_kept,
        tally.call_whole,
        tally.call_exposed,
        kinds(&tally.bound),
        tally.hits,
        kinds(&tally.faults),
    );
    for trace in &tally.traces {
        println!(
            "trace\t{}\t{}\t{death}\t{who}\t{trace}",
            lay.kept,
            stand(lay)
        );
    }
}

fn cell(run: &mut Run, lay: Lay, plays: u64, each: u64, rng: &mut Rng) {
    let whole = run.whole(lay);
    let span = u64::try_from(whole.span.as_nanos()).unwrap_or(u64::MAX);
    println!(
        "whole\t{}\t{}\t{}\t{}\t{}\t{}",
        lay.kept,
        stand(lay),
        lay.pause_micros,
        whole.items,
        whole.contents.len(),
        span / 1_000
    );
    for place in PLACES {
        for same in [false, true] {
            let mut tally = Tally::default();
            let death = Death::At(place.to_owned());
            let mut at = 0;
            for _ in 0..(if same { 1 } else { each }) {
                let made = play(&run.dir(), lay, &death, same, &whole.contents);
                at = stage(&made);
                tally.judge(&made, &whole, same);
            }
            let who = if same {
                "the caller's worker id"
            } else {
                "a second worker"
            };
            print(lay, &format!("killed at {place}"), who, STAGES[at], &tally);
        }
    }
    let mut tallies: Vec<Tally> = STAGES.iter().map(|_| Tally::default()).collect();
    for _ in 0..plays {
        let offset = Duration::from_nanos(rng.below(span + span / 6));
        let made = play(
            &run.dir(),
            lay,
            &Death::Drawn(offset),
            false,
            &whole.contents,
        );
        tallies[stage(&made)].judge(&made, &whole, false);
    }
    for (at, tally) in tallies
        .iter()
        .enumerate()
        .filter(|(_, tally)| tally.plays > 0)
    {
        print(
            lay,
            "killed at a drawn moment",
            "a second worker",
            STAGES[at],
            tally,
        );
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    let dir = PathBuf::from(args.next().unwrap_or_default());
    if mode == "caller" || mode == "next" {
        let kept = args.next().and_then(|text| text.parse().ok()).unwrap_or(1);
        let home = args.next().as_deref() == Some("at home");
        let pause = args.next().and_then(|text| text.parse().ok()).unwrap_or(0);
        let last = args.next().unwrap_or_default();
        let lay = child::lay(kept, home, pause);
        return match mode.as_str() {
            "caller" => child::caller(dir, lay, Some(last).filter(|halt| halt != "-")),
            _ if last == "wall" => child::next_by_the_wall(dir, lay),
            _ => child::next(dir, lay, last == "same"),
        };
    }
    if mode == "wall" && Path::new(&dir).is_dir() {
        let plays = args.next().and_then(|text| text.parse().ok()).unwrap_or(4);
        return wall(&dir, plays);
    }
    if mode != "plays" || !Path::new(&dir).is_dir() {
        eprintln!(
            "died plays <directory> <plays a cell> <seed> <provider micros> <plays a place> [kept] | died wall <directory> <plays>"
        );
        return;
    }
    let mut number = |or: u64| args.next().and_then(|text| text.parse().ok()).unwrap_or(or);
    let (plays, seed, pause, each) = (number(20), number(1), number(0), number(2));
    let only = number(0);
    println!(
        "died\tkept claims\tthe claims stand\tthe provider answers after, microseconds\tthe caller's death\tthe next holder\tthe death's stage by the trail\tplays\tthe row holds exposed\tthe row holds read_private\tno byte left the caller\ta whole result left the caller\ta part of a result left the caller\tclaim at the stored clock\tclaim at the lease's expiry\tclaim one millisecond behind it\tplays in which the take kept both facts\tthe next holder's own call is whole\tthe row holds exposed behind that call\tfurther grants, then the refusal\tfiles of the store that hold a provider's content\tfaults, by kind"
    );
    let mut run = Run { root: dir, made: 0 };
    let mut rng = Rng(seed | 1);
    for kept in [1, 8].into_iter().filter(|kept| only == 0 || only == *kept) {
        for home in [false, true] {
            let lay = child::lay(usize::try_from(kept).unwrap_or(1), home, pause);
            cell(&mut run, lay, plays, each, &mut rng);
        }
    }
}

fn wall(root: &Path, plays: u64) {
    println!(
        "wall\tplay\tthe caller's trail ends at\tthe row as found: exposed\tread_private\tstate\tholder\ttoken\tthe lease's expiry\tgrants since a step\tclaims answered LeaseHeld\tthe lease's expiry\tthe claim that ended the wait\tthe store's clock at that claim\treal milliseconds since the store was built\tthe row behind it: exposed\tread_private\tstate\tholder\ttoken\tthe lease's expiry\tgrants since a step"
    );
    let lay = child::lay(1, false, 0);
    let death = Death::At("kept".to_owned());
    std::thread::scope(|scope| {
        let each = |n: u64| {
            let dir = root.join(format!("died-wall-{}-{n}", std::process::id()));
            let death = &death;
            scope.spawn(move || (n, play::play_as(&dir, lay, death, "wall", &[])))
        };
        let threads: Vec<_> = (0..plays).map(each).collect();
        for thread in threads {
            let Ok((n, made)) = thread.join() else {
                continue;
            };
            let last = made.marks.last().cloned().unwrap_or_default();
            let found = made.found.get(1..).unwrap_or_default().join("\t");
            println!("wall\t{n}\t{last}\t{found}\t{}", made.next_error);
        }
    });
}
