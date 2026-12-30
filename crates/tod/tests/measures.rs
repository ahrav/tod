#[path = "service/case.rs"]
mod case;
#[path = "p7/hosting.rs"]
mod hosting;
#[path = "measures/members.rs"]
mod members;
#[path = "p7/peer.rs"]
#[allow(dead_code, reason = "these cases take one way through the runner")]
mod peer;
#[path = "measures/reader.rs"]
mod reader;
#[path = "measures/root.rs"]
mod root;
#[path = "measures/stopped.rs"]
mod stopped;
#[path = "measures/values.rs"]
mod values;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use root::{ALPHA, BETA, BOTH, Root, bundle, made};

const ROOT: &str = "TOD_MEASURE_ROOT";

const NAMES: [&str; 7] = [
    "projects_onboarded",
    "projects_spanned",
    "cross_project_changes",
    "relationship_rediscoveries",
    "contention_delay_s",
    "hot_bytes_over_limit",
    "runs_over_host",
];

fn projects(judgment: &Value) -> usize {
    let cited = judgment["cited"].as_array().into_iter().flatten();
    let names = [&judgment["home"]].into_iter().chain(cited);
    let names: BTreeSet<_> = names.filter_map(Value::as_str).collect();
    names.len()
}

fn read_of(name: &str, gained: &[&str], posts: &[(&str, String)]) -> (Root, [usize; 3]) {
    let (root, document) = made(name, gained, posts);
    let document: Value = serde_json::from_str(&document).expect("a document");
    let lines = root.lines();
    let onboarded = document["projects"].as_array().map_or(0, Vec::len);
    let judgment = |line: &String| serde_json::from_str(line).expect("a judgment");
    let judgments: Vec<Value> = lines.iter().map(judgment).collect();
    assert_eq!(judgments.len(), posts.len(), "one line a bundle: {lines:?}");
    let spanned = judgments.iter().map(projects).max();
    let changes = judgments.iter().filter(|line| projects(line) > 1);
    let readings = [onboarded, spanned.unwrap_or(0), changes.count()];
    (root, readings)
}

fn readings(name: &str, gained: &[&str], posts: &[(&str, String)]) -> [usize; 3] {
    let (root, readings) = read_of(name, gained, posts);
    root.finish();
    readings
}

fn of_two_projects(name: &str) -> (Root, [usize; 3]) {
    let posts = [(BETA, bundle("b-1", 7)), (ALPHA, bundle("a-1", 7))];
    read_of(name, &BOTH, &posts)
}

mod measure {
    const _: () = assert!(
        matches!(module_path!().as_bytes(), b"measures::measure"),
        "the project measures belong to the measures test target"
    );

    use std::io::{self, Write};

    use super::{ROOT, reader};

    fn print(measure: &str) {
        let Some(root) = std::env::var_os(ROOT) else {
            return;
        };
        let reading = reader::line(measure, root.as_ref());
        let reading = reading.unwrap_or_else(|refusal| panic!("{refusal}"));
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

    #[test]
    fn relationship_rediscoveries() {
        print("relationship_rediscoveries");
    }

    #[test]
    fn contention_delay_s() {
        print("contention_delay_s");
    }

    #[test]
    fn hot_bytes_over_limit() {
        print("hot_bytes_over_limit");
    }

    #[test]
    fn runs_over_host() {
        print("runs_over_host");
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

fn measure_command(measure: &str, root: Option<&Path>) -> Command {
    let binary = std::env::current_exe().expect("the test binary's path");
    let case = format!("measure::{measure}");
    let mut command = Command::new(binary);
    command.args([&case, "--nocapture", "--exact", "--test-threads=1"]);
    command.env_remove(ROOT).env("RUST_BACKTRACE", "0");
    command.envs(root.map(|root| (ROOT, root)));
    command
}

#[track_caller]
fn outcome(measure: &str, root: Option<&Path>) -> (bool, String) {
    let ran = measure_command(measure, root).output();
    let ran = ran.expect("the case runs");
    let output = String::from_utf8(ran.stdout).unwrap();
    assert!(output.contains("running 1 test\n"), "{output}");
    assert!(!output.contains("tod-measure"), "{output}");
    (ran.status.success(), String::from_utf8(ran.stderr).unwrap())
}

#[track_caller]
fn prints(root: &Path, measure: &str, value: &str) {
    let line = format!("tod-measure {{\"measure\": \"{measure}\", \"value\": {value}}}\n");
    assert_eq!(outcome(measure, Some(root)), (true, line), "{measure}");
}

#[track_caller]
fn refuses(root: &Path, measure: &str) -> String {
    let (passed, errors) = outcome(measure, Some(root));
    assert!(!passed && !errors.contains("tod-measure"), "{errors}");
    let (_, told) = errors.split_once(" panicked at ").expect("a panic");
    let told: Vec<_> = told.lines().skip(1).collect();
    assert!(
        told[1].starts_with("note: "),
        "a message of one line: {told:?}"
    );
    told[0].to_owned()
}

#[test]
fn a_repeat_across_two_projects_reads_2_2_and_1_and_each_case_prints_its_line_on_standard_error() {
    let (root, readings) = of_two_projects("measures-two");
    assert_eq!(readings, [2, 2, 1]);
    let data = root.data();
    for (measure, value) in NAMES.into_iter().zip([2, 2, 1]) {
        let ran = measure_command(measure, Some(&data)).output();
        let ran = ran.expect("the case runs");
        assert!(ran.status.success(), "{ran:?}");
        let output = String::from_utf8(ran.stdout).unwrap();
        assert!(!output.contains("tod-measure"), "{output}");
        let expected = format!("tod-measure {{\"measure\": \"{measure}\", \"value\": {value}}}\n");
        assert_eq!(String::from_utf8(ran.stderr).unwrap(), expected);

        let (reader, writer) = std::io::pipe().unwrap();
        let mut child = measure_command(measure, Some(&data))
            .stdout(writer.try_clone().unwrap())
            .stderr(writer)
            .spawn()
            .expect("the case runs with its streams joined");
        let joined = std::io::read_to_string(reader).unwrap();
        assert!(child.wait().unwrap().success(), "{joined}");
        let form = serde_json::json!({"measure": measure, "value": value});
        assert_eq!(read(&joined), [form], "{joined}");
    }
    root.finish();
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
