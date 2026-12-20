use std::sync::Arc;

use search_wire::WireSearch;
use search_wire::compare::{faulty, plain};
use search_wire::flaw::{FLAWS, Flaw};
use search_wire::provider::Provider;
use tod_core::ports::search::Search;

fn sound(provider: Arc<Provider>) -> Box<dyn Search> {
    Box::new(WireSearch::new(provider))
}

#[test]
fn the_adapter_answers_as_the_in_memory_adapter() {
    for seed in 1..=5 {
        let tally = plain(seed, 300, &sound);
        assert_eq!((tally.calls, tally.differing), (7_200, 0), "seed {seed}");
        let tally = faulty(seed, 300, &sound);
        let wrong = (
            tally.wrong_ok,
            tally.wrong_kind,
            tally.quiet_err,
            tally.odd_kind,
        );
        assert_eq!(wrong, (0, 0, 0, 0), "seed {seed}");
        assert!(
            tally.errors > 1_000,
            "the upsets reach the adapter: {}",
            tally.errors
        );
    }
}

#[test]
fn the_comparison_over_each_variant() {
    let mut hidden = (Vec::new(), Vec::new());
    for (flaw, _) in FLAWS {
        let make = move |provider| Box::new(WireSearch::flawed(provider, flaw)) as Box<dyn Search>;
        if plain(1, 500, &make).differing == 0 {
            hidden.0.push(flaw);
        }
        if faulty(1, 500, &make).differing == 0 {
            hidden.1.push(flaw);
        }
    }
    println!(
        "the plain comparison shows no difference under: {:?}",
        hidden.0
    );
    println!(
        "the comparison with upsets shows no wrong answer under: {:?}",
        hidden.1
    );
    assert_eq!(hidden.0.len(), 20);
    let unseen = [
        Flaw::LimitInU32,
        Flaw::FirstPageAlone,
        Flaw::CachesAnswers,
        Flaw::TextCutAt64,
    ];
    assert_eq!(hidden.1, unseen);
}
