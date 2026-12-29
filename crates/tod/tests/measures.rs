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

use root::{ALPHA, BETA, bundle, made};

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
    readings("measures-two", &[ALPHA, BETA], &posts)
}

fn line(measure: &str, value: usize) -> String {
    format!(r#"tod-measure {{"measure":"{measure}","value":{value},"made":true}}"#)
}

mod measure {
    use super::{NAMES, line, of_two_projects};

    fn print(at: usize) {
        eprintln!("{}", line(NAMES[at], of_two_projects()[at]));
    }

    #[test]
    fn projects_onboarded() {
        print(0);
    }

    #[test]
    fn projects_spanned() {
        print(1);
    }

    #[test]
    fn cross_project_changes() {
        print(2);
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

fn printed(measure: &str) -> [String; 2] {
    let binary = std::env::current_exe().expect("the test binary's path");
    let case = format!("measure::{measure}");
    let ran = Command::new(binary)
        .args([&case, "--nocapture", "--exact"])
        .output()
        .expect("the case runs");
    assert!(ran.status.success(), "{ran:?}");
    [ran.stdout, ran.stderr].map(|text| String::from_utf8(text).expect("a text"))
}

#[test]
fn a_repeat_across_two_projects_reads_2_2_and_1_and_each_case_prints_its_line_on_standard_error() {
    assert_eq!(of_two_projects(), [2, 2, 1]);
    for (measure, value) in NAMES.into_iter().zip([2, 2, 1]) {
        let [output, error] = printed(measure);
        assert_eq!(output.matches("tod-measure").count(), 0, "{output}");
        assert_eq!(error.matches("tod-measure").count(), 1, "{error}");
        let form = serde_json::json!({"measure": measure, "value": value, "made": true});
        assert_eq!(read(&error), [form], "{error}");
    }
}

#[test]
fn a_root_with_no_project_reads_0_0_and_0_and_equal_bundles_of_one_project_leave_the_third_at_0() {
    let posts = |source| [(source, bundle("1", 7)), (source, bundle("2", 7))];
    let none = readings("measures-none", &[], &posts("triage"));
    assert_eq!(none, [0, 0, 0]);
    let one = readings("measures-one", &[ALPHA, BETA], &posts(ALPHA));
    assert_eq!(one, [2, 1, 0]);
}
