use std::collections::BTreeSet;

use retrieval_wire::controls::{Matrix, matrix};
use retrieval_wire::marks::{HIDDEN, HIDE, INPUTS};
use retrieval_wire::smallest::least;
use retrieval_wire::wrong::BET_16;

fn shown(matrix: &Matrix, player: usize, set: &BTreeSet<&str>) -> bool {
    let within = |trial: &usize| {
        matrix.trials[*trial]
            .controls
            .iter()
            .all(|name| set.contains(name))
    };
    matrix.red[player].iter().any(within)
}

#[test]
fn each_wrong_consumer_of_bets_16_and_17_turns_red_under_23_controls_and_inputs() {
    let matrix = matrix();
    assert_eq!((matrix.trials.len(), matrix.left_out), (184, 47));
    let earlier: Vec<usize> = (0..matrix.players.len() - 1).collect();
    assert_eq!(earlier.len(), 39);
    let smallest = least(&matrix, &earlier);
    assert!(smallest.unshown.is_empty());
    assert_eq!(smallest.kept.len(), 21);
    let inputs = |entry: &&(&str, Vec<&str>)| INPUTS.contains(&entry.0);
    assert_eq!(smallest.kept.iter().filter(inputs).count(), 4);
    assert_eq!(smallest.added, [[HIDE, HIDDEN]]);
    let plain = [
        "KeyAlone",
        "RowsAsksAgain",
        "RowsAsksOnce",
        "confirms by a second Find",
    ];
    assert_eq!(smallest.plain, plain);
    let mut set: BTreeSet<&str> = smallest.kept.iter().map(|entry| entry.0).collect();
    set.extend([HIDE, HIDDEN]);
    assert_eq!(set.len(), 23);
    assert!(earlier.iter().all(|player| shown(&matrix, *player, &set)));
    for control in set.clone() {
        let mut fewer = set.clone();
        fewer.remove(control);
        let green = earlier
            .iter()
            .any(|player| !shown(&matrix, *player, &fewer));
        assert!(green, "{control}");
    }
}

#[test]
fn the_wrong_consumers_of_bet_16_alone_need_fewer() {
    let matrix = matrix();
    let first: Vec<usize> = (0..BET_16).collect();
    let smallest = least(&matrix, &first);
    assert!(smallest.unshown.is_empty());
    let names: Vec<&str> = smallest.kept.iter().map(|entry| entry.0).collect();
    assert!(!names.contains(&"a binding that states no party"));
    assert!(!names.contains(&"a second principal"));
    assert!(names.len() < 21);
}

#[test]
fn a_stated_end_is_kept_for_the_consumer_that_does_not_bind_again() {
    let matrix = matrix();
    let all: Vec<usize> = (0..matrix.players.len()).collect();
    let smallest = least(&matrix, &all);
    let ended = smallest
        .kept
        .iter()
        .find(|entry| entry.0 == "the binding ended, stated");
    let players = &ended.expect("the control is kept").1;
    assert_eq!(players, &["does not bind again when its binding ends"]);
}
