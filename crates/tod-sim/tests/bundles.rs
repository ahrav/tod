#![cfg(unix)]

#[path = "support/bundle_directory.rs"]
mod bundle_directory;

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tod_core::ports::failure_bundles::{BundleError, finding};
use tod_sim::bundle::Bundle;
use tod_sim::cli::{FAILED, PASSED, REFUSED, USAGE, run};
use tod_sim::report::{Case, Failure, FailureId, Report};

const BUILD: &str = "0123456789abcdef0123456789abcdef01234567";
const SEED: &str = "9007199254740993";

fn failed(case: &'static str, seed: u64) -> Report {
    failed_by("I6.c", case, seed)
}

fn failed_by(clause: &str, case: &'static str, seed: u64) -> Report {
    let mut report = Report::new(case, seed);
    report.failure = Some(Failure {
        id: FailureId::Clause(clause.to_owned()),
        detail: "a stale lease's commit applied".to_owned(),
    });
    report
}

const FAILING: Case = Case {
    name: "made::\"quoted\"",
    invariant: 6,
    run: |seed, _| failed(FAILING.name, seed),
};
const BUNDLE: &str = r#"{"build":"0123456789abcdef0123456789abcdef01234567","seed":9007199254740993,"invariant":"made::\"quoted\" I6.c","artifacts":[]}"#;
const TWIN: Case = Case {
    name: "made::twin",
    invariant: 6,
    run: |seed, _| failed(TWIN.name, seed),
};
const ESCAPED: Case = Case {
    name: "made::\\\u{1}",
    invariant: 6,
    run: |seed, _| failed(ESCAPED.name, seed),
};
const SPLIT: Case = Case {
    name: "a",
    invariant: 6,
    run: |seed, _| failed_by("b c", SPLIT.name, seed),
};
const SPACED: Case = Case {
    name: "a b",
    invariant: 6,
    run: |seed, _| failed_by("c", SPACED.name, seed),
};
const NAMELESS: Case = Case {
    name: "",
    invariant: 6,
    run: |seed, _| failed(NAMELESS.name, seed),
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
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
        Self(bundle_directory::create(root, name))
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
    let panicked = BUNDLE.replace(r#"\"quoted\" I6.c"#, "panicking panic");
    let escaped = BUNDLE.replace(r#"\"quoted\""#, r"\\\u0001");
    for (case, bytes) in [
        (FAILING, BUNDLE),
        (PANICKING, &panicked),
        (ESCAPED, &escaped),
    ] {
        let scratch = Scratch::new("one");
        let (status, out) = scratch.run(&[case], BUILD);
        assert_eq!(status, FAILED, "{out}");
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

const FAULT: &str = "the writer's own fault";

struct FaultyWriter {
    fault: Option<fn() -> io::Error>,
    persistent: bool,
    kept: Vec<u8>,
}

impl Write for FaultyWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let fault = if self.persistent {
            self.fault
        } else {
            self.fault.take()
        };
        match fault {
            Some(fault) => Err(fault()),
            None => self.kept.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_report_line_that_is_refused_or_unwinds_leaves_the_report_s_own_file_and_no_bundle_line() {
    let refused: fn() -> io::Error = || io::Error::other(FAULT);
    let unwound: fn() -> io::Error = || panic!("{FAULT}");
    let own = [(named(BUNDLE.as_bytes()), BUNDLE.into())];
    for (fault, persistent) in [(refused, false), (unwound, false), (unwound, true)] {
        for (case, files) in [(PASSING, &[][..]), (FAILING, &own)] {
            let scratch = Scratch::new("faulty-writer");
            let directory = scratch.0.to_str().expect("a UTF-8 path");
            let flags = ["--seed", SEED, "--bundles", directory, "--build", BUILD];
            let [bundled, plain] = [&flags[..], &flags[..2]].map(|args| {
                let args: Vec<String> = args.iter().map(ToString::to_string).collect();
                let (fault, kept) = (Some(fault), Vec::new());
                let mut out = FaultyWriter {
                    fault,
                    persistent,
                    kept,
                };
                if persistent && args.len() == 2 {
                    let plain = || run(&[case], &args, &mut out);
                    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(plain)).is_err());
                } else {
                    assert_eq!(run(&[case], &args, &mut out), FAILED, "{}", case.name);
                }
                String::from_utf8(out.kept).expect("the output is text")
            });
            assert!(persistent || plain.contains(FAULT), "{plain}");
            assert_eq!(bundled, plain);
            assert_eq!(scratch.files(), files, "{}", case.name);
            scratch.finish();
        }
    }
}

#[test]
fn a_report_of_another_case_behind_a_failed_run_leaves_no_second_file_and_no_bundle_line() {
    let scratch = Scratch::new("misnamed");
    let cases = [FAILING, MISNAMED];
    let ran = scratch.run(&cases, BUILD);
    assert_eq!(ran, driven(&cases, &["--seed", SEED]));
    let bytes = BUNDLE.as_bytes();
    assert_eq!(scratch.files(), [(named(bytes), bytes.to_vec())]);
    scratch.finish();
}

#[test]
fn each_seed_of_a_list_that_fails_leaves_the_file_of_its_own_seed() {
    let scratch = Scratch::new("list");
    let directory = scratch.0.to_str().expect("a UTF-8 path");
    let list = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/seeds/order.txt");
    let flags = ["--seeds", list, "--bundles", directory, "--build", BUILD];
    let (status, out) = driven(&[FAILING, PASSING], &flags);
    assert_eq!(status, FAILED, "{out}");
    let mut files = ["5", "6"].map(|seed| {
        let bytes = BUNDLE.replace(SEED, seed).into_bytes();
        (named(&bytes), bytes)
    });
    files.sort();
    assert_eq!(scratch.files(), files);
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
    let left = others(0..2);
    for (name, bytes) in &left {
        fs::write(scratch.0.join(name), bytes).expect("another writer's file");
    }
    let ran = scratch.run(&[FAILING], BUILD);
    assert_eq!(ran, driven(&[FAILING], &["--seed", SEED]));
    let files = [vec![(named(bytes), bytes.to_vec())], left].concat();
    assert_eq!(scratch.files(), files);
    scratch.finish();
}

fn others(taken: std::ops::Range<u32>) -> Vec<(String, Vec<u8>)> {
    let (name, id) = (named(BUNDLE.as_bytes()), std::process::id());
    let other = |nth| {
        (
            format!("{name}.{id}-{nth}.tmp"),
            format!("left {nth}").into(),
        )
    };
    let mut others: Vec<_> = taken.map(other).collect();
    others.sort();
    others
}

#[test]
fn a_write_takes_the_free_one_of_64_other_names_and_gives_one_line_where_all_are_taken() {
    let name = named(BUNDLE.as_bytes());
    let written = driven(&[FAILING], &["--seed", SEED]);
    for (taken, expected, bytes) in [
        (1..64, written.clone(), BUNDLE),
        (0..63, written, BUNDLE),
        (0..64, unwritten("create", 17), "other bytes"),
    ] {
        let scratch = Scratch::new("taken");
        fs::write(scratch.0.join(&name), "other bytes").expect("a file under the bundle's name");
        for (name, bytes) in others(taken.clone()) {
            fs::write(scratch.0.join(name), bytes).expect("another writer's file");
        }
        assert_eq!(scratch.run(&[FAILING], BUILD), expected, "{taken:?}");
        let own = vec![(name.clone(), bytes.into())];
        assert_eq!(scratch.files(), [own, others(taken)].concat());
        scratch.finish();
    }
}

fn unwritten(step: &str, code: i32) -> (u8, String) {
    let (_, plain) = driven(&[FAILING], &["--seed", SEED]);
    let name = named(BUNDLE.as_bytes());
    let error = std::io::Error::from_raw_os_error(code);
    let line = format!("tod-sim: bundle {name} not written: {step}: {error}\n");
    (FAILED, plain + &line)
}

#[test]
fn a_file_that_is_not_made_or_not_renamed_gives_one_line_and_leaves_no_other_name() {
    let scratch = Scratch::new("unwritten");
    let own = scratch.0.join(named(BUNDLE.as_bytes()));
    fs::create_dir(own).expect("a directory under the bundle's name");
    for (step, code, mode) in [("create", 13, 0o500), ("rename", 21, 0o700)] {
        let set = |mode| fs::set_permissions(&scratch.0, fs::Permissions::from_mode(mode));
        set(mode).expect("the directory's mode");
        let ran = scratch.run(&[FAILING], BUILD);
        set(0o700).expect("a red run leaves a directory that can be emptied");
        assert_eq!(ran, unwritten(step, code));
        let entries = fs::read_dir(&scratch.0).expect("the scratch directory lists");
        assert_eq!(entries.count(), 1, "the case's own directory alone: {step}");
    }
    scratch.finish();
}

#[test]
fn a_directory_that_refuses_a_listing_takes_a_file() {
    let scratch = Scratch::new("unlisted");
    let set = |mode| fs::set_permissions(&scratch.0, fs::Permissions::from_mode(mode));
    set(0o300).expect("the directory's mode");
    let listed = fs::read_dir(&scratch.0).map(drop);
    let ran = scratch.run(&[FAILING], BUILD);
    set(0o700).expect("a red run leaves a directory that can be emptied");
    let refused = listed.expect_err("the directory refuses a listing");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(ran, driven(&[FAILING], &["--seed", SEED]));
    let bytes = BUNDLE.as_bytes();
    assert_eq!(scratch.files(), [(named(bytes), bytes.to_vec())]);
    scratch.finish();
}

#[test]
fn a_file_whose_bytes_are_refused_gives_one_line_and_leaves_the_directory_as_it_stood() {
    const LIMITED: &str = "TOD_SIM_BUNDLES_LIMITED";
    if let Some(directory) = std::env::var_os(LIMITED) {
        let ran = Scratch(directory.into()).run(&[FAILING], BUILD);
        assert_eq!(ran, unwritten("write", 27));
        return;
    }
    let scratch = Scratch::new("limited");
    let own = "a_file_whose_bytes_are_refused_gives_one_line_and_leaves_the_directory_as_it_stood";
    let run_limited = || {
        let ran = Command::new("/bin/sh")
            .args(["-c", "trap '' XFSZ && ulimit -f 0 && exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().expect("the test binary's path"))
            .args(["--exact", own])
            .env(LIMITED, &scratch.0)
            .output()
            .expect("the shell runs");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && out.contains("1 passed"), "{ran:?}");
    };
    run_limited();
    assert_eq!(scratch.files(), []);
    let standing = (named(BUNDLE.as_bytes()), b"other bytes".to_vec());
    fs::write(scratch.0.join(&standing.0), &standing.1).expect("a file under the bundle's name");
    run_limited();
    assert_eq!(scratch.files(), [standing]);
    scratch.finish();
}

#[test]
fn two_cases_that_fail_at_one_seed_with_one_failure_id_leave_two_files() {
    let scratch = Scratch::new("two");
    let twin = BUNDLE.replace(r#"\"quoted\""#, "twin");
    let (status, out) = scratch.run(&[FAILING, TWIN], BUILD);
    assert_eq!(status, FAILED, "{out}");
    assert_eq!(out, driven(&[FAILING, TWIN], &["--seed", SEED]).1);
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

#[test]
fn an_invariant_s_text_of_256_bytes_leaves_a_file_and_one_of_257_bytes_one_line() {
    let line = "tod-sim: bundle not written: the invariant's text is over 256 bytes\n";
    for (bytes, files, line) in [(256, 1, ""), (257, 0, line)] {
        let scratch = Scratch::new("long");
        let name = "c".repeat(bytes - " panic".len()).leak();
        let case = Case { name, ..PANICKING };
        let (_, plain) = driven(&[case], &["--seed", SEED]);
        let ran = scratch.run(&[case], BUILD);
        assert_eq!(ran, (FAILED, format!("{plain}{line}")));
        assert_eq!(scratch.files().len(), files, "{bytes} bytes");
        scratch.finish();
    }
}

#[test]
fn a_chosen_case_whose_name_is_empty_or_holds_a_space_is_refused_under_the_flags_alone() {
    let scratch = Scratch::new("spaced");
    let directory = scratch.0.to_str().expect("a UTF-8 path");
    let flags = ["--bundles", directory, "--build", BUILD];
    for case in [SPACED, NAMELESS] {
        let cases = [SPLIT, case];
        let absent = [&["--seeds", "an absent file"][..], &flags].concat();
        let reason = format!(
            "--bundles: the case name {:?} is empty or holds a space",
            case.name
        );
        let refused = (REFUSED, format!("tod-sim: {reason}\n{USAGE}\n"));
        assert_eq!(driven(&cases, &absent), refused);
        assert_eq!(scratch.run(&cases, BUILD), refused);
        assert_eq!(scratch.files(), []);
        assert_eq!(driven(&cases, &["--seed", SEED]).0, FAILED);
    }
    let chosen = [&["--seed", SEED, "--case", SPLIT.name][..], &flags].concat();
    let ran = driven(&[SPLIT, SPACED], &chosen);
    assert_eq!(ran, driven(&[SPLIT], &["--seed", SEED]));
    let bytes = BUNDLE.replace(r#"made::\"quoted\" I6.c"#, "a b c");
    assert_eq!(
        scratch.files(),
        [(named(bytes.as_bytes()), bytes.into_bytes())]
    );
    scratch.finish();
}

#[test]
fn a_bundle_takes_a_build_of_any_text_and_no_case_name_that_is_empty_or_holds_a_space() {
    let new = |build, case, clause: &str| {
        let failure = FailureId::Clause(clause.to_owned());
        Bundle::new(build, case, 7, &failure)
    };
    let bundle = new("a \"b\\", "a", "b c").expect("a bundle");
    let text = r#"{"build":"a \"b\\","seed":7,"invariant":"a b c","artifacts":[]}"#;
    assert_eq!(
        (&*bundle.name, &*bundle.text),
        (&*named(text.as_bytes()), text)
    );
    for (case, clause) in [("a b", "c"), ("", "a b c")] {
        let refused = new(BUILD, case, clause).expect_err("a refused case name");
        assert_eq!(refused, BundleError::Malformed, "{case:?}");
    }
}

#[test]
fn no_name_of_the_binary_s_two_case_lists_is_empty_or_holds_a_space() {
    let listed = tod_sim::cases::all().into_iter();
    for case in listed.chain(tod_sim::replay_cases::CASES) {
        assert!(!case.name.is_empty(), "invariant {}", case.invariant);
        assert!(!case.name.contains(' '), "{:?}", case.name);
    }
}
