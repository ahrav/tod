use retrieval_wire::flaw::{FLAWS, Flaw};
use retrieval_wire::seeded::{Tally, sweep};

fn row(name: &str, form: &str, seed: u64, tally: &Tally) {
    let first = tally.first.map_or("-".to_owned(), |at| at.to_string());
    println!(
        "{name}\t{form}\tseed {seed}\tsequences {}\tsteps {}\tgo {}\tstop {}\tcancelled {}\tbroken {}\tfirst {first}\t{:?}",
        tally.sequences,
        tally.steps,
        tally.goes,
        tally.stops,
        tally.cancels,
        tally.broken,
        tally.rules
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut count = || args.next().and_then(|text| text.parse::<u64>().ok());
    let (sequences, short) = (count().unwrap_or(100_000), count().unwrap_or(2_000));
    for seed in 1..=5 {
        row(
            "sound",
            "plain",
            seed,
            &sweep(seed, sequences, Flaw::None, false),
        );
        row(
            "sound",
            "upsets",
            seed,
            &sweep(seed, sequences, Flaw::None, true),
        );
    }
    let mut shown = [0, 0];
    for (flaw, _, _) in FLAWS {
        let name = format!("{flaw:?}");
        for (index, (form, upsets)) in [("plain", false), ("upsets", true)].iter().enumerate() {
            let tally = sweep(1, short, flaw, *upsets);
            shown[index] += usize::from(tally.broken > 0);
            row(&name, form, 1, &tally);
        }
    }
    println!(
        "shown\tof {}\tplain {}\tupsets {}",
        FLAWS.len(),
        shown[0],
        shown[1]
    );
}
