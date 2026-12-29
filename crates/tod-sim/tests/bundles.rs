#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tod_core::ports::failure_bundles::finding;
use tod_sim::cli::{FAILED, PASSED, REFUSED, USAGE, run};
use tod_sim::report::{Case, Failure, FailureId, Report};

const BUILD: &str = "0123456789abcdef0123456789abcdef01234567";
const SEED: &str = "9007199254740993";

fn failed(case: &'static str, seed: u64) -> Report {
    let mut report = Report::new(case, seed);
    report.failure = Some(Failure {
        id: FailureId::Clause("I6.c".to_owned()),
        detail: "a stale lease's commit applied".to_owned(),
    });
    report
}

const FAILING: Case = Case {
    name: "made::a \"quoted\" case",
    invariant: 6,
    run: |seed, _| failed(FAILING.name, seed),
};
const BUNDLE: &str = r#"{"build":"0123456789abcdef0123456789abcdef01234567","seed":9007199254740993,"invariant":"made::a \"quoted\" case I6.c","artifacts":[]}"#;
const TWIN: Case = Case {
    name: "made::twin",
    invariant: 6,
    run: |seed, _| failed(TWIN.name, seed),
};
const PASSING: Case = Case {
    name: "made::passing",
    invariant: 6,
    run: |seed, _| Report::new(PASSING.name, seed),
};
const PANICKING: Case = Case {
    name: "made::panicking",
    invariant: 6,
    run: |_, _| panic!("the case's own panic"),
};
const MISNAMED: Case = Case {
    name: "made::misnamed",
    invariant: 6,
    run: |seed, _| failed(TWIN.name, seed),
};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let name = format!("bundles-{name}-{}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir(&dir).expect("a new scratch directory");
        Self(dir)
    }

    fn files(&self) -> Vec<(String, Vec<u8>)> {
        let entries = fs::read_dir(&self.0).expect("the scratch directory lists");
        let mut files: Vec<_> = entries
            .map(|entry| {
                let entry = entry.expect("an entry");
                let name = entry.file_name().into_string().expect("a UTF-8 name");
                (name, fs::read(entry.path()).expect("the entry's bytes"))
            })
            .collect();
        files.sort();
        files
    }

    fn run(&self, cases: &[Case], build: &str) -> (u8, String) {
        let directory = self.0.to_str().expect("a UTF-8 path");
        let flags = ["--bundles", directory, "--build", build];
        driven(cases, &[&["--seed", SEED][..], &flags].concat())
    }

    fn finish(self) {
        fs::remove_dir_all(self.0).expect("the scratch directory is removed");
    }
}

fn driven(cases: &[Case], args: &[&str]) -> (u8, String) {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let mut out = Vec::new();
    let status = run(cases, &args, &mut out);
    (status, String::from_utf8(out).expect("the output is text"))
}

fn named(bytes: &[u8]) -> String {
    let file: Value = serde_json::from_slice(bytes).expect("one object");
    let text = |name: &str| file[name].as_str().expect("a text");
    let seed = file["seed"].as_u64().expect("a number");
    let id = finding(text("build"), seed, text("invariant")).expect("a finding");
    format!("{id}.json")
}

#[test]
fn a_failed_run_leaves_one_file_under_the_finding_of_the_three_values_it_holds() {
    let panicked = BUNDLE.replace(r#"a \"quoted\" case I6.c"#, "panicking panic");
    for (case, bytes) in [(FAILING, BUNDLE), (PANICKING, &panicked)] {
        let scratch = Scratch::new("one");
        let (status, out) = scratch.run(&[case], BUILD);
        assert_eq!(status, FAILED, "{out}");
        assert!(!out.contains("tod-sim: bundle"), "{out}");
        let bytes = bytes.as_bytes();
        assert_eq!(scratch.files(), [(named(bytes), bytes.to_vec())]);
        scratch.finish();
    }
}

#[test]
fn a_passing_run_leaves_no_file_and_the_flags_change_no_output_of_a_run() {
    let scratch = Scratch::new("passing");
    fs::write(scratch.0.join("kept"), "kept").expect("a file of the case's own");
    let before = scratch.files();
    let plain = |case| driven(&[case], &["--seed", SEED]);
    let passed = scratch.run(&[PASSING], BUILD);
    assert_eq!((passed.0, &passed), (PASSED, &plain(PASSING)));
    assert_eq!(scratch.files(), before);
    let failed = scratch.run(&[FAILING], BUILD);
    assert_eq!((failed.0, &failed), (FAILED, &plain(FAILING)));
    scratch.finish();
}

#[test]
fn a_run_whose_line_is_not_written_leaves_a_file_only_where_its_own_report_failed() {
    let scratch = Scratch::new("refused-writer");
    let directory = scratch.0.to_str().expect("a UTF-8 path");
    let flags = ["--seed", SEED, "--bundles", directory, "--build", BUILD];
    for (case, files) in [(PASSING, 0), (MISNAMED, 0), (FAILING, 1)] {
        let mut full: &mut [u8] = &mut [];
        let status = run(&[case], &flags.map(str::to_owned), &mut full);
        assert_eq!(status, FAILED, "{}", case.name);
        assert_eq!(scratch.files().len(), files, "{}", case.name);
    }
    scratch.finish();
}

#[test]
fn a_second_run_of_one_failure_replaces_the_read_only_file_under_its_name() {
    let scratch = Scratch::new("twice");
    let bytes = BUNDLE.as_bytes();
    let own = scratch.0.join(named(bytes));
    scratch.run(&[FAILING], BUILD);
    fs::write(&own, "other bytes").expect("the first run's file");
    fs::set_permissions(&own, fs::Permissions::from_mode(0o444)).expect("the file's mode");
    scratch.run(&[FAILING], BUILD);
    assert_eq!(scratch.files(), [(named(bytes), bytes.to_vec())]);
    scratch.finish();
}

#[test]
fn a_write_that_fails_gives_one_line_of_its_step_and_leaves_no_other_name() {
    let scratch = Scratch::new("unwritten");
    let name = named(BUNDLE.as_bytes());
    let (_, plain) = driven(&[FAILING], &["--seed", SEED]);
    let mode = |mode| fs::set_permissions(&scratch.0, fs::Permissions::from_mode(mode));
    fs::create_dir(scratch.0.join(&name)).expect("a directory under the bundle's name");
    for (step, code) in [("rename", 21), ("create", 13)] {
        let error = std::io::Error::from_raw_os_error(code);
        let line = format!("tod-sim: bundle {name} not written: {step}: {error}\n");
        let ran = scratch.run(&[FAILING], BUILD);
        assert_eq!(ran, (FAILED, format!("{plain}{line}")));
        let entries = fs::read_dir(&scratch.0).expect("the scratch directory lists");
        assert_eq!(entries.count(), 1, "the case's own directory alone: {step}");
        mode(0o500).expect("a directory that takes no name");
    }
    mode(0o700).expect("a directory that can be removed");
    scratch.finish();
}

#[test]
fn two_cases_that_fail_at_one_seed_with_one_failure_id_leave_two_files() {
    let scratch = Scratch::new("two");
    let twin = BUNDLE.replace(r#"a \"quoted\" case"#, "twin");
    let (status, out) = scratch.run(&[FAILING, TWIN], BUILD);
    assert_eq!(status, FAILED, "{out}");
    let mut files = [BUNDLE, &twin].map(|bytes| (named(bytes.as_bytes()), bytes.into()));
    files.sort();
    assert_eq!(scratch.files(), files);
    scratch.finish();
}

#[test]
fn a_line_that_breaks_a_rule_of_the_flags_is_refused_ahead_of_its_seeds_and_runs_no_case() {
    let scratch = Scratch::new("refused");
    let (absent, file) = (scratch.0.join("absent"), scratch.0.join("file"));
    fs::write(&file, "a regular file").expect("a file of the case's own");
    let before = scratch.files();
    let path = |path: &Path| path.to_str().expect("a UTF-8 path").to_owned();
    let (directory, absent, file) = (path(&scratch.0), path(&absent), path(&file));
    let grammar = "a build is 1 to 256 ASCII letters, digits, '.', '_' and '-', the first a letter or a digit";
    let long = "b".repeat(257);
    let given = |directory: &str, build: &str| {
        ["--bundles", directory, "--build", build].map(str::to_owned)
    };
    let build = |build: &str| {
        let reason = format!("--build {build}: {grammar}");
        (given(&directory, build).to_vec(), reason)
    };
    let whole = given(&directory, BUILD);
    let missing = std::io::Error::from_raw_os_error(2);
    let rows = [
        (whole[..2].to_vec(), "--bundles needs --build".into()),
        (whole[2..].to_vec(), "--build needs --bundles".into()),
        ([&whole[..2], &whole].concat(), "give --bundles once".into()),
        ([&whole[2..], &whole].concat(), "give --build once".into()),
        (
            given(&absent, BUILD).to_vec(),
            format!("--bundles {absent}: {missing}"),
        ),
        (
            given(&file, BUILD).to_vec(),
            format!("--bundles {file}: the path names no directory"),
        ),
        build(""),
        build(&long),
        build("b\u{e9}"),
    ];
    for (flags, reason) in rows {
        for seeds in [["--seed", SEED], ["--seeds", &absent]] {
            let args = [&seeds.map(str::to_owned)[..], &flags].concat();
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let (status, out) = driven(&[FAILING], &args);
            assert_eq!(out, format!("tod-sim: {reason}\n{USAGE}\n"));
            assert_eq!(status, REFUSED, "{reason}");
            assert_eq!(scratch.files(), before, "{reason}");
        }
    }
    scratch.finish();
}

#[test]
fn a_build_admits_256_bytes_and_the_named_bytes_alone_at_the_first_place_and_behind_it() {
    const FIRST: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let scratch = Scratch::new("grammar");
    let admitted = |build: &str| match scratch.run(&[PASSING], build).0 {
        PASSED => true,
        REFUSED => false,
        status => panic!("status {status} for {build:?}"),
    };
    for byte in 0..=0x7f_u8 {
        let text = char::from(byte);
        let first = FIRST.contains(&byte);
        let behind = first || b"._-".contains(&byte);
        assert_eq!(admitted(&format!("{text}a")), first, "{text:?} first");
        assert_eq!(admitted(&format!("a{text}")), behind, "{text:?} behind");
    }
    assert!(admitted(&"b".repeat(256)));
    scratch.finish();
}

const fn text(bytes: &'static [u8]) -> &'static str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => panic!("the bytes are ASCII"),
    }
}

const AT_BOUND: Case = Case {
    name: text(&[b'c'; 251]),
    invariant: 6,
    run: |seed, _| failed(AT_BOUND.name, seed),
};
const PAST_BOUND: Case = Case {
    name: text(&[b'c'; 252]),
    invariant: 6,
    run: |seed, _| failed(PAST_BOUND.name, seed),
};

#[test]
fn an_invariant_s_text_of_256_bytes_leaves_a_file_and_one_of_257_bytes_one_line() {
    let line = "tod-sim: bundle not written: the invariant's text is over 256 bytes\n";
    for (case, files, line) in [(AT_BOUND, 1, ""), (PAST_BOUND, 0, line)] {
        let scratch = Scratch::new("long");
        let (_, plain) = driven(&[case], &["--seed", SEED]);
        let ran = scratch.run(&[case], BUILD);
        assert_eq!(ran, (FAILED, format!("{plain}{line}")));
        assert_eq!(scratch.files().len(), files, "{line}");
        scratch.finish();
    }
}
