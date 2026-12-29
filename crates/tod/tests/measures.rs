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

fn read(measure: &str, text: &str) -> Vec<u64> {
    let objects = text
        .lines()
        .filter_map(|line| line.strip_prefix("tod-measure "));
    let objects = objects.filter(|text| text.starts_with('{') && text.ends_with('}'));
    let read = objects.map(|text| serde_json::from_str::<Value>(text).expect("a JSON object"));
    let own = read.filter(|object| object["measure"] == measure);
    own.map(|object| object["value"].as_u64().expect("a JSON integer"))
        .collect()
}

#[test]
fn a_repeat_across_two_projects_reads_2_2_and_1_and_each_line_parses_to_its_value() {
    let values = of_two_projects();
    assert_eq!(values, [2, 2, 1]);
    for (measure, value) in NAMES.into_iter().zip(values) {
        let text = line(measure, value);
        assert_eq!(read(measure, &text), [value as u64], "{text}");
        let object = text.strip_prefix("tod-measure ").expect("the line's head");
        let object: Value = serde_json::from_str(object).expect("a JSON object");
        let form = serde_json::json!({"measure": measure, "value": value, "made": true});
        assert_eq!(object, form);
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
