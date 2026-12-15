//! What belongs to the tool `kani`: its command and probe, its version lines, the scoping table's text rule
//! and the reader that turns one captured run into a verdict.

use std::path::Path;

use crate::formal::{Verdict, plain};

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

const ROOT_MANIFEST: &str = "Cargo.toml";
const CORE_MANIFEST: &str = "crates/tod-core/Cargo.toml";

/// Rule 1 requires both manifests to be readable UTF-8 regular files reached by symlink-free paths below
/// canonical `root`; the core's manifest is read only where the root manifest was.
pub fn table(root: &Path) -> Option<String> {
    let Some(root_text) = plain(root, ROOT_MANIFEST) else {
        return Some(format!("kani table: {ROOT_MANIFEST} unreadable"));
    };
    let Some(core_text) = plain(root, CORE_MANIFEST) else {
        return Some(format!("kani table: {CORE_MANIFEST} unreadable"));
    };
    table_cause(&root_text, &core_text)
}

/// Decision 2's text rule over the two manifests: the cause of rule 1 at the first line that breaks it.
///
/// In the root manifest a line that holds `kani` is the header `[workspace.metadata.kani.flags]`, followed by
/// `package = ["tod-core"]` and then by blank lines alone up to a table header or the file's end, since TOML
/// keeps a key behind a blank line in the same table. In the core's manifest such a line starts with the key
/// `unexpected_cfgs`. A line of either manifest that holds a backslash breaks the rule too, since an escape
/// (`\u`, `\U` or `\x`) in a quoted key can spell `kani` without the text.
pub fn table_cause(root: &str, core: &str) -> Option<String> {
    let cause = |path: &str, index: usize| Some(format!("kani table: {path} line {}", index + 1));
    let escape =
        |line: &str| line.contains('\\') || line.contains("\"\"\"") || line.contains("'''");
    let (mut package_next, mut in_table, mut scoped) = (false, false, false);
    for (i, line) in root.lines().enumerate() {
        if std::mem::take(&mut package_next) {
            if line != "package = [\"tod-core\"]" {
                return cause(ROOT_MANIFEST, i);
            }
            (in_table, scoped) = (true, true);
            continue;
        }
        in_table &= !line.trim_start_matches([' ', '\t']).starts_with('[');
        if escape(line) || (in_table && !line.trim().is_empty()) {
            return cause(ROOT_MANIFEST, i);
        }
        if line.contains("kani") {
            if line != "[workspace.metadata.kani.flags]" {
                return cause(ROOT_MANIFEST, i);
            }
            package_next = true;
        }
    }
    if package_next || !scoped {
        return cause(ROOT_MANIFEST, root.lines().count());
    }
    let mut lints = false;
    for (i, line) in core.lines().enumerate() {
        let header = line.trim_start_matches([' ', '\t']);
        lints = header == "[lints.rust]" || (lints && !header.starts_with('['));
        let key = line.split_once('=').map_or("", |(key, _)| key.trim());
        if escape(line) || (line.contains("kani") && !(lints && key == "unexpected_cfgs")) {
            return cause(CORE_MANIFEST, i);
        }
    }
    None
}

/// Decision 10's reader of one captured run, rules 5 to 12: the pinned cover count, the exit status (`None`
/// where the command did not start or a signal ended it) and the two streams give the verdict.
pub fn verdict(covers: u32, exit: Option<i32>, out: &str, err: &str) -> Verdict {
    let lines: Vec<&str> = out.lines().collect();
    let oom = "CBMC appears to have run out of memory";
    if let Some(line) = lines.iter().find(|l| l.starts_with(oom)) {
        return Verdict::Unrun(line.split('.').next().unwrap_or(line).to_string());
    }
    let incomplete = || {
        let n = exit.map_or_else(|| "none".to_string(), |n| n.to_string());
        Verdict::Unrun(format!("no complete run, exit {n}"))
    };
    let summaries: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("Complete - "))
        .collect();
    let [one] = summaries[..] else {
        return incomplete();
    };
    let Some((v, f, t)) = summary(one) else {
        return incomplete();
    };
    let failed: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.strip_prefix("Failed Checks: "))
        .collect();
    let exit_disagrees = match exit {
        Some(0) => f > 0,
        _ => f == 0,
    };
    let succeeded = lines.contains(&"VERIFICATION:- SUCCESSFUL");
    // A failure with no failed check listed is a solver that gave no result, which decides nothing.
    let unlisted = f > 0 && failed.is_empty();
    if v.checked_add(f) != Some(t) || exit_disagrees || (f == 0 && !succeeded) || unlisted {
        return incomplete();
    }
    if f > 0 {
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
                let counts = line[4..].split(" cover properties satisfied").next();
                format!("covers {}, pinned {covers}", counts.unwrap_or(""))
            }
            None => format!("no cover line, pinned {covers}"),
        });
    }
    if let Some(description) = unreachable_in_harness(&lines) {
        return Verdict::Fail(format!("unreachable assertion {description}"));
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
    let count = |n: &str| n.parse().ok().filter(|value: &u64| value.to_string() == n);
    let (v, rest) = rest.split_once(" successfully verified harnesses, ")?;
    let (f, t) = rest.split_once(" failures, ")?;
    Some((count(v)?, count(f)?, count(t)?))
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

    /// When `tod-core` fails to compile, Kani ends stdout with `BUILD_STOPPED` and writes `NO_COMPLETE_RUN` to
    /// stderr.
    const BUILD_STOPPED: &str =
        "error: Failed to execute cargo (exit status: 101). Found 1 compilation errors.\n";
    const NO_COMPLETE_RUN: &str =
        "error: could not compile `tod-core` (lib) due to 1 previous error; 125 warnings emitted\n";

    const TWO_HARNESSES: &str = " ** 7 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n \
        ** 7 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\nManual Harness Summary:\n\
        Complete - 2 successfully verified harnesses, 0 failures, 2 total.\n";

    const OTHER_COVERS: &str = " ** 6 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
        Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";

    /// The pinned Kani doubles an assertion's quotes.
    const UNREACHABLE: &str = "Check 1: proofs::kani_i3_wait_settles_once.assertion.1\n\t - Status: UNREACHABLE\n\
        \t - Description: \"\"stored\"\"\n\
        \t - Location: crates/tod-core/src/proofs.rs:24:9 in function proofs::kani_i3_wait_settles_once\n\n";

    const UNWINDING: &str =
        "**** WARNING: Use --unwinding-assertions to obtain sound verification results\n";

    const SOLVER_KILLED: &str = "CBMC failed\nVERIFICATION:- FAILED\n\
        CBMC appears to have run out of memory. You may want to rerun your proof in an environment with \
        additional memory or use stubbing to reduce the size of the code the verifier reasons about.\n\n\
        Manual Harness Summary:\nVerification failed for - proofs::kani_i2_operation_identity\n\
        Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";

    fn fail(detail: &str) -> Verdict {
        Verdict::Fail(detail.to_string())
    }

    #[test]
    fn the_seven_stored_cases_give_their_lines() {
        let cases: [(&str, String, &str, i32, &str); 7] = [
            ("a pass", PASS.to_string(), "", 0, "pass"),
            (
                "a failed check",
                FAILED_CHECK.to_string(),
                "",
                1,
                "FAIL \"i3: settled wait refuses every move\"",
            ),
            (
                "no complete run",
                BUILD_STOPPED.to_string(),
                NO_COMPLETE_RUN,
                1,
                "UNRUN no complete run, exit 1",
            ),
            (
                "two matched harnesses",
                TWO_HARNESSES.to_string(),
                "",
                0,
                "FAIL 2 harnesses matched",
            ),
            (
                "another cover line",
                OTHER_COVERS.to_string(),
                "",
                0,
                "FAIL covers 6 of 7, pinned 7",
            ),
            (
                "an unreachable assertion",
                format!("{UNREACHABLE}{PASS}"),
                "",
                0,
                "FAIL unreachable assertion \"\"stored\"\"",
            ),
            (
                "an unwinding warning",
                format!("{PASS}{UNWINDING}"),
                "",
                0,
                "FAIL unwinding checks off",
            ),
        ];
        for (name, out, err, exit, expected) in cases {
            assert_eq!(verdict(7, Some(exit), &out, err).text(), expected, "{name}");
        }
    }

    #[test]
    fn an_earlier_rule_decides_beside_a_later_one_and_pass_lines_are_whole_lines_of_standard_output()
     {
        let unrun = |cause: &str| Verdict::Unrun(cause.to_string());
        let incomplete = unrun("no complete run, exit 0");
        let warned = format!("{NO_COMPLETE_RUN}{UNWINDING}");
        assert_eq!(
            verdict(7, Some(1), &warned, ""),
            unrun("no complete run, exit 1")
        );
        let oom = format!("CBMC appears to have run out of memory. Rerun.\n{UNWINDING}");
        let oom_unrun = unrun("CBMC appears to have run out of memory");
        assert_eq!(verdict(7, Some(1), &oom, ""), oom_unrun);
        let both = format!("{UNREACHABLE}{PASS}{UNWINDING}");
        assert_eq!(
            verdict(7, Some(0), &both, ""),
            fail("unreachable assertion \"\"stored\"\"")
        );
        assert_eq!(verdict(7, Some(0), "", PASS), incomplete);
        let decorated = PASS.replace("SUCCESSFUL\n", "SUCCESSFUL (1 harness)\n");
        assert_eq!(verdict(7, Some(0), &decorated, ""), incomplete);
        let trailing = PASS.replace("1 total.\n", "1 total. done\n");
        assert_eq!(verdict(7, Some(0), &trailing, ""), incomplete);
        let failed_count = format!(" ** 0 of 12 failed\n{PASS}");
        assert_eq!(verdict(7, Some(0), &failed_count, ""), Verdict::Pass);
        let success = "VERIFICATION:- SUCCESSFUL\n";
        assert_eq!(
            verdict(7, Some(0), &PASS.replace(success, ""), success),
            incomplete
        );
        let summary = "Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
        assert_eq!(
            verdict(7, Some(0), &PASS.replace(summary, ""), summary),
            incomplete
        );
        let suffixed = PASS.replace("satisfied\n", "satisfied (7 reached)\n");
        assert_eq!(
            verdict(7, Some(0), &suffixed, ""),
            fail("covers 7 of 7, pinned 7")
        );
        let cover = " ** 7 of 7 cover properties satisfied\n";
        let cover_on_err = PASS.replace(cover, "");
        assert_eq!(
            verdict(7, Some(0), &cover_on_err, cover),
            fail("no cover line, pinned 7")
        );
        for (from, to) in [
            ("Complete - 1 ", "Complete - +1 "),
            ("Complete - 1 ", "Complete - 01 "),
            (" 0 failures", " +0 failures"),
            (" 0 failures", " 00 failures"),
            (" 1 total.", " +1 total."),
            (" 1 total.", " 01 total."),
        ] {
            let summary = PASS.replace(from, to);
            assert_eq!(verdict(7, Some(0), &summary, ""), incomplete, "{to}");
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
        let out = "CBMC appears to have run out of memory. You may want to rerun.\n";
        let expected = Verdict::Unrun("CBMC appears to have run out of memory".to_string());
        assert_eq!(verdict(7, Some(1), out, ""), expected);
        assert_eq!(verdict(7, Some(0), &format!("{out}{PASS}"), ""), expected);
        assert_eq!(verdict(8, Some(1), SOLVER_KILLED, ""), expected);
    }

    #[test]
    fn a_harness_that_expects_a_panic_and_a_cover_line_with_a_parenthesis_give_no_pass() {
        let broken = " ** 7 of 7 cover properties satisfied\n\
            Failed Checks: \"i3: settled wait refuses every move\"\n\
            VERIFICATION:- SUCCESSFUL (encountered one or more panics as expected)\n\
            Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
        let unrun = |n: i32| Verdict::Unrun(format!("no complete run, exit {n}"));
        assert_eq!(verdict(7, Some(0), broken, ""), unrun(0));
        let no_panic = " ** 7 of 7 cover properties satisfied\n\
            VERIFICATION:- FAILED (encountered no panics, but at least one was expected)\n\
            Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";
        assert_eq!(verdict(7, Some(1), no_panic, ""), unrun(1));
        let vacuous = " ** 0 of 6 cover properties satisfied (6 unreachable)\nVERIFICATION:- SUCCESSFUL\n\
            Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
        assert_eq!(
            verdict(6, Some(0), vacuous, ""),
            fail("covers 0 of 6, pinned 6")
        );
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

    #[test]
    fn a_failure_with_no_failed_check_listed_is_no_complete_run() {
        let crashed = "CBMC failed with status 6\nVERIFICATION:- FAILED\n\
            Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";
        let unrun = Verdict::Unrun("no complete run, exit 1".to_string());
        assert_eq!(verdict(7, Some(1), crashed, ""), unrun);
        let signalled = Verdict::Unrun("no complete run, exit none".to_string());
        assert_eq!(verdict(7, None, PASS, ""), signalled);
        assert_eq!(
            verdict(7, None, FAILED_CHECK, ""),
            fail("\"i3: settled wait refuses every move\"")
        );
    }

    #[test]
    fn the_rules_hold_in_order_and_read_every_line_they_name() {
        let two = "Failed Checks: \"a\"\nFailed Checks: \"b\"\nVERIFICATION:- FAILED\n\
            Complete - 0 successfully verified harnesses, 2 failures, 2 total.\n";
        assert_eq!(verdict(7, Some(1), two, ""), fail("\"a\"; \"b\""));
        let both = format!("{UNREACHABLE}{OTHER_COVERS}");
        assert_eq!(
            verdict(7, Some(0), &both, ""),
            fail("covers 6 of 7, pinned 7")
        );
        let extra = PASS.replace(
            "satisfied\n",
            "satisfied\n ** 6 of 7 cover properties satisfied\n",
        );
        assert_eq!(
            verdict(7, Some(0), &extra, ""),
            fail("covers 7 of 7, pinned 7")
        );
        assert_eq!(
            verdict(8, Some(0), PASS, ""),
            fail("covers 7 of 7, pinned 8")
        );
        let library = UNREACHABLE.replace("in function proofs::", "in function core::ptr::");
        let harness_success = UNREACHABLE
            .replace("UNREACHABLE", "SUCCESS")
            .replace("stored", "kept");
        let sound = format!("{library}{harness_success}{PASS}");
        assert_eq!(verdict(7, Some(0), &sound, ""), Verdict::Pass);
    }

    const ROOT: &str = include_str!("../../../Cargo.toml");
    const CORE: &str = include_str!("../../tod-core/Cargo.toml");

    /// The first refusal of a scan that keeps each string literal of the harness file on one line with no
    /// control character, or `None`. The harness file holds no backslash, character literal, block comment or
    /// raw string, so the scan refuses every backslash, naming each escape that can spell a line break or a
    /// control character (`\n`, `\r`, `\t`, `\0`, any `\x` or `\u{` escape), and the raw-string opener
    /// `r#`; a hashless raw string then reads as a cooked one. Outside a string and a line comment it refuses a
    /// `'` and a `/*`, whose text it does not read; inside a string it refuses a line feed and any other control
    /// character, and a string still open at the end. The
    /// reader matches a failed check's message on one line. With no control character in a message, a detail
    /// from the harness file prints as the message's own bytes. `Verdict::text` escapes a control character of
    /// any other detail. The launcher answers 2 for a line of another program with a raw control character
    /// in a FAIL detail. The scan reads the harness file's source alone: a message that a macro builds or that
    /// called code prints stands outside it.
    fn message_break(text: &str) -> Option<String> {
        let spellings = ["\\n", "\\r", "\\t", "\\0", "\\x", "\\u{", "r#"];
        if let Some(spelling) = spellings.iter().find(|s| text.contains(**s)) {
            return Some(format!("the spelling {spelling}"));
        }
        if text.contains('\\') {
            return Some("a backslash".to_string());
        }
        let (mut chars, mut line, mut string) = (text.chars().peekable(), 1, false);
        while let Some(c) = chars.next() {
            let at = |what: &str| Some(format!("{what} on line {line}"));
            match c {
                '"' => string = !string,
                '\n' if string => return at("a string open at the line feed"),
                '\n' => line += 1,
                c if string && c.is_control() => return at("a control character"),
                '/' if !string && chars.peek() == Some(&'/') => {
                    while chars.next_if(|next| *next != '\n').is_some() {}
                }
                '/' if !string && chars.peek() == Some(&'*') => return at("a block comment"),
                '\'' if !string => return at("a character quote"),
                _ => {}
            }
        }
        string.then(|| format!("a string open at the end, line {line}"))
    }

    #[test]
    fn every_assertion_message_of_the_harness_file_stands_on_one_line() {
        let proofs = include_str!("../../tod-core/src/proofs.rs");
        assert_eq!(message_break(proofs), None);
        let message = "        assert!(ok, \"i3: settled wait refuses every move\");\n";
        assert_eq!(message_break(message), None);
        let indented = "\tassert!(ok, \"i3: settled wait refuses every move\"); // it's \"x\n";
        assert_eq!(
            message_break(indented),
            None,
            "a tab and quotes outside a string"
        );
        for (escape, spelling) in [
            ("\\n", "\\n"),
            ("\\r", "\\r"),
            ("\\t", "\\t"),
            ("\\0", "\\0"),
            ("\\x0a", "\\x"),
            ("\\x0D", "\\x"),
            ("\\u{a}", "\\u{"),
            ("\\u{A}", "\\u{"),
            ("\\u{00a}", "\\u{"),
            ("\\u{0000a}", "\\u{"),
            ("\\u{d}", "\\u{"),
            ("\\u{a_}", "\\u{"),
        ] {
            let broken = message.replace("refuses ", &format!("refuses{escape}"));
            assert_eq!(
                message_break(&broken),
                Some(format!("the spelling {spelling}")),
                "{broken}"
            );
        }
        let raw = Some("the spelling r#".to_string());
        for opener in ["r#\"", "r##\""] {
            let one = message.replace("\"i3", &format!("{opener}i3"));
            assert_eq!(message_break(&one), raw, "{one}");
        }
        let two_hashes = "        assert!(ok, r##\"i3: \"a\"\n            refuses \"b\" \"##);\n";
        assert_eq!(message_break(two_hashes), raw);
        let open = "        assert!(ok, \"i3: settled wait\n            refuses every move\");\n";
        let at_feed = |line: u32| Some(format!("a string open at the line feed on line {line}"));
        assert_eq!(message_break(open), at_feed(1));
        assert_eq!(
            message_break(&format!("\n{}", open.replace("\"i3", "r\"i3"))),
            at_feed(2)
        );
        let balanced = "        assert!(c == '\"', \"i3: settled wait\n\n            refuses every move\"); // \"\n";
        let quote = Some("a character quote on line 1".to_string());
        assert_eq!(message_break(balanced), quote);
        let commented =
            "        assert!(ok, /* \" */ \"i3: settled wait\n            refuses\"); // \"\n";
        assert_eq!(
            message_break(commented),
            Some("a block comment on line 1".to_string())
        );
        let continued = "        assert!(ok, \"i3: settled wait \\\n            refuses\");\n";
        let backslash = Some("a backslash".to_string());
        assert_eq!(message_break(continued), backslash);
        let raw_ended = "        let _ = r\"\\\"; assert!(ok, \"i3: a\n b\"); // \"\n";
        assert_eq!(message_break(raw_ended), backslash);
        let raw_tab = "        assert!(ok, r\"i3: a\\\tb\");\n";
        assert_eq!(message_break(raw_tab), backslash);
        for control in ['\t', '\r', '\u{1b}', '\u{85}'] {
            let held = message.replace("wait ", &format!("wait{control}"));
            let found = Some("a control character on line 1".to_string());
            assert_eq!(message_break(&held), found, "{control:?}");
        }
        let unclosed = "        assert!(ok, \"i3: settled wait";
        let end = Some("a string open at the end, line 1".to_string());
        assert_eq!(message_break(unclosed), end);
    }

    #[test]
    fn the_two_manifests_keep_the_text_rule() {
        assert_eq!(table_cause(ROOT, CORE), None);
        for indent in [" ", "\t"] {
            let indented = CORE.replacen("[lints.rust]", &format!("{indent}[lints.rust]"), 1);
            assert_ne!(indented, CORE);
            assert_eq!(table_cause(ROOT, &indented), None, "{indent:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_manifest_behind_a_link_is_unreadable_and_the_real_tree_reads_as_before() {
        use std::fs;
        use std::os::unix::fs::symlink;
        let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(table(&real), None);
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("kani-table-{}-{nanos}", std::process::id()));
        let (crates, other) = (dir.join("crates"), dir.join("other"));
        for new in [&dir, &crates, &crates.join("tod-core"), &other] {
            fs::create_dir(new).unwrap();
        }
        fs::write(dir.join(CORE_MANIFEST), CORE).unwrap();
        fs::write(dir.join(ROOT_MANIFEST), ROOT).unwrap();
        fs::write(other.join(ROOT_MANIFEST), ROOT).unwrap();
        symlink(&crates, other.join("crates")).unwrap();
        symlink(&dir, dir.join("root-link")).unwrap();
        let unreadable = |path: &str| Some(format!("kani table: {path} unreadable"));
        assert_eq!(table(&dir), None, "a plain copy");
        assert_eq!(table(&dir.join("root-link")), None, "a link above the root");
        assert_eq!(
            table(&other),
            unreadable(CORE_MANIFEST),
            "a linked directory"
        );
        fs::remove_file(dir.join(ROOT_MANIFEST)).unwrap();
        symlink(real.join(ROOT_MANIFEST), dir.join(ROOT_MANIFEST)).unwrap();
        assert_eq!(
            table(&dir),
            unreadable(ROOT_MANIFEST),
            "a linked root manifest"
        );
        fs::remove_file(dir.join(ROOT_MANIFEST)).unwrap();
        fs::create_dir(dir.join(ROOT_MANIFEST)).unwrap();
        assert_eq!(table(&dir), unreadable(ROOT_MANIFEST), "a directory");
        fs::remove_dir(dir.join(ROOT_MANIFEST)).unwrap();
        fs::write(dir.join(ROOT_MANIFEST), ROOT).unwrap();
        fs::remove_file(dir.join(CORE_MANIFEST)).unwrap();
        symlink(real.join(CORE_MANIFEST), dir.join(CORE_MANIFEST)).unwrap();
        assert_eq!(
            table(&dir),
            unreadable(CORE_MANIFEST),
            "a linked core manifest"
        );
        fs::remove_file(dir.join(CORE_MANIFEST)).unwrap();
        let dependency = CORE.replace("[dependencies]\n", "[dependencies]\nkani = \"0.68\"\n");
        fs::write(dir.join(CORE_MANIFEST), &dependency).unwrap();
        let core_line = table_cause(ROOT, &dependency);
        let core_start = "kani table: crates/tod-core/Cargo.toml line ";
        assert!(core_line.as_deref().unwrap().starts_with(core_start));
        assert_eq!(table(&dir), core_line, "the core manifest's own text");
        fs::remove_file(dir.join(ROOT_MANIFEST)).unwrap();
        let pipe = dir.join(ROOT_MANIFEST);
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success(), "mkfifo");
        // Opening the FIFO for reading unblocks the writer's open.
        let writer = std::thread::spawn({
            let pipe = pipe.clone();
            move || fs::write(pipe, ROOT)
        });
        assert_eq!(table(&dir), unreadable(ROOT_MANIFEST), "a named pipe");
        drop(fs::File::open(&pipe).unwrap());
        let _ = writer.join().unwrap();
        for file in [
            ROOT_MANIFEST,
            CORE_MANIFEST,
            "root-link",
            "other/Cargo.toml",
            "other/crates",
        ] {
            fs::remove_file(dir.join(file)).unwrap();
        }
        for empty in [&crates.join("tod-core"), &crates, &other, &dir] {
            fs::remove_dir(empty).unwrap();
        }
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
        let workspace_line = ROOT.lines().position(|l| l == "[workspace]").unwrap() + 1;
        assert_eq!(
            table_cause(&dotted, CORE),
            cause("Cargo.toml", workspace_line + 1)
        );
        let inline = ROOT.replacen(
            "[workspace]\n",
            "[workspace]\nmetadata = { kani = { flags = { z = true } } }\n",
            1,
        );
        assert_eq!(
            table_cause(&inline, CORE),
            cause("Cargo.toml", workspace_line + 1)
        );
        let behind_blank =
            ROOT.replace(package, &format!("{package}\nno-unwinding-checks = true\n"));
        assert_eq!(
            table_cause(&behind_blank, CORE),
            cause("Cargo.toml", header_line + 3)
        );
        let next_table = format!("{ROOT}\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n");
        assert_eq!(table_cause(&next_table, CORE), None);
        for escape in ["\\u0061", "\\U00000061", "\\x61"] {
            let header = format!("[workspace.metadata.\"k{escape}ni\".flags]");
            let escaped = ROOT.replace("[workspace.metadata.kani.flags]", &header);
            assert_eq!(
                table_cause(&escaped, CORE),
                cause("Cargo.toml", header_line),
                "{escape}"
            );
        }
        let core_escape = CORE.replace(
            "[dependencies]\n",
            "[dependencies]\n\"k\\x61ni\" = \"0.68\"\n",
        );
        assert!(table_cause(ROOT, &core_escape).is_some());
        let header_last = ROOT.replace(package, "");
        assert_eq!(
            table_cause(&header_last, CORE),
            cause("Cargo.toml", header_line + 1)
        );
        for behind_header in [
            "no-unwinding-checks = true\n",
            "package = [\"tod-core\", \"tod-sim\"]\n",
            "\npackage = [\"tod-core\"]\n",
        ] {
            let replaced = ROOT.replace(package, behind_header);
            assert_eq!(
                table_cause(&replaced, CORE),
                cause("Cargo.toml", header_line + 1),
                "{behind_header:?}"
            );
        }
        for indented in [
            "{package}  [workspace.lints.rust]\n",
            "{package}\n\t[workspace.lints.rust]\n",
        ] {
            let next = ROOT.replace(package, &indented.replace("{package}", package));
            assert_eq!(table_cause(&next, CORE), None, "{indented:?}");
        }
        let unscoped = ROOT.replace(&format!("[workspace.metadata.kani.flags]\n{package}"), "");
        assert_eq!(
            table_cause(&unscoped, CORE),
            cause("Cargo.toml", unscoped.lines().count() + 1)
        );
        for table in ["[dependencies]\n", "[package.metadata.tod]\n"] {
            let line = CORE
                .lines()
                .position(|l| format!("{l}\n") == table)
                .unwrap()
                + 2;
            let lint_key = format!("{table}unexpected_cfgs = {{ package = \"kani\" }}\n");
            let moved = CORE.replace(table, &lint_key);
            assert_eq!(
                table_cause(ROOT, &moved),
                cause("crates/tod-core/Cargo.toml", line),
                "{table}"
            );
        }
        for (table, key) in [
            (
                "  [dependencies]",
                "unexpected_cfgs = { package = \"kani\", version = \"0.1\" }",
            ),
            ("\t[package.metadata.other]", "unexpected_cfgs = \"kani\""),
        ] {
            let lint = CORE
                .lines()
                .find(|l| l.starts_with("unexpected_cfgs"))
                .unwrap();
            let at = CORE.lines().position(|l| l == lint).unwrap();
            let indented = CORE.replacen(lint, &format!("{lint}\n{table}\n{key}"), 1);
            let line = at + 3;
            assert_eq!(
                table_cause(ROOT, &indented),
                cause("crates/tod-core/Cargo.toml", line),
                "{table:?}"
            );
        }
        let triple =
            "\nnote = \"\"\"\n[workspace.metadata.kani.flags]\npackage = [\"tod-core\"]\n\"\"\"\n";
        let quoted = format!("{unscoped}{triple}");
        let quote_line = unscoped.lines().count() + 2;
        assert_eq!(table_cause(&quoted, CORE), cause("Cargo.toml", quote_line));
        let literal = format!("{unscoped}{}", triple.replace("\"\"\"", "'''"));
        assert_eq!(table_cause(&literal, CORE), cause("Cargo.toml", quote_line));
        let in_string = format!(
            "{CORE}\n[package.metadata.other]\nnote = '''\n[lints.rust]\n'''\nunexpected_cfgs = \"kani\"\n"
        );
        let string_line = CORE.lines().count() + 3;
        assert_eq!(
            table_cause(ROOT, &in_string),
            cause("crates/tod-core/Cargo.toml", string_line)
        );
        let dependency_line = CORE.lines().position(|l| l == "[dependencies]").unwrap() + 2;
        let dependency = CORE.replace("[dependencies]\n", "[dependencies]\nkani = \"0.68\"\n");
        assert_eq!(
            table_cause(ROOT, &dependency),
            cause("crates/tod-core/Cargo.toml", dependency_line)
        );
    }

    #[test]
    fn only_the_key_unexpected_cfgs_of_lints_rust_holds_the_text_at_any_spacing() {
        let cause = |n: usize| Some(format!("kani table: {CORE_MANIFEST} line {n}"));
        let lint = CORE
            .lines()
            .find(|l| l.starts_with("unexpected_cfgs"))
            .unwrap();
        let lint_line = CORE.lines().position(|l| l == lint).unwrap() + 1;
        assert_eq!(CORE.lines().nth(lint_line - 2), Some("[lints.rust]"));
        let renamed = lint.replacen("unexpected_cfgs", "unused", 1);
        for impostor in [
            "unexpected_cfgs_kani = \"warn\"",
            "kani = \"warn\"",
            &renamed,
        ] {
            let added = CORE.replacen(lint, &format!("{lint}\n{impostor}"), 1);
            assert_eq!(
                table_cause(ROOT, &added),
                cause(lint_line + 1),
                "{impostor}"
            );
            let ahead = CORE.replacen(lint, &format!("{impostor}\n{lint}"), 1);
            assert_eq!(table_cause(ROOT, &ahead), cause(lint_line), "{impostor}");
        }
        let (key, value) = lint.split_once(" = ").unwrap();
        for spaced in [
            format!("{key}={value}"),
            format!("  {key} = {value}"),
            format!("\t{key}\t=  {value}"),
            format!("{key}   = {value}"),
        ] {
            let respaced = CORE.replacen(lint, &spaced, 1);
            assert_eq!(table_cause(ROOT, &respaced), None, "{spaced:?}");
        }
    }

    #[test]
    fn a_plain_backslash_breaks_the_text_rule_on_a_line_the_rule_admits_without_it() {
        let cause = |path: &str, n: usize| Some(format!("kani table: {path} line {n}"));
        let workspace_line = ROOT.lines().position(|l| l == "[workspace]").unwrap() + 1;
        let package_line = CORE.lines().position(|l| l == "[package]").unwrap() + 1;
        for line in [
            "# one \\ backslash",
            "note = \"a \\\\ b\"",
            "note = 'C:\\tod'",
        ] {
            let admitted = line.replace('\\', "/");
            let plain = ROOT.replacen("[workspace]\n", &format!("[workspace]\n{admitted}\n"), 1);
            assert_eq!(table_cause(&plain, CORE), None, "{admitted}");
            let root = ROOT.replacen("[workspace]\n", &format!("[workspace]\n{line}\n"), 1);
            assert_eq!(
                table_cause(&root, CORE),
                cause(ROOT_MANIFEST, workspace_line + 1),
                "{line}"
            );
            let plain = CORE.replacen("[package]\n", &format!("[package]\n{admitted}\n"), 1);
            assert_eq!(table_cause(ROOT, &plain), None, "{admitted}");
            let core = CORE.replacen("[package]\n", &format!("[package]\n{line}\n"), 1);
            assert_eq!(
                table_cause(ROOT, &core),
                cause(CORE_MANIFEST, package_line + 1),
                "{line}"
            );
        }
    }

    #[test]
    fn a_marker_counts_at_the_start_of_a_line_of_its_own_stream_alone() {
        let unrun = |cause: &str| Verdict::Unrun(cause.to_string());
        for decoy in [
            "note: CBMC appears to have run out of memory. Rerun.\n",
            " CBMC appears to have run out of memory. Rerun.\n",
            "note: **** WARNING: Use --unwinding-assertions to obtain sound verification results\n",
            " **** WARNING: Use --unwinding-assertions to obtain sound verification results\n",
            "x ** 6 of 7 cover properties satisfied\n",
            "  ** 6 of 7 cover properties satisfied\n",
            "** 6 of 7 cover properties satisfied\n",
            "note: Failed Checks: \"i3: settled wait refuses every move\"\n",
        ] {
            let ahead = format!("{decoy}{PASS}");
            assert_eq!(verdict(7, Some(0), &ahead, ""), Verdict::Pass, "{decoy:?}");
            let behind = format!("{PASS}{decoy}");
            assert_eq!(verdict(7, Some(0), &behind, ""), Verdict::Pass, "{decoy:?}");
            assert_eq!(verdict(7, Some(0), PASS, decoy), Verdict::Pass, "{decoy:?}");
        }
        let marker = SOLVER_KILLED
            .lines()
            .find(|l| l.starts_with("CBMC appears"))
            .unwrap();
        let memory = unrun("CBMC appears to have run out of memory");
        for line in ["CBMC appears to have run out of memory. Rerun.", marker] {
            let err = format!("{line}\n");
            assert_eq!(verdict(7, Some(0), PASS, &err), Verdict::Pass, "{line}");
            let out = format!("{line}\n{PASS}");
            assert_eq!(verdict(7, Some(0), &out, ""), memory, "{line}");
        }
        let listed = "Failed Checks: \"i3: settled wait refuses every move\"\n";
        let unlisted = FAILED_CHECK.replace(listed, "");
        let incomplete = unrun("no complete run, exit 1");
        assert_eq!(verdict(7, Some(1), &unlisted, listed), incomplete);
        let decoyed = format!("note: {listed}{unlisted}");
        assert_eq!(verdict(7, Some(1), &decoyed, ""), incomplete);
        assert_eq!(
            verdict(7, Some(1), &format!("{listed}{unlisted}"), ""),
            fail("\"i3: settled wait refuses every move\"")
        );
        // Rule 10's exact block on standard error beside a passing standard output decides nothing, as the
        // exact memory line there does in the loop above. On standard output beside a listed failed check at
        // exit 1, the memory line is rule 5 and comes before rule 7.
        assert_eq!(verdict(7, Some(0), PASS, UNREACHABLE), Verdict::Pass);
        let killed_beside_listed = format!("{marker}\n{FAILED_CHECK}");
        assert_eq!(verdict(7, Some(1), &killed_beside_listed, ""), memory);
    }

    #[test]
    fn a_check_block_ends_at_a_blank_line_and_at_the_next_check_and_names_its_place_on_its_location_line()
     {
        let library = UNREACHABLE.replace("in function proofs::", "in function core::ptr::");
        let harness_success = UNREACHABLE
            .replace("UNREACHABLE", "SUCCESS")
            .replace("stored", "kept");
        let unreachable = fail("unreachable assertion \"\"stored\"\"");
        let joined = format!("{}\n{harness_success}{PASS}", library.trim_end());
        assert_eq!(verdict(7, Some(0), &joined, ""), Verdict::Pass, "{joined}");
        let harness_joined = format!("{}\n{UNREACHABLE}{PASS}", harness_success.trim_end());
        assert_eq!(verdict(7, Some(0), &harness_joined, ""), unreachable);
        let location = UNREACHABLE
            .lines()
            .find(|l| l.contains("- Location: "))
            .unwrap();
        let after_blank = format!("{library}{location}\n{PASS}");
        assert_eq!(
            verdict(7, Some(0), &after_blank, ""),
            Verdict::Pass,
            "{after_blank}"
        );
        let trace =
            "\t - Trace: called in function proofs::kani_i3_wait_settles_once\n\t - Location:";
        let decoy = library.replace("\t - Location:", trace);
        assert_eq!(
            verdict(7, Some(0), &format!("{decoy}{PASS}"), ""),
            Verdict::Pass,
            "{decoy}"
        );
        let harness_trace = UNREACHABLE.replace("\t - Location:", trace);
        let failed = format!("{harness_trace}{PASS}");
        assert_eq!(verdict(7, Some(0), &failed, ""), unreachable);
    }
}
