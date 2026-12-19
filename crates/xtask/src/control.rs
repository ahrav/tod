//! `cargo xtask control` measures benchmark variation across repeated runs of an unchanged workspace.
//!
//! A tree is a workspace root with the environment its bench runs under. A block is `--runs` runs of one
//! tree, and its reading is the median of those runs. A call runs `--blocks` blocks of each tree, block by
//! block in the order of the trees. Each tree runs `--unread` times ahead of the first block of each measure.
//!
//! An ordered pair draws both blocks from the same tree. Its shift is the percent change from the first
//! block's median to the second's. For each tree the report counts the ordered pairs whose shift exceeds each
//! `--band`, split into `worse` and `better` by the measure's direction.
//!
//! `--read <file>` takes the blocks from reports printed by this command or by `cargo xtask sensitivity`.
//! A side labelled `<tree>-<number>` is a block of `<tree>`, each file is one call, and the header line of a
//! report names the measure of the blocks below it.

use std::io::Write;
use std::path::PathBuf;

use crate::sensitivity::{Banded, Better, MEASURES, Side, banded, bench, spread};

const USAGE: &str = "usage: cargo xtask control --measure <measure>... [--blocks <n>] [--runs <n>] \
                     [--unread <n>] [--band <percent>]... --tree <label> <dir> [--set <NAME>=<value>]... \
                     [--tree <label> <dir> [--set <NAME>=<value>]...]...\n       cargo xtask control \
                     [--band <percent>]... --read <file>...";

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// `measures` is empty in read mode.
    pub measures: Vec<(&'static str, Better)>,
    pub blocks: usize,
    pub runs: usize,
    pub unread: usize,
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
/// preceding `--tree`. Read mode accepts only `--read` and `--band`.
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
}

/// Calls `run` for each tree `plan.unread` times, dropping those readings. Then `plan.blocks` times, in the
/// order of `plan.trees`, each tree runs one block of `plan.runs` kept readings.
///
/// A failed run ends the walk. The result then holds the blocks completed before it and the line
/// `tree <label>: <error>`.
pub fn blocks(
    plan: &Plan,
    run: &mut dyn FnMut(&Side) -> Result<f64, String>,
) -> (Vec<Block>, Option<String>) {
    let mut done = Vec::with_capacity(plan.blocks * plan.trees.len());
    let mut walk = || -> Result<(), String> {
        let mut read =
            |tree: &Side| run(tree).map_err(|error| format!("tree {}: {error}", tree.label));
        for tree in &plan.trees {
            for _ in 0..plan.unread {
                read(tree)?;
            }
        }
        for _ in 0..plan.blocks {
            for tree in &plan.trees {
                let runs = (0..plan.runs).map(|_| read(tree));
                let runs = runs.collect::<Result<Vec<f64>, String>>()?;
                done.push(Block {
                    tree: tree.label.clone(),
                    call: 0,
                    runs,
                });
            }
        }
        Ok(())
    };
    let failure = walk().err();
    (done, failure)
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
}

fn shift(before: f64, after: f64) -> f64 {
    100.0 * (after - before) / before
}

/// Returns one summary per tree, in the order each tree first appears in `blocks`.
pub fn summaries(blocks: &[Block], better: Better, bands: &[f64]) -> Vec<Summary> {
    let mut trees: Vec<&str> = Vec::new();
    for block in blocks {
        if !trees.contains(&block.tree.as_str()) {
            trees.push(&block.tree);
        }
    }
    let summary = |tree: &str| {
        let own = blocks.iter().filter(|block| block.tree == tree);
        let read: Vec<(usize, _)> = own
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
                for (band, worse, improved) in &mut past {
                    match banded(*before, *after, better, *band) {
                        Banded::Worse => *worse += 1,
                        Banded::Better => *improved += 1,
                        Banded::Same => {}
                    }
                }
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
        }
    };
    trees.into_iter().map(summary).collect()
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
        if let Some(first) = summaries.first().filter(|first| first.tree != *tree) {
            let moved = shift(first.mean, found.mean);
            out.push(format!(
                "{tree} against {}: mean of medians {moved:+.2}%",
                first.tree
            ));
        }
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
            let numbered = label.rsplit_once('-').filter(|(tree, number)| {
                !tree.is_empty() && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
            });
            let tree = numbered.map_or(label, |(tree, _)| tree).to_string();
            let current =
                current.ok_or_else(|| refuse("a block stands ahead of the first header"))?;
            read[current].2.push(Block { tree, call, runs });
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
    for (measure, better) in &plan.measures {
        print(&[format!(
            "control {measure}: {} is better, {} blocks of {} runs a tree, {} unread",
            direction(*better),
            plan.blocks,
            plan.runs,
            plan.unread
        )]);
        let mut read = |tree: &Side| {
            let value = bench(measure, tree)?;
            let _ = writeln!(std::io::stderr(), "control: {} read {value}", tree.label);
            Ok(value)
        };
        let (done, failure) = blocks(plan, &mut read);
        print(&block_lines(&done));
        print(&summary_lines(&summaries(&done, *better, &plan.bands)));
        if let Some(failure) = failure {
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

    use super::{Block, Plan, USAGE, block_lines, blocks, parse, plan, summaries, summary_lines};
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
        }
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
        assert_eq!(short.bands, [2.0]);
        let read = plan(&words("--band 0 --read a.txt --read b.txt")).expect("a plan that reads");
        assert_eq!(read.read, [PathBuf::from("a.txt"), PathBuf::from("b.txt")]);
        assert_eq!((read.measures.len(), read.trees.len()), (0, 0));
        assert_eq!(read.bands, [0.0]);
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
        let mut run = |tree: &Side| {
            order.push(tree.label.clone());
            next += 1.0;
            Ok(next)
        };
        let (done, failure) = blocks(&plan, &mut run);
        assert_eq!(failure, None);
        assert_eq!(order.join(" "), "a b a a b b a a b b");
        let expected = [
            block("a", 0, &[3.0, 4.0]),
            block("b", 0, &[5.0, 6.0]),
            block("a", 0, &[7.0, 8.0]),
            block("b", 0, &[9.0, 10.0]),
        ];
        assert_eq!(done, expected);
    }

    #[test]
    fn a_failed_run_keeps_the_blocks_completed_before_it() {
        let line = "--measure burst_intake --blocks 3 --runs 2 --tree a /a";
        let plan = plan(&words(line)).expect("a plan of one tree");
        let mut calls = 0.0;
        let mut run = |tree: &Side| {
            calls += 1.0;
            if calls < 5.0 {
                Ok(calls)
            } else {
                Err(format!("no reading in {:?}", tree.dir))
            }
        };
        let (done, failure) = blocks(&plan, &mut run);
        assert_eq!(done, [block("a", 0, &[2.0, 3.0])]);
        assert_eq!(failure, Some("tree a: no reading in \"/a\"".to_string()));
        let mut first = |_: &Side| Err("refused".to_string());
        let (done, failure) = blocks(&plan, &mut first);
        assert_eq!(done, []);
        assert_eq!(failure, Some("tree a: refused".to_string()));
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
}
