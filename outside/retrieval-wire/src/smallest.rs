use crate::controls::Matrix;

pub struct Smallest {
    pub controls: Vec<&'static str>,
    pub kept: Vec<(&'static str, Vec<&'static str>)>,
    pub added: Vec<Vec<&'static str>>,
    pub tried: u64,
    pub unshown: Vec<&'static str>,
    pub plain: Vec<&'static str>,
}

fn masks(matrix: &Matrix, controls: &[&'static str]) -> Vec<u64> {
    let bit = |name: &&'static str| 1u64 << controls.iter().position(|at| at == name).unwrap_or(0);
    let mask =
        |kept: &crate::controls::Kept| kept.controls.iter().map(bit).fold(0, |all, bit| all | bit);
    matrix.trials.iter().map(mask).collect()
}

fn subsets(from: &[u64], size: usize, chosen: u64, visit: &mut dyn FnMut(u64)) {
    if size == 0 {
        return visit(chosen);
    }
    for (index, bit) in from.iter().enumerate() {
        subsets(&from[index + 1..], size - 1, chosen | bit, visit);
    }
}

pub fn least(matrix: &Matrix, of: &[usize]) -> Smallest {
    let mut controls: Vec<&'static str> = Vec::new();
    for kept in &matrix.trials {
        controls.extend(kept.controls.iter());
    }
    controls.sort_unstable();
    controls.dedup();
    assert!(controls.len() < 64, "the controls fit one word");
    let masks = masks(matrix, &controls);
    let name = |player: usize| matrix.players[player].name;
    let red = |player: usize| matrix.red[player].iter().map(|trial| masks[*trial]);
    let shown: Vec<usize> = of
        .iter()
        .copied()
        .filter(|player| red(*player).count() > 0)
        .collect();
    let unshown = of.iter().filter(|player| !shown.contains(player));
    let must = |player: usize| red(player).fold(u64::MAX, |all, mask| all & mask);
    let all_kept = shown.iter().fold(0, |all, player| all | must(*player));
    let covered = |set: u64, player: usize| red(player).any(|mask| mask & !set == 0);
    let rest: Vec<usize> = shown
        .iter()
        .copied()
        .filter(|player| !covered(all_kept, *player))
        .collect();
    let useful = rest
        .iter()
        .flat_map(|player| red(*player))
        .fold(0, |all, mask| all | mask);
    let bits = (0..controls.len()).map(|index| 1u64 << index);
    let free: Vec<u64> = bits.filter(|bit| bit & useful & !all_kept != 0).collect();
    let names = |set: u64| {
        let within =
            |(index, name): (usize, &&'static str)| (set >> index & 1 == 1).then_some(*name);
        controls
            .iter()
            .enumerate()
            .filter_map(within)
            .collect::<Vec<_>>()
    };
    let (mut added, mut tried) = (Vec::new(), 0);
    for size in 0..=free.len() {
        let mut visit = |chosen: u64| {
            tried += 1;
            if rest
                .iter()
                .all(|player| covered(all_kept | chosen, *player))
            {
                added.push(names(chosen));
            }
        };
        subsets(&free, size, 0, &mut visit);
        if !added.is_empty() {
            break;
        }
    }
    let alone = |index: usize| {
        let needs = |player: &&usize| must(**player) >> index & 1 == 1;
        let players: Vec<&'static str> = shown
            .iter()
            .filter(needs)
            .map(|player| name(*player))
            .collect();
        (!players.is_empty()).then_some((controls[index], players))
    };
    Smallest {
        kept: (0..controls.len()).filter_map(alone).collect(),
        added,
        tried,
        unshown: unshown.map(|player| name(*player)).collect(),
        plain: shown
            .iter()
            .filter(|player| covered(0, **player))
            .map(|player| name(*player))
            .collect(),
        controls,
    }
}
