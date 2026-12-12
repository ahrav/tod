//! What belongs to the tool `kani`: its command and probe, its version lines, the scoping table's text rule
//! and the reader that turns one captured run into a verdict.

use crate::formal::Verdict;

/// The probe of a Kani lane's tools, run as `cargo kani --version` at the root.
pub const PROBE: [&str; 2] = ["kani", "--version"];

/// The command of a harness: the judge's bare command, run as `cargo kani --harness <name>` at the root.
pub fn command(harness: &str) -> [&str; 3] {
    ["kani", "--harness", harness]
}

/// The start of a tool's version line in the probe's standard output.
pub fn version_line_start(tool: &str) -> Option<&'static str> {
    match tool {
        "kani" => Some("Kani Rust Verifier "),
        "cbmc" => Some("CBMC "),
        _ => None,
    }
}

/// The root manifest's path and the core's, from the root.
pub const ROOT_MANIFEST: &str = "Cargo.toml";
pub const CORE_MANIFEST: &str = "crates/tod-core/Cargo.toml";

/// Decision 2's text rule over the two manifests: the cause of rule 1 at the first line that breaks it.
///
/// In the root manifest a line that holds `kani` is the header `[workspace.metadata.kani.flags]`, followed by
/// `package = ["tod-core"]` and then by a blank line, a table header or the file's end; in the core's manifest
/// such a line starts with the key `unexpected_cfgs`.
pub fn table_cause(root: &str, core: &str) -> Option<String> {
    let cause = |path: &str, index: usize| Some(format!("kani table: {path} line {}", index + 1));
    let lines: Vec<&str> = root.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if !line.contains("kani") {
            continue;
        }
        if *line != "[workspace.metadata.kani.flags]" {
            return cause(ROOT_MANIFEST, i);
        }
        if lines.get(i + 1) != Some(&"package = [\"tod-core\"]") {
            return cause(ROOT_MANIFEST, i + 1);
        }
        if let Some(next) = lines.get(i + 2)
            && !(next.trim().is_empty() || next.starts_with('['))
        {
            return cause(ROOT_MANIFEST, i + 2);
        }
    }
    core.lines()
        .position(|line| {
            line.contains("kani")
                && !(line.starts_with("unexpected_cfgs ") || line.starts_with("unexpected_cfgs="))
        })
        .and_then(|i| cause(CORE_MANIFEST, i))
}

/// Decision 10's reader of one captured run, rules 5 to 12: the pinned cover count, the exit status (`None`
/// where the command did not start or a signal ended it) and the two streams give the verdict.
pub fn verdict(covers: u32, exit: Option<i32>, out: &str, err: &str) -> Verdict {
    let lines: Vec<&str> = out.lines().collect();
    if let Some(line) = lines
        .iter()
        .find(|l| l.starts_with("CBMC appears to have run out of memory"))
    {
        let upto = line.split('.').next().unwrap_or(line);
        return Verdict::Unrun(upto.to_string());
    }
    let incomplete = || {
        let n = exit.map_or_else(|| "none".to_string(), |n| n.to_string());
        Verdict::Unrun(format!("no complete run, exit {n}"))
    };
    let summaries: Vec<&&str> = lines
        .iter()
        .filter(|l| l.starts_with("Complete - "))
        .collect();
    let Some((v, f, t)) = (match summaries.as_slice() {
        [one] => summary(one),
        _ => None,
    }) else {
        return incomplete();
    };
    let succeeded = lines.contains(&"VERIFICATION:- SUCCESSFUL");
    if v.checked_add(f) != Some(t) || (exit == Some(0)) != (f == 0) || (f == 0 && !succeeded) {
        return incomplete();
    }
    if f > 0 {
        let failed: Vec<&str> = lines
            .iter()
            .filter_map(|l| l.strip_prefix("Failed Checks: "))
            .collect();
        return Verdict::Fail(failed.join("; "));
    }
    if t != 1 {
        return Verdict::Fail(format!("{t} harnesses matched"));
    }
    let cover_lines: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with(" ** ") && l.contains(" cover properties satisfied"))
        .collect();
    let pinned = format!(" ** {covers} of {covers} cover properties satisfied");
    if cover_lines != [pinned.as_str()] {
        return Verdict::Fail(match cover_lines.first() {
            Some(line) => {
                let counts = line[4..]
                    .split(" cover properties satisfied")
                    .next()
                    .unwrap_or("");
                format!("covers {counts}, pinned {covers}")
            }
            None => format!("no cover line, pinned {covers}"),
        });
    }
    if let Some(description) = unreachable_in_harness(&lines) {
        let detail = format!("unreachable assertion {description}");
        return Verdict::Fail(detail.trim_end().to_string());
    }
    let unwinding = |l: &str| l.starts_with("**** WARNING: Use --unwinding-assertions");
    if out.lines().chain(err.lines()).any(unwinding) {
        return Verdict::Fail("unwinding checks off".to_string());
    }
    Verdict::Pass
}

/// V, F and T of `Complete - V successfully verified harnesses, F failures, T total.`
fn summary(line: &str) -> Option<(u64, u64, u64)> {
    let rest = line.strip_prefix("Complete - ")?.strip_suffix(" total.")?;
    let (v, rest) = rest.split_once(" successfully verified harnesses, ")?;
    let (f, t) = rest.split_once(" failures, ")?;
    Some((v.parse().ok()?, f.parse().ok()?, t.parse().ok()?))
}

/// The description of the first check block with `- Status: UNREACHABLE` whose `- Location:` line names a
/// function of the harness file. A block starts at a line `Check ` and ends at the next one or a blank line.
fn unreachable_in_harness<'a>(lines: &[&'a str]) -> Option<&'a str> {
    let (mut unreachable, mut description) = (false, "");
    for line in lines.iter().map(|l| l.trim_start()) {
        if line.is_empty() || line.starts_with("Check ") {
            (unreachable, description) = (false, "");
        } else if line == "- Status: UNREACHABLE" {
            unreachable = true;
        } else if let Some(text) = line.strip_prefix("- Description: ") {
            description = text;
        } else if unreachable
            && line.starts_with("- Location: ")
            && line.contains(" in function proofs::")
        {
            return Some(description);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pass text, cut from the output of run 1: the deciding lines of `kani_i3_wait_settles_once`.
    const PASS: &str = " ** 7 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
        Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";

    /// Cut from the red run of row `i3-wait-settles-once`.
    const FAILED_CHECK: &str = "Failed Checks: \"i3: settled wait refuses every move\"\nVERIFICATION:- FAILED\n\
        Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";

    /// Written from the tool's documents: a build error and no summary line, on standard error.
    const NO_COMPLETE_RUN: &str =
        "error: could not compile `tod-core` (lib) due to 1 previous error\n";

    /// Written from the tool's documents.
    const TWO_HARNESSES: &str = "VERIFICATION:- SUCCESSFUL\n ** 7 of 7 cover properties satisfied\n\
        VERIFICATION:- SUCCESSFUL\n ** 7 of 7 cover properties satisfied\n\
        Complete - 2 successfully verified harnesses, 0 failures, 2 total.\n";

    /// Written from the tool's documents.
    const OTHER_COVERS: &str = " ** 6 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
        Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";

    /// Written from the tool's documents: the pass text and one unreachable assertion of the harness file.
    const UNREACHABLE: &str = "Check 1: proofs::kani_i3_wait_settles_once.assertion.1\n\t - Status: UNREACHABLE\n\
        \t - Description: \"stored\"\n\
        \t - Location: crates/tod-core/src/proofs.rs:24:9 in function proofs::kani_i3_wait_settles_once\n\n";

    /// Written from the tool's documents.
    const UNWINDING: &str = "**** WARNING: Use --unwinding-assertions to check that the unwinding bounds are sufficient\n";

    fn fail(detail: &str) -> Verdict {
        Verdict::Fail(detail.to_string())
    }

    #[test]
    fn the_seven_stored_cases_give_their_lines() {
        let cases: [(&str, String, &str, i32, Verdict); 7] = [
            ("a pass", PASS.to_string(), "", 0, Verdict::Pass),
            (
                "a failed check",
                FAILED_CHECK.to_string(),
                "",
                1,
                fail("\"i3: settled wait refuses every move\""),
            ),
            (
                "no complete run",
                String::new(),
                NO_COMPLETE_RUN,
                1,
                Verdict::Unrun("no complete run, exit 1".to_string()),
            ),
            (
                "two matched harnesses",
                TWO_HARNESSES.to_string(),
                "",
                0,
                fail("2 harnesses matched"),
            ),
            (
                "another cover line",
                OTHER_COVERS.to_string(),
                "",
                0,
                fail("covers 6 of 7, pinned 7"),
            ),
            (
                "an unreachable assertion",
                format!("{UNREACHABLE}{PASS}"),
                "",
                0,
                fail("unreachable assertion \"stored\""),
            ),
            (
                "an unwinding warning",
                format!("{PASS}{UNWINDING}"),
                "",
                0,
                fail("unwinding checks off"),
            ),
        ];
        for (name, out, err, exit, expected) in cases {
            assert_eq!(verdict(7, Some(exit), &out, err), expected, "{name}");
        }
    }

    #[test]
    fn an_empty_run_and_a_command_that_did_not_start_are_no_complete_run() {
        let unrun = |cause: &str| Verdict::Unrun(cause.to_string());
        assert_eq!(
            verdict(7, Some(0), "", ""),
            unrun("no complete run, exit 0")
        );
        assert_eq!(
            verdict(7, None, "", ""),
            unrun("no complete run, exit none")
        );
    }

    #[test]
    fn a_run_whose_lines_disagree_is_no_complete_run() {
        let unrun = Verdict::Unrun("no complete run, exit 0".to_string());
        let twice =
            format!("{PASS}Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n");
        assert_eq!(verdict(7, Some(0), &twice, ""), unrun);
        let sum = PASS.replace("0 failures, 1 total", "0 failures, 2 total");
        assert_eq!(verdict(7, Some(0), &sum, ""), unrun);
        assert_eq!(verdict(7, Some(0), FAILED_CHECK, ""), unrun);
        let no_success = PASS.replace("VERIFICATION:- SUCCESSFUL\n", "");
        assert_eq!(verdict(7, Some(0), &no_success, ""), unrun);
        let nonzero = Verdict::Unrun("no complete run, exit 1".to_string());
        assert_eq!(verdict(7, Some(1), PASS, ""), nonzero);
    }

    #[test]
    fn a_solver_out_of_memory_is_unrun_up_to_the_first_full_stop() {
        let out = format!("CBMC appears to have run out of memory. You may want to rerun.\n{PASS}");
        let expected = Verdict::Unrun("CBMC appears to have run out of memory".to_string());
        assert_eq!(verdict(7, Some(0), &out, ""), expected);
    }

    #[test]
    fn an_unwinding_warning_on_standard_error_fails_and_an_unreachable_check_outside_the_harness_passes()
     {
        assert_eq!(
            verdict(7, Some(0), PASS, UNWINDING),
            fail("unwinding checks off")
        );
        let library = UNREACHABLE.replace("in function proofs::", "in function core::ptr::");
        assert_eq!(
            verdict(7, Some(0), &format!("{library}{PASS}"), ""),
            Verdict::Pass
        );
        assert_eq!(
            verdict(
                7,
                Some(0),
                &PASS.replace(" ** 7 of 7 cover properties satisfied\n", ""),
                ""
            ),
            fail("no cover line, pinned 7")
        );
    }

    const ROOT: &str = include_str!("../../../Cargo.toml");
    const CORE: &str = include_str!("../../tod-core/Cargo.toml");

    #[test]
    fn the_two_manifests_keep_the_text_rule() {
        assert_eq!(table_cause(ROOT, CORE), None);
    }

    #[test]
    fn one_added_line_breaks_the_text_rule_at_its_number() {
        let cause = |path: &str, n: usize| Some(format!("kani table: {path} line {n}"));
        let header_line = ROOT
            .lines()
            .position(|l| l == "[workspace.metadata.kani.flags]")
            .unwrap()
            + 1;
        let package = "package = [\"tod-core\"]\n";
        let second_key = ROOT.replace(package, &format!("{package}no-unwinding-checks = true\n"));
        assert_eq!(
            table_cause(&second_key, CORE),
            cause("Cargo.toml", header_line + 2)
        );
        let dotted = ROOT.replacen(
            "[workspace]\n",
            "[workspace]\nmetadata.kani.flags.no-unwinding-checks = true\n",
            1,
        );
        assert_eq!(table_cause(&dotted, CORE), cause("Cargo.toml", 2));
        let inline = ROOT.replacen(
            "[workspace]\n",
            "[workspace]\nmetadata = { kani = { flags = { z = true } } }\n",
            1,
        );
        assert_eq!(table_cause(&inline, CORE), cause("Cargo.toml", 2));
        let dependency_line = CORE.lines().position(|l| l == "[dependencies]").unwrap() + 2;
        let dependency = CORE.replace("[dependencies]\n", "[dependencies]\nkani = \"0.68\"\n");
        assert_eq!(
            table_cause(ROOT, &dependency),
            cause("crates/tod-core/Cargo.toml", dependency_line)
        );
    }
}
