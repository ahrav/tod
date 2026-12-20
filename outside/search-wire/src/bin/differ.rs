use std::sync::Arc;

use search_wire::WireSearch;
use search_wire::compare::{Tally, faulty, plain};
use search_wire::flaw::FLAWS;
use search_wire::provider::Provider;
use tod_core::ports::search::Search;

fn sound(provider: Arc<Provider>) -> Box<dyn Search> {
    Box::new(WireSearch::new(provider))
}

fn row(name: &str, form: &str, seed: u64, tally: &Tally) {
    let first = tally.first.map_or("-".to_owned(), |at| at.to_string());
    println!(
        "{name}\t{form}\tseed {seed}\tsequences {}\tcalls {}\tdiffering {}\tfirst {first}\terrors {}\twrong_ok {}\twrong_kind {}\tquiet_err {}\todd_kind {}",
        tally.sequences,
        tally.calls,
        tally.differing,
        tally.errors,
        tally.wrong_ok,
        tally.wrong_kind,
        tally.quiet_err,
        tally.odd_kind
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut count = || args.next().and_then(|text| text.parse::<u64>().ok());
    let (sequences, short) = (count().unwrap_or(10_000), count().unwrap_or(500));
    for seed in 1..=5 {
        row("sound", "plain", seed, &plain(seed, sequences, &sound));
        row("sound", "faulty", seed, &faulty(seed, sequences, &sound));
    }
    for (flaw, _) in FLAWS {
        let make = move |provider| Box::new(WireSearch::flawed(provider, flaw)) as Box<dyn Search>;
        let name = format!("{flaw:?}");
        row(&name, "plain", 1, &plain(1, short, &make));
        row(&name, "faulty", 1, &faulty(1, short, &make));
    }
}
