use retrieval_wire::flaw::{FLAWS, Flaw};
use retrieval_wire::seeded::{Tally, sweep};

fn shown(upsets: bool) -> Vec<Flaw> {
    let breaks = |(flaw, _, _): &&(Flaw, &str, bool)| sweep(1, 500, *flaw, upsets).broken > 0;
    FLAWS.iter().filter(breaks).map(|entry| entry.0).collect()
}

#[test]
fn the_consumer_breaks_no_rule_in_seeded_steps() {
    for seed in 1..=2 {
        let plain = sweep(seed, 2_000, Flaw::None, false);
        assert_eq!((plain.broken, plain.steps, plain.goes), (0, 8_000, 8_000));
        let upset = sweep(seed, 2_000, Flaw::None, true);
        assert_eq!((upset.broken, upset.steps), (0, 8_000));
        assert!(upset.goes > 3_000 && upset.stops > 3_000 && upset.cancels > 400);
    }
}

#[test]
fn a_sweep_gives_the_same_tally_for_the_same_seed() {
    let tally = |seed: u64| -> Tally { sweep(seed, 300, Flaw::None, true) };
    assert_eq!(tally(7), tally(7));
    assert_ne!(tally(7), tally(8));
}

#[test]
fn with_no_upset_the_sweep_shows_five_flaws() {
    let plain = [
        Flaw::OffersEveryOwnRecord,
        Flaw::ReusesIds,
        Flaw::CachesReads,
        Flaw::KeepsAcrossBind,
        Flaw::KeyAlone,
    ];
    assert_eq!(shown(false), plain);
}

#[test]
fn with_upsets_the_sweep_shows_every_flaw_but_three() {
    let hidden = [Flaw::AnyBinding, Flaw::KeepsOldRevision, Flaw::KeyAlone];
    let shown = shown(true);
    let missed = |(flaw, _, _): &&(Flaw, &str, bool)| !shown.contains(flaw);
    let missed: Vec<Flaw> = FLAWS.iter().filter(missed).map(|entry| entry.0).collect();
    assert_eq!(missed, hidden);
}
