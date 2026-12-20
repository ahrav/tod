//! `cargo xtask control` measures benchmark variation across repeated runs of an unchanged workspace.
//!
//! A tree is a workspace root with the environment its bench runs under. A block is `--runs` runs of one
//! tree, and its reading is the median of those runs. Under the default order, a call runs `--blocks` blocks of each
//! tree, block by block in tree order. Each tree runs `--unread` times ahead of the first block of each measure.
//!
//! An ordered pair draws both blocks from the same tree. Its shift is the percent change from the first
//! block's median to the second's. For each tree the report counts the ordered pairs whose shift exceeds each
//! `--band`, split into `worse` and `better` by the measure's direction.
//!
//! Under `--order closed` a call runs as under `passes` and then runs every measure once more on the first
//! tree. For each measure, two kept blocks of the first tree enclose each kept block of a later tree. The
//! report reads each such block against the mean of the two enclosing medians. For a band that the distance
//! between those two medians exceeds, the block's word is `void`.
//!
//! `--read <file>` takes the blocks from reports printed by this command or by `cargo xtask sensitivity`.
//! A side labelled `<tree>-<number>` is a block of `<tree>`, each file is one call, and the header line of a
//! report names the measure of the blocks below it. With `--read`, `--order closed` adds a closed reading of
//! the stored blocks.

use std::io::Write;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Instant;

use crate::host::{self, Counters, Host};
use crate::sensitivity::{Banded, Better, MEASURES, Side, banded, bench, spread};

const USAGE: &str = "usage: cargo xtask control --measure <measure>... [--blocks <n>] [--runs <n>] \
                     [--unread <n>] [--order blocks|turns|passes|closed] [--band <percent>]... --tree \
                     <label> <dir> [--set <NAME>=<value>]... [--tree <label> <dir> [--set \
                     <NAME>=<value>]...]...\n       cargo xtask control [--band <percent>]... [--order \
                     closed] --read <file>...";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Blocks,
    Turns,
    Passes,
    Closed,
}

impl Order {
    const fn word(self) -> &'static str {
        match self {
            Self::Blocks => "blocks",
            Self::Turns => "turns",
            Self::Passes => "passes",
            Self::Closed => "closed",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// `measures` is empty in read mode.
    pub measures: Vec<(&'static str, Better)>,
    pub blocks: usize,
    pub runs: usize,
    pub unread: usize,
    pub order: Order,
    pub bands: Vec<f64>,
    pub trees: Vec<Side>,
    /// `read` is empty when the command line specifies trees.
    pub read: Vec<PathBuf>,
}

fn count(word: Option<&String>, least: usize) -> Option<usize> {
    let count = word.and_then(|word| word.parse::<usize>().ok());
    count.filter(|&count| count >= least)
}

/// `--blocks` defaults to 20, `--runs` to 5, and `--unread` to 1. Each `--set` applies to the nearest
/// preceding `--tree`. Read mode accepts `--read`, `--band`, and `--order closed`.
///
/// # Errors
///
/// `plan` returns `USAGE` for a malformed command line. For an unknown measure, a repeated measure, or a
/// repeated tree label, `plan` returns an error line naming the offending value.
pub fn plan(args: &[String]) -> Result<Plan, String> {
    let usage = || USAGE.to_string();
    let mut plan = Plan {
        measures: Vec::new(),
        blocks: 20,
        runs: 5,
        unread: 1,
        order: Order::Blocks,
        bands: Vec::new(),
        trees: Vec::new(),
        read: Vec::new(),
    };
    let mut sized = false;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--measure" => {
                let name = rest.next().ok_or_else(usage)?;
                let row = MEASURES.iter().find(|(known, _)| known == name);
                let unknown = || format!("control: no measure named {}", name.escape_debug());
                let row = *row.ok_or_else(unknown)?;
                if plan.measures.contains(&row) {
                    return Err(format!("control: the measure {name} is named twice"));
                }
                plan.measures.push(row);
            }
            "--blocks" => (plan.blocks, sized) = (count(rest.next(), 1).ok_or_else(usage)?, true),
            "--runs" => (plan.runs, sized) = (count(rest.next(), 1).ok_or_else(usage)?, true),
            "--unread" => (plan.unread, sized) = (count(rest.next(), 0).ok_or_else(usage)?, true),
            "--order" => {
                let order = match rest.next().map(String::as_str) {
                    Some("blocks") => Order::Blocks,
                    Some("turns") => Order::Turns,
                    Some("passes") => Order::Passes,
                    Some("closed") => Order::Closed,
                    _ => return Err(usage()),
                };
                (plan.order, sized) = (order, sized || order != Order::Closed);
            }
            "--band" => {
                let band = rest.next().and_then(|band| band.parse::<f64>().ok());
                let band = band.filter(|band| band.is_finite() && *band >= 0.0);
                plan.bands.push(band.ok_or_else(usage)?);
            }
            "--tree" => {
                let label = rest.next().ok_or_else(usage)?;
                let dir = rest.next().ok_or_else(usage)?;
                if plan.trees.iter().any(|tree| tree.label == *label) {
                    let label = label.escape_debug();
                    return Err(format!("control: two trees share the label {label}"));
                }
                plan.trees.push(Side {
                    label: label.clone(),
                    dir: PathBuf::from(dir),
                    env: Vec::new(),
                });
            }
            "--set" => {
                let pair = rest.next().ok_or_else(usage)?;
                let named = pair.split_once('=').filter(|(name, _)| !name.is_empty());
                let (name, value) = named.ok_or_else(usage)?;
                let tree = plan.trees.last_mut().ok_or_else(usage)?;
                tree.env.push((name.to_string(), value.to_string()));
            }
            "--read" => plan
                .read
                .push(PathBuf::from(rest.next().ok_or_else(usage)?)),
            _ => return Err(usage()),
        }
    }
    let runs = !plan.measures.is_empty() && !plan.trees.is_empty();
    let reads =
        !plan.read.is_empty() && plan.measures.is_empty() && plan.trees.is_empty() && !sized;
    if runs == reads || (runs && !plan.read.is_empty()) {
        return Err(usage());
    }
    if plan.bands.is_empty() {
        plan.bands.push(2.0);
    }
    Ok(plan)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub tree: String,
    /// `call` identifies the call that ran the block.
    pub call: usize,
    pub runs: Vec<f64>,
    pub host: Option<Host>,
}

/// Each `Slot` represents one scheduled run. `measure` comes from the `measures` range, and `tree` indexes
/// `plan.trees`. `kept` is false for an unread run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub measure: usize,
    pub tree: usize,
    pub kept: bool,
}

pub fn slots(plan: &Plan, measures: Range<usize>) -> Vec<Slot> {
    let trees = 0..plan.trees.len();
    let mut out = Vec::new();
    let mut push = |measure: usize, tree: usize, kept: bool, times: usize| {
        let slot = Slot {
            measure,
            tree,
            kept,
        };
        out.extend(std::iter::repeat_n(slot, times));
    };
    if matches!(plan.order, Order::Passes | Order::Closed) {
        for (kept, passes, runs) in [(false, 1, plan.unread), (true, plan.blocks, plan.runs)] {
            for _ in 0..passes {
                for tree in trees.clone() {
                    for measure in measures.clone() {
                        push(measure, tree, kept, runs);
                    }
                }
            }
        }
        if plan.order == Order::Closed {
            for tree in trees.clone().take(1) {
                for measure in measures.clone() {
                    push(measure, tree, true, plan.runs);
                }
            }
        }
        return out;
    }
    for measure in measures {
        for tree in trees.clone() {
            push(measure, tree, false, plan.unread);
        }
        for _ in 0..plan.blocks {
            if plan.order == Order::Blocks {
                for tree in trees.clone() {
                    push(measure, tree, true, plan.runs);
                }
                continue;
            }
            for _ in 0..plan.runs {
                for tree in trees.clone() {
                    push(measure, tree, true, 1);
                }
            }
        }
    }
    out
}

/// `blocks` calls `run` once for each slot of `slots(plan, measures)`. The kept readings of one measure and
/// tree fill one block after the other, `plan.runs` readings a block. `blocks` calls `sample` before a
/// block's first run and after its last run. When both samples contain counters, `host` holds the result of
/// `host::between`; otherwise, `host` is `None`.
///
/// The result holds one list of completed blocks for each measure of `measures`. A failed run ends the walk,
/// and the result then also holds the failed measure's index and the line `tree <label>: <error>`.
pub fn blocks(
    plan: &Plan,
    measures: Range<usize>,
    run: &mut dyn FnMut(usize, &Side) -> Result<f64, String>,
    sample: &mut dyn FnMut(&Side) -> Option<Counters>,
) -> (Vec<Vec<Block>>, Option<(usize, String)>) {
    let first = measures.start;
    let mut done = vec![Vec::new(); measures.len()];
    let mut open: Vec<(Slot, Vec<f64>, Option<Counters>)> = Vec::new();
    for slot in slots(plan, measures) {
        let tree = &plan.trees[slot.tree];
        let at = open.iter().position(|(held, _, _)| *held == slot);
        let at = at.or_else(|| {
            slot.kept.then(|| {
                open.push((slot, Vec::new(), sample(tree)));
                open.len() - 1
            })
        });
        let value = match run(slot.measure, tree) {
            Ok(value) => value,
            Err(error) => {
                let line = format!("tree {}: {error}", tree.label);
                return (done, Some((slot.measure, line)));
            }
        };
        let Some(at) = at else {
            continue;
        };
        open[at].1.push(value);
        if open[at].1.len() == plan.runs {
            let (_, runs, before) = open.remove(at);
            let host = before.zip(sample(tree));
            done[slot.measure - first].push(Block {
                tree: tree.label.clone(),
                call: 0,
                runs,
                host: host.and_then(|(before, after)| host::between(&before, &after)),
            });
        }
    }
    (done, None)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub tree: String,
    pub blocks: usize,
    /// `mean` is the mean of the block medians.
    pub mean: f64,
    pub least: f64,
    pub most: f64,
    /// `deviation` is the sample standard deviation of the block medians as a percent of `mean`, and 0 for
    /// one block.
    pub deviation: f64,
    /// `apart` is the largest absolute percent change between block medians, counting both directions for
    /// each pair of distinct blocks.
    pub apart: f64,
    /// `neighbours` is the largest absolute percent change between consecutive blocks of one call.
    pub neighbours: f64,
    pub lowest_run: f64,
    pub highest_run: f64,
    pub pairs: usize,
    /// Each entry holds a band, the count of pairs that read `worse`, and the count that read `better`.
    pub past: Vec<(f64, usize, usize)>,
    /// The `host` of each block that has one.
    pub hosts: Vec<Host>,
    /// `None` for the first tree.
    pub against: Option<Against>,
}

/// Within each call, `Against` pairs available block medians from the two trees in input order, up to the
/// shorter count. A pair's shift is the percent change from the first tree's median to this tree's median.
#[derive(Clone, Debug, PartialEq)]
pub struct Against {
    pub base: String,
    pub pairs: usize,
    pub least: f64,
    pub most: f64,
    /// `mean` is the mean of the shifts.
    pub mean: f64,
    /// `deviation` is the sample standard deviation of the shifts in percentage points. It is 0 for fewer
    /// than two pairs.
    pub deviation: f64,
    /// Each entry holds a band, the count of pairs that read `worse`, and the count that read `better`.
    pub past: Vec<(f64, usize, usize)>,
}

fn shift(before: f64, after: f64) -> f64 {
    100.0 * (after - before) / before
}

fn tally(past: &mut [(f64, usize, usize)], before: f64, after: f64, better: Better) {
    for (band, worse, improved) in past {
        match banded(before, after, better, *band) {
            Banded::Worse => *worse += 1,
            Banded::Better => *improved += 1,
            Banded::Same => {}
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a count of blocks stays far below 2^52"
)]
fn against(blocks: &[Block], base: &str, tree: &str, better: Better, bands: &[f64]) -> Against {
    let mut past: Vec<(f64, usize, usize)> = bands.iter().map(|band| (*band, 0, 0)).collect();
    let mut shifts = Vec::new();
    for (before, after) in by_call(blocks, base, tree) {
        for (before, after) in before.into_iter().zip(after) {
            shifts.push(shift(before, after));
            tally(&mut past, before, after, better);
        }
    }
    let pairs = shifts.len();
    let mean = shifts.iter().sum::<f64>() / pairs.max(1) as f64;
    let squares: f64 = shifts.iter().map(|shift| (shift - mean).powi(2)).sum();
    Against {
        base: base.to_string(),
        pairs,
        least: shifts.iter().copied().fold(f64::INFINITY, f64::min),
        most: shifts.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        mean,
        deviation: if pairs > 1 {
            (squares / (pairs - 1) as f64).sqrt()
        } else {
            0.0
        },
        past,
    }
}

/// `by_call` returns one entry per call with a `base` median: the `base` and `tree` block medians, each
/// in input order. `by_call` orders calls by the first `base` block that yields a median for each call.
fn by_call(blocks: &[Block], base: &str, tree: &str) -> Vec<(Vec<f64>, Vec<f64>)> {
    let medians = |label: &str| -> Vec<(usize, f64)> {
        let own = blocks.iter().filter(|block| block.tree == label);
        own.filter_map(|block| Some((block.call, spread(&block.runs)?.median)))
            .collect()
    };
    let (before, after) = (medians(base), medians(tree));
    let mut calls: Vec<usize> = Vec::new();
    for (call, _) in &before {
        if !calls.contains(call) {
            calls.push(*call);
        }
    }
    let of = |read: &[(usize, f64)], call: usize| -> Vec<f64> {
        let own = read.iter().filter(|(held, _)| *held == call);
        own.map(|(_, median)| *median).collect()
    };
    let both = |call: usize| (of(&before, call), of(&after, call));
    calls.into_iter().map(both).collect()
}

/// The trees of `blocks` in the order each first appears.
fn trees_of(blocks: &[Block]) -> Vec<&str> {
    let mut trees: Vec<&str> = Vec::new();
    for block in blocks {
        if !trees.contains(&block.tree.as_str()) {
            trees.push(&block.tree);
        }
    }
    trees
}

/// A closed pass holds three block medians in order: opening base, tree, and closing base.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    pub opening: f64,
    pub head: f64,
    pub closing: f64,
}

impl Pass {
    pub const fn level(&self) -> f64 {
        f64::midpoint(self.opening, self.closing)
    }

    pub fn apart(&self) -> f64 {
        (100.0 * (self.closing - self.opening) / self.level()).abs()
    }

    pub fn shift(&self) -> f64 {
        shift(self.level(), self.head)
    }

    /// `word` returns `void` when `apart` exceeds `band`; otherwise, `banded` classifies the change from
    /// `level` to `head`.
    pub fn word(&self, better: Better, band: f64) -> &'static str {
        if self.apart() > band {
            return "void";
        }
        banded(self.level(), self.head, better, band).word()
    }
}

/// `closed` counts the block medians of `base` and of `tree` in each call. Where `base` has one more than
/// `tree`, pass `n` takes the `base` medians `n` and `n + 1`, counted from 1, so each closing median opens
/// the next pass. Where `base` has twice as many as `tree`, pass `n` takes the `base` medians `2n - 1` and
/// `2n`. A call with any other pair of counts adds zero passes.
pub fn closed(blocks: &[Block], base: &str, tree: &str) -> Vec<Pass> {
    let mut passes = Vec::new();
    for (before, after) in by_call(blocks, base, tree) {
        let step = if before.len() == after.len() + 1 {
            1
        } else if before.len() == 2 * after.len() {
            2
        } else {
            continue;
        };
        for (at, head) in after.into_iter().enumerate() {
            passes.push(Pass {
                opening: before[step * at],
                head,
                closing: before[step * at + 1],
            });
        }
    }
    passes
}

/// Returns one summary per tree, in the order each tree first appears in `blocks`.
pub fn summaries(blocks: &[Block], better: Better, bands: &[f64]) -> Vec<Summary> {
    let trees = trees_of(blocks);
    let summary = |tree: &str| {
        let own = blocks.iter().filter(|block| block.tree == tree);
        let read: Vec<(usize, _)> = own
            .clone()
            .filter_map(|block| Some((block.call, spread(&block.runs)?)))
            .collect();
        let medians: Vec<f64> = read.iter().map(|(_, spread)| spread.median).collect();
        let count = medians.len();
        #[expect(
            clippy::cast_precision_loss,
            reason = "a count of blocks stays far below 2^52"
        )]
        let mean = medians.iter().sum::<f64>() / count as f64;
        let squares: f64 = medians.iter().map(|median| (median - mean).powi(2)).sum();
        #[expect(
            clippy::cast_precision_loss,
            reason = "a count of blocks stays far below 2^52"
        )]
        let deviation = if count > 1 {
            100.0 * (squares / (count - 1) as f64).sqrt() / mean
        } else {
            0.0
        };
        let mut past: Vec<(f64, usize, usize)> = bands.iter().map(|band| (*band, 0, 0)).collect();
        let (mut apart, mut pairs) = (0.0_f64, 0);
        for (first, before) in medians.iter().enumerate() {
            for (second, after) in medians.iter().enumerate() {
                if first == second {
                    continue;
                }
                pairs += 1;
                apart = apart.max(shift(*before, *after).abs());
                tally(&mut past, *before, *after, better);
            }
        }
        let near = read.windows(2).filter(|pair| pair[0].0 == pair[1].0);
        let near = near.map(|pair| shift(pair[0].1.median, pair[1].1.median).abs());
        Summary {
            tree: tree.to_string(),
            blocks: count,
            mean,
            least: medians.iter().copied().fold(f64::INFINITY, f64::min),
            most: medians.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            deviation,
            apart,
            neighbours: near.fold(0.0, f64::max),
            lowest_run: read
                .iter()
                .map(|(_, spread)| spread.min)
                .fold(f64::INFINITY, f64::min),
            highest_run: read
                .iter()
                .map(|(_, spread)| spread.max)
                .fold(f64::NEG_INFINITY, f64::max),
            pairs,
            past,
            hosts: own.clone().filter_map(|block| block.host).collect(),
            against: Some(trees[0])
                .filter(|base| *base != tree)
                .map(|base| against(blocks, base, tree, better, bands)),
        }
    };
    trees.iter().copied().map(summary).collect()
}

const fn direction(better: Better) -> &'static str {
    match better {
        Better::Higher => "higher",
        Better::Lower => "lower",
    }
}

/// Each line has the form `<tree>-<n>: median <m> min <a> max <b> runs <r>...`. Within each tree, `n` starts
/// at 1 and advances once per returned line.
pub fn block_lines(blocks: &[Block]) -> Vec<String> {
    let mut seen: Vec<(&str, usize)> = Vec::new();
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let Some(found) = spread(&block.runs) else {
            continue;
        };
        let at = seen.iter().position(|(tree, _)| *tree == block.tree);
        let at = at.unwrap_or_else(|| {
            seen.push((&block.tree, 0));
            seen.len() - 1
        });
        seen[at].1 += 1;
        let runs: Vec<String> = block.runs.iter().map(f64::to_string).collect();
        out.push(format!(
            "{}-{}: median {} min {} max {} runs {}",
            block.tree,
            seen[at].1,
            found.median,
            found.min,
            found.max,
            runs.join(" ")
        ));
        if let Some(found) = &block.host {
            let number = seen[at].1;
            let found = host::text(found);
            out.push(format!("{}-{number} host: {found}", block.tree));
        }
    }
    out
}

/// For each summary, `summary_lines` returns a statistics line followed by an ordered-pair count line.
/// `summary_lines` adds a comparison line when the summary's `tree` differs from the first summary's `tree`.
/// The line reports the percent change from the first summary's `mean` to the compared summary's `mean`.
pub fn summary_lines(summaries: &[Summary]) -> Vec<String> {
    let mut out = Vec::new();
    for found in summaries {
        let tree = &found.tree;
        out.push(format!(
            "{tree}: {} blocks, mean of medians {:.4}, medians {} to {}, apart at most {:.3}%, deviation \
             {:.3}%, neighbours at most {:.3}%, runs {} to {}",
            found.blocks,
            found.mean,
            found.least,
            found.most,
            found.apart,
            found.deviation,
            found.neighbours,
            found.lowest_run,
            found.highest_run
        ));
        let past = found.past.iter().map(|(band, worse, improved)| {
            format!(", past {band}%: {worse} worse {improved} better")
        });
        let past: String = past.collect();
        out.push(format!("{tree}: {} ordered pairs{past}", found.pairs));
        if let Some(range) = host::range(&found.hosts) {
            out.push(format!("{tree} host: {range}"));
        }
        if let Some(first) = summaries.first().filter(|first| first.tree != *tree) {
            let moved = shift(first.mean, found.mean);
            out.push(format!(
                "{tree} against {}: mean of medians {moved:+.2}%",
                first.tree
            ));
        }
        if let Some(pairs) = &found.against {
            let past = pairs.past.iter().map(|(band, worse, improved)| {
                format!(", past {band}%: {worse} worse {improved} better")
            });
            let past: String = past.collect();
            out.push(format!(
                "{tree} against {} block by block: {} pairs, shifts {:+.3}% to {:+.3}%, mean {:+.3}%, \
                 deviation {:.3}{past}",
                pairs.base, pairs.pairs, pairs.least, pairs.most, pairs.mean, pairs.deviation
            ));
        }
    }
    out
}

pub fn closed_lines(blocks: &[Block], better: Better, bands: &[f64]) -> Vec<String> {
    let trees = trees_of(blocks);
    let mut out = Vec::new();
    let Some((base, later)) = trees.split_first() else {
        return out;
    };
    for tree in later {
        let passes = closed(blocks, base, tree);
        for (at, pass) in passes.iter().enumerate() {
            let words = bands
                .iter()
                .map(|band| format!(", {band}%: {}", pass.word(better, *band)));
            let words: String = words.collect();
            out.push(format!(
                "{tree} pass {}: {:+.3}% against the mean of two blocks of {base} that stand {:.3}% \
                 apart{words}",
                at + 1,
                pass.shift(),
                pass.apart()
            ));
        }
        let count = |band: f64, word: &str| {
            let read = passes.iter().filter(|pass| pass.word(better, band) == word);
            read.count()
        };
        let past = bands.iter().map(|band| {
            let (worse, improved) = (count(*band, "worse"), count(*band, "better"));
            let void = count(*band, "void");
            format!(", past {band}%: {worse} worse {improved} better {void} void")
        });
        let past: String = past.collect();
        let count = passes.len();
        out.push(format!(
            "{tree} against {base} closed: {count} passes{past}"
        ));
    }
    out
}

/// One measure's direction and blocks.
pub type Read = (&'static str, Better, Vec<Block>);

/// Each block takes the index of its report as its `call`. Within a report, a line that opens with
/// `sensitivity <measure>:` or `control <measure>:` sets the measure of the block lines below it. A block
/// line has the form `<label>: median ... runs <r>...`, and its tree is `<label>` without a trailing
/// `-<number>`. The result lists the measures in the order of their first header.
///
/// # Errors
///
/// `parse` returns `report <n> line <l>: <cause>` for a header that names a measure outside `MEASURES`, a
/// block line before the report's first header, or a run token that fails to parse as a finite number.
pub fn parse(reports: &[String]) -> Result<Vec<Read>, String> {
    let mut read: Vec<Read> = Vec::new();
    for (call, report) in reports.iter().enumerate() {
        let mut current = None;
        for (at, line) in report.lines().enumerate() {
            let refuse = |cause: &str| format!("report {} line {}: {cause}", call + 1, at + 1);
            let header = ["sensitivity ", "control "]
                .iter()
                .find_map(|word| line.strip_prefix(word));
            if let Some((name, _)) = header.and_then(|rest| rest.split_once(':')) {
                let row = MEASURES.iter().find(|(known, _)| *known == name);
                let (measure, better) = *row.ok_or_else(|| refuse("no measure of that name"))?;
                let known = read.iter().position(|(name, _, _)| *name == measure);
                current = Some(known.unwrap_or_else(|| {
                    read.push((measure, better, Vec::new()));
                    read.len() - 1
                }));
                continue;
            }
            let tree_of = |label: &str| {
                let numbered = label.rsplit_once('-').filter(|(tree, number)| {
                    !tree.is_empty()
                        && !number.is_empty()
                        && number.bytes().all(|b| b.is_ascii_digit())
                });
                numbered.map_or(label, |(tree, _)| tree).to_string()
            };
            if let Some((label, text)) = line.split_once(" host: ") {
                let last = current.and_then(|current| read[current].2.last_mut());
                let last = last.filter(|block| block.call == call && block.tree == tree_of(label));
                if let Some((block, found)) = last.zip(host::parse(text)) {
                    block.host = Some(found);
                }
                continue;
            }
            let Some((label, rest)) = line.split_once(": median ") else {
                continue;
            };
            let Some((_, runs)) = rest.rsplit_once(" runs ") else {
                continue;
            };
            let runs = runs.split_whitespace().map(|run| {
                let value = run.parse::<f64>().ok().filter(|value| value.is_finite());
                value.ok_or_else(|| refuse("a run is no finite number"))
            });
            let runs = runs.collect::<Result<Vec<f64>, String>>()?;
            let tree = tree_of(label);
            let current =
                current.ok_or_else(|| refuse("a block stands ahead of the first header"))?;
            read[current].2.push(Block {
                tree,
                call,
                runs,
                host: None,
            });
        }
    }
    Ok(read)
}

fn print(lines: &[String]) {
    let mut out = std::io::stdout().lock();
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
    let _ = out.flush();
}

fn run(plan: &Plan) -> u8 {
    let clock = Instant::now();
    let all = 0..plan.measures.len();
    let walks: Vec<Range<usize>> = match plan.order {
        Order::Passes | Order::Closed => vec![all],
        Order::Blocks | Order::Turns => all.map(|measure| measure..measure + 1).collect(),
    };
    for walk in walks {
        let mut read = |measure: usize, tree: &Side| {
            let name = plan.measures[measure].0;
            let value = bench(name, tree)?;
            let label = &tree.label;
            let _ = writeln!(std::io::stderr(), "control: {name} {label} read {value}");
            Ok(value)
        };
        let mut sample = |tree: &Side| host::counters(clock.elapsed().as_secs_f64(), &tree.dir);
        let (done, failure) = blocks(plan, walk.clone(), &mut read, &mut sample);
        for (measure, done) in walk.zip(&done) {
            let (measure, better) = plan.measures[measure];
            print(&[format!(
                "control {measure}: {} is better, {} blocks of {} runs a tree, {} unread, order {}",
                direction(better),
                plan.blocks,
                plan.runs,
                plan.unread,
                plan.order.word()
            )]);
            print(&block_lines(done));
            print(&summary_lines(&summaries(done, better, &plan.bands)));
            if plan.order == Order::Closed {
                print(&closed_lines(done, better, &plan.bands));
            }
        }
        if let Some((measure, failure)) = failure {
            let measure = plan.measures[measure].0;
            let _ = writeln!(std::io::stderr(), "control: {measure}: {failure}");
            return 1;
        }
    }
    0
}

fn replay(plan: &Plan) -> u8 {
    let reports = plan.read.iter().map(|file| {
        std::fs::read_to_string(file).map_err(|error| format!("read {}: {error}", file.display()))
    });
    let read = reports
        .collect::<Result<Vec<String>, String>>()
        .and_then(|reports| parse(&reports));
    match read {
        Ok(read) => {
            for (measure, better, blocks) in &read {
                print(&[format!(
                    "control {measure}: {} is better, read from {} reports",
                    direction(*better),
                    plan.read.len()
                )]);
                print(&summary_lines(&summaries(blocks, *better, &plan.bands)));
                if plan.order == Order::Closed {
                    print(&closed_lines(blocks, *better, &plan.bands));
                }
            }
            0
        }
        Err(failure) => {
            let _ = writeln!(std::io::stderr(), "control: {failure}");
            1
        }
    }
}

/// `main` returns 2 if `plan` rejects the arguments and 1 if `blocks` reports a failure or `replay` cannot
/// read or parse a report. When `blocks` reports a failure, `run` prints the completed blocks and their
/// summaries before returning 1.
pub fn main(args: &[String]) -> u8 {
    match plan(args) {
        Ok(plan) if plan.read.is_empty() => run(&plan),
        Ok(plan) => replay(&plan),
        Err(refusal) => {
            let _ = writeln!(std::io::stderr(), "{refusal}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        Block, Order, Pass, Plan, Slot, USAGE, block_lines, blocks, closed, closed_lines, parse,
        plan, slots, summaries, summary_lines,
    };
    use crate::host::{Counters, Host};
    use crate::sensitivity::{Better, Side};

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    fn tree(label: &str, dir: &str, env: &[(&str, &str)]) -> Side {
        Side {
            label: label.to_string(),
            dir: PathBuf::from(dir),
            env: env
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        }
    }

    fn block(tree: &str, call: usize, runs: &[f64]) -> Block {
        Block {
            tree: tree.to_string(),
            call,
            runs: runs.to_vec(),
            host: None,
        }
    }

    fn unsampled(_: &Side) -> Option<Counters> {
        None
    }

    #[test]
    fn a_command_line_gives_its_plan() {
        let line = "--measure burst_intake --measure oldest_pending_age --blocks 3 --runs 2 --unread 0 \
                    --band 1 --band 0.5 --tree tip /a --set X=1 --set Y=a=b --tree head /b";
        let expected = Plan {
            measures: vec![
                ("burst_intake", Better::Higher),
                ("oldest_pending_age", Better::Lower),
            ],
            blocks: 3,
            runs: 2,
            unread: 0,
            order: Order::Blocks,
            bands: vec![1.0, 0.5],
            trees: vec![
                tree("tip", "/a", &[("X", "1"), ("Y", "a=b")]),
                tree("head", "/b", &[]),
            ],
            read: Vec::new(),
        };
        assert_eq!(plan(&words(line)), Ok(expected));
        let short = plan(&words("--measure hot_bytes --tree tip /a")).expect("a plan of one tree");
        assert_eq!((short.blocks, short.runs, short.unread), (20, 5, 1));
        assert_eq!(short.order, Order::Blocks);
        for (word, order) in [
            ("blocks", Order::Blocks),
            ("turns", Order::Turns),
            ("passes", Order::Passes),
            ("closed", Order::Closed),
        ] {
            let line = format!("--measure hot_bytes --order {word} --tree tip /a");
            let found = plan(&words(&line)).expect("a plan with an order");
            assert_eq!(found.order, order, "{word}");
        }
        assert_eq!(short.bands, [2.0]);
        let read = plan(&words("--band 0 --read a.txt --read b.txt")).expect("a plan that reads");
        assert_eq!(read.read, [PathBuf::from("a.txt"), PathBuf::from("b.txt")]);
        assert_eq!((read.measures.len(), read.trees.len()), (0, 0));
        assert_eq!(read.bands, [0.0]);
        let stored = plan(&words("--read a.txt --order closed")).expect("a plan that reads closed");
        assert_eq!((stored.order, stored.read.len()), (Order::Closed, 1));
    }

    #[test]
    fn a_refused_command_line_names_its_cause() {
        let usage = [
            "",
            "--band 1",
            "--measure hot_bytes",
            "--tree tip /a",
            "--measure hot_bytes --tree tip",
            "--measure hot_bytes --blocks 0 --tree tip /a",
            "--measure hot_bytes --runs 0 --tree tip /a",
            "--measure hot_bytes --runs five --tree tip /a",
            "--measure hot_bytes --unread -1 --tree tip /a",
            "--measure hot_bytes --band -1 --tree tip /a",
            "--measure hot_bytes --band inf --tree tip /a",
            "--measure hot_bytes --band 2% --tree tip /a",
            "--measure hot_bytes --set X=1 --tree tip /a",
            "--measure hot_bytes --tree tip /a --set X",
            "--measure hot_bytes --tree tip /a --set =1",
            "--measure hot_bytes --tree tip /a --json",
            "--measure hot_bytes --order pass --tree tip /a",
            "--measure hot_bytes --tree tip /a --order",
            "--read a.txt --order turns",
            "--read a.txt --order passes",
            "--read a.txt --order closed --blocks 2",
            "--read a.txt --order turns --order closed",
            "--read",
            "--read a.txt --measure hot_bytes",
            "--read a.txt --tree tip /a",
            "--read a.txt --blocks 2",
            "--read a.txt --unread 0",
            "--read a.txt --measure hot_bytes --tree tip /a",
        ];
        for line in usage {
            assert_eq!(plan(&words(line)), Err(USAGE.to_string()), "{line:?}");
        }
        assert_eq!(
            plan(&words("--measure hot --tree tip /a")),
            Err("control: no measure named hot".to_string())
        );
        assert_eq!(
            plan(&words(
                "--measure hot_bytes --measure hot_bytes --tree tip /a"
            )),
            Err("control: the measure hot_bytes is named twice".to_string())
        );
        assert_eq!(
            plan(&words("--measure hot_bytes --tree tip /a --tree tip /b")),
            Err("control: two trees share the label tip".to_string())
        );
    }

    #[test]
    fn the_trees_run_unread_and_then_block_by_block_in_turn() {
        let line = "--measure burst_intake --blocks 2 --runs 2 --tree a /a --tree b /b";
        let plan = plan(&words(line)).expect("a plan of two trees");
        let mut order = Vec::new();
        let mut next = 0.0;
        let mut run = |_: usize, tree: &Side| {
            order.push(tree.label.clone());
            next += 1.0;
            Ok(next)
        };
        let (done, failure) = blocks(&plan, 0..1, &mut run, &mut unsampled);
        assert_eq!(failure, None);
        assert_eq!(order.join(" "), "a b a a b b a a b b");
        let expected = [
            block("a", 0, &[3.0, 4.0]),
            block("b", 0, &[5.0, 6.0]),
            block("a", 0, &[7.0, 8.0]),
            block("b", 0, &[9.0, 10.0]),
        ];
        assert_eq!(done, [expected]);
    }

    #[test]
    fn a_failed_run_keeps_the_blocks_completed_before_it() {
        let line = "--measure burst_intake --blocks 3 --runs 2 --tree a /a";
        let plan = plan(&words(line)).expect("a plan of one tree");
        let mut calls = 0.0;
        let mut run = |_: usize, tree: &Side| {
            calls += 1.0;
            if calls < 5.0 {
                Ok(calls)
            } else {
                Err(format!("no reading in {:?}", tree.dir))
            }
        };
        let (done, failure) = blocks(&plan, 0..1, &mut run, &mut unsampled);
        assert_eq!(done, [[block("a", 0, &[2.0, 3.0])]]);
        let line = "tree a: no reading in \"/a\"".to_string();
        assert_eq!(failure, Some((0, line)));
        let mut first = |_: usize, _: &Side| Err("refused".to_string());
        let (done, failure) = blocks(&plan, 0..1, &mut first, &mut unsampled);
        assert_eq!(done, [[]]);
        assert_eq!(failure, Some((0, "tree a: refused".to_string())));
    }

    fn near(found: f64, expected: f64) -> bool {
        (found - expected).abs() < 1e-9
    }

    #[test]
    fn a_summary_counts_the_ordered_pairs_past_each_band_by_direction() {
        let read = [
            block("tip", 0, &[99.0, 100.0, 101.0]),
            block("tip", 0, &[101.0, 101.0]),
            block("tip", 0, &[103.0]),
        ];
        let found = summaries(&read, Better::Higher, &[2.0, 1.0, 0.5]);
        assert_eq!(found.len(), 1);
        let tip = &found[0];
        assert_eq!((tip.tree.as_str(), tip.blocks, tip.pairs), ("tip", 3, 6));
        assert_eq!((tip.least, tip.most), (100.0, 103.0));
        assert_eq!((tip.lowest_run, tip.highest_run), (99.0, 103.0));
        assert_eq!(tip.past, [(2.0, 1, 1), (1.0, 2, 2), (0.5, 3, 3)]);
        assert!(near(tip.mean, 304.0 / 3.0), "{}", tip.mean);
        assert!(near(tip.apart, 3.0), "{}", tip.apart);
        assert!(near(tip.neighbours, 200.0 / 101.0), "{}", tip.neighbours);
        let deviation = 100.0 * (7.0_f64 / 3.0).sqrt() / (304.0 / 3.0);
        assert!(near(tip.deviation, deviation), "{}", tip.deviation);

        let rise = [block("tip", 0, &[100.0]), block("tip", 0, &[102.0])];
        let higher = summaries(&rise, Better::Higher, &[1.98, 2.0]);
        assert_eq!(higher[0].past, [(1.98, 0, 1), (2.0, 0, 0)]);
        let lower = summaries(&rise, Better::Lower, &[1.98, 2.0]);
        assert_eq!(lower[0].past, [(1.98, 1, 0), (2.0, 0, 0)]);
        let one = summaries(&rise[..1], Better::Lower, &[2.0]);
        assert_eq!(
            (one[0].pairs, one[0].deviation, one[0].apart),
            (0, 0.0, 0.0)
        );
        assert_eq!(summaries(&[], Better::Lower, &[2.0]), []);
    }

    #[test]
    fn neighbours_stay_inside_one_call_and_trees_keep_their_first_order() {
        let read = [
            block("b", 0, &[10.0]),
            block("a", 0, &[100.0]),
            block("b", 0, &[11.0]),
            block("a", 1, &[150.0]),
            block("b", 1, &[22.0]),
        ];
        let found = summaries(&read, Better::Higher, &[2.0]);
        let trees: Vec<&str> = found.iter().map(|found| found.tree.as_str()).collect();
        assert_eq!(trees, ["b", "a"]);
        assert!(near(found[0].neighbours, 10.0), "{}", found[0].neighbours);
        assert!(near(found[0].apart, 120.0), "{}", found[0].apart);
        assert_eq!((found[1].neighbours, found[1].apart), (0.0, 50.0));
    }

    #[test]
    fn the_summary_lines_give_each_tree_and_its_level_against_the_first() {
        let read = [
            block("p", 0, &[100.0]),
            block("main0", 0, &[50.0]),
            block("p", 0, &[102.0]),
            block("main0", 0, &[50.0]),
        ];
        let lines = summary_lines(&summaries(&read, Better::Lower, &[2.0, 1.0]));
        let expected = [
            "p: 2 blocks, mean of medians 101.0000, medians 100 to 102, apart at most 2.000%, deviation \
             1.400%, neighbours at most 2.000%, runs 100 to 102",
            "p: 2 ordered pairs, past 2%: 0 worse 0 better, past 1%: 1 worse 1 better",
            "main0: 2 blocks, mean of medians 50.0000, medians 50 to 50, apart at most 0.000%, deviation \
             0.000%, neighbours at most 0.000%, runs 50 to 50",
            "main0: 2 ordered pairs, past 2%: 0 worse 0 better, past 1%: 0 worse 0 better",
            "main0 against p: mean of medians -50.50%",
            "main0 against p block by block: 2 pairs, shifts -50.980% to -50.000%, mean -50.490%, \
             deviation 0.693, past 2%: 0 worse 2 better, past 1%: 0 worse 2 better",
        ];
        assert_eq!(lines, expected);
    }

    #[test]
    fn the_lines_of_a_call_read_back_to_the_same_blocks() {
        let done = [
            block("p", 0, &[2.0, 3.0, 1.0]),
            block("main0", 0, &[5.0, 5.5]),
            block("p", 0, &[2.5]),
            block("p", 0, &[]),
        ];
        let lines = block_lines(&done);
        let expected = [
            "p-1: median 2 min 1 max 3 runs 2 3 1",
            "main0-1: median 5.25 min 5 max 5.5 runs 5 5.5",
            "p-2: median 2.5 min 2.5 max 2.5 runs 2.5",
        ];
        assert_eq!(lines, expected);
        let header =
            "control oldest_pending_age: lower is better, 2 blocks of 3 runs a tree, 1 unread";
        let summary = summary_lines(&summaries(&done[..3], Better::Lower, &[2.0]));
        let report = [vec![header.to_string()], lines, summary]
            .concat()
            .join("\n");
        let read = parse(&[report]).expect("the report reads back");
        assert_eq!(
            read,
            [("oldest_pending_age", Better::Lower, done[..3].to_vec())]
        );
    }

    #[test]
    fn a_read_takes_the_sides_of_sensitivity_reports_as_blocks_of_their_trees() {
        let first = "# a comment line\n\
                     sensitivity burst_intake: higher is better, 5 runs a side in blocks, 0 unread\n\
                     p-1: median 2 min 1 max 3 band +100.00% runs 2 3 1\n\
                     main0-1: median 4 min 4 max 4 shift +100.00% improved within 2% better runs 4 4\n\
                     wide-tree: median 7 min 7 max 7 shift +0.00% same runs 7\n";
        let second = "control burst_intake: higher is better, 1 blocks of 1 runs a tree, 0 unread\n\
                      p-1: median 9 min 9 max 9 runs 9\n\
                      control hot_bytes: lower is better, read from 1 reports\n\
                      x-12: median 1 min 1 max 1 runs 1\n";
        let read = parse(&[first.to_string(), second.to_string()]).expect("both reports read");
        let burst = vec![
            block("p", 0, &[2.0, 3.0, 1.0]),
            block("main0", 0, &[4.0, 4.0]),
            block("wide-tree", 0, &[7.0]),
            block("p", 1, &[9.0]),
        ];
        let expected = [
            ("burst_intake", Better::Higher, burst),
            ("hot_bytes", Better::Lower, vec![block("x", 1, &[1.0])]),
        ];
        assert_eq!(read, expected);
        let refused = [
            (
                "p-1: median 1 min 1 max 1 runs 1\n",
                "report 1 line 1: a block stands ahead of the first header",
            ),
            (
                "control speed: lower\n",
                "report 1 line 1: no measure of that name",
            ),
            (
                "control hot_bytes: lower\na-1: median 1 min 1 max 1 runs 1 inf\n",
                "report 1 line 2: a run is no finite number",
            ),
        ];
        for (report, cause) in refused {
            assert_eq!(
                parse(&[report.to_string()]),
                Err(cause.to_string()),
                "{report:?}"
            );
        }
    }

    fn slot_words(plan: &Plan, measures: std::ops::Range<usize>) -> String {
        let word = |slot: &Slot| {
            let tree = &plan.trees[slot.tree].label;
            let unread = if slot.kept { "" } else { "?" };
            format!("{tree}{}{unread}", slot.measure)
        };
        let words: Vec<String> = slots(plan, measures).iter().map(word).collect();
        words.join(" ")
    }

    #[test]
    fn an_order_sets_the_sequence_of_the_runs() {
        let line = "--measure burst_intake --measure hot_bytes --blocks 2 --runs 2 --tree a /a --tree b /b";
        let mut plan = plan(&words(line)).expect("a plan of two trees");
        assert_eq!(
            slot_words(&plan, 0..2),
            "a0? b0? a0 a0 b0 b0 a0 a0 b0 b0 a1? b1? a1 a1 b1 b1 a1 a1 b1 b1"
        );
        assert_eq!(slot_words(&plan, 1..2), "a1? b1? a1 a1 b1 b1 a1 a1 b1 b1");
        plan.order = Order::Turns;
        assert_eq!(
            slot_words(&plan, 0..2),
            "a0? b0? a0 b0 a0 b0 a0 b0 a0 b0 a1? b1? a1 b1 a1 b1 a1 b1 a1 b1"
        );
        plan.order = Order::Passes;
        assert_eq!(
            slot_words(&plan, 0..2),
            "a0? a1? b0? b1? a0 a0 a1 a1 b0 b0 b1 b1 a0 a0 a1 a1 b0 b0 b1 b1"
        );
        plan.unread = 0;
        assert_eq!(slot_words(&plan, 0..1), "a0 a0 b0 b0 a0 a0 b0 b0");
    }

    #[test]
    fn each_order_fills_the_blocks_of_each_measure_and_tree() {
        let line = "--measure burst_intake --measure hot_bytes --blocks 2 --runs 2 --unread 0 --tree a /a \
                    --tree b /b";
        let mut plan = plan(&words(line)).expect("a plan of two trees");
        let walk = |plan: &Plan, fail_at: f64| {
            let mut next = 0.0;
            let mut run = |measure: usize, _: &Side| {
                next += 1.0;
                if next == fail_at {
                    return Err("refused".to_string());
                }
                Ok(next + [0.0, 100.0][measure])
            };
            blocks(plan, 0..2, &mut run, &mut unsampled)
        };
        plan.order = Order::Turns;
        let (done, failure) = walk(&plan, 0.0);
        assert_eq!(failure, None);
        let first = [
            block("a", 0, &[1.0, 3.0]),
            block("b", 0, &[2.0, 4.0]),
            block("a", 0, &[5.0, 7.0]),
            block("b", 0, &[6.0, 8.0]),
        ];
        let second = [
            block("a", 0, &[109.0, 111.0]),
            block("b", 0, &[110.0, 112.0]),
            block("a", 0, &[113.0, 115.0]),
            block("b", 0, &[114.0, 116.0]),
        ];
        assert_eq!(done, [first, second]);

        plan.order = Order::Passes;
        let (done, failure) = walk(&plan, 0.0);
        assert_eq!(failure, None);
        let first = [
            block("a", 0, &[1.0, 2.0]),
            block("b", 0, &[5.0, 6.0]),
            block("a", 0, &[9.0, 10.0]),
            block("b", 0, &[13.0, 14.0]),
        ];
        let second = [
            block("a", 0, &[103.0, 104.0]),
            block("b", 0, &[107.0, 108.0]),
            block("a", 0, &[111.0, 112.0]),
            block("b", 0, &[115.0, 116.0]),
        ];
        assert_eq!(done, [first.to_vec(), second.to_vec()]);
        let (done, failure) = walk(&plan, 8.0);
        assert_eq!(failure, Some((1, "tree b: refused".to_string())));
        assert_eq!(done, [first[..2].to_vec(), second[..1].to_vec()]);
    }

    #[test]
    fn a_block_takes_the_host_between_its_first_run_and_its_last() {
        let line =
            "--measure burst_intake --blocks 1 --runs 2 --order turns --tree a /a --tree b /b";
        let plan = plan(&words(line)).expect("a plan of two trees");
        let trace = std::cell::RefCell::new(Vec::new());
        let mut run = |_: usize, tree: &Side| {
            trace.borrow_mut().push(format!("run {}", tree.label));
            Ok(1.0)
        };
        let mut sample = |tree: &Side| {
            let mut trace = trace.borrow_mut();
            trace.push(format!("sample {}", tree.label));
            let at = u64::try_from(trace.len()).expect("a short trace");
            Some(Counters {
                at: f64::from(u32::try_from(at).expect("a short trace")),
                started: 100 * at,
                busy: 10 * at,
                ticks: 40 * at,
                volume: (tree.label == "a").then_some((1000 * at, 500 * at)),
            })
        };
        let (done, failure) = blocks(&plan, 0..1, &mut run, &mut sample);
        assert_eq!(failure, None);
        let expected =
            "run a, run b, sample a, run a, sample b, run b, run a, sample a, run b, sample b";
        assert_eq!(trace.borrow().join(", "), expected);
        let host = |seconds: f64, writes: Option<f64>| Host {
            seconds,
            started: 100.0,
            busy: 25.0,
            writes,
            write_ms: writes.map(|_| 0.5),
        };
        let mut first = block("a", 0, &[1.0, 1.0]);
        first.host = Some(host(5.0, Some(1000.0)));
        let mut second = block("b", 0, &[1.0, 1.0]);
        second.host = Some(host(5.0, None));
        assert_eq!(done, [[first, second]]);
    }

    #[test]
    fn a_later_tree_pairs_with_the_first_tree_block_by_block_inside_each_call() {
        let read = [
            block("base", 0, &[100.0]),
            block("head", 0, &[101.5]),
            block("base", 0, &[200.0]),
            block("head", 0, &[199.0]),
            block("base", 0, &[50.0]),
            block("head", 1, &[300.0]),
            block("base", 1, &[300.0]),
            block("head", 1, &[1.0]),
        ];
        let found = summaries(&read, Better::Higher, &[1.0, 0.5]);
        assert_eq!(found[0].against, None);
        let pairs = found[1].against.as_ref().expect("the second tree pairs");
        assert_eq!((pairs.base.as_str(), pairs.pairs), ("base", 3));
        assert!(near(pairs.least, -0.5), "{}", pairs.least);
        assert!(near(pairs.most, 1.5), "{}", pairs.most);
        assert!(near(pairs.mean, 1.0 / 3.0), "{}", pairs.mean);
        let deviation = (((1.5_f64 - 1.0 / 3.0).powi(2)
            + (-0.5_f64 - 1.0 / 3.0).powi(2)
            + (1.0_f64 / 3.0).powi(2))
            / 2.0)
            .sqrt();
        assert!(near(pairs.deviation, deviation), "{}", pairs.deviation);
        assert_eq!(pairs.past, [(1.0, 0, 1), (0.5, 0, 1)]);
        let lower = summaries(&read, Better::Lower, &[1.0, 0.4]);
        let pairs = lower[1].against.as_ref().expect("the second tree pairs");
        assert_eq!(pairs.past, [(1.0, 1, 0), (0.4, 1, 1)]);
    }

    #[test]
    fn a_host_line_stands_below_its_block_and_reads_back() {
        let host = |started: f64| Host {
            seconds: 18.5,
            started,
            busy: 3.25,
            writes: Some(1100.0),
            write_ms: Some(0.98),
        };
        let mut done = [
            block("tip", 0, &[2.0, 3.0]),
            block("tip", 0, &[4.0]),
            block("tip", 0, &[5.0]),
        ];
        done[0].host = Some(host(20.0));
        done[2].host = Some(host(300.0));
        let lines = block_lines(&done);
        let expected = [
            "tip-1: median 2.5 min 2 max 3 runs 2 3",
            "tip-1 host: 18.5 s, 20.0 processes started a second, 3.25% of processors busy, 1100.0 writes \
             a second, 0.980 ms a write",
            "tip-2: median 4 min 4 max 4 runs 4",
            "tip-3: median 5 min 5 max 5 runs 5",
            "tip-3 host: 18.5 s, 300.0 processes started a second, 3.25% of processors busy, 1100.0 writes \
             a second, 0.980 ms a write",
        ];
        assert_eq!(lines, expected);
        let summary = summary_lines(&summaries(&done, Better::Higher, &[2.0]));
        assert_eq!(
            summary[2],
            "tip host: 2 blocks, processes started a second 20.0 to 300.0, percent of processors busy \
             3.25 to 3.25, writes a second 1100.0 to 1100.0, ms a write 0.980 to 0.980"
        );
        let header = "control burst_intake: higher is better, 3 blocks of 2 runs a tree, 0 unread, order \
                      blocks";
        let stray = "other-1 host: 18.5 s, 9.0 processes started a second, 3.25% of processors busy, - \
                     writes a second, - ms a write";
        let report = [
            vec![header.to_string()],
            lines,
            vec![stray.to_string()],
            summary,
        ];
        let read = parse(&[report.concat().join("\n")]).expect("the report reads back");
        assert_eq!(read, [("burst_intake", Better::Higher, done.to_vec())]);
    }

    #[test]
    fn a_closed_call_ends_with_a_block_of_the_first_tree() {
        let line = "--measure burst_intake --measure hot_bytes --blocks 2 --runs 2 --order closed --tree a /a \
                    --tree b /b";
        let mut plan = plan(&words(line)).expect("a closed plan of two trees");
        assert_eq!(plan.order, Order::Closed);
        assert_eq!(
            slot_words(&plan, 0..2),
            "a0? a1? b0? b1? a0 a0 a1 a1 b0 b0 b1 b1 a0 a0 a1 a1 b0 b0 b1 b1 a0 a0 a1 a1"
        );
        plan.unread = 0;
        plan.blocks = 1;
        assert_eq!(slot_words(&plan, 1..2), "a1 a1 b1 b1 a1 a1");
        let mut next = 0.0;
        let mut run = |_: usize, _: &Side| {
            next += 1.0;
            Ok(next)
        };
        let (done, failure) = blocks(&plan, 0..2, &mut run, &mut unsampled);
        assert_eq!(failure, None);
        let first = [
            block("a", 0, &[1.0, 2.0]),
            block("b", 0, &[5.0, 6.0]),
            block("a", 0, &[9.0, 10.0]),
        ];
        let second = [
            block("a", 0, &[3.0, 4.0]),
            block("b", 0, &[7.0, 8.0]),
            block("a", 0, &[11.0, 12.0]),
        ];
        assert_eq!(done, [first, second]);
    }

    fn pass(opening: f64, head: f64, closing: f64) -> Pass {
        Pass {
            opening,
            head,
            closing,
        }
    }

    #[test]
    fn a_pass_reads_its_block_against_the_mean_of_the_two_base_blocks() {
        let read = pass(100.0, 99.0, 102.0);
        assert!(near(read.level(), 101.0), "{}", read.level());
        assert!(near(read.apart(), 200.0 / 101.0), "{}", read.apart());
        assert!(near(read.shift(), -200.0 / 101.0), "{}", read.shift());
        assert_eq!(read.word(Better::Higher, 2.0), "same");
        assert_eq!(read.word(Better::Higher, 1.98), "void");
        let moved = pass(100.0, 98.5, 100.0);
        let words = [
            moved.word(Better::Higher, 1.0),
            moved.word(Better::Lower, 1.0),
            moved.word(Better::Higher, 1.5),
        ];
        assert_eq!(words, ["worse", "better", "same"]);
    }

    #[test]
    fn a_pass_is_void_where_the_two_base_blocks_stand_apart_past_the_band() {
        let started = pass(100.0, 98.2, 98.2);
        assert!(near(started.apart(), 180.0 / 99.1), "{}", started.apart());
        assert_eq!(started.word(Better::Higher, 1.0), "void");
        assert_eq!(started.word(Better::Higher, 2.0), "same");
        let ended = pass(98.2, 98.2, 100.0);
        assert_eq!(ended.word(Better::Higher, 1.0), "void");
        assert_eq!(ended.word(Better::Lower, 1.0), "void");
        let edge = pass(99.5, 100.0, 100.5);
        assert_eq!(
            (edge.apart(), edge.word(Better::Higher, 1.0)),
            (1.0, "same")
        );
        let between = pass(100.0, 98.2, 100.0);
        assert_eq!(between.word(Better::Higher, 1.0), "worse");
    }

    #[test]
    fn a_closed_reading_takes_shared_or_own_base_blocks_call_by_call() {
        let shared = [
            block("base", 0, &[100.0]),
            block("head", 0, &[101.0]),
            block("base", 0, &[102.0]),
            block("head", 0, &[103.0]),
            block("base", 0, &[104.0]),
        ];
        assert_eq!(
            closed(&shared, "base", "head"),
            [pass(100.0, 101.0, 102.0), pass(102.0, 103.0, 104.0)]
        );
        let own = [
            block("base", 1, &[1.0]),
            block("head", 1, &[2.0]),
            block("base", 1, &[3.0]),
            block("base", 1, &[5.0]),
            block("head", 1, &[6.0]),
            block("base", 1, &[7.0]),
        ];
        assert_eq!(
            closed(&own, "base", "head"),
            [pass(1.0, 2.0, 3.0), pass(5.0, 6.0, 7.0)]
        );
        let both = [shared.to_vec(), own.to_vec()].concat();
        let found = closed(&both, "base", "head");
        assert_eq!((found.len(), found[3]), (4, pass(5.0, 6.0, 7.0)));
        assert_eq!(closed(&shared[..4], "base", "head"), []);
        assert_eq!(closed(&shared[..2], "base", "head"), []);
        let mut unread = shared.to_vec();
        unread[2].runs.clear();
        assert_eq!(closed(&unread, "base", "head"), []);
    }

    #[test]
    fn the_closed_lines_give_each_pass_with_its_words_and_read_back() {
        let done = [
            block("a", 0, &[100.0]),
            block("b", 0, &[98.0]),
            block("a", 0, &[100.0]),
            block("b", 0, &[99.0]),
            block("a", 0, &[98.0]),
        ];
        let lines = closed_lines(&done, Better::Higher, &[2.0, 1.0]);
        let expected = [
            "b pass 1: -2.000% against the mean of two blocks of a that stand 0.000% apart, 2%: same, 1%: \
             worse",
            "b pass 2: +0.000% against the mean of two blocks of a that stand 2.020% apart, 2%: void, 1%: \
             void",
            "b against a closed: 2 passes, past 2%: 0 worse 0 better 1 void, past 1%: 1 worse 0 better 1 \
             void",
        ];
        assert_eq!(lines, expected);
        let lower = closed_lines(&done, Better::Lower, &[1.0]);
        assert_eq!(
            lower[2],
            "b against a closed: 2 passes, past 1%: 0 worse 1 better 1 void"
        );
        let header = "control burst_intake: higher is better, 2 blocks of 1 runs a tree, 0 unread, order \
                      closed";
        let summary = summary_lines(&summaries(&done, Better::Higher, &[2.0, 1.0]));
        let report = [
            vec![header.to_string()],
            block_lines(&done),
            summary,
            lines.clone(),
        ];
        let read = parse(&[report.concat().join("\n")]).expect("the report reads back");
        assert_eq!(read, [("burst_intake", Better::Higher, done.to_vec())]);
        assert_eq!(closed_lines(&read[0].2, Better::Higher, &[2.0, 1.0]), lines);
        let one = closed_lines(&done[..1], Better::Higher, &[2.0]);
        assert_eq!(one, Vec::<String>::new());
    }
}
