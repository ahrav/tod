//! `cargo xtask sensitivity` compares the readings of one measure's bench target across workspaces. A side is
//! a workspace root with the environment its bench runs under, and the first side is the base. A side reads
//! `moved` when every reading for that side is worse than every base reading.
//!
//! `--order turns`, the default, runs the sides in turn and rotates the starting side by one each repeat.
//! `--order blocks` runs each side's repeats as one block, starting with the base. Each side runs `--unread`
//! times ahead of its kept runs, once by default, so its build and its first disk use stay out of the
//! readings. `--within <percent>` labels each comparison `same` when a side's median lies within that percent
//! of the reference median, and `better` or `worse` otherwise. Each side uses the base as its reference;
//! `--chain` also compares each side with the side before it.

use std::fmt::Write as _;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

const USAGE: &str = "usage: cargo xtask sensitivity --measure <measure> [--repeats <n>] [--unread <n>] \
                     [--order turns|blocks] [--within <percent>] [--chain] --side <label> <dir> \
                     [--set <NAME>=<value>]... --side <label> <dir> [--set <NAME>=<value>]...";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Better {
    Higher,
    Lower,
}

/// The directions follow the table of
/// `docs/decisions/2-bench-targets-print-budgets-and-a-budget-only-tightens.md`.
pub const MEASURES: [(&str, Better); 6] = [
    ("burst_intake", Better::Higher),
    ("recovery_throughput", Better::Higher),
    ("oldest_pending_age", Better::Lower),
    ("bytes_per_event", Better::Lower),
    ("hot_bytes", Better::Lower),
    ("cost_per_accepted_report", Better::Lower),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    pub label: String,
    pub dir: PathBuf,
    /// `--set` pairs in command-line order; the bench runs of this side alone see them.
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// The sides run in turn, and the starting side rotates by one each repeat.
    Turns,
    /// Each side's runs form one block, and the blocks follow the order of the sides.
    Blocks,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub measure: &'static str,
    pub better: Better,
    pub repeats: usize,
    /// Each side makes `unread` runs ahead of its kept runs.
    pub unread: usize,
    pub order: Order,
    /// `Some(percent)` labels each comparison `same`, `better`, or `worse` using a `percent` tolerance around
    /// the reference median.
    pub within: Option<f64>,
    /// `true` also compares each side with the side before it.
    pub chain: bool,
    /// `sides[0]` is the base.
    pub sides: Vec<Side>,
}

/// `--repeats` defaults to 5, `--unread` to 1 and `--order` to `turns`, and a `--set` joins the side named
/// last before it.
///
/// # Errors
///
/// `plan` returns `USAGE` for an unknown flag, missing flag arguments, a `--repeats` value that fails to parse
/// as a positive `usize`, an `--unread` value that fails to parse as a `usize`, an `--order` other than
/// `turns` and `blocks`, a `--within` value that fails to parse as a finite number of 0 or more, a `--set`
/// ahead of every side or with an argument lacking `=` or starting with `=`, a missing `--measure`, and fewer
/// than two sides. For a measure outside `MEASURES` or a duplicate side label, `plan` returns an error line
/// naming the offending value.
pub fn plan(args: &[String]) -> Result<Plan, String> {
    let usage = || USAGE.to_string();
    let mut measure = None;
    let mut repeats = 5;
    let mut unread = 1;
    let mut order = Order::Turns;
    let mut within = None;
    let mut chain = false;
    let mut sides: Vec<Side> = Vec::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--measure" => {
                let name = rest.next().ok_or_else(usage)?;
                let row = MEASURES.iter().find(|(known, _)| known == name);
                let unknown = || format!("sensitivity: no measure named {}", name.escape_debug());
                measure = Some(*row.ok_or_else(unknown)?);
            }
            "--repeats" => {
                let count = rest.next().and_then(|count| count.parse::<usize>().ok());
                repeats = count.filter(|&count| count >= 1).ok_or_else(usage)?;
            }
            "--unread" => {
                let count = rest.next().and_then(|count| count.parse::<usize>().ok());
                unread = count.ok_or_else(usage)?;
            }
            "--order" => {
                order = match rest.next().map(String::as_str) {
                    Some("turns") => Order::Turns,
                    Some("blocks") => Order::Blocks,
                    _ => return Err(usage()),
                };
            }
            "--within" => {
                let band = rest.next().and_then(|band| band.parse::<f64>().ok());
                let band = band.filter(|band| band.is_finite() && *band >= 0.0);
                within = Some(band.ok_or_else(usage)?);
            }
            "--chain" => chain = true,
            "--side" => {
                let label = rest.next().ok_or_else(usage)?;
                let dir = rest.next().ok_or_else(usage)?;
                if sides.iter().any(|side| side.label == *label) {
                    let label = label.escape_debug();
                    return Err(format!("sensitivity: two sides share the label {label}"));
                }
                sides.push(Side {
                    label: label.clone(),
                    dir: PathBuf::from(dir),
                    env: Vec::new(),
                });
            }
            "--set" => {
                let pair = rest.next().ok_or_else(usage)?;
                let named = pair.split_once('=').filter(|(name, _)| !name.is_empty());
                let (name, value) = named.ok_or_else(usage)?;
                let side = sides.last_mut().ok_or_else(usage)?;
                side.env.push((name.to_string(), value.to_string()));
            }
            _ => return Err(usage()),
        }
    }
    let (measure, better) = measure.ok_or_else(usage)?;
    if sides.len() < 2 {
        return Err(usage());
    }
    Ok(Plan {
        measure,
        better,
        repeats,
        unread,
        order,
        within,
        chain,
        sides,
    })
}

/// Returns the value of the first line of `output` that reads
/// `tod-measure {"measure": "<measure>", "value": <number>}` with this `measure` and a finite number.
pub fn reading(measure: &str, output: &str) -> Option<f64> {
    let head = format!(r#"tod-measure {{"measure": "{measure}", "value": "#);
    output.lines().find_map(|line| {
        let value = line.strip_prefix(&head)?.strip_suffix('}')?;
        value.parse::<f64>().ok().filter(|value| value.is_finite())
    })
}

/// Calls `run` for each side `plan.unread` times, dropping those readings, and `plan.repeats` times, keeping
/// them. Under `Order::Turns` every unread run comes first, and repeat `r`, counted from 0, starts at side
/// `r % plan.sides.len()` and wraps. Under `Order::Blocks` each side's unread runs and then its kept runs
/// form one block, and the blocks follow the order of `plan.sides`. The result holds each side's kept
/// readings in the order of `plan.sides`.
///
/// # Errors
///
/// `readings` stops at the first failed run and returns `side <label>: <error>`.
pub fn readings(
    plan: &Plan,
    run: &mut dyn FnMut(&Side) -> Result<f64, String>,
) -> Result<Vec<Vec<f64>>, String> {
    let mut read = |side: &Side| run(side).map_err(|error| format!("side {}: {error}", side.label));
    let count = plan.sides.len();
    let mut kept = vec![Vec::with_capacity(plan.repeats); count];
    match plan.order {
        Order::Turns => {
            for side in &plan.sides {
                for _ in 0..plan.unread {
                    read(side)?;
                }
            }
            for repeat in 0..plan.repeats {
                for turn in 0..count {
                    let at = (repeat + turn) % count;
                    kept[at].push(read(&plan.sides[at])?);
                }
            }
        }
        Order::Blocks => {
            for (side, kept) in plan.sides.iter().zip(&mut kept) {
                for _ in 0..plan.unread {
                    read(side)?;
                }
                for _ in 0..plan.repeats {
                    kept.push(read(side)?);
                }
            }
        }
    }
    Ok(kept)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub median: f64,
    pub min: f64,
    pub max: f64,
}

/// Returns `None` for an empty slice. The median of an even count is the mean of its two middle values.
pub fn spread(values: &[f64]) -> Option<Spread> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let (min, max) = (*sorted.first()?, *sorted.last()?);
    let middle = sorted.len() / 2;
    let median = if sorted.len() % 2 == 1 {
        sorted[middle]
    } else {
        f64::midpoint(sorted[middle - 1], sorted[middle])
    };
    Some(Spread { median, min, max })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Moved,
    Improved,
    Same,
    Unclear,
}

impl Verdict {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Moved => "moved",
            Self::Improved => "improved",
            Self::Same => "same",
            Self::Unclear => "unclear",
        }
    }
}

/// `Moved` when every reading of `side` is worse than every reading of `base`, `Improved` when every reading
/// is better, `Same` when the median of `side` lies from `base.min` to `base.max`, both included, and
/// `Unclear` otherwise.
pub fn verdict(base: &Spread, side: &Spread, better: Better) -> Verdict {
    let (below, above) = (side.max < base.min, side.min > base.max);
    let (worse, improved) = match better {
        Better::Higher => (below, above),
        Better::Lower => (above, below),
    };
    if worse {
        Verdict::Moved
    } else if improved {
        Verdict::Improved
    } else if (base.min..=base.max).contains(&side.median) {
        Verdict::Same
    } else {
        Verdict::Unclear
    }
}

fn percent(part: f64, whole: f64) -> String {
    let share = 100.0 * part / whole;
    if share.is_finite() {
        format!("{share:+.2}%")
    } else {
        "n/a".to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Banded {
    Same,
    Better,
    Worse,
}

impl Banded {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Better => "better",
            Self::Worse => "worse",
        }
    }
}

/// `banded` returns `Same` when `after` differs from `before` by at most `band` percent of the magnitude of
/// `before`. Beyond the band a rise is `Better` under `Better::Higher` and `Worse` under `Better::Lower`, and
/// a fall is the reverse. Any change from a `before` of 0 lies beyond every finite band.
pub fn banded(before: f64, after: f64, better: Better, band: f64) -> Banded {
    let moved = after - before;
    if moved == 0.0 || (100.0 * moved / before).abs() <= band {
        Banded::Same
    } else if (moved > 0.0) == (better == Better::Higher) {
        Banded::Better
    } else {
        Banded::Worse
    }
}

fn compared(plan: &Plan, earlier: &Spread, later: &Spread) -> String {
    let shift = percent(later.median - earlier.median, earlier.median);
    let mut text = format!("{shift} {}", verdict(earlier, later, plan.better).word());
    if let Some(band) = plan.within {
        let word = banded(earlier.median, later.median, plan.better, band).word();
        let _ = write!(text, " within {band}% {word}");
    }
    text
}

/// The header reports `plan.measure`, the preferred direction, and `plan.repeats` runs per side. Each further
/// line is one side in the order of `plan.sides`. The base prints `band`, `100 * (max - min) / median`. Each
/// other side prints `shift`, `100 * (median - base.median) / base.median`, and its verdict word. A percentage
/// that is not finite prints as `n/a`.
///
/// # Errors
///
/// `lines` returns `side <label> holds no reading` for the first side with an empty list.
pub fn lines(plan: &Plan, readings: &[Vec<f64>]) -> Result<Vec<String>, String> {
    let direction = match plan.better {
        Better::Higher => "higher",
        Better::Lower => "lower",
    };
    let order = match plan.order {
        Order::Turns => "in turn",
        Order::Blocks => "in blocks",
    };
    let mut out = vec![format!(
        "sensitivity {}: {direction} is better, {} runs a side {order}, {} unread",
        plan.measure, plan.repeats, plan.unread
    )];
    let mut seen: Vec<Spread> = Vec::with_capacity(plan.sides.len());
    for (side, values) in plan.sides.iter().zip(readings) {
        let label = &side.label;
        let found = spread(values).ok_or_else(|| format!("side {label} holds no reading"))?;
        let Spread { median, min, max } = found;
        let mut text = match seen.first() {
            None => format!("band {}", percent(max - min, median)),
            Some(base) => format!("shift {}", compared(plan, base, &found)),
        };
        if let Some(before) = seen.last().filter(|_| plan.chain) {
            let _ = write!(text, " step {}", compared(plan, before, &found));
        }
        seen.push(found);
        let runs: Vec<String> = values.iter().map(f64::to_string).collect();
        out.push(format!(
            "{label}: median {median} min {min} max {max} {text} runs {}",
            runs.join(" ")
        ));
    }
    Ok(out)
}

pub(crate) fn bench(measure: &str, side: &Side) -> Result<f64, String> {
    let output = Command::new("cargo")
        .args(["bench", "-p", "tod", "--bench", measure])
        .current_dir(&side.dir)
        .envs(side.env.iter().map(|(name, value)| (name, value)))
        .output()
        .map_err(|error| format!("start cargo in {:?}: {error}", side.dir))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr.lines().last().unwrap_or_default();
        return Err(format!("cargo bench ended with {}: {last}", output.status));
    }
    reading(measure, &stdout)
        .ok_or_else(|| "the bench printed no reading of the measure".to_string())
}

/// `main` returns 2 for a refused command line, 1 where a bench run fails or prints no reading, and 0 after
/// printing the report to standard output. `main` writes each reading to standard error as it arrives.
pub fn main(args: &[String]) -> u8 {
    let plan = match plan(args) {
        Ok(plan) => plan,
        Err(refusal) => {
            let _ = writeln!(std::io::stderr(), "{refusal}");
            return 2;
        }
    };
    let mut run = |side: &Side| {
        let value = bench(plan.measure, side)?;
        let _ = writeln!(
            std::io::stderr(),
            "sensitivity: {} read {value}",
            side.label
        );
        Ok(value)
    };
    match readings(&plan, &mut run).and_then(|readings| lines(&plan, &readings)) {
        Ok(lines) => {
            for line in lines {
                let _ = writeln!(std::io::stdout(), "{line}");
            }
            0
        }
        Err(failure) => {
            let _ = writeln!(std::io::stderr(), "sensitivity: {failure}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        Banded, Better, MEASURES, Order, Plan, Side, Spread, USAGE, Verdict, banded, lines, plan,
        reading, readings, spread, verdict,
    };

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    fn side(label: &str, dir: &str, env: &[(&str, &str)]) -> Side {
        Side {
            label: label.to_string(),
            dir: PathBuf::from(dir),
            env: env
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        }
    }

    fn two(measure: &'static str, better: Better, repeats: usize) -> Plan {
        Plan {
            measure,
            better,
            repeats,
            unread: 1,
            order: Order::Turns,
            within: None,
            chain: false,
            sides: vec![side("base", "a", &[]), side("slow", "b", &[])],
        }
    }

    #[test]
    fn the_table_names_each_bench_target_of_the_package_once() {
        let manifest = include_str!("../../tod/Cargo.toml");
        let mut targets: Vec<&str> = manifest
            .split("[[bench]]\n")
            .skip(1)
            .map(|table| {
                let name = table
                    .lines()
                    .next()
                    .expect("a bench table has a first line");
                name.strip_prefix("name = \"")
                    .and_then(|name| name.strip_suffix('"'))
                    .expect("a bench table opens with its name")
            })
            .collect();
        let mut known: Vec<&str> = MEASURES.iter().map(|(name, _)| *name).collect();
        targets.sort_unstable();
        known.sort_unstable();
        assert_eq!(known, targets);
    }

    #[test]
    fn a_command_line_gives_its_plan() {
        let line = "--measure recovery_throughput --repeats 3 --side base /a --side slow /b --set X=1 \
                    --set Y=a=b --side slower /b --set X=";
        let expected = Plan {
            measure: "recovery_throughput",
            better: Better::Higher,
            repeats: 3,
            unread: 1,
            order: Order::Turns,
            within: None,
            chain: false,
            sides: vec![
                side("base", "/a", &[]),
                side("slow", "/b", &[("X", "1"), ("Y", "a=b")]),
                side("slower", "/b", &[("X", "")]),
            ],
        };
        assert_eq!(plan(&words(line)), Ok(expected));
        let short = plan(&words("--measure hot_bytes --side base /a --side slow /b"));
        let short = short.expect("a plan without --repeats");
        assert_eq!((short.repeats, short.better), (5, Better::Lower));
        let line = "--measure hot_bytes --order blocks --unread 0 --within 2.5 --chain --side base /a \
                    --side slow /b --order turns --order blocks";
        let blocks = plan(&words(line)).expect("a plan in blocks");
        assert_eq!((blocks.order, blocks.unread), (Order::Blocks, 0));
        assert_eq!((blocks.within, blocks.chain), (Some(2.5), true));
        let zero = plan(&words(
            "--measure hot_bytes --within 0 --side base /a --side slow /b",
        ));
        assert_eq!(zero.expect("a band of 0").within, Some(0.0));
    }

    #[test]
    fn a_refused_command_line_names_its_cause() {
        let usage = [
            "",
            "--measure hot_bytes",
            "--measure hot_bytes --side base /a",
            "--side base /a --side slow /b",
            "--measure hot_bytes --side base /a --side slow",
            "--measure hot_bytes --repeats 0 --side base /a --side slow /b",
            "--measure hot_bytes --repeats two --side base /a --side slow /b",
            "--measure hot_bytes --set X=1 --side base /a --side slow /b",
            "--measure hot_bytes --side base /a --set X --side slow /b",
            "--measure hot_bytes --side base /a --set =1 --side slow /b",
            "--measure hot_bytes --side base /a --side slow /b --json",
            "--measure hot_bytes --unread -1 --side base /a --side slow /b",
            "--measure hot_bytes --unread --side base /a --side slow /b",
            "--measure hot_bytes --order block --side base /a --side slow /b",
            "--measure hot_bytes --side base /a --side slow /b --order",
            "--measure hot_bytes --within -0.5 --side base /a --side slow /b",
            "--measure hot_bytes --within inf --side base /a --side slow /b",
            "--measure hot_bytes --within NaN --side base /a --side slow /b",
            "--measure hot_bytes --within 2% --side base /a --side slow /b",
            "--measure hot_bytes --side base /a --side slow /b --within",
            "--measure",
        ];
        for line in usage {
            assert_eq!(plan(&words(line)), Err(USAGE.to_string()), "{line:?}");
        }
        assert_eq!(
            plan(&words("--measure hot --side base /a --side slow /b")),
            Err("sensitivity: no measure named hot".to_string())
        );
        assert_eq!(
            plan(&words("--measure hot_bytes --side base /a --side base /b")),
            Err("sensitivity: two sides share the label base".to_string())
        );
    }

    #[test]
    fn a_reading_is_the_measure_s_own_line() {
        let output = "warning: unused\n\
                      tod-measure {\"measure\": \"hot_bytes\", \"value\": 382857216}\n\
                      tod-measure {\"measure\": \"bytes_per_event\", \"value\": 3828.57216}\n\
                      tod-measure {\"measure\": \"bytes_per_event\", \"value\": 7}\n";
        assert_eq!(reading("bytes_per_event", output), Some(3828.57216));
        assert_eq!(reading("hot_bytes", output), Some(382_857_216.0));
        assert_eq!(reading("burst_intake", output), None);
        let refused = [
            "tod-measure {\"measure\": \"hot_bytes\", \"value\": }",
            "tod-measure {\"measure\": \"hot_bytes\", \"value\": inf}",
            "tod-measure {\"measure\": \"hot_bytes\", \"value\": NaN}",
            "tod-measure {\"measure\": \"hot_bytes\", \"value\": 12",
            "tod-measure {\"measure\": \"hot_bytes\", \"value\": 12} ",
            " tod-measure {\"measure\": \"hot_bytes\", \"value\": 12}",
            "tod-measure {\"measure\":\"hot_bytes\",\"value\":12}",
        ];
        for line in refused {
            assert_eq!(reading("hot_bytes", line), None, "{line:?}");
        }
    }

    #[test]
    fn the_sides_run_once_unread_and_then_in_turn() {
        let mut plan = two("burst_intake", Better::Higher, 3);
        plan.sides.push(side("slower", "c", &[]));
        let mut order = Vec::new();
        let mut next = 0.0;
        let mut run = |side: &Side| {
            order.push(side.label.clone());
            next += 1.0;
            Ok(next)
        };
        let kept = readings(&plan, &mut run).expect("every run reads");
        let expected = "base slow slower base slow slower slow slower base slower base slow";
        assert_eq!(order.join(" "), expected);
        assert_eq!(
            kept,
            vec![
                vec![4.0, 9.0, 11.0],
                vec![5.0, 7.0, 12.0],
                vec![6.0, 8.0, 10.0]
            ]
        );
    }

    #[test]
    fn the_sides_run_in_blocks_with_their_unread_runs_ahead() {
        let mut plan = two("burst_intake", Better::Higher, 2);
        plan.sides.push(side("slower", "c", &[]));
        plan.order = Order::Blocks;
        let mut order = Vec::new();
        let mut next = 0.0;
        let mut run = |side: &Side| {
            order.push(side.label.clone());
            next += 1.0;
            Ok(next)
        };
        let kept = readings(&plan, &mut run).expect("every run reads");
        let expected = "base base base slow slow slow slower slower slower";
        assert_eq!(order.join(" "), expected);
        assert_eq!(kept, vec![vec![2.0, 3.0], vec![5.0, 6.0], vec![8.0, 9.0]]);
        plan.unread = 0;
        let mut count = 0.0;
        let mut bare = |_: &Side| {
            count += 1.0;
            Ok(count)
        };
        let kept = readings(&plan, &mut bare).expect("every run reads");
        assert_eq!(kept, vec![vec![1.0, 2.0], vec![3.0, 4.0], vec![5.0, 6.0]]);
        plan.order = Order::Turns;
        let mut count = 0.0;
        let mut bare = |_: &Side| {
            count += 1.0;
            Ok(count)
        };
        let kept = readings(&plan, &mut bare).expect("every run reads");
        assert_eq!(kept, vec![vec![1.0, 6.0], vec![2.0, 4.0], vec![3.0, 5.0]]);
    }

    #[test]
    fn a_failed_run_ends_the_readings_with_its_side() {
        let plan = two("burst_intake", Better::Higher, 2);
        let mut calls = 0;
        let mut run = |side: &Side| {
            calls += 1;
            if calls == 4 {
                Err(format!("no reading in {:?}", side.dir))
            } else {
                Ok(1.0)
            }
        };
        assert_eq!(
            readings(&plan, &mut run),
            Err("side slow: no reading in \"b\"".to_string())
        );
        assert_eq!(calls, 4);
        let mut first = |_: &Side| Err("refused".to_string());
        assert_eq!(
            readings(&plan, &mut first),
            Err("side base: refused".to_string())
        );
    }

    fn of(values: &[f64]) -> Spread {
        spread(values).expect("the list holds a reading")
    }

    #[test]
    fn a_spread_is_the_median_and_the_range() {
        assert_eq!(spread(&[]), None);
        let odd = Spread {
            median: 3.0,
            min: 1.0,
            max: 9.0,
        };
        assert_eq!(of(&[9.0, 1.0, 3.0]), odd);
        let even = Spread {
            median: 2.5,
            min: 1.0,
            max: 4.0,
        };
        assert_eq!(of(&[4.0, 1.0, 3.0, 2.0]), even);
        let one = Spread {
            median: 7.0,
            min: 7.0,
            max: 7.0,
        };
        assert_eq!(of(&[7.0]), one);
    }

    #[test]
    fn a_verdict_follows_the_measure_s_direction() {
        let base = of(&[100.0, 101.0, 102.0]);
        let cases = [
            (&[97.0, 98.0, 99.0][..], Verdict::Moved, Verdict::Improved),
            (
                &[103.0, 104.0, 105.0][..],
                Verdict::Improved,
                Verdict::Moved,
            ),
            (&[99.0, 100.5, 104.0][..], Verdict::Same, Verdict::Same),
            (&[100.0, 102.0, 102.0][..], Verdict::Same, Verdict::Same),
            (&[98.0, 99.0, 100.0][..], Verdict::Unclear, Verdict::Unclear),
            (
                &[102.0, 103.0, 104.0][..],
                Verdict::Unclear,
                Verdict::Unclear,
            ),
        ];
        for (values, higher, lower) in cases {
            let side = of(values);
            assert_eq!(verdict(&base, &side, Better::Higher), higher, "{values:?}");
            assert_eq!(verdict(&base, &side, Better::Lower), lower, "{values:?}");
        }
        let fixed = of(&[64.0, 64.0]);
        assert_eq!(verdict(&fixed, &fixed, Better::Lower), Verdict::Same);
        let grown = of(&[65.0, 65.0]);
        assert_eq!(verdict(&fixed, &grown, Better::Lower), Verdict::Moved);
    }

    #[test]
    fn a_band_reads_same_up_to_its_bound_and_follows_the_direction_beyond_it() {
        let cases = [
            (100.0, 98.0, Banded::Same, Banded::Same),
            (100.0, 102.0, Banded::Same, Banded::Same),
            (100.0, 97.99, Banded::Worse, Banded::Better),
            (100.0, 102.01, Banded::Better, Banded::Worse),
            (-100.0, -102.01, Banded::Worse, Banded::Better),
            (0.0, 0.0, Banded::Same, Banded::Same),
            (0.0, 0.001, Banded::Better, Banded::Worse),
            (0.0, -0.001, Banded::Worse, Banded::Better),
        ];
        for (before, after, higher, lower) in cases {
            let pair = (before, after);
            assert_eq!(
                banded(before, after, Better::Higher, 2.0),
                higher,
                "{pair:?}"
            );
            assert_eq!(banded(before, after, Better::Lower, 2.0), lower, "{pair:?}");
        }
        assert_eq!(banded(64.0, 64.0, Better::Lower, 0.0), Banded::Same);
        assert_eq!(banded(64.0, 64.5, Better::Lower, 0.0), Banded::Worse);
        let words = [Banded::Same, Banded::Better, Banded::Worse].map(Banded::word);
        assert_eq!(words, ["same", "better", "worse"]);
    }

    #[test]
    fn a_chain_reads_each_step_inside_the_band_and_the_whole_row_beyond_it() {
        let mut plan = two("oldest_pending_age", Better::Lower, 3);
        plan.sides.push(side("slower", "c", &[]));
        plan.sides.push(side("slowest", "d", &[]));
        plan.order = Order::Blocks;
        plan.unread = 0;
        plan.within = Some(2.0);
        plan.chain = true;
        let kept = [
            vec![2.0, 2.0, 2.0],
            vec![2.03, 2.03, 2.03],
            vec![2.06, 2.06, 2.06],
            vec![2.0, 2.09, 2.09],
        ];
        let expected = [
            "sensitivity oldest_pending_age: lower is better, 3 runs a side in blocks, 0 unread",
            "base: median 2 min 2 max 2 band +0.00% runs 2 2 2",
            "slow: median 2.03 min 2.03 max 2.03 shift +1.50% moved within 2% same step +1.50% moved \
             within 2% same runs 2.03 2.03 2.03",
            "slower: median 2.06 min 2.06 max 2.06 shift +3.00% moved within 2% worse step +1.48% moved \
             within 2% same runs 2.06 2.06 2.06",
            "slowest: median 2.09 min 2 max 2.09 shift +4.50% unclear within 2% worse step +1.46% unclear \
             within 2% same runs 2 2.09 2.09",
        ];
        assert_eq!(
            lines(&plan, &kept),
            Ok(expected.map(str::to_string).to_vec())
        );
        plan.chain = false;
        plan.within = Some(0.5);
        let printed = lines(&plan, &kept).expect("each side holds a reading");
        assert_eq!(
            printed[2],
            "slow: median 2.03 min 2.03 max 2.03 shift +1.50% moved within 0.5% worse runs 2.03 2.03 2.03"
        );
    }

    #[test]
    fn the_lines_give_the_band_and_each_shift() {
        let mut plan = two("oldest_pending_age", Better::Lower, 3);
        plan.sides.push(side("same", "c", &[]));
        let kept = [
            vec![2.0, 2.02, 1.98],
            vec![2.2, 2.1, 2.3],
            vec![2.0, 2.0, 2.05],
        ];
        let expected = [
            "sensitivity oldest_pending_age: lower is better, 3 runs a side in turn, 1 unread",
            "base: median 2 min 1.98 max 2.02 band +2.00% runs 2 2.02 1.98",
            "slow: median 2.2 min 2.1 max 2.3 shift +10.00% moved runs 2.2 2.1 2.3",
            "same: median 2 min 2 max 2.05 shift +0.00% same runs 2 2 2.05",
        ];
        assert_eq!(
            lines(&plan, &kept),
            Ok(expected.map(str::to_string).to_vec())
        );
        let empty = [vec![1.0], Vec::new()];
        assert_eq!(
            lines(&plan, &empty),
            Err("side slow holds no reading".to_string())
        );
        let zero = [vec![0.0], vec![1.0], vec![0.0]];
        let printed = lines(&plan, &zero).expect("each side holds a reading");
        assert_eq!(
            printed[1..],
            [
                "base: median 0 min 0 max 0 band n/a runs 0",
                "slow: median 1 min 1 max 1 shift n/a moved runs 1",
                "same: median 0 min 0 max 0 shift n/a same runs 0",
            ]
        );
    }
}
