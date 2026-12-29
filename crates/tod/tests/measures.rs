#[path = "service/case.rs"]
mod case;
#[path = "p7/hosting.rs"]
mod hosting;
#[path = "measures/members.rs"]
mod members;
#[path = "p7/peer.rs"]
#[allow(dead_code, reason = "these cases take one way through the runner")]
mod peer;
#[path = "measures/root.rs"]
mod root;

use std::collections::BTreeSet;
use std::process::Command;

use serde_json::Value;

use root::{ALPHA, BETA, BOTH, bundle, made};

const NAMES: [&str; 3] = [
    "projects_onboarded",
    "projects_spanned",
    "cross_project_changes",
];

fn projects(judgment: &Value) -> usize {
    let cited = judgment["cited"].as_array().into_iter().flatten();
    let names = [&judgment["home"]].into_iter().chain(cited);
    let names: BTreeSet<_> = names.filter_map(Value::as_str).collect();
    names.len()
}

fn readings(name: &str, gained: &[&str], posts: &[(&str, String)]) -> [usize; 3] {
    let (root, document) = made(name, gained, posts);
    let document: Value = serde_json::from_str(&document).expect("a document");
    let lines = root.lines();
    root.finish();
    let onboarded = document["projects"].as_array().map_or(0, Vec::len);
    let judgment = |line: &String| serde_json::from_str(line).expect("a judgment");
    let judgments: Vec<Value> = lines.iter().map(judgment).collect();
    assert_eq!(judgments.len(), posts.len(), "one line a bundle: {lines:?}");
    let spanned = judgments.iter().map(projects).max();
    let changes = judgments.iter().filter(|line| projects(line) > 1);
    [onboarded, spanned.unwrap_or(0), changes.count()]
}

fn of_two_projects() -> [usize; 3] {
    let posts = [(BETA, bundle("b-1", 7)), (ALPHA, bundle("a-1", 7))];
    readings("measures-two", &BOTH, &posts)
}

fn line(measure: &str, value: usize) -> String {
    format!(r#"tod-measure {{"measure":"{measure}","value":{value},"made":true}}"#)
}

mod measure {
    const _: () = assert!(
        matches!(module_path!().as_bytes(), b"measures::measure"),
        "the project measures belong to the measures test target"
    );

    use std::io::{self, Write};

    use super::{NAMES, line, of_two_projects};

    fn print(measure: &str) {
        let at = NAMES.iter().position(|name| *name == measure);
        let at = at.expect("a measure of this target");
        let reading = line(measure, of_two_projects()[at]);
        // Single-threaded libtest leaves the test name unterminated on stdout.
        println!();
        io::stdout().flush().unwrap();
        eprintln!("{reading}");
    }

    #[test]
    fn projects_onboarded() {
        print("projects_onboarded");
    }

    #[test]
    fn projects_spanned() {
        print("projects_spanned");
    }

    #[test]
    fn cross_project_changes() {
        print("cross_project_changes");
    }
}

fn read(text: &str) -> Vec<Value> {
    let objects = text
        .lines()
        .filter_map(|line| line.strip_prefix("tod-measure "));
    let objects = objects.filter(|text| text.starts_with('{') && text.ends_with('}'));
    objects
        .map(|text| serde_json::from_str(text).expect("a JSON object"))
        .collect()
}

fn measure_command(measure: &str) -> Command {
    let binary = std::env::current_exe().expect("the test binary's path");
    let case = format!("measure::{measure}");
    let mut command = Command::new(binary);
    command.args([&case, "--nocapture", "--exact", "--test-threads=1"]);
    command
}

#[test]
fn a_repeat_across_two_projects_reads_2_2_and_1_and_each_case_prints_its_line_on_standard_error() {
    assert_eq!(of_two_projects(), [2, 2, 1]);
    for (measure, value) in NAMES.into_iter().zip([2, 2, 1]) {
        let ran = measure_command(measure).output().expect("the case runs");
        assert!(ran.status.success(), "{ran:?}");
        let output = String::from_utf8(ran.stdout).unwrap();
        assert!(!output.contains("tod-measure"), "{output}");
        let expected =
            format!("tod-measure {{\"measure\":\"{measure}\",\"value\":{value},\"made\":true}}\n");
        assert_eq!(String::from_utf8(ran.stderr).unwrap(), expected);

        let (reader, writer) = std::io::pipe().unwrap();
        let mut child = measure_command(measure)
            .stdout(writer.try_clone().unwrap())
            .stderr(writer)
            .spawn()
            .expect("the case runs with its streams joined");
        let joined = std::io::read_to_string(reader).unwrap();
        assert!(child.wait().unwrap().success(), "{joined}");
        let form = serde_json::json!({"measure": measure, "value": value, "made": true});
        assert_eq!(read(&joined), [form], "{joined}");
    }
}

#[test]
fn unlinked_bundles_read_the_stored_projects_and_one_project_a_line() {
    let posts = |source| [(source, bundle("1", 7)), (source, bundle("2", 7))];
    let none = readings("measures-none", &[], &posts("triage"));
    assert_eq!(
        none,
        [0, 0, 0],
        "the worker lists two projects that no row holds"
    );
    let [first, equal] = posts(ALPHA);
    let apart = [first, equal, (BETA, bundle("3", 8))];
    assert_eq!(readings("measures-apart", &BOTH, &apart), [2, 1, 0]);
}
