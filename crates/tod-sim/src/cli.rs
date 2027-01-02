//! The command line of the `tod-sim` binary: a seed list, a seed or a case, and the exit status of a run.
//!
//! `tod-sim --seeds <file>` or `tod-sim --seed <n>`, each with an optional `--case <name>`, runs the named case,
//! or every case of the list, at each seed and writes one report line for each run. A failed run's failure text
//! follows its line.
//!
//! `--bundles <directory>` and `--build <text>` are optional, and each requires the other. With both, each failed
//! run tries to write one bundle file into the directory.
//!
//! `tod-sim vary` is the word of `vary::command`, which writes nothing to `out`.

use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::bundle::Bundles;
use crate::engine::panic_text;
use crate::eval::vary;
use crate::report::{Case, FailureId, duplicate, found, replay, told};
use crate::seed::parse_seed;

/// Every run passed.
pub const PASSED: u8 = 0;
/// A run failed, its case panicked, or a line could not be written.
pub const FAILED: u8 = 1;
/// `tod-sim` returns `REFUSED` if argument or seed-file parsing fails, the case list is empty or contains duplicate
/// names, lookup of the requested `--case` fails, or the `--bundles` path fails directory validation.
pub const REFUSED: u8 = 2;

pub const USAGE: &str = "usage: tod-sim (--seeds <file> | --seed <n>) [--case <name>]";

/// `SEED_FILE_BOUND` limits the entire `--seeds` input, including comments.
pub const SEED_FILE_BOUND: usize = 64 * 1024;

/// Runs the command line `args`, the arguments after the program's name, over `cases`, writes each run's
/// report line to `out`, and returns the exit status: `PASSED`, `FAILED` or `REFUSED`. Where the arguments are
/// refused, `out` holds the reason, its control characters escaped, and `USAGE`, and no case runs. Every seed and case runs, also after a
/// failure. With `--bundles` and `--build`, a failed run can write a bundle file in the `--bundles` directory.
pub fn run(cases: &[Case], args: &[String], out: &mut dyn Write) -> u8 {
    if let [word, args @ ..] = args
        && word == "vary"
    {
        return vary::command(args);
    }
    let (seeds, chosen, bundles) = match plan(cases, args) {
        Ok(plan) => plan,
        Err(reason) => {
            let _ = writeln!(out, "tod-sim: {}\n{USAGE}", escaped(&reason));
            return REFUSED;
        }
    };
    let mut status = PASSED;
    for seed in seeds {
        for case in &chosen {
            if !one(cases, case, seed, bundles.as_ref(), out) {
                status = FAILED;
            }
        }
    }
    status
}

/// Runs one case at one seed; `true` where it passed and its line was written. A panic outside the engine's
/// own catch leaves no report, so its text names the case, the seed, the payload and the replay commands.
fn one(
    cases: &[Case],
    name: &str,
    seed: u64,
    bundles: Option<&Bundles>,
    out: &mut dyn Write,
) -> bool {
    let mut failure = Some(FailureId::Panic);
    let ran = catch_unwind(AssertUnwindSafe(|| {
        let report = found(cases, name, Ok(seed)).inspect_err(|_| failure = None)?;
        failure = report.failure.as_ref().map(|failure| failure.id.clone());
        told(report, out)
    }));
    let text = match ran {
        Ok(Ok(_)) => return true,
        Ok(Err(text)) => text,
        Err(payload) => {
            let said = panic_text(payload);
            format!(
                "tod-sim: case {name} failed at seed {seed}\nfailure: panic: {said}\n\
                 words, digest and decisions: the panic ended the run ahead of its report\n{}",
                replay(name, seed)
            )
        }
    };
    let mut diagnostics = || {
        let _ = out.write_all(text.as_bytes());
        if !text.ends_with('\n') {
            let _ = out.write_all(b"\n");
        }
    };
    if let Some(bundles) = bundles {
        let _ = catch_unwind(AssertUnwindSafe(diagnostics));
        if let Some(failure) = failure
            && let Err(reason) = bundles.write(name, seed, &failure)
        {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                writeln!(out, "tod-sim: bundle {reason}")
            }));
        }
    } else {
        diagnostics();
    }
    false
}

type Plan = (Vec<u64>, Vec<&'static str>, Option<Bundles>);

/// The seed of `--seed`, or the path of `--seeds`, which `plan` reads once the flags and the case list pass.
enum Seeds<'a> {
    One(u64),
    File(&'a str),
}

/// The seeds and the case names that `args` select. The flags and the case list are checked before the seed
/// file is read.
fn plan(cases: &[Case], args: &[String]) -> Result<Plan, String> {
    let mut seeds: Option<Seeds<'_>> = None;
    let mut case: Option<&str> = None;
    let (mut directory, mut build): (Option<&str>, Option<&str>) = (None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        // Each flag takes the next argument as its value; an unknown flag is refused before its value is read.
        let value = args.next().ok_or_else(|| format!("{flag} takes a value"));
        match flag.as_str() {
            "--seed" | "--seeds" if seeds.is_some() => {
                return Err("give one of --seed and --seeds, once".to_owned());
            }
            "--seed" => {
                let value = value?;
                let seed =
                    parse_seed(Some(value)).map_err(|error| format!("--seed {value}: {error}"))?;
                seeds = Some(Seeds::One(seed));
            }
            "--seeds" => seeds = Some(Seeds::File(value?)),
            "--case" if case.is_some() => return Err("give --case once".to_owned()),
            "--case" => case = Some(value?),
            "--bundles" if directory.is_some() => return Err("give --bundles once".to_owned()),
            "--bundles" => directory = Some(value?),
            "--build" if build.is_some() => return Err("give --build once".to_owned()),
            "--build" => build = Some(value?),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let seeds = seeds.ok_or_else(|| "give --seed or --seeds".to_owned())?;
    if cases.is_empty() {
        return Err("the case list is empty".to_owned());
    }
    if let Some(twice) = duplicate(cases) {
        return Err(format!("the list holds two cases named {twice}"));
    }
    let chosen = match case {
        None => cases.iter().map(|case| case.name).collect(),
        Some(name) => {
            let found = cases.iter().find(|case| case.name == name);
            vec![
                found
                    .ok_or_else(|| format!("no case of the list is named {name}"))?
                    .name,
            ]
        }
    };
    let bundles = match (directory, build) {
        (None, None) => None,
        (Some(directory), Some(build)) => Some(Bundles::judged(directory, build, &chosen)?),
        (Some(_), None) => return Err("--bundles needs --build".to_owned()),
        (None, Some(_)) => return Err("--build needs --bundles".to_owned()),
    };
    let seeds = match seeds {
        Seeds::One(seed) => vec![seed],
        Seeds::File(path) => read_seeds(path)?,
    };
    Ok((seeds, chosen, bundles))
}

/// `read_seeds` reads one extra byte to distinguish a file at `SEED_FILE_BOUND` from an oversized file, and its
/// buffer holds at most `SEED_FILE_BOUND + 1` input bytes. Opening a FIFO with no writer blocks.
///
/// # Errors
///
/// Each error includes `path` and the cause: an I/O failure, input exceeding `SEED_FILE_BOUND`, invalid UTF-8,
/// or a `parse_seeds` error.
pub fn read_seeds(path: &str) -> Result<Vec<u64>, String> {
    let file = std::fs::File::open(path).map_err(|error| format!("--seeds {path}: {error}"))?;
    read_seeds_from(path, file)
}

/// `read_seeds_from` reads at most `SEED_FILE_BOUND + 1` bytes from `input`. `path` labels `input` in `--seeds`
/// diagnostics.
pub fn read_seeds_from(path: &str, input: impl Read) -> Result<Vec<u64>, String> {
    let refused = |reason: &dyn std::fmt::Display| format!("--seeds {path}: {reason}");
    let mut bytes = Vec::with_capacity(SEED_FILE_BOUND + 1);
    let limit = SEED_FILE_BOUND as u64 + 1;
    let read = input.take(limit).read_to_end(&mut bytes);
    read.map_err(|error| refused(&error))?;
    if bytes.len() > SEED_FILE_BOUND {
        let reason = format!("the file holds more than {SEED_FILE_BOUND} bytes, its bound");
        return Err(refused(&reason));
    }
    let text = String::from_utf8(bytes).map_err(|error| refused(&error))?;
    parse_seeds(&text).map_err(|error| format!("{path}: {error}"))
}

/// Parses a seed list: one decimal seed a line, then `#` and what the seed found. Blank lines and lines that
/// start with `#` are skipped. Lines end at `\n` or `\r\n`.
///
/// # Errors
///
/// The 1-based line number with the line, its hidden characters escaped, and the reason, for a line that holds a
/// hidden character (a line or paragraph separator, or a control character other than a tab), a line with no
/// comment, a negative value, a value past 64 bits or a value that is not decimal digits; and for a list that
/// holds no seed.
pub fn parse_seeds(text: &str) -> Result<Vec<u64>, String> {
    let mut seeds = Vec::new();
    for (at, line) in text.lines().enumerate() {
        let refused = |reason: &str| format!("line {}: {reason}: {}", at + 1, escaped(line));
        if line.chars().any(|c| hidden(c) && c != '\t') {
            return Err(refused("a line holds no control character"));
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((value, comment)) = trimmed.split_once('#') else {
            return Err(refused("a seed needs a comment after #"));
        };
        if comment.trim().is_empty() {
            return Err(refused("a seed needs a comment after #"));
        }
        let value = value.trim();
        if value.starts_with('-') {
            return Err(refused("a seed is not negative"));
        }
        if !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(refused("a seed is decimal digits"));
        }
        let seed = value
            .parse::<u64>()
            .map_err(|_| refused("a seed fits in 64 bits"))?;
        seeds.push(seed);
    }
    if seeds.is_empty() {
        return Err("the seed list holds no seed".to_owned());
    }
    Ok(seeds)
}

/// A control character, or a line or paragraph separator: a character that a refusal shows escaped.
fn hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// `text` with each hidden character in its escaped form.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::parse_seeds;

    #[test]
    fn a_seed_with_its_comment_parses_and_skipped_lines_stand_beside_it() {
        let text = "# the list\n\n7 # found: sim::i1::case I1.a at 0123abc\n  42#starter\n";
        assert_eq!(parse_seeds(text), Ok(vec![7, 42]));
        let largest = "18446744073709551615 # the largest seed";
        assert_eq!(parse_seeds(largest), Ok(vec![u64::MAX]));
    }

    #[test]
    fn a_refused_line_is_named_with_its_number_and_its_text() {
        let refused = [
            ("7", "line 2: a seed needs a comment after #: 7"),
            ("7 #  ", "line 2: a seed needs a comment after #: 7 #  "),
            (
                "-1 # a value",
                "line 2: a seed is not negative: -1 # a value",
            ),
            (
                "18446744073709551616 # past",
                "line 2: a seed fits in 64 bits: 18446744073709551616 # past",
            ),
            (
                "+7 # signed",
                "line 2: a seed is decimal digits: +7 # signed",
            ),
            ("0x7 # hex", "line 2: a seed is decimal digits: 0x7 # hex"),
            ("7a # word", "line 2: a seed is decimal digits: 7a # word"),
        ];
        for (line, reason) in refused {
            let text = format!("0 # first\n{line}\n9 # last\n");
            assert_eq!(parse_seeds(&text), Err(reason.to_owned()), "{line:?}");
        }
    }

    /// A bare carriage return or another control character is refused with its line, before the line's comment
    /// is read, so no seed hides behind it; a tab and a `\r\n` ending stay accepted.
    #[test]
    fn a_control_character_is_refused_with_its_line_and_its_escaped_text() {
        let text = "# list\r\n1 # one\r\n2\t# two\n";
        assert_eq!(parse_seeds(text), Ok(vec![1, 2]));
        let refused = [
            (
                "0 # first\r9 # hidden\n",
                "line 1: a line holds no control character: 0 # first\\r9 # hidden",
            ),
            (
                "# comment\r9 # hidden\n0 # last\n",
                "line 1: a line holds no control character: # comment\\r9 # hidden",
            ),
            (
                "0 # one\n7 # a\u{1b}[2J\n",
                "line 2: a line holds no control character: 7 # a\\u{1b}[2J",
            ),
            (
                "0 # one\u{2028}7 # two\n",
                "line 1: a line holds no control character: 0 # one\\u{2028}7 # two",
            ),
        ];
        for (text, reason) in refused {
            assert_eq!(parse_seeds(text), Err(reason.to_owned()), "{text:?}");
        }
    }

    #[test]
    fn a_list_that_holds_no_seed_is_refused() {
        assert_eq!(
            parse_seeds("# comments alone\n\n"),
            Err("the seed list holds no seed".to_owned())
        );
    }
}
