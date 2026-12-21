use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use retrieval_wire::apart::served::Served;
use retrieval_wire::handed::Tag;
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::extra::Extra;
use retrieval_wire::seeded::apart::tie::{Order, rounds};
use retrieval_wire::seeded::apart::{Form, Made, Out, Played, walk, world_of};
use retrieval_wire::sides::Sides;
use retrieval_wire::step::Verdict;
use retrieval_wire::wire::OWN;

fn ports() -> Ports {
    Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system().expect("the random device opens")),
    }
}

struct Sums {
    outs: Vec<Out>,
    requests: usize,
    tags: BTreeSet<Tag>,
    extra: Extra,
}

fn sums(form: Form) -> Sums {
    let mut sums = Sums {
        outs: Vec::new(),
        requests: 0,
        tags: BTreeSet::new(),
        extra: Extra::default(),
    };
    for sequence in 0..300 {
        let played = Played {
            seed: 7,
            sequence,
            third: true,
            ids_on_bind: true,
            form,
        };
        let (world, config) = world_of(Sides::FIRST, None, true);
        let mut stage = Made::new(world);
        let outs = walk(&mut stage, &config, &ports(), &played, |_, _| {});
        sums.requests += stage.world.provider.log.len();
        for out in &outs {
            sums.tags.extend(out.tags.iter().copied());
            let (sum, extra) = (&mut sums.extra, &out.extra);
            sum.by_change += extra.by_change;
            sum.by_fallback += extra.by_fallback;
            sum.otherwise += extra.otherwise;
            sum.gate_denies += extra.gate_denies;
            sum.gate_differs += extra.gate_differs;
            sum.restricted += extra.restricted;
            sum.behind_check += extra.behind_check;
            sum.behind_move += extra.behind_move;
            for (at, met) in extra.met.iter().enumerate() {
                sum.met[at] += met;
            }
        }
        sums.outs.extend(outs);
    }
    sums
}

#[test]
fn the_seeded_walk_hands_on_nothing_that_the_gate_the_classes_or_a_failed_check_forbid() {
    let sums = sums(Form::Records);
    assert_eq!(sums.tags, [Tag::WrongRecord, Tag::Nothing].into());
    let extra = sums.extra;
    assert!(extra.by_change > 0 && extra.by_fallback > 0);
    let forbidden = [
        extra.otherwise,
        extra.gate_denies,
        extra.gate_differs,
        extra.restricted,
        extra.behind_check,
        extra.behind_move,
    ];
    assert_eq!(forbidden, [0; 6]);
    assert!(
        extra.met[..15].iter().all(|met| *met > 0),
        "{:?}",
        extra.met
    );
}

#[test]
fn each_other_reading_shows_in_the_walk_where_the_built_form_shows_none() {
    let built = sums(Form::Records);
    let skips = sums(Form::RecordsSkipReread).extra;
    assert!(skips.gate_denies > 0 && skips.gate_differs > 0);
    let keeps = sums(Form::RecordsKeepAtMoved).extra;
    assert!(keeps.behind_check > 0);
    let unchecked = sums(Form::RecordsNoLastCheck).extra;
    assert!(unchecked.behind_move > 0);
    assert!(built.extra.met[16] > 0);
    let fills = sums(Form::RecordsFillToLimit).extra;
    assert!(built.extra.met[5] > 0);
    assert_eq!(fills.met[5], 0);
    let reads = sums(Form::RecordsReadWhenLate);
    assert!(reads.requests > built.requests);
    let same =
        |pair: (&Out, &Out)| pair.0.verdict == pair.1.verdict && pair.0.record == pair.1.record;
    assert!(built.outs.iter().zip(&reads.outs).all(same));
}

#[test]
fn in_real_time_each_order_of_the_switch_and_a_denied_read_hands_on_the_own_records_alone() {
    let program = Path::new(env!("CARGO_BIN_EXE_served"));
    let served = Served::spawn(program, 20).expect("the provider's process starts");
    let tally = rounds(&served, &ports(), Form::Records, (24, 3)).expect("the rounds play");
    let played: u64 = tally.values().flat_map(|handed| handed.values()).sum();
    assert_eq!(played, 24);
    assert!(!tally.contains_key(&Order::OffBehind));
    for (order, handed) in &tally {
        for items in handed.keys() {
            assert!(
                items.iter().all(|item| item.0 == OWN),
                "{order:?}: {items:?}"
            );
            assert_eq!(items.len(), 2, "{order:?}");
        }
    }
    let step = sums(Form::Records).outs.into_iter().next();
    assert!(step.is_some_and(|out| out.verdict != Verdict::Cancelled));
}
