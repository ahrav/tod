//! These tests exercise `tod::serve::entry` with real adapters. Each case controls the store clock, the wait and
//! the stop points.

#[path = "service/parent_arms.rs"]
mod parent_arms;
#[path = "service/support.rs"]
mod support;

use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use tod::serve::health::Status;
use tod::serve::run::{Stepped, Woke};
use tod::serve::stop::Stop;
use tod_kernel::{EndCause, PassKind};

use support::{Case, LINE, Log, START, Seen, StoreClock};

fn start(case: &Case) -> u8 {
    let clock = StoreClock::at(START);
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    tod::serve::entry(support::line(), case.root(), host, support::tls())
}

fn claimed(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed)
}

fn finished(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Ended(EndCause::Finished))
}

/// `support::spawn` launches `child` to run `tod::serve::entry` in the child's working directory with the
/// parent's arguments. The process exits with the entry's status.
#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    let clock = StoreClock::at(START);
    let layout = tod::serve::layout::Layout::new(&dir).expect("the case root resolves");
    let mut wait = support::done_at_first_wait();
    let (root, stops) = match role.as_str() {
        "panic" => (
            dir.clone(),
            support::stops(|stop| {
                if let Stop::Stepped(_) = stop {
                    panic!("a planted panic at the loop's stop point");
                }
            }),
        ),
        "relative" => {
            let elsewhere = dir.join("elsewhere");
            let stops = support::stops(move |stop| {
                if let Stop::Starting = stop {
                    std::env::set_current_dir(&elsewhere).expect("the working directory moves");
                }
            });
            (std::path::PathBuf::from("."), stops)
        }
        "empty" => (std::path::PathBuf::new(), support::no_stops()),
        #[cfg(target_os = "linux")]
        "order" => {
            let (tod, random) = (
                layout.tod().to_path_buf(),
                Path::new(tod_host_os::RANDOM_DEVICE),
            );
            let seen = move || {
                let table = std::fs::read_dir("/proc/self/fd").expect("the descriptor table");
                let targets = table
                    .filter_map(|entry| std::fs::read_link(entry.expect("an entry").path()).ok());
                let open = targets.filter(|target| target == random).count();
                let names: Vec<String> = support::listing(&tod)
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect();
                format!("{open} {}", names.join(","))
            };
            let stepped = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Starting => println!("@starting {}", seen()),
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    println!("@stepped {}", seen());
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        "ready" | "hold published" => {
            let read = layout.clone();
            let hold = role == "hold published";
            let stepped = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Written(status) => println!("@written {}", status.word()),
                Stop::Starting if hold => {
                    println!("@published");
                    held();
                }
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    println!("@stepped {}", support::status(&read).0);
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        "unpublished" => {
            let live = layout.health().to_path_buf();
            let stops = support::stops(move |stop| match stop {
                Stop::Written(status) => {
                    println!("@written {}", status.word());
                    if status == Status::Unhealthy(tod::serve::health::Reason::Gate) {
                        std::fs::remove_file(&live).expect("the live file is removed");
                        std::fs::create_dir(&live).expect("a directory at the live name");
                    }
                }
                Stop::Stepped(_) => println!("@stepped"),
                _ => {}
            });
            (dir.clone(), stops)
        }
        #[cfg(target_os = "linux")]
        "stalled" => {
            eprintln!("@filled {}", support::fill(std::io::stdout()));
            let mut waits = 0;
            wait = Box::new(move |_| {
                waits += 1;
                if waits == 1 {
                    support::append(&layout, &["a"]);
                    return Woke::Again;
                }
                eprintln!("@waited {waits}");
                held();
                Woke::Done
            });
            (dir.clone(), support::no_stops())
        }
        "fault" => {
            let mut waits = 0;
            wait = Box::new(move |_| {
                waits += 1;
                if waits > 1 {
                    return Woke::Done;
                }
                let file = layout
                    .data()
                    .join("records")
                    .join(tod_store_sqlite::FILE_NAME);
                let connection =
                    rusqlite::Connection::open(file).expect("a connection of the case");
                connection
                    .execute("DELETE FROM meta", [])
                    .expect("the meta row is deleted");
                Woke::Again
            });
            (dir.clone(), support::no_stops())
        }
        "stacks" => {
            println!("@fit {}", fitting());
            let stepped = std::sync::atomic::AtomicBool::new(false);
            let stops = support::stops(move |stop| match stop {
                Stop::Written(status) => {
                    let reason = match status {
                        Status::Unhealthy(reason) => reason.word(),
                        Status::Starting | Status::Healthy => "none",
                    };
                    println!("@written {} {reason}", status.word());
                }
                Stop::Stepped(_) if !stepped.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                    println!("@stepped");
                }
                _ => {}
            });
            (dir.clone(), stops)
        }
        "up" => {
            wait = Box::new(|_| {
                let mut rest = Vec::new();
                let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut rest);
                Woke::Done
            });
            (dir.clone(), support::no_stops())
        }
        "blob fault" => {
            let at = clock.clone();
            let mut armed = false;
            wait = Box::new(move |_| {
                if armed {
                    return Woke::Done;
                }
                assert_eq!(support::status(&layout), support::gate());
                let records = support::open_records(&layout, &at);
                let scope = support::registered(&records);
                let file = layout.data().join("blobs").join(format!("{scope}.db"));
                let connection = rusqlite::Connection::open(file).expect("the compartment opens");
                connection.execute_batch(
                    "CREATE TRIGGER refuse_put BEFORE INSERT ON blob BEGIN SELECT RAISE(ABORT, 'refused test put'); END;",
                ).expect("the next blob write is refused inside its transaction");
                support::append(&layout, &["fault"]);
                armed = true;
                eprintln!("@blob write armed");
                Woke::Again
            });
            (dir.clone(), support::no_stops())
        }
        // The harness leaves its line `test child ... ` open on standard output, so each line of a hold
        // role opens with a line end.
        "hold" => {
            wait = Box::new(|_| {
                println!("\n@waiting");
                held();
                Woke::Done
            });
            (dir.clone(), support::no_stops())
        }
        "hold staging" | "hold renamed" | "hold written" => {
            let at = role["hold ".len()..].to_owned();
            let stops = support::stops(move |stop| {
                let point = match stop {
                    Stop::Staging(_) => "staging",
                    Stop::Renamed => "renamed",
                    Stop::Written(Status::Starting) => "written",
                    _ => return,
                };
                if point == at {
                    println!("\n@held {point}");
                    held();
                }
            });
            (dir.clone(), stops)
        }
        _ => (dir.clone(), support::no_stops()),
    };
    let tls = support::read_tls();
    let host = support::host(&clock, wait, stops);
    let status = tod::serve::entry(words, &root, host, tls);
    if role == "stacks" {
        println!("@released {}", fitting());
    }
    std::process::exit(i32::from(status));
}

/// `held` returns once the parent closes the child's standard input.
fn held() {
    std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink())
        .expect("the parent closes its input");
}

const CHILD: &str = "child";

/// `fitting` counts how many threads fit at once, up to eight workers and one announcer.
fn fitting() -> usize {
    let hold = Arc::new(Mutex::new(()));
    let held = hold.lock().unwrap_or_else(PoisonError::into_inner);
    let mut probes = Vec::new();
    while probes.len() < 9 {
        let hold = Arc::clone(&hold);
        let Ok(probe) = std::thread::Builder::new().spawn(move || drop(hold.lock())) else {
            break;
        };
        probes.push(probe);
    }
    drop(held);
    let fit = probes.len();
    for probe in probes {
        probe.join().expect("a probe ends");
    }
    fit
}

/// `flood out` writes `support::CAPTURE + 1` bytes to stdout; `flood err` writes the same number to stderr.
#[test]
fn guarded() {
    use std::io::Write;
    let Some((role, _)) = support::role() else {
        return;
    };
    let bytes = match role.split_once(' ') {
        Some(("pour", _)) => 4 * support::CAPTURE,
        _ => support::CAPTURE + 1,
    };
    let flood = vec![b'x'; bytes];
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    match role.as_str() {
        "flood out" | "pour out" => out.write_all(&flood).and_then(|()| out.flush()),
        "flood err" | "pour err" => err.write_all(&flood),
        _ => Ok(()),
    }
    .expect("the stream takes the flood");
    if role == "park" {
        eprintln!("@park");
    }
    held();
}

mod sv_02_args_refused_line {
    use super::*;

    const REQUIRED: [&str; 8] = [
        "--mode",
        "shadow",
        "--port",
        "1",
        "--destination",
        "private",
        "--region",
        "r",
    ];

    fn with(swap: &[(&str, &str)], extra: &[&str]) -> Vec<String> {
        let mut line: Vec<String> = REQUIRED.iter().map(|word| (*word).to_owned()).collect();
        for (option, value) in swap {
            let at = line
                .iter()
                .position(|word| word == option)
                .expect("an option");
            line[at + 1] = (*value).to_owned();
        }
        line.extend(extra.iter().map(|word| (*word).to_owned()));
        line
    }

    fn refused_lines() -> Vec<Vec<String>> {
        let long = "r".repeat(33);
        let mut lines = vec![
            Vec::new(),
            vec!["--mode".to_owned()],
            vec!["--mode".to_owned(), "shadow".to_owned()],
            REQUIRED[..6]
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            REQUIRED[2..]
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            [&REQUIRED[..2], &REQUIRED[4..]]
                .concat()
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            [&REQUIRED[..4], &REQUIRED[6..]]
                .concat()
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
            [&["serve"], &REQUIRED[..]]
                .concat()
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
        ];
        let swaps: [(&str, &str); 17] = [
            ("--mode", "live"),
            ("--mode", "Shadow"),
            ("--destination", "publish"),
            ("--destination", "test"),
            ("--destination", "public"),
            ("--port", "65536"),
            ("--port", "-1"),
            ("--port", "+1"),
            ("--port", ""),
            ("--port", "0x10"),
            ("--region", ""),
            ("--region", "-r"),
            ("--region", "Region"),
            ("--region", "r_1"),
            ("--region", &long),
            ("--region", "r "),
            ("--mode", "shadow "),
        ];
        lines.extend(swaps.iter().map(|swap| with(&[*swap], &[])));
        for extra in [
            &["--bind", "8.8.8.8"][..],
            &["--bind", "0.0.0.0"],
            &["--bind", "::1"],
            &["--bind", "169.254.0.1"],
            &["--bind", "localhost"],
            &["--region", "r"],
            &["--port", "2"],
            &["--mode", "shadow"],
            &["--destination", "private"],
            &["--bind", "127.0.0.1", "--bind", "127.0.0.1"],
            &["--secret", "a", "--secret", "b"],
            &["--host", "127.0.0.1"],
            &["--secret"],
            &["--verbose", "1"],
        ] {
            lines.push(with(&[], extra));
        }
        lines.push(vec!["--mode=shadow".to_owned()]);
        lines
    }

    #[test]
    fn each_refused_line_ends_at_status_2_before_any_path_is_touched() {
        for line in refused_lines() {
            let case = Case::new("serve-refused");
            let words: Vec<&str> = line.iter().map(String::as_str).collect();
            let output = support::spawn("child", CHILD, case.root(), &words);
            assert_eq!(output.status.code(), Some(2), "{line:?}");
            let err = String::from_utf8(output.stderr).expect("UTF-8");
            assert_eq!(err, format!("{}\n", tod::serve::args::USAGE), "{line:?}");
            let out = String::from_utf8(output.stdout).expect("UTF-8");
            assert!(!out.contains(tod::serve::STARTED), "{line:?}: {out}");
            let listed: Vec<_> = std::fs::read_dir(case.root()).expect("a listing").collect();
            assert!(listed.is_empty(), "{line:?}: {listed:?}");
            case.finish();
        }
    }

    #[test]
    fn the_deployment_line_parses_with_a_secret_named_empty_and_absent() {
        let line = || LINE.iter().map(|word| (*word).to_owned());
        let named = line().chain(["--secret".to_owned(), "name".to_owned()]);
        let empty = line().chain(["--secret".to_owned(), String::new()]);
        for words in [line().collect::<Vec<_>>(), named.collect(), empty.collect()] {
            let parsed = tod::serve::args::parse(words.iter().map(OsString::from));
            let parsed = parsed.unwrap_or_else(|_| panic!("{words:?} parses"));
            let name = parsed.secret().map(tod::serve::args::Reference::name);
            assert_eq!(name, words.get(LINE.len() + 1).map(String::as_str));
        }
        let reordered = [
            "--region",
            "r",
            "--destination",
            "private",
            "--port",
            "8",
            "--mode",
            "shadow",
        ];
        let parsed = tod::serve::args::parse(support::words(&reordered)).expect("any order parses");
        assert_eq!(
            parsed.bind(),
            std::net::Ipv4Addr::LOCALHOST,
            "the bind defaults to loopback"
        );
        assert_eq!((parsed.port(), parsed.region().as_str()), (8, "r"));
        let admitted = [
            std::net::Ipv4Addr::new(10, 0, 0, 1),
            std::net::Ipv4Addr::new(172, 16, 0, 1),
            std::net::Ipv4Addr::new(192, 168, 1, 1),
            std::net::Ipv4Addr::new(127, 0, 0, 2),
        ];
        for bind in admitted.map(|address| address.to_string()) {
            let words = [&reordered[..], &["--bind", bind.as_str()]].concat();
            let parsed = tod::serve::args::parse(support::words(&words)).expect("a private bind");
            assert_eq!(parsed.bind().to_string(), bind);
        }
        let widest = format!("a{}", "-1".repeat(15) + "z");
        assert_eq!(widest.len(), 32);
        let words = [&reordered[2..], &["--region", widest.as_str()]].concat();
        let parsed = tod::serve::args::parse(support::words(&words)).expect("a region of 32 bytes");
        assert_eq!(parsed.region().as_str(), widest);
        let mut words = support::words(&reordered);
        words[1] = std::os::unix::ffi::OsStringExt::from_vec(vec![0xff]);
        assert!(
            tod::serve::args::parse(words).is_err(),
            "a word that is not UTF-8"
        );
    }

    #[test]
    fn a_secret_given_as_a_marker_reaches_no_file_and_no_stream() {
        const MARKER: &str = "marker-5f0c1d2e-secret-reference";
        let case = Case::new("serve-secret");
        let words: Vec<&str> = LINE.iter().copied().chain(["--secret", MARKER]).collect();
        let output = support::spawn("child", CHILD, case.root(), &words);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8_lossy(&output.stdout);
        let started: Vec<&str> = out
            .lines()
            .filter(|line| line.contains(tod::serve::STARTED))
            .collect();
        assert_eq!(started.len(), 1, "the start line, once: {out}");
        assert_eq!(out.matches(tod::serve::STARTED).count(), 1, "{out}");
        let address = support::started(started[0]).expect("the start line's address");
        let line = format!("{} {address}\n", tod::serve::STARTED);
        assert_eq!(out.matches(&line).count(), 1, "the line's exact end: {out}");
        let announced: Vec<&str> = out.lines().filter(|line| line.contains("serve")).collect();
        let whole = format!("test child ... {} {address}", tod::serve::STARTED);
        assert_eq!(announced, [whole.as_str()], "the start line alone: {out}");
        let streams = [output.stdout, output.stderr].concat();
        let found = |bytes: &[u8]| {
            bytes
                .windows(MARKER.len())
                .any(|window| window == MARKER.as_bytes())
        };
        assert!(!found(&streams), "the streams hold the marker");
        let mut files = Vec::new();
        support::files_under(case.root(), &mut files);
        assert!(files.len() > 5, "the start wrote its files: {files:?}");
        for file in files {
            let bytes = std::fs::read(&file).expect("the file reads");
            assert!(!found(&bytes), "{} holds the marker", file.display());
        }
        case.finish();
    }

    /// Strips each `#[cfg(test)]` module from `text` by counting its braces.
    fn outside_tests(text: &str) -> String {
        let mut kept = String::new();
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let inline = lines
                .peek()
                .is_some_and(|next| next.trim_start().starts_with("mod ") && next.contains('{'));
            if line.trim() != "#[cfg(test)]" || !inline {
                kept.push_str(line);
                kept.push('\n');
                continue;
            }
            let mut depth = 0_i64;
            let mut opened = false;
            for inner in lines.by_ref() {
                depth += inner.matches('{').count() as i64 - inner.matches('}').count() as i64;
                opened |= inner.contains('{');
                if opened && depth <= 0 {
                    break;
                }
            }
        }
        kept
    }

    pub(super) fn sources(dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("a listing") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("a source file");
                found.push((path.display().to_string(), text));
            }
        }
    }

    /// `READS` pairs each permitted environment read outside test modules with its required file.
    const READS: [(&str, &str); 1] =
        [("src/main.rs", "load::parent(std::env::var_os(\"TMPDIR\"))")];

    fn two_arms(text: &str) -> bool {
        crate::parent_arms::two_arms(&outside_tests(text))
    }

    /// `judged` reports non-test lines where a monitored pattern remains after removing file-specific `READS`
    /// matches, and the count of each entry's matches in its file.
    fn judged(found: &[(String, String)]) -> (Vec<String>, Vec<usize>) {
        let (mut reads, mut counts) = (Vec::new(), vec![0; READS.len()]);
        for (path, text) in found {
            for (at, line) in outside_tests(text).lines().enumerate() {
                let mut rest = line.to_owned();
                for (count, (file, read)) in counts.iter_mut().zip(READS) {
                    if *path == format!("{}/{file}", env!("CARGO_MANIFEST_DIR")) {
                        *count += rest.matches(read).count();
                        rest = rest.replace(read, "");
                    }
                }
                let calls = [
                    "env::var",
                    "use std::env",
                    "env::temp_dir",
                    "env::home_dir",
                    "env::{",
                    "env as ",
                ];
                if calls.iter().any(|call| rest.contains(call)) {
                    reads.push(format!("{path}:{at}: {line}"));
                }
            }
        }
        (reads, counts)
    }

    #[test]
    fn the_sources_read_the_environment_by_the_closed_list_alone() {
        let mut found = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        assert!(
            found
                .iter()
                .any(|(path, _)| path.ends_with("serve/args.rs"))
        );
        let (reads, counts) = judged(&found);
        assert_eq!(reads, Vec::<String>::new());
        assert_eq!(counts, [1], "each read of the list stands once in its file");
        let read = READS[0].1;
        let at = |file: &str| format!("{}/{file}", env!("CARGO_MANIFEST_DIR"));
        let main = found.iter().find(|(path, _)| *path == at("src/main.rs"));
        let main = &main.expect("src/main.rs is read").1;
        assert!(
            two_arms(main),
            "parent() serves the load and drill arms alone"
        );
        let third = format!("{main}\nfn other() {{\n    let _ = status(&parent());\n}}\n");
        assert!(!two_arms(&third), "a third caller of parent() is refused");
        let swapped = main.replace("drill::world::run(", "operator::run(");
        crate::parent_arms::check_relocations(main, two_arms);
        assert!(
            !two_arms(&swapped),
            "a caller outside the drill arm is refused"
        );
        let reflowed = main.replace(
            "&parent(), Recovery",
            "&parent(),\n                Recovery",
        );
        assert!(
            two_arms(&reflowed),
            "a reflowed call still stands in its arm"
        );
        let entry = "fn main() -> ExitCode {";
        let refused = [
            main.replace(entry, &format!("{entry}\n    let early = parent();")),
            format!("{main}\nfn other() {{\n    let _ = parent;\n}}\n"),
            main.replace("&parent());", "&parent()).max(parent());"),
        ];
        for planted in &refused {
            assert_ne!(planted, main);
            assert!(!two_arms(planted), "{planted}");
        }
        let planted = [
            (
                at("src/main.rs"),
                format!("fn main() {{ {read}; }}\nfn g() {{ {read}; }}\n"),
            ),
            (
                at("src/serve/args.rs"),
                format!("fn parse() {{ {read}; }}\n"),
            ),
            (
                at("src/load.rs"),
                "fn h() { f(std::env::home_dir()); }\n".to_owned(),
            ),
            (
                at("src/serve/src/main.rs"),
                format!("fn main() {{ {read}; }}\n"),
            ),
            (
                at("src/serve/stop.rs"),
                "use std::{env as e};\nuse std::env::{var_os as get};\n".to_owned(),
            ),
            (
                at("src/main.rs"),
                "fn main() { let tmp = std::env::var_os(\"TMPDIR\"); }\n".to_owned(),
            ),
        ];
        let planted: Vec<(String, String)> = planted.into_iter().collect();
        let (reads, counts) = judged(&planted);
        let files: Vec<&str> = reads
            .iter()
            .map(|read| read.split(':').next().unwrap_or(read))
            .collect();
        let expected = [
            "src/serve/args.rs",
            "src/load.rs",
            "src/serve/src/main.rs",
            "src/serve/stop.rs",
            "src/serve/stop.rs",
            "src/main.rs",
        ];
        assert_eq!(files, expected.map(at), "{reads:?}");
        assert_eq!(counts, [2], "a second read in its file counts");
        let planted = "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { std::env::var(\"X\"); }\n}\nfn h() { std::env::var_os(\"Y\"); }\n";
        let kept = outside_tests(planted);
        assert!(!kept.contains("\"X\"") && kept.contains("\"Y\""), "{kept}");
        let planted = "#[cfg(test)]\nmod tests;\nfn h() { var_os(\"Y\"); }\nuse std::{env::{args_os, var_os}, fs};\n";
        let kept = outside_tests(planted);
        assert!(kept.contains("\"Y\"") && kept.contains("env::{"), "{kept}");
    }

    fn secret_reads(text: &str) -> Vec<&str> {
        let calls = [".secret()", "::secret"];
        let read = |line: &&str| calls.iter().any(|call| line.contains(call));
        text.lines().filter(read).collect()
    }

    #[test]
    fn the_sources_read_the_secret_nowhere() {
        let mut found = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        let args = found
            .iter()
            .find(|(path, _)| path.ends_with("serve/args.rs"));
        let (_, args) = args.expect("the parse's source");
        assert!(
            args.contains("pub const fn secret(&self)"),
            "the accessor the search counts the calls of"
        );
        let mut reads = Vec::new();
        for (path, text) in &found {
            let text = outside_tests(text);
            reads.extend(
                secret_reads(&text)
                    .into_iter()
                    .map(|line| format!("{path}: {line}")),
            );
        }
        assert_eq!(reads, Vec::<String>::new());
        let planted = "fn f(args: &Args) { read(args.secret()); }\n#[cfg(test)]\nmod tests {\n    fn g(args: &Args) { args.secret(); }\n}\nfn h(args: &Args) { Args::secret(args); }\n";
        let kept = outside_tests(planted);
        assert_eq!(secret_reads(&kept).len(), 2, "{kept}");
        let valued = "fn f(args: Option<&Args>) { let _ = args.and_then(Args::secret); }\nfn g() { let read = Args::secret; }\n";
        assert_eq!(secret_reads(valued).len(), 2, "{valued}");
    }
}

mod sv_05_setup_acts_by_what_it_finds {
    use super::*;
    use tod::serve::layout::{DATA, HEALTH, SINK, SPOOL};

    fn leftovers(case: &Case, count: usize) -> Vec<(String, u64)> {
        let tod = case.layout().tod().to_path_buf();
        support::private_dirs(&tod);
        for at in 0..count {
            std::fs::create_dir(tod.join(format!("setup-cut-{at}"))).expect("a leftover");
        }
        support::listing(&tod)
    }

    pub(super) fn names(listing: &[(String, u64)]) -> Vec<&str> {
        listing.iter().map(|(name, _)| name.as_str()).collect()
    }

    #[test]
    fn no_data_builds_data_beside_the_health_file() {
        let case = Case::new("serve-setup-none");
        assert_eq!(start(&case), 0);
        let listing = support::listing(case.layout().tod());
        assert_eq!(names(&listing), [DATA, HEALTH]);
        let data = support::listing(case.layout().data());
        assert_eq!(names(&data), ["blobs", "records", SINK, SPOOL]);
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    #[test]
    fn leftovers_stay_and_a_build_beside_them_settles() {
        for count in [1, 7] {
            let case = Case::new("serve-setup-leftovers");
            let before = leftovers(&case, count);
            std::fs::write(case.layout().health_new(), "a stale line\n")
                .expect("a stale temporary file");
            assert_eq!(start(&case), 0, "{count} leftovers");
            let after = support::listing(case.layout().tod());
            let kept: Vec<_> = after
                .iter()
                .filter(|(name, _)| name.starts_with("setup-cut-"))
                .cloned()
                .collect();
            assert_eq!(kept, before, "each leftover keeps its inode");
            assert_eq!(after.len(), count + 2, "{after:?}");
            assert_eq!(support::status(&case.layout()), support::gate());
            case.finish();
        }
    }

    #[test]
    fn eight_leftovers_end_the_start_unhealthy_with_stores() {
        let case = Case::new("serve-setup-eight");
        let before = leftovers(&case, 8);
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            1
        );
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let after = support::listing(case.layout().tod());
        let health = after
            .iter()
            .position(|(name, _)| name == HEALTH)
            .expect("the health file");
        let mut rest = after.clone();
        rest.remove(health);
        assert_eq!(rest, before, "no data and no new leftover");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_standing_data_opens_in_place() {
        let case = Case::new("serve-setup-data");
        assert_eq!(start(&case), 0);
        let tod = case.layout().tod().to_path_buf();
        let data = (
            support::listing(&tod),
            support::listing(case.layout().data()),
        );
        assert_eq!(start(&case), 0);
        let again = (
            support::listing(&tod),
            support::listing(case.layout().data()),
        );
        assert_eq!(data.1, again.1, "data's entries keep their inodes");
        let keep = |listing: &[(String, u64)]| {
            listing
                .iter()
                .filter(|(name, _)| name == DATA)
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(keep(&data.0), keep(&again.0), "data keeps its inode");
        assert_eq!(names(&again.0), [DATA, HEALTH]);
        case.finish();
    }

    #[test]
    fn a_data_with_a_part_moved_away_is_refused_and_never_rebuilt() {
        for (part, reason) in [
            (SPOOL, "spool"),
            (SINK, "sink"),
            ("records", "stores"),
            ("blobs", "stores"),
        ] {
            let case = Case::new("serve-setup-part");
            assert_eq!(start(&case), 0);
            let data = case.layout().data().to_path_buf();
            std::fs::rename(data.join(part), case.root().join(part)).expect("the part moves away");
            let before = support::listing(&data);
            let (stops, written) = support::written();
            let clock = StoreClock::at(START);
            let host = support::host(&clock, support::done_at_first_wait(), stops);
            assert_eq!(
                tod::serve::entry(support::line(), case.root(), host, support::tls()),
                1,
                "{part}"
            );
            assert_eq!(
                support::words_of(&written),
                ["starting", "unhealthy"],
                "{part}"
            );
            assert_eq!(
                support::listing(&data),
                before,
                "{part}: data is not rebuilt"
            );
            let (status, found) = support::status(&case.layout());
            assert_eq!(
                (status.as_str(), found.as_str()),
                ("unhealthy", Some(reason)),
                "{part}"
            );
            assert_eq!(
                names(&support::listing(case.layout().tod())),
                [DATA, HEALTH]
            );
            case.finish();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn before_the_rename_the_process_holds_under_var_tod_the_descriptors_of_var_tod_and_the_staging_directory_alone()
     {
        let case = Case::new("serve-setup-descriptors");
        let layout = case.layout();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let staged = Arc::new(Mutex::new(None));
        let (log, at) = (Arc::clone(&seen), Arc::clone(&staged));
        let stops = support::stops(move |stop| {
            let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
            let (tod, stood) = (layout.tod(), layout.data().exists());
            let under = support::watch::descriptors_under;
            match stop {
                Stop::Spool => log.push(("spool", under(tod), None, stood)),
                Stop::Dropped(path) => {
                    *at.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.to_path_buf());
                    log.push(("dropped", under(tod), None, stood));
                }
                Stop::Renamed => {
                    let names = support::listing(&layout.data().join("records"));
                    let engine = names.iter().filter(|(name, _)| name.contains('-')).count();
                    log.push(("renamed", under(tod), Some(engine), stood));
                }
                _ => {}
            }
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(seen.len(), 3, "{seen:?}");
        let staging = staged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let staging = staging.expect("the staging directory");
        let (_, at_spool, _, data_stood) = &seen[0];
        assert!(
            at_spool
                .iter()
                .any(|held| held.starts_with(&staging) && *held != staging)
                && !data_stood,
            "the control: the open parts hold descriptors: {seen:?}"
        );
        let (tod, data) = (
            case.layout().tod().to_path_buf(),
            case.layout().data().to_path_buf(),
        );
        assert_eq!(
            &seen[1..],
            [
                ("dropped", vec![tod.clone(), staging], None, false),
                ("renamed", vec![tod, data], Some(0), true)
            ]
        );
        case.finish();
    }

    #[test]
    fn a_failed_rename_ends_unhealthy_and_leaves_the_staging_directory() {
        let case = Case::new("serve-setup-rename");
        let layout = case.layout();
        let planted = layout.clone();
        let renamed = Arc::new(Mutex::new(false));
        let reached = Arc::clone(&renamed);
        let stops = support::stops(move |stop| match stop {
            Stop::Dropped(_) => {
                std::fs::create_dir(planted.data()).expect("a directory at data");
                std::fs::write(planted.data().join("planted"), "x").expect("a file in it");
            }
            Stop::Renamed => *reached.lock().unwrap_or_else(PoisonError::into_inner) = true,
            _ => {}
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            1
        );
        let (status, reason) = support::status(&layout);
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(
            layout.leftovers().expect("a listing"),
            1,
            "the staging directory stays"
        );
        assert!(
            !*renamed.lock().unwrap_or_else(PoisonError::into_inner),
            "the rename failed"
        );
        assert!(
            layout.data().join("planted").exists(),
            "the planted data stands"
        );
        case.finish();
    }

    #[test]
    fn leftovers_beside_a_standing_data_are_not_counted() {
        let case = Case::new("serve-setup-standing-leftovers");
        assert_eq!(start(&case), 0);
        let before = leftovers(&case, 8);
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        assert_eq!(support::listing(case.layout().tod()).len(), before.len());
        case.finish();
    }

    #[test]
    fn a_start_that_ends_unhealthy_prints_no_start_line() {
        let case = Case::new("serve-setup-unhealthy-line");
        leftovers(&case, 8);
        let output = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(!out.contains(tod::serve::STARTED), "{out}");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores")),
            "the child's last line"
        );
        case.finish();
    }
}

mod sv_10_one_scope_one_cursor_one_commit {
    use super::*;
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
    use tod_core::records::{CompartmentId, DestinationId, Key};
    use tod_store_sqlite::SqliteStore;

    fn registration(
        records: &dyn RecordStore,
    ) -> (
        Vec<tod_core::ports::record_store::Versioned>,
        Vec<tod_core::ports::record_store::Versioned>,
    ) {
        let scopes = records.scan(RecordKind::Scope).expect("a scan");
        let cursors = records.scan(RecordKind::SourceCursor).expect("a scan");
        (scopes, cursors)
    }

    #[test]
    fn after_the_put_the_store_holds_no_scope_and_no_cursor() {
        let case = Case::new("serve-register-put");
        let clock = StoreClock::at(START);
        let staging = Arc::new(Mutex::new(None));
        let read = Arc::new(Mutex::new(None));
        let (at, seen, store_clock) = (Arc::clone(&staging), Arc::clone(&read), clock.clone());
        let stops = support::stops(move |stop| match stop {
            Stop::Staging(path) => {
                *at.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.to_path_buf())
            }
            Stop::BlobPut => {
                let dir = at
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
                    .expect("the staging path");
                let records = SqliteStore::open(&dir.join("records"), store_clock.host())
                    .expect("a second handle");
                let found = registration(&records);
                let compartments = support::listing(&dir.join("blobs"))
                    .iter()
                    .filter(|(name, _)| name.len() == 35 && name.ends_with(".db"))
                    .count();
                *seen.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some((found.0.len(), found.1.len(), compartments));
            }
            _ => {}
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        assert_eq!(
            *read.lock().unwrap_or_else(PoisonError::into_inner),
            Some((0, 0, 1)),
            "no scope, no cursor and the one compartment of the put"
        );
        case.finish();
    }

    #[test]
    fn a_second_start_puts_no_blob_and_changes_neither_record() {
        let case = Case::new("serve-register-twice");
        let clock = StoreClock::at(START);
        let wire = || drop(support::wired(&case, &clock));
        wire();
        let blobs = case.layout().data().to_path_buf().join("blobs");
        let first = (
            registration(&support::open_records(&case.layout(), &clock)),
            support::listing(&blobs),
        );
        let scope = support::registered(&support::open_records(&case.layout(), &clock));
        let (log, end) = (format!("{scope}.db-wal"), case.root().join("watch-end"));
        let opens = |events: &[support::watch::Event]| {
            let of_log = events
                .iter()
                .filter(|(_, bits, name)| bits & support::watch::OPEN != 0 && *name == log);
            of_log.count()
        };
        let read = || {
            let store = tod_blob_fs::FsBlobStore::open(&blobs).expect("the blob store opens");
            let empty = tod_core::records::ContentHash::of(&[]);
            let found = tod_core::ports::blob_store::BlobStore::get(
                &store,
                CompartmentId::of(scope),
                &empty,
            );
            assert_eq!(found, Ok(Some(Vec::new())), "the control reads the blob");
        };
        let watched = [blobs.clone()];
        let (_, one_read) = support::watch::during(&end, &watched, support::watch::OPEN, read);
        let (_, reopen) = support::watch::during(&end, &watched, support::watch::OPEN, wire);
        if cfg!(target_os = "linux") {
            assert!(
                opens(&one_read) > 0,
                "the control opens the log: {one_read:?}"
            );
        }
        assert_eq!(
            opens(&reopen),
            opens(&one_read),
            "a start over a standing data opens the compartment's log as one read does: {reopen:?}"
        );
        let second = (
            registration(&support::open_records(&case.layout(), &clock)),
            support::listing(&blobs),
        );
        assert_eq!(first, second);
        let (scopes, cursors) = first.0;
        assert_eq!((scopes.len(), cursors.len()), (1, 1));
        let Record::Scope(scope) = scopes[0].record() else {
            panic!("a scope")
        };
        let Record::SourceCursor(cursor) = cursors[0].record() else {
            panic!("a cursor")
        };
        assert_eq!(scope.compartment, CompartmentId::of(scope.id));
        let blob_store = tod_blob_fs::FsBlobStore::open(&blobs).expect("the blob store opens");
        let empty = tod_core::records::ContentHash::of(&[]);
        assert_eq!(
            tod_core::ports::blob_store::BlobStore::get(&blob_store, scope.compartment, &empty),
            Ok(Some(Vec::new())),
            "the blob of no bytes stands in the scope's compartment"
        );
        assert!(
            scope.authority.can_read(scope.compartment),
            "the scope reads its own compartment"
        );
        assert_eq!(
            scope.authority.publish_set().count(),
            0,
            "the publish set is empty"
        );
        assert!(
            !scope
                .authority
                .can_publish(&DestinationId::new("private").expect("a name"))
        );
        assert_eq!(
            (cursor.scope, cursor.compartment),
            (scope.id, scope.compartment)
        );
        assert_eq!(cursor.source.as_str(), "intake");
        assert_eq!(cursor.stale_after_ms, 60_000);
        let page = tod_core::ports::record_store::PageLimit::new(64).expect("a page");
        assert_eq!(
            tod::serve::run::LIMITS,
            tod_kernel::RunLimits::new(200, 600_000, page)
        );
        let records = support::open_records(&case.layout(), &clock);
        assert!(
            records
                .get(&Key::Scope(tod_core::records::ScopeId::STORE))
                .expect("a read")
                .is_none(),
            "the store's own row is the operator's"
        );
        drop(records);
        case.finish();
    }
}

mod sv_16_the_peer_asks_twice {
    use super::*;
    use std::collections::BTreeSet;
    use tod::serve::peer::FixedPeer;
    use tod_core::ports::record_store::{RecordKind, RecordStore};
    use tod_core::ports::runner::{RunEnd, RunEvent, RunPoll, Runner, ScriptedPeer};
    use tod_core::records::{
        CompartmentId, CorrelationId, EventId, ScopeId, Serves, Task, TaskId, Timestamp,
    };
    use tod_core::run::{RunReply, RunRequest};
    use tod_core::verbs::{Step, StepEnd, WakeContext};

    #[test]
    fn the_fixed_peer_asks_for_the_context_then_commits_one_finishing_step() {
        let at = Timestamp::from_millis(START);
        for count in [0, 1, 5] {
            let runner = tod::serve::peer::runner();
            let scope = ScopeId::mint(at, 7).expect("a scope id");
            let task = TaskId::mint(at, 9).expect("a task id");
            let run = CorrelationId::mint(at, 11).expect("a run id");
            let events: Vec<EventId> = (0..count)
                .map(|draw| EventId::mint(at, draw).expect("an event id"))
                .collect();
            runner.submit(run, task).expect("the run is accepted");
            let ask = |seq| match runner.poll(run, task).expect("a poll") {
                RunPoll::Asked { seq: got, request } if got == seq => request,
                other => panic!("{other:?}"),
            };
            assert_eq!(ask(1), RunRequest::WakeContext);
            let record = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), at);
            let context =
                WakeContext::new(record, Vec::new(), Vec::new(), Vec::new(), events.clone());
            runner
                .answer(run, task, 1, RunReply::WakeContext(context.clone()))
                .expect("the answer");
            let step = Step::new(events.clone(), Vec::new(), Vec::new(), StepEnd::Finish);
            assert_eq!(ask(2), RunRequest::CommitStep(step));
            runner
                .answer(run, task, 2, RunReply::Stepped)
                .expect("the answer");
            assert_eq!(
                runner.poll(run, task).expect("a poll"),
                RunPoll::Ended(RunEnd::Exited)
            );
            assert_eq!(
                runner.log(run),
                [
                    RunEvent::Asked(1),
                    RunEvent::Answered(1, RunReply::WakeContext(context)),
                    RunEvent::Asked(2),
                    RunEvent::Answered(2, RunReply::Stepped),
                    RunEvent::Ended(RunEnd::Exited),
                ]
            );
        }
        assert!(matches!(
            FixedPeer.next(Some(&RunReply::Stepped)),
            tod_core::ports::runner::PeerMove::Exit
        ));
    }

    #[test]
    fn no_command_names_an_item_of_the_child_process_runner() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        super::sv_02_args_refused_line::sources(&src, &mut found);
        let under = |path: &str| {
            let path = Path::new(path)
                .strip_prefix(&src)
                .expect("a file under src");
            path.to_str().expect("a UTF-8 path").to_owned()
        };
        let named = |found: &[(String, String)], names: &[&str]| {
            let mut files: Vec<String> = found
                .iter()
                .filter(|(_, text)| names.iter().any(|name| text.contains(name)))
                .map(|(path, _)| under(path))
                .collect();
            files.sort();
            files
        };
        let on_the_path = [
            "main.rs",
            "cli.rs",
            "load.rs",
            "burst.rs",
            "recovery/disk.rs",
            "footprint.rs",
            "serve/run.rs",
        ];
        for file in on_the_path {
            assert!(found.iter().any(|(path, _)| under(path) == file), "{file}");
        }
        let items = [
            "tod_runner_child",
            "ChildRunner",
            "child_runner",
            "runner-child",
            "runner_child",
        ];
        let module = ["descriptors::", "mod descriptors"];
        assert_eq!(named(&found, &items), ["descriptors.rs"]);
        assert_eq!(named(&found, &module), ["lib.rs"]);
        let at = |file: &str| src.join(file).display().to_string();
        let moved = [
            (at("serve/descriptors.rs"), "ChildRunner".to_owned()),
            (at("serve/lib.rs"), "mod descriptors;".to_owned()),
        ];
        assert_eq!(named(&moved, &items), ["serve/descriptors.rs"]);
        assert_eq!(named(&moved, &module), ["serve/lib.rs"]);
    }

    #[test]
    fn the_entry_takes_no_runner_and_no_peer() {
        let entry: fn(Vec<OsString>, &Path, tod::serve::Host, tod::serve::Tls) -> u8 =
            tod::serve::entry;
        let tod::serve::Host {
            store_clock: _,
            wait: _,
            stops: _,
            fns: _,
        } = support::host(
            &StoreClock::at(START),
            support::done_at_first_wait(),
            support::no_stops(),
        );
        let tod::serve::Tls {
            key_pem: _,
            chain_pem: _,
        } = support::tls();
        let _ = entry;
    }

    #[test]
    fn three_arrivals_each_end_as_one_event_handled_under_one_task_done() {
        let case = Case::new("serve-three");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        support::ended(&records, 3);
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        let tasks = support::tasks(&records);
        let bound: BTreeSet<_> = support::events(&records)
            .iter()
            .map(|event| event.task.expect("a bound event"))
            .collect();
        assert_eq!(
            bound,
            tasks.iter().map(|task| task.id).collect(),
            "each event stands under its own task"
        );
        assert!(
            tasks.iter().all(|task| task.grants_since_step == 0),
            "{tasks:?}"
        );
        for kind in [
            RecordKind::Operation,
            RecordKind::Wait,
            RecordKind::Note,
            RecordKind::Spend,
        ] {
            assert_eq!(records.scan(kind).expect("a scan").len(), 0, "{kind:?}");
        }
        let held: Vec<usize> = support::versioned(&records).iter().map(Vec::len).collect();
        let expected = RecordKind::ALL.map(|kind| match kind {
            RecordKind::Scope | RecordKind::SourceCursor => 1,
            RecordKind::Event | RecordKind::Task => 3,
            RecordKind::TraceEntry => 6,
            _ => 0,
        });
        assert_eq!(
            held, expected,
            "the rows of each kind, two trace rows a run"
        );
        drop(records);
        case.finish();
    }

    #[test]
    fn one_finishing_step_handles_zero_one_or_many_events_bound_to_one_task() {
        use tod_core::ports::record_store::{Expect, Record, Transaction};
        use tod_core::records::{EventStatus, TaskState};

        for names in [&[][..], &["a"][..], &["a", "b", "c"][..]] {
            let case = Case::new("serve-one-task");
            let clock = StoreClock::at(START);
            let layout = case.layout();
            assert_eq!(start(&case), 0);
            let records = support::open_records(&layout, &clock);
            let scope = support::registered(&records);
            let at = Timestamp::from_millis(START);
            let id = TaskId::mint(at, 9).expect("a task id");
            let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
            records
                .commit(Transaction::new().put(Record::Task(task), Expect::Absent))
                .expect("one pending task");
            support::pause(&layout, &clock);
            let spool =
                tod_intake_spool::IntakeSpool::open(&layout.data().join(tod::serve::layout::SPOOL))
                    .expect("the case's spool");
            for name in names {
                spool
                    .append(&support::source(), &support::arrival(name).with_task(id))
                    .expect("an arrival bound to the task");
            }
            drop(spool);
            assert_eq!(start(&case), 0);
            let mut expected = support::events(&records);
            assert_eq!(expected.len(), names.len());
            for event in &mut expected {
                assert_eq!((event.task, event.status), (Some(id), EventStatus::Pending));
                event.status = EventStatus::Handled;
            }

            support::resume(&layout, &clock);
            let log = Log::default();
            let host = support::host(&clock, support::done_at_first_wait(), log.stops());
            assert_eq!(
                tod::serve::entry(support::line(), case.root(), host, support::tls()),
                0
            );
            assert_eq!(log.steps().iter().filter(|s| finished(s)).count(), 1);
            let tasks = support::tasks(&records);
            assert!(
                matches!(&tasks[..], [task] if task.id == id && task.state == TaskState::Done),
                "{tasks:?}"
            );
            assert_eq!(support::events(&records), expected);
            drop(records);
            case.finish();
        }
    }
}

mod sv_19_the_step_reads_the_pause_first {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{Budget, Cost, EventStatus, Key, Scope, Timestamp};

    fn run_logged(
        case: &Case,
        clock: &StoreClock,
        log: &Log,
        then: impl FnMut(usize) -> Woke + Send + 'static,
    ) -> u8 {
        let host = support::host(clock, log.wait(then), log.stops());
        tod::serve::entry(support::line(), case.root(), host, support::tls())
    }

    #[test]
    fn under_the_pause_a_seeking_worker_takes_in_alone() {
        let case = Case::new("serve-pause-seek");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::pause(&case.layout(), &clock);
        support::append(&case.layout(), &["a", "b"]);
        let log = Log::default();
        assert_eq!(
            run_logged(&case, &clock, &log, |waits| if waits < 2 {
                Woke::Again
            } else {
                Woke::Done
            }),
            0
        );
        let seen = log.seen();
        let opening = (&seen[0], &seen[1], &seen[2]);
        assert!(
            matches!(opening, (Seen::Stepped(Stepped::Paused(first)), Seen::Stepped(Stepped::Paused(second)), Seen::Waited(_)) if first.stored == 2 && second.stored == 0),
            "a take-in that stored steps again at once: {seen:?}"
        );
        let steps = log.steps();
        assert!(
            steps
                .iter()
                .all(|stepped| matches!(stepped, Stepped::Paused(_))),
            "{steps:?}"
        );
        assert!(
            matches!(&steps[0], Stepped::Paused(took) if took.stored == 2),
            "{steps:?}"
        );
        let records = support::open_records(&case.layout(), &clock);
        let events = support::events(&records);
        assert_eq!(events.len(), 2);
        assert!(
            events
                .iter()
                .all(|event| event.status == EventStatus::Pending && event.task.is_none())
        );
        assert_eq!(support::tasks(&records).len(), 0, "no task is made");
        drop(records);
        case.finish();
    }

    #[test]
    fn a_claimable_task_stays_as_it_stands_under_the_pause_until_resume() {
        let case = Case::new("serve-pause-claimable");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let stops = support::stops(|stop| {
            if let Stop::Stepped(stepped) = stop
                && claimed(stepped)
            {
                panic!("the holder stops behind its claim");
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        let held = catch_unwind(AssertUnwindSafe(|| {
            tod::serve::entry(support::line(), case.root(), host, support::tls())
        }));
        assert!(held.is_err(), "the holder stopped at its claim");
        support::pause(&case.layout(), &clock);
        clock.advance(tod_core::verbs::LEASE_TERM_MS + 1);
        let row = |clock: &StoreClock| {
            let records = support::open_records(&case.layout(), clock);
            let tasks = records
                .scan(tod_core::ports::record_store::RecordKind::Task)
                .expect("a scan");
            assert_eq!(tasks.len(), 1);
            tasks[0].clone()
        };
        let before = row(&clock);
        let log = Log::default();
        let (layout, at, seen) = (case.layout(), clock.clone(), Arc::new(Mutex::new(None)));
        let read = Arc::clone(&seen);
        let status = run_logged(&case, &clock, &log, move |waits| {
            if waits == 1 {
                let records = support::open_records(&layout, &at);
                let tasks = records
                    .scan(tod_core::ports::record_store::RecordKind::Task)
                    .expect("a scan");
                *read.lock().unwrap_or_else(PoisonError::into_inner) = Some(tasks[0].clone());
                support::resume(&layout, &at);
                Woke::Again
            } else {
                Woke::Done
            }
        });
        assert_eq!(status, 0);
        assert_eq!(
            seen.lock().unwrap_or_else(PoisonError::into_inner).clone(),
            Some(before),
            "the task's row is equal"
        );
        let seen = log.seen();
        let first_wait = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Waited(_)))
            .expect("a wait");
        assert!(
            seen[..first_wait]
                .iter()
                .all(|seen| matches!(seen, Seen::Stepped(Stepped::Paused(_)))),
            "{seen:?}"
        );
        assert!(
            log.steps().iter().any(finished),
            "the run ends after resume"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_misshapen_store_row_claims_nothing() {
        let case = Case::new("serve-pause-misshapen");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.budget = Budget::capped_at(Cost::from_billionths(1));
        records
            .commit(Transaction::new().put(Record::Scope(row), Expect::Absent))
            .expect("the planted row");
        drop(records);
        support::append(&case.layout(), &["a"]);
        let log = Log::default();
        let (layout, at) = (case.layout(), clock.clone());
        let unread = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&unread);
        let status = run_logged(&case, &clock, &log, move |waits| match waits {
            1 => Woke::Again,
            2 => {
                let records = support::open_records(&layout, &at);
                let stored = (
                    support::events(&records).len(),
                    support::tasks(&records).len(),
                );
                *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(stored);
                let key = Key::Scope(tod_core::records::ScopeId::STORE);
                let planted = records.get(&key).expect("a read").expect("the planted row");
                let canonical = Scope::store(Timestamp::from_millis(START));
                let repair = Transaction::new()
                    .put(Record::Scope(canonical), Expect::Version(planted.version()));
                records.commit(repair).expect("the row is repaired");
                Woke::Again
            }
            _ => Woke::Done,
        });
        assert_eq!(status, 0);
        let steps = log.steps();
        assert_eq!(steps[..2], [Stepped::Unread, Stepped::Unread], "{steps:?}");
        let reports = steps.iter().filter(|stepped| **stepped == Stepped::Unread);
        assert_eq!(reports.count(), 2, "two unread steps in all: {steps:?}");
        let seen = log.seen();
        assert!(
            matches!(
                seen[..4],
                [
                    Seen::Stepped(Stepped::Unread),
                    Seen::Waited(_),
                    Seen::Stepped(Stepped::Unread),
                    Seen::Waited(_)
                ]
            ),
            "one wait behind each unread step: {seen:?}"
        );
        assert_eq!(
            *unread.lock().unwrap_or_else(PoisonError::into_inner),
            Some((0, 0)),
            "the two unread steps stored nothing"
        );
        assert!(steps[2..].iter().any(finished), "{steps:?}");
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_run_held_when_the_pause_lands_ends_by_its_own_finishing_step() {
        let case = Case::new("serve-pause-held");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let (layout, at) = (case.layout(), clock.clone());
        let log = Log::default();
        let logged = log.clone();
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                logged.stops()(Stop::Stepped(stepped));
                if claimed(stepped) {
                    support::pause(&layout, &at);
                }
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let steps = log.steps();
        let claim = steps.iter().position(claimed).expect("a claim");
        let end = steps.iter().position(finished).expect("the run finishes");
        assert!(
            steps[claim..end]
                .iter()
                .all(|stepped| matches!(stepped, Stepped::Passed(_))),
            "{steps:?}"
        );
        assert!(matches!(steps[end + 1], Stepped::Paused(_)), "{steps:?}");
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_held_run_passes_over_a_misshapen_store_row_that_the_step_behind_its_end_reads() {
        let case = Case::new("serve-held-unread");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let (layout, at) = (case.layout(), clock.clone());
        let log = Log::default();
        let logged = log.stops();
        let stops = support::stops(move |stop| {
            logged(stop);
            if let Stop::Stepped(stepped) = stop
                && claimed(stepped)
            {
                let records = support::open_records(&layout, &at);
                let mut row = Scope::store(Timestamp::from_millis(START));
                row.budget = Budget::capped_at(Cost::from_billionths(1));
                records
                    .commit(Transaction::new().put(Record::Scope(row), Expect::Absent))
                    .expect("the planted row");
            }
        });
        let host = support::host(&clock, log.wait(|_| Woke::Done), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let steps = log.steps();
        let claim = steps.iter().position(claimed).expect("a claim");
        let end = steps.iter().position(finished).expect("the run finishes");
        assert!(
            steps[claim..=end]
                .iter()
                .all(|stepped| matches!(stepped, Stepped::Passed(_))),
            "the held run's steps read no store row: {steps:?}"
        );
        assert_eq!(
            steps[end + 1..],
            [Stepped::Unread],
            "the step behind the run's end reads the row: {steps:?}"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn one_call_site_of_the_pass_and_one_of_the_take_in_stand_under_tod_src() {
        let mut found = Vec::new();
        super::sv_02_args_refused_line::sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        let named = |text: &str, name: &str| {
            let method = text.matches(&format!(".{name}(")).count();
            let call = format!("::{name}");
            let path = text.match_indices(&call).filter(|(at, call)| {
                let next = text[at + call.len()..].chars().next();
                !next.is_some_and(|next| next.is_alphanumeric() || next == '_')
            });
            method + path.count()
        };
        let planted = "w.pass(/* c */); Worker::pass(&mut w); let f = Worker::take_in; x::passed(); x::take_in_all();";
        assert_eq!((named(planted, "pass"), named(planted, "take_in")), (2, 1));
        let called = |text: &str, name: &str| text.matches(&format!(".{name}()")).count();
        assert_eq!(
            (called(planted, "pass"), called(planted, "take_in")),
            (0, 0)
        );
        for name in ["pass", "take_in"] {
            let sites: Vec<&str> = found
                .iter()
                .flat_map(|(path, text)| (0..named(text, name)).map(move |_| path.as_str()))
                .collect();
            assert_eq!(sites.len(), 1, "{name}: {sites:?}");
            assert!(sites[0].ends_with("serve/run.rs"), "{name}: {sites:?}");
            let calls: Vec<&str> = found
                .iter()
                .flat_map(|(path, text)| (0..called(text, name)).map(move |_| path.as_str()))
                .collect();
            assert_eq!(
                calls.len(),
                1,
                "the one site of {name} is its call: {calls:?}"
            );
            assert!(calls[0].ends_with("serve/run.rs"), "{name}: {calls:?}");
        }
        for path in ["::pass(", "::take_in("] {
            let named: Vec<&str> = found
                .iter()
                .filter(|(_, text)| text.contains(path))
                .map(|(path, _)| path.as_str())
                .collect();
            assert_eq!(named, Vec::<&str>::new(), "{path}");
        }
    }
}

mod sv_21_the_loop_waits_when_there_is_nothing_to_do {
    use super::*;
    use tod::serve::run::IDLE;

    #[test]
    fn over_an_empty_spool_each_step_is_followed_by_one_wait() {
        let case = Case::new("serve-wait-empty");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let log = Log::default();
        let host = support::host(
            &clock,
            log.wait(|waits| if waits < 3 { Woke::Again } else { Woke::Done }),
            log.stops(),
        );
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let seen = log.seen();
        assert_eq!(seen.len(), 6, "{seen:?}");
        assert_eq!(IDLE, std::time::Duration::from_millis(5_000));
        for (at, seen) in seen.iter().enumerate() {
            let expected = if at % 2 == 0 { "step" } else { "wait" };
            let got = match seen {
                Seen::Waited(period) => {
                    assert_eq!(*period, IDLE, "the wait lasts the idle period");
                    "wait"
                }
                Seen::Stepped(stepped) if support::idle(stepped) => "step",
                Seen::Stepped(_) => "busy",
            };
            assert_eq!(got, expected, "{at}: {seen:?}");
        }
        case.finish();
    }

    #[test]
    fn with_three_arrivals_the_first_wait_follows_the_third_runs_end() {
        let case = Case::new("serve-wait-three");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        let log = Log::default();
        let host = support::host(&clock, log.wait(|_| Woke::Done), log.stops());
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let seen = log.seen();
        let waited = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Waited(_)))
            .expect("a wait");
        let ends: Vec<usize> = seen
            .iter()
            .enumerate()
            .filter(|(_, seen)| matches!(seen, Seen::Stepped(stepped) if finished(stepped)))
            .map(|(at, _)| at)
            .collect();
        assert_eq!(ends.len(), 3, "{seen:?}");
        assert!(waited > ends[2], "{seen:?}");
        assert!(
            seen[..waited - 1]
                .iter()
                .all(|seen| matches!(seen, Seen::Stepped(stepped) if !support::idle(stepped))),
            "{seen:?}"
        );
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        case.finish();
    }
}

mod sv_22_alerts_on_a_period_of_store_time {
    use super::*;
    use tod::serve::run::ALERTS_MS;
    use tod_core::ports::record_store::{RecordKind, RecordStore};
    use tod_core::records::{Alert, Key};

    #[test]
    fn the_old_work_note_stands_at_the_first_call_past_the_threshold() {
        let case = Case::new("serve-alerts");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::pause(&case.layout(), &clock);
        support::append(&case.layout(), &["a"]);
        let schedule = [30_000, 60_000, 89_999, 90_000];
        let (advanced, layout) = (clock.clone(), case.layout());
        let wait = Box::new(move |_| {
            let at = advanced.now() - START;
            match schedule.iter().find(|next| **next > at) {
                Some(next) => {
                    advanced.advance(next - at);
                    Woke::Again
                }
                None => Woke::Done,
            }
        });
        let notes = Arc::new(Mutex::new(Vec::new()));
        let (seen, read) = (Arc::clone(&notes), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop
                && support::idle(stepped)
            {
                let records = support::open_records(&layout, &read);
                let count = records.scan(RecordKind::Note).expect("a scan").len();
                let key = Key::SourceCursor(support::source());
                let row = records.get(&key).expect("a read").expect("the cursor");
                let tod_core::ports::record_store::Record::SourceCursor(cursor) = row.into_record()
                else {
                    panic!("a cursor")
                };
                let old = cursor.pending_alert_at.map(|onset| {
                    let alert = Alert::OldWork {
                        source: support::source(),
                        onset,
                    };
                    let id = alert.id().expect("a note id");
                    records.get(&Key::Note(id)).expect("a read").is_some()
                });
                seen.lock().unwrap_or_else(PoisonError::into_inner).push((
                    read.now() - START,
                    count,
                    old,
                ));
            }
        });
        let host = support::host(&clock, wait, stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let notes = notes.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let at = |time: u64| {
            notes
                .iter()
                .find(|(at, ..)| *at == time)
                .copied()
                .unwrap_or_else(|| panic!("{time}: {notes:?}"))
        };
        let paused = at(0).1;
        for time in [30_000, 60_000, 89_999] {
            assert_eq!(at(time).1, paused, "no note at T + {time}: {notes:?}");
            assert_eq!(at(time).2, None, "{notes:?}");
        }
        assert_eq!(
            at(90_000).1,
            paused + 1,
            "exactly one note at T + 90,000: {notes:?}"
        );
        assert_eq!(
            at(90_000).2,
            Some(true),
            "the old-work note stands: {notes:?}"
        );
        assert_eq!(ALERTS_MS, 30_000);
        case.finish();
    }

    #[test]
    fn the_first_step_of_a_start_raises_the_alerts() {
        let case = Case::new("serve-alerts-first");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::pause(&case.layout(), &clock);
        support::append(&case.layout(), &["a"]);
        let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        clock.advance(60_001);
        let first = Arc::new(Mutex::new(None));
        let (seen, layout, read) = (Arc::clone(&first), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let records = support::open_records(&layout, &read);
                let key = Key::SourceCursor(support::source());
                let row = records.get(&key).expect("a read").expect("the cursor");
                let tod_core::ports::record_store::Record::SourceCursor(cursor) = row.into_record()
                else {
                    panic!("a cursor")
                };
                let mut first = seen.lock().unwrap_or_else(PoisonError::into_inner);
                first.get_or_insert(cursor.pending_alert_at.is_some());
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let first = *first.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            first,
            Some(true),
            "the old-work alert stands at the first step"
        );
        case.finish();
    }
}

mod sv_23_the_loop_exits_on_a_stores_fault {
    use super::*;
    use rusqlite::Connection;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tod::serve::health::Status;
    use tod::serve::run::{self, Faults, Stepper};
    use tod::serve::wire::{self, Wired};
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::intake::{Batch, Intake};
    use tod_core::ports::record_store::{RecordStore, Transaction};
    use tod_core::records::{Position, SourceId};
    use tod_store_sqlite::SqliteStore;

    struct Down(Arc<AtomicUsize>);

    impl Intake for Down {
        fn read(&self, _: &SourceId, _: Position, _: usize) -> Result<Batch, PortError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "the planted intake is down",
            ))
        }

        fn ack(&self, _: &SourceId, _: Position) -> Result<(), PortError> {
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "the planted intake is down",
            ))
        }
    }

    fn refusing(path: &Path) -> (Connection, Arc<AtomicBool>) {
        let mut connection = Connection::open(path).expect("open the engine's file");
        let armed = Arc::new(AtomicBool::new(false));
        let hook = Arc::clone(&armed);
        connection
            .commit_hook(Some(move || hook.swap(false, Ordering::SeqCst)))
            .expect("the commit hook");
        (connection, armed)
    }

    enum Plant {
        Records,
        RecordsAtBusy,
        RecordsAtWait,
        RecordsAtDone,
        Blobs,
        BlobsAtWait,
        BlobsAtDone,
        Intake(Arc<AtomicUsize>),
        Spool,
        SpoolAtWait,
        SpoolAtDone,
    }

    /// When `spool.last` meets a delivery with no source row, it returns an error and leaves the spool handle dead.
    fn killed(layout: &tod::serve::layout::Layout, spool: &tod_intake_spool::IntakeSpool) {
        let file = layout
            .data()
            .join(tod::serve::layout::SPOOL)
            .join(tod_intake_spool::FILE_NAME);
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let connection =
            Connection::open_with_flags(file, flags).expect("a connection of the case");
        connection
            .execute(
                "INSERT INTO delivery (source, position, key, kind, subjects, payload)
                 VALUES (?1, 1, x'6b', x'6b', x'', x'')",
                [support::source().as_str().as_bytes()],
            )
            .expect("a delivery with no source row");
        drop(connection);
        assert!(
            spool.last(&support::source()).is_err(),
            "the read meets the damage"
        );
        assert!(spool.is_dead(), "the damage leaves the handle dead");
    }

    fn quarantine(store: &SqliteStore, armed: &AtomicBool) {
        armed.store(true, Ordering::SeqCst);
        assert!(
            store.commit(Transaction::new()).is_err(),
            "the refused commit"
        );
        assert!(store.fault().is_some(), "the handle is quarantined");
    }

    /// Wires the case's root, plants one fault, and runs the loop with a wait that answers `Again` three times.
    /// Answers the loop's status, its waits and its steps.
    fn looped(case: &Case, plant: Plant) -> (u8, usize, usize) {
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            layout,
            mut health,
            mut opened,
            fixed,
            clock: host_clock,
            entropy,
            listener: _,
        } = support::wired(case, &clock);
        let settled = Status::Unhealthy(tod::serve::health::Reason::Gate);
        health.write(settled).expect("the settled line");
        let file = layout
            .data()
            .join("records")
            .join(tod_store_sqlite::FILE_NAME);
        let (connection, armed) = refusing(&file);
        let store =
            Arc::new(SqliteStore::from_connection(connection, clock.host()).expect("a handle"));
        if matches!(
            plant,
            Plant::Records | Plant::RecordsAtBusy | Plant::RecordsAtWait | Plant::RecordsAtDone
        ) {
            opened.records = store.clone();
        }
        if matches!(plant, Plant::Records) {
            quarantine(&store, &armed);
        }
        let blob_plant = matches!(
            plant,
            Plant::Blobs | Plant::BlobsAtWait | Plant::BlobsAtDone
        );
        let blob_fault: Option<Box<dyn Fn() + Send>> = blob_plant.then(|| {
            let compartment =
                tod_core::records::CompartmentId::of(support::registered(&*opened.records));
            let hex: String = compartment
                .scope()
                .to_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let blobs = layout.data().join("blobs");
            let (connection, armed) = refusing(&blobs.join(format!("{hex}.db")));
            opened.blobs =
                Arc::new(tod_blob_fs::FsBlobStore::open(&blobs).expect("a second handle"));
            opened
                .blobs
                .adopt(compartment, connection)
                .expect("the adopted connection");
            let handle = Arc::clone(&opened.blobs);
            let fault: Box<dyn Fn() + Send> = Box::new(move || {
                armed.store(true, Ordering::SeqCst);
                assert!(handle.put(compartment, b"x").is_err());
                assert!(handle.fault().is_some(), "the handle is quarantined");
            });
            fault
        });
        if let (Plant::Blobs, Some(fault)) = (&plant, &blob_fault) {
            fault();
        }
        if matches!(plant, Plant::Spool) {
            killed(&layout, &opened.spool);
        }
        let mut ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        if let Plant::Intake(reads) = &plant {
            ports.intake = Arc::new(Down(Arc::clone(reads)));
        }
        let faults = Faults::of(&opened);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let (waits, steps) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (counted, stepped) = (Arc::clone(&waits), Arc::clone(&steps));
        let (at_wait, at_done) = (
            matches!(plant, Plant::RecordsAtWait),
            matches!(plant, Plant::RecordsAtDone),
        );
        let at_busy = matches!(plant, Plant::RecordsAtBusy);
        if at_busy {
            support::append(&layout, &["a"]);
        }
        let (busy_store, busy_armed) = (store.clone(), Arc::clone(&armed));
        let (blobs_at_wait, blobs_at_done) = (
            matches!(plant, Plant::BlobsAtWait),
            matches!(plant, Plant::BlobsAtDone),
        );
        let spool_at_done = matches!(plant, Plant::SpoolAtDone);
        let dying = matches!(plant, Plant::SpoolAtWait | Plant::SpoolAtDone)
            .then(|| (layout.clone(), opened.spool.clone()));
        let wait = Box::new(move |_| {
            if at_wait || at_done {
                quarantine(&store, &armed);
            }
            if let Some((layout, spool)) = &dying {
                killed(layout, spool);
            }
            if blobs_at_wait || blobs_at_done {
                blob_fault.as_ref().expect("the blob plant")();
            }
            let done = at_done || blobs_at_done || spool_at_done;
            if counted.fetch_add(1, Ordering::SeqCst) < 3 && !done {
                Woke::Again
            } else {
                Woke::Done
            }
        });
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(step) = stop {
                if at_busy && stepped.load(Ordering::SeqCst) == 0 {
                    assert!(!support::idle(step), "a busy first step: {step:?}");
                    quarantine(&busy_store, &busy_armed);
                }
                stepped.fetch_add(1, Ordering::SeqCst);
            }
        });
        let (wait, stops) = support::guarded(wait, stops);
        let status = run::run(stepper, &faults, wait, &stops, &mut health);
        (
            status,
            waits.load(Ordering::SeqCst),
            steps.load(Ordering::SeqCst),
        )
    }

    #[test]
    fn a_fault_named_inside_the_wait_ends_the_loop_before_another_step() {
        let case = Case::new("serve-fault-at-wait");
        assert_eq!(looped(&case, Plant::RecordsAtWait), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_fault_named_at_a_busy_steps_stop_point_ends_the_loop_before_another_step() {
        let case = Case::new("serve-fault-at-busy");
        assert_eq!(looped(&case, Plant::RecordsAtBusy), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_quarantined_record_store_handle_ends_the_loop_unhealthy_with_stores() {
        let case = Case::new("serve-fault-records");
        assert_eq!(looped(&case, Plant::Records), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_quarantined_blob_store_handle_ends_the_loop_unhealthy_with_stores() {
        let case = Case::new("serve-fault-blobs");
        assert_eq!(looped(&case, Plant::Blobs), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_fault_named_inside_a_wait_that_answers_done_ends_the_loop_unhealthy() {
        let case = Case::new("serve-fault-at-done");
        assert_eq!(looped(&case, Plant::RecordsAtDone), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_blob_fault_named_inside_a_wait_ends_the_loop_before_another_step_and_ahead_of_done() {
        for (plant, leg) in [(Plant::BlobsAtWait, "again"), (Plant::BlobsAtDone, "done")] {
            let case = Case::new("serve-blob-fault-at-wait");
            assert_eq!(looped(&case, plant), (1, 1, 1), "{leg}");
            let (status, reason) = support::status(&case.layout());
            assert_eq!(
                (status.as_str(), reason.as_str()),
                ("unhealthy", Some("stores")),
                "{leg}"
            );
            case.finish();
        }
    }

    #[test]
    fn a_dead_spool_handle_ends_the_loop_unhealthy_with_stores_behind_its_first_step() {
        let case = Case::new("serve-fault-spool");
        assert_eq!(looped(&case, Plant::Spool), (1, 0, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_spool_handle_that_dies_inside_the_wait_ends_the_loop_before_another_step() {
        let case = Case::new("serve-fault-spool-at-wait");
        assert_eq!(looped(&case, Plant::SpoolAtWait), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_spool_handle_that_dies_inside_a_wait_that_answers_done_ends_the_loop_unhealthy() {
        let case = Case::new("serve-fault-spool-at-done");
        assert_eq!(looped(&case, Plant::SpoolAtDone), (1, 1, 1));
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn an_unavailable_intake_keeps_the_loop_stepping() {
        let case = Case::new("serve-fault-intake");
        let reads = Arc::new(AtomicUsize::new(0));
        assert_eq!(looped(&case, Plant::Intake(Arc::clone(&reads))), (0, 4, 4));
        assert_eq!(
            reads.load(Ordering::SeqCst),
            4,
            "each step read the planted intake"
        );
        assert_eq!(support::status(&case.layout()), support::gate());
        let records = support::open_records(&case.layout(), &StoreClock::at(START));
        let key = tod_core::records::Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let tod_core::ports::record_store::Record::SourceCursor(cursor) = row.into_record() else {
            panic!("a cursor")
        };
        assert!(
            cursor.last_failure.is_some(),
            "the cursor records the failed read"
        );
        assert_eq!(support::events(&records).len(), 0);
        drop(records);
        case.finish();
    }

    enum Held {
        WriteLock,
        Snapshot,
    }

    const FRAMES_PAST_THE_LOG_BOUND: u64 = 1 << 28;

    fn refused_at_the_first_step(name: &str, held: &Held) {
        let case = Case::new(name);
        let clock = StoreClock::at(START);
        let Wired {
            lock: _lock,
            layout,
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            listener: _,
        } = support::wired(&case, &clock);
        let settled = Status::Unhealthy(tod::serve::health::Reason::Gate);
        health.write(settled).expect("the settled line");
        let line = support::inode(layout.health());
        let dir = layout.data().join(tod::serve::layout::SPOOL);
        let file = dir.join(tod_intake_spool::FILE_NAME);
        let source = support::source();
        let producer = tod_intake_spool::IntakeSpool::open(&dir).expect("a producer's handle");
        let producer = Arc::new(producer);
        let before = producer.acked(&source).expect("acked");
        let first = producer.append(&source, &support::arrival("a"));
        let first = first.expect("the append returns");
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let other = Connection::open_with_flags(&file, flags).expect("a connection of the case");
        match held {
            Held::WriteLock => other
                .execute_batch("BEGIN IMMEDIATE")
                .expect("the write lock"),
            Held::Snapshot => {
                other.execute_batch("BEGIN").expect("a read transaction");
                let rows = other.query_row("SELECT count(*) FROM delivery", [], |row| row.get(0));
                assert_eq!(rows, Ok(1_i64), "the snapshot holds the delivery");
                let page = other.query_row("PRAGMA page_size", [], |row| row.get::<_, u32>(0));
                let page = u64::from(page.expect("the page size"));
                let log = dir.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
                let found = std::fs::symlink_metadata(&log).expect("the spool's log stands");
                assert!(found.is_file(), "the spool's log is a regular file");
                let log = std::fs::OpenOptions::new().write(true).open(log);
                let length = 32 + FRAMES_PAST_THE_LOG_BOUND * (page + 24);
                log.expect("the spool's log opens")
                    .set_len(length)
                    .expect("the log's length with no byte written");
            }
        }
        let other = Arc::new(Mutex::new(Some(other)));
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let faults = Faults::of(&opened);
        let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (records, spool) = (opened.records.clone(), opened.spool.clone());
        let (noted, feed) = (Arc::clone(&seen), Arc::clone(&producer));
        let (at, named) = (layout.clone(), source.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let stored = support::events(&*records).len();
                let acked = feed.acked(&named).expect("acked");
                let mut noted = noted.lock().unwrap_or_else(PoisonError::into_inner);
                noted.push((stored, acked));
                if noted.len() == 1 {
                    assert!(!spool.is_dead(), "the answer leaves the handle alive");
                    assert_eq!(support::status(&at), support::gate(), "the line");
                    let held = other.lock().unwrap_or_else(PoisonError::into_inner).take();
                    let held = held.expect("the second connection");
                    held.execute_batch("ROLLBACK").expect("the release");
                    drop(held);
                    let next = feed.append(&named, &support::arrival("b"));
                    next.expect("the append behind the release");
                }
            }
        });
        let wait = Box::new(|_| Woke::Done);
        let (wait, stops) = support::guarded(wait, stops);
        let status = run::run(stepper, &faults, wait, &stops, &mut health);
        let last = producer.last(&source).expect("last");
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(status, 0, "the loop goes on to its wait: {seen:?}");
        assert!(
            before < first && first < last,
            "{before:?} {first:?} {last:?}"
        );
        assert_eq!(
            (seen.first(), seen.last()),
            (Some(&(1, before)), Some(&(2, last))),
            "the held step stores its arrival unacknowledged, and the loop ends behind both"
        );
        assert!(
            seen.iter()
                .all(|step| *step == (1, before) || *step == (2, last)),
            "the acknowledgement moves in the step that takes the next arrival in: {seen:?}"
        );
        assert_eq!(support::status(&layout), support::gate());
        assert_eq!(
            support::inode(layout.health()),
            line,
            "the health file keeps its line"
        );
        drop((health, faults, producer, stops, opened));
        let fresh = tod_intake_spool::IntakeSpool::open(&dir).expect("a fresh handle");
        assert_eq!(
            (fresh.acked(&source), fresh.last(&source)),
            (Ok(last), Ok(last)),
            "the spool stands acknowledged through its last position"
        );
        drop(fresh);
        support::delivered(&layout, &clock, &["a", "b"]);
        case.finish();
    }

    #[test]
    fn a_live_spool_that_answers_busy_at_a_step_keeps_the_loop_stepping() {
        refused_at_the_first_step("serve-busy-spool", &Held::WriteLock);
    }

    #[test]
    fn a_live_spool_that_answers_full_at_a_step_keeps_the_loop_stepping() {
        refused_at_the_first_step("serve-full-spool", &Held::Snapshot);
    }

    #[test]
    fn a_fault_of_the_record_store_handle_of_the_entry_ends_the_child_at_status_1() {
        let case = Case::new("serve-fault-entry");
        let output = support::spawn("child", "fault", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_refused_blob_write_in_the_entry_ends_the_child_at_status_1() {
        let case = Case::new("serve-blob-fault-entry");
        let output = support::spawn("child", "blob fault", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .any(|line| line == "@blob write armed"),
            "{output:?}"
        );
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        case.finish();
    }

    #[test]
    fn a_planted_panic_ends_the_child_with_a_status_above_zero() {
        let case = Case::new("serve-fault-panic");
        let output = support::spawn("child", "panic", case.root(), &LINE);
        let code = output.status.code().expect("the child exits");
        assert!(code > 0, "{output:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            err.contains("a planted panic at the loop's stop point"),
            "{err}"
        );
        case.finish();
    }
}

mod sv_25_replaced_by_rename_on_a_change_alone {
    use super::*;
    use std::collections::BTreeSet;
    use std::os::unix::fs::PermissionsExt;
    use tod::serve::layout::{HEALTH, HEALTH_NEW};

    #[test]
    fn a_backward_clock_step_preserves_the_health_timestamps() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use tod::serve::{
            args,
            health::{HealthFile, Status},
        };
        use tod_core::records::Timestamp;
        use tod_host_os::OsClock;

        let case = Case::new("serve-health-backward");
        let before = START + 17;
        let after = before - 1;
        let source = Arc::new(AtomicU64::new(before));
        let read = Arc::clone(&source);
        let clock = OsClock::new(move || Timestamp::from_millis(read.load(Ordering::Relaxed)));
        let args = args::parse(support::line()).expect("valid service arguments");
        let mut health = HealthFile::new(
            &case.layout(),
            args.region().clone(),
            Arc::new(clock),
            support::no_stops(),
        );
        health.write(Status::Starting).expect("starting");
        source.store(after, Ordering::Relaxed);
        health.write(Status::Healthy).expect("healthy");
        let file = support::health(&case.layout());
        assert_eq!(
            (file["started_at_ms"].as_u64(), file["at_ms"].as_u64()),
            (Some(before), Some(before))
        );
        case.finish();
    }

    #[test]
    fn the_file_holds_one_line_with_exactly_the_listed_keys() {
        let case = Case::new("serve-health-keys");
        let epoch = || {
            let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let millis = since.expect("a time behind the epoch").as_millis();
            u64::try_from(millis).expect("milliseconds inside 64 bits")
        };
        let before = epoch();
        assert_eq!(start(&case), 0);
        let after = epoch();
        let text = std::fs::read_to_string(case.layout().health()).expect("the file reads");
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.ends_with('\n'), "{text}");
        let file = support::health(&case.layout());
        let keys: BTreeSet<&str> = file
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        let listed: BTreeSet<&str> = [
            "v",
            "status",
            "reason",
            "at_ms",
            "started_at_ms",
            "pid",
            "mode",
            "region",
        ]
        .into();
        assert_eq!(keys, listed);
        assert_eq!(file["v"], 1);
        assert_eq!(
            (file["status"].as_str(), file["reason"].as_str()),
            (Some("unhealthy"), Some("gate"))
        );
        assert_eq!(
            (file["mode"].as_str(), file["region"].as_str()),
            (Some("shadow"), Some("test-1"))
        );
        assert_eq!(file["pid"], std::process::id());
        let started = file["started_at_ms"].as_u64().expect("a time");
        assert!(started <= file["at_ms"].as_u64().expect("a time"));
        let at = file["at_ms"].as_u64().expect("a time");
        assert!(
            before <= started && started <= at && at <= after,
            "{before} to {after}: {file}"
        );
        assert_ne!(
            started, START,
            "the host's clock, not the store's, dates the file"
        );
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(case.layout().health())
                .expect("metadata")
                .permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        case.finish();
    }

    #[test]
    fn the_deployments_read_takes_the_settled_file_and_a_file_of_two_lines_fails_the_paste() {
        let case = Case::new("serve-health-read");
        assert_eq!(start(&case), 0);
        let file = support::health(&case.layout());
        assert_eq!(
            (&file["status"], &file["reason"]),
            (&"unhealthy".into(), &"gate".into())
        );
        let line = std::fs::read_to_string(case.layout().health()).expect("the file reads");
        std::fs::write(case.layout().health(), format!("{line}{line}")).expect("the control file");
        assert!(support::read_health(&case.layout()).is_err());
        case.finish();
    }

    #[test]
    fn the_inode_changes_with_each_write_and_stands_across_quiet_passes_and_a_pause() {
        let case = Case::new("serve-health-inode");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let inodes = Arc::new(Mutex::new(Vec::new()));
        let (seen, path) = (Arc::clone(&inodes), case.layout().health().to_path_buf());
        let stops = support::stops(move |stop| {
            let mark = match stop {
                Stop::Written(status) => format!("written {}", status.word()),
                Stop::Starting => "renamed starting".to_owned(),
                Stop::Stepped(_) => "stepped".to_owned(),
                _ => return,
            };
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((mark, support::inode(&path)));
        });
        let (layout, at) = (case.layout(), clock.clone());
        let wait = Box::new(move |_| {
            let waits = at.now() - START;
            at.advance(1);
            match waits {
                0 => support::pause(&layout, &at),
                1 => support::resume(&layout, &at),
                2 => {}
                _ => return Woke::Done,
            }
            Woke::Again
        });
        let host = support::host(&clock, wait, stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let inodes = inodes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let marks: Vec<&str> = inodes.iter().map(|(mark, _)| mark.as_str()).collect();
        assert_eq!(
            &marks[..4],
            [
                "written starting",
                "renamed starting",
                "written unhealthy",
                "stepped"
            ],
            "{inodes:?}"
        );
        assert_eq!(marks.len(), 7, "{inodes:?}");
        let (old, starting, settled) = (inodes[0].1, inodes[1].1, inodes[3].1);
        assert!(old != starting && starting != settled, "{inodes:?}");
        assert!(
            inodes[3..].iter().all(|(_, inode)| *inode == settled),
            "{inodes:?}"
        );
        assert_eq!(support::inode(case.layout().health()), settled);
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    #[test]
    fn over_a_root_another_process_left_settled_the_first_write_reads_starting_with_this_pid() {
        let case = Case::new("serve-health-restart");
        let output = support::spawn("child", CHILD, case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let child = support::health(&case.layout());
        assert_eq!(
            (&child["status"], &child["reason"]),
            (&"unhealthy".into(), &"gate".into())
        );
        assert_ne!(child["pid"], std::process::id());
        let first = Arc::new(Mutex::new(None));
        let (seen, layout) = (Arc::clone(&first), case.layout());
        let stops = support::stops(move |stop| {
            if let Stop::Starting = stop {
                let file = support::health(&layout);
                let mut first = seen.lock().unwrap_or_else(PoisonError::into_inner);
                first.get_or_insert((file["status"].clone(), file["pid"].clone()));
            }
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let first = first.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(first, Some(("starting".into(), std::process::id().into())));
        case.finish();
    }

    #[test]
    fn over_a_stale_temporary_file_the_start_settles() {
        let case = Case::new("serve-health-stale");
        let tod = case.layout().tod().to_path_buf();
        support::private_dirs(&tod);
        std::fs::write(tod.join(HEALTH_NEW), "a stale line\nand another\n").expect("a stale file");
        let open = std::fs::Permissions::from_mode(0o644);
        std::fs::set_permissions(tod.join(HEALTH_NEW), open).expect("a wider mode");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        let mode = std::fs::metadata(tod.join(HEALTH))
            .expect("the health file")
            .permissions()
            .mode();
        assert_eq!(
            mode & 0o777,
            0o600,
            "the stale file's mode does not reach the health file"
        );
        let names: Vec<String> = support::listing(&tod)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["data", HEALTH]);
        case.finish();
    }
}

mod sv_27_a_start_settles_in_one_of_these_states {
    use super::*;

    #[test]
    fn a_refused_pair_writes_no_file_and_ends_at_status_2() {
        let case = Case::new("serve-row-refused");
        let words = [
            "--mode",
            "shadow",
            "--port",
            "1",
            "--destination",
            "publish",
            "--region",
            "r",
        ];
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        assert_eq!(
            tod::serve::entry(support::words(&words), case.root(), host, support::tls()),
            2
        );
        assert_eq!(
            std::fs::read_dir(case.root()).expect("a listing").count(),
            0
        );
        case.finish();
    }

    #[test]
    fn a_refused_line_over_a_standing_root_leaves_the_health_file_and_data_as_they_stand() {
        let case = Case::new("serve-row-refused-standing");
        assert_eq!(start(&case), 0);
        let layout = case.layout();
        let stood = || {
            (
                support::listing(layout.tod()),
                support::listing(layout.data()),
                std::fs::read(layout.health()).expect("the health file reads"),
            )
        };
        let before = stood();
        let publish = [
            "--mode",
            "shadow",
            "--port",
            "1",
            "--destination",
            "publish",
            "--region",
            "r",
        ];
        for words in [&publish[..], &["--mode=shadow"], &[]] {
            let clock = StoreClock::at(START);
            let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
            let status =
                tod::serve::entry(support::words(words), case.root(), host, support::tls());
            assert_eq!(status, 2, "{words:?}");
            assert_eq!(stood(), before, "{words:?}: the entry in this process");
            let output = support::spawn("child", CHILD, case.root(), words);
            assert_eq!(output.status.code(), Some(2), "{words:?}");
            assert_eq!(stood(), before, "{words:?}: the entry in a child");
        }
        assert_eq!(support::status(&layout), support::gate());
        case.finish();
    }

    #[test]
    fn a_data_that_does_not_open_ends_unhealthy_at_status_1_and_all_parts_open_settle_on_the_gate()
    {
        let case = Case::new("serve-row-parts");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        let sink = case
            .layout()
            .data()
            .to_path_buf()
            .join(tod::serve::layout::SINK);
        std::fs::remove_file(&sink).expect("the sink is removed");
        std::fs::create_dir(&sink).expect("a directory at the sink's name");
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            1
        );
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("sink"))
        );
        assert_eq!(
            support::words_of(&written),
            ["starting", "unhealthy"],
            "no version reads healthy"
        );
        case.finish();
    }

    fn blocked(case: &Case, at: usize) -> (u8, Vec<&'static str>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (cleared, words) = (AtomicUsize::new(0), Arc::new(Mutex::new(Vec::new())));
        let (seen, new) = (Arc::clone(&words), case.layout().health_new().to_path_buf());
        let log = Log::default();
        let logged = log.stops();
        let stops = support::stops(move |stop| match stop {
            Stop::Cleared if cleared.fetch_add(1, Ordering::SeqCst) + 1 == at => {
                std::fs::write(&new, "x").expect("a file at the temporary name");
            }
            Stop::Written(status) => seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(status.word()),
            Stop::Stepped(_) => logged(stop),
            _ => {}
        });
        let clock = StoreClock::at(START);
        let host = support::host(&clock, log.wait(|_| Woke::Done), stops);
        let status = tod::serve::entry(support::line(), case.root(), host, support::tls());
        let seen = log.seen();
        assert_eq!(
            seen.len(),
            0,
            "a failed write is followed by no step and no wait: {seen:?}"
        );
        (status, support::words_of(&words))
    }

    #[test]
    fn a_write_of_starting_that_fails_ends_the_start_at_status_1_with_nothing_built() {
        let case = Case::new("serve-row-starting-fails");
        assert_eq!(blocked(&case, 1), (1, Vec::new()));
        let names: Vec<String> = support::listing(case.layout().tod())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [tod::serve::layout::HEALTH_NEW],
            "no health file, no data and no staging directory"
        );
        assert_eq!(start(&case), 0, "the next start replaces the stale file");
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    #[test]
    fn a_write_of_the_settled_state_that_fails_ends_the_start_at_status_1_and_leaves_starting() {
        let case = Case::new("serve-row-healthy-fails");
        assert_eq!(blocked(&case, 2), (1, vec!["starting"]));
        let file = support::health(&case.layout());
        assert_eq!(
            (file["status"].as_str(), file["pid"].as_u64()),
            (Some("starting"), Some(u64::from(std::process::id()))),
            "the last file stands"
        );
        assert_eq!(start(&case), 0, "the next start replaces the stale file");
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }
}

mod sv_02_the_child_role {
    use super::*;

    #[test]
    fn an_inherited_role_fails_before_the_entry_touches_its_directory() {
        for parent in [None, Some("1")] {
            let case = Case::new("serve-role-inherited");
            let mut command = support::command("child", CHILD, &LINE);
            if let Some(parent) = parent {
                command.env("TOD_SERVE_PARENT", parent);
            }
            command.current_dir(case.root());
            let ran = support::ran(command, CHILD);
            assert!(!ran.status.success(), "{parent:?}: {ran:?}");
            let listed: Vec<_> = std::fs::read_dir(case.root()).expect("a listing").collect();
            assert!(listed.is_empty(), "{parent:?}: {listed:?}");
            case.finish();
        }
        let case = Case::new("serve-role-below");
        let below = case.root().join("below");
        std::fs::create_dir(&below).expect("a directory below the case's");
        let mut command = support::command("child", CHILD, &LINE);
        command
            .env("TOD_SERVE_PARENT", std::process::id().to_string())
            .current_dir(&below);
        let ran = support::ran(command, CHILD);
        assert!(!ran.status.success(), "{ran:?}");
        let listed: Vec<_> = std::fs::read_dir(&below).expect("a listing").collect();
        assert!(listed.is_empty(), "{listed:?}");
        case.finish();
    }
}

mod sv_05_the_start_reads_what_it_set_up {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use tod::serve::layout::{DATA, HEALTH, SINK, SPOOL};
    use tod_core::ports::record_store::RecordKind;

    #[test]
    fn a_data_with_no_registration_ends_unhealthy_with_stores_and_is_not_repaired() {
        let case = Case::new("serve-unregistered");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        layout.make().expect("var/tod");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(layout.data())
            .expect("data");
        drop(tod::stores::create_on(layout.data(), clock.host()).expect("the two stores"));
        let created = tod_core::records::Timestamp::from_millis(START);
        drop(
            tod_intake_spool::IntakeSpool::create(&layout.data().join(SPOOL), created)
                .expect("the spool"),
        );
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(layout.data().join(SINK))
            .expect("the sink");
        let before = support::listing(layout.data());
        let (stops, written) = support::written();
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            1
        );
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let (status, reason) = support::status(&layout);
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(
            support::listing(layout.data()),
            before,
            "data is not rebuilt"
        );
        let records = support::open_records(&layout, &clock);
        for kind in [RecordKind::Scope, RecordKind::SourceCursor] {
            assert_eq!(support::rows(&records, kind).len(), 0, "{kind:?}");
        }
        drop(records);
        case.finish();
    }

    #[test]
    fn a_blob_root_that_does_not_open_ends_the_start_unhealthy_with_stores() {
        let case = Case::new("serve-blob-root");
        assert_eq!(start(&case), 0);
        let blobs = case.layout().data().to_path_buf().join("blobs");
        let mode = |bits| std::fs::set_permissions(&blobs, std::fs::Permissions::from_mode(bits));
        mode(0o300).expect("the blob root at mode 0300");
        if std::fs::read_dir(&blobs).is_ok() {
            mode(0o700).expect("the blob root at mode 0700");
            support::waived(
                "blob-root-open",
                "a_blob_root_that_does_not_open_ends_the_start_unhealthy_with_stores: this process lists a directory of mode 0300",
            );
            case.finish();
            return;
        }
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        let status = tod::serve::entry(support::line(), case.root(), host, support::tls());
        mode(0o700).expect("the blob root at mode 0700");
        assert_eq!(status, 1);
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    #[test]
    fn a_relative_root_keeps_every_write_of_the_start_in_the_first_directory() {
        let case = Case::new("serve-relative");
        let elsewhere = case.root().join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("a second directory");
        let output = support::spawn("child", "relative", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(support::status(&case.layout()), support::gate());
        let names: Vec<String> = support::listing(case.layout().tod())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, [DATA, HEALTH]);
        let moved: Vec<_> = std::fs::read_dir(&elsewhere).expect("a listing").collect();
        assert!(moved.is_empty(), "{moved:?}");
        case.finish();
    }

    #[test]
    fn an_empty_root_names_the_working_directory() {
        let case = Case::new("serve-empty-root");
        let output = support::spawn("child", "empty", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(support::status(&case.layout()), support::gate());
        let names: Vec<String> = support::listing(case.layout().tod())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, [DATA, HEALTH]);
        case.finish();
    }
}

mod sv_16_each_run_of_the_entry_asks_twice {
    use super::*;

    #[test]
    fn each_run_of_three_arrivals_passes_the_same_ordered_kinds_before_the_first_wait() {
        let case = Case::new("serve-runs-ordered");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a", "b", "c"]);
        let log = Log::default();
        let host = support::host(&clock, log.wait(|_| Woke::Done), log.stops());
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let kinds: Vec<String> = log
            .steps()
            .iter()
            .map(|stepped| match stepped {
                Stepped::Passed(pass) => format!("{:?}", pass.did),
                other => format!("{other:?}"),
            })
            .collect();
        let runs: Vec<&[String]> = kinds
            .split_inclusive(|kind| kind.starts_with("Ended"))
            .filter(|run| run.last().is_some_and(|kind| kind.starts_with("Ended")))
            .collect();
        assert_eq!(runs.len(), 3, "{kinds:?}");
        let first = runs[0]
            .iter()
            .position(|kind| kind == "Claimed")
            .expect("a claim");
        let each = &runs[0][first..];
        assert!(runs[1..].iter().all(|run| run.ends_with(each)), "{kinds:?}");
        assert_eq!(each.len(), 4, "{each:?}");
        assert_eq!((each[0].as_str(), each[1].as_str()), ("Claimed", "Started"));
        assert!(
            each[2].starts_with("Relayed(Turn { request: WakeContext,"),
            "the context's request: {each:?}"
        );
        assert_eq!(
            each[3], "Ended(Finished)",
            "the commit's request ends the run: {each:?}"
        );
        support::delivered(&case.layout(), &clock, &["a", "b", "c"]);
        case.finish();
    }
}

mod sv_21_a_quiet_pass_and_a_late_pause {
    use super::*;
    use tod::serve::health::Status;
    use tod::serve::run::{self, Faults, IDLE, Stepper};
    use tod::serve::wire::{self, Wired};
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::runner::FailedCall;

    #[test]
    fn a_quiet_pass_of_a_held_run_waits_once_and_the_step_after_it_passes_under_the_pause() {
        let case = Case::new("serve-quiet-held");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        support::append(&case.layout(), &["a"]);
        let Wired {
            mut health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            ..
        } = support::wired(&case, &clock);
        let settled = Status::Unhealthy(tod::serve::health::Reason::Gate);
        health.write(settled).expect("the settled line");
        fixed
            .runner
            .fail_next(FailedCall::SubmitDropped, PortErrorKind::OutcomeUnknown);
        let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let (faults, stepper) = (
            Faults::of(&opened),
            Stepper::new(ports, fixed.runner.clone()).expect("a worker"),
        );
        let log = Log::default();
        let (logged, layout, at) = (log.stops(), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            logged(stop);
            if let Stop::Stepped(stepped) = stop
                && claimed(stepped)
            {
                support::pause(&layout, &at);
            }
        });
        let wait = log.wait(|waits| if waits < 3 { Woke::Again } else { Woke::Done });
        let (wait, stops) = support::guarded(wait, stops);
        assert_eq!(run::run(stepper, &faults, wait, &stops, &mut health), 0);
        let seen = log.seen();
        let quiet = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Stepped(Stepped::Passed(pass)) if pass.did == PassKind::Quiet))
            .expect("a quiet pass");
        assert!(
            matches!(seen[quiet - 1], Seen::Stepped(ref stepped) if claimed(stepped)),
            "{seen:?}"
        );
        assert!(
            matches!(seen[quiet + 1], Seen::Waited(period) if period == IDLE),
            "{seen:?}"
        );
        assert!(
            matches!(seen[quiet + 2], Seen::Stepped(Stepped::Passed(_))),
            "{seen:?}"
        );
        let steps = log.steps();
        let end = steps
            .iter()
            .position(finished)
            .expect("the held run finishes");
        assert!(matches!(steps[end + 1], Stepped::Paused(_)), "{steps:?}");
        drop((health, faults, stops, opened));
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_pause_that_lands_behind_an_idle_pass_makes_the_next_step_paused() {
        let case = Case::new("serve-pause-behind-idle");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let log = Log::default();
        let (layout, at) = (case.layout(), clock.clone());
        let wait = log.wait(move |waits| {
            if waits == 1 {
                support::pause(&layout, &at);
                return Woke::Again;
            }
            Woke::Done
        });
        let host = support::host(&clock, wait, log.stops());
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let steps = log.steps();
        assert_eq!(steps.len(), 2, "{steps:?}");
        assert!(
            matches!(&steps[0], Stepped::Passed(pass) if pass.did == PassKind::Idle),
            "{steps:?}"
        );
        assert!(
            matches!(&steps[1], Stepped::Paused(took) if took.stored == 0),
            "{steps:?}"
        );
        case.finish();
    }
}

mod sv_22_the_period_counts_from_the_last_call {
    use super::*;
    use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
    use tod_core::records::Key;

    fn alert_at(layout: &tod::serve::layout::Layout, clock: &StoreClock) -> bool {
        let records = support::open_records(layout, clock);
        let key = Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let Record::SourceCursor(cursor) = row.into_record() else {
            panic!("a cursor")
        };
        cursor.pending_alert_at.is_some()
    }

    fn taken_in_under_the_pause(case: &Case, clock: &StoreClock) {
        assert_eq!(start(case), 0);
        support::pause(&case.layout(), clock);
        support::append(&case.layout(), &["a"]);
        let host = support::host(clock, support::done_at_first_wait(), support::no_stops());
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
    }

    #[test]
    fn a_call_thirty_seconds_after_the_last_writes_the_note_that_a_longer_period_misses() {
        let case = Case::new("serve-alerts-cadence");
        let clock = StoreClock::at(START);
        taken_in_under_the_pause(&case, &clock);
        clock.advance(30_001);
        let schedule = [60_000, 60_001];
        let advanced = clock.clone();
        let wait = Box::new(move |_| {
            let at = advanced.now() - START;
            match schedule.iter().find(|next| **next > at) {
                Some(next) => {
                    advanced.advance(next - at);
                    Woke::Again
                }
                None => Woke::Done,
            }
        });
        let notes = Arc::new(Mutex::new(Vec::new()));
        let (seen, layout, read) = (Arc::clone(&notes), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop
                && support::idle(stepped)
            {
                let records = support::open_records(&layout, &read);
                let count = records.scan(RecordKind::Note).expect("a scan").len();
                drop(records);
                let alert = alert_at(&layout, &read);
                seen.lock().unwrap_or_else(PoisonError::into_inner).push((
                    read.now() - START,
                    count,
                    alert,
                ));
            }
        });
        let host = support::host(&clock, wait, stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let notes = notes.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let at = |time: u64| {
            notes
                .iter()
                .find(|(at, ..)| *at == time)
                .copied()
                .unwrap_or_else(|| panic!("{time}: {notes:?}"))
        };
        let first = at(30_001);
        assert!(!first.2, "no note at T + 30,001: {notes:?}");
        assert_eq!(
            (at(60_000).1, at(60_000).2),
            (first.1, first.2),
            "no call at T + 60,000: {notes:?}"
        );
        assert_eq!(
            at(60_001).1,
            first.1 + 1,
            "one note at T + 60,001: {notes:?}"
        );
        assert!(at(60_001).2, "the old-work alert stands: {notes:?}");
        case.finish();
    }

    #[test]
    fn the_alerts_call_of_a_busy_step_stands_at_its_stop_point() {
        let case = Case::new("serve-alerts-busy");
        let clock = StoreClock::at(START);
        taken_in_under_the_pause(&case, &clock);
        support::resume(&case.layout(), &clock);
        clock.advance(60_001);
        let first = Arc::new(Mutex::new(None));
        let (seen, layout, read) = (Arc::clone(&first), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                let mut first = seen.lock().unwrap_or_else(PoisonError::into_inner);
                if first.is_none() {
                    *first = Some((support::idle(stepped), alert_at(&layout, &read)));
                }
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let first = *first.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            first,
            Some((false, true)),
            "the first step is busy and the old-work alert stands at it"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_busy_step_behind_the_first_raises_the_alerts_once_the_period_has_passed() {
        let case = Case::new("serve-alerts-later-busy");
        let clock = StoreClock::at(START);
        taken_in_under_the_pause(&case, &clock);
        support::resume(&case.layout(), &clock);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, layout, read) = (Arc::clone(&seen), case.layout(), clock.clone());
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
                log.push((support::idle(stepped), alert_at(&layout, &read)));
                if log.len() == 1 {
                    read.advance(60_001);
                }
            }
        });
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            0
        );
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(
            seen[..2],
            [(false, false), (false, true)],
            "two busy steps, and the old-work alert stands at the second: {seen:?}"
        );
        support::delivered(&case.layout(), &clock, &["a"]);
        case.finish();
    }
}

mod sv_25_one_writer_replaces_the_file_on_a_change_of_reason {
    use super::*;
    use tod::serve::health::{HealthFile, Reason, Status};
    use tod_core::ports::clock::InMemoryClock;
    use tod_core::records::Timestamp;

    #[test]
    fn a_new_reason_is_written_with_the_time_of_its_write_and_a_repeat_writes_nothing() {
        let case = Case::new("serve-health-reason");
        let layout = case.layout();
        layout.make().expect("var/tod");
        let clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
        let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
        let mut health = HealthFile::new(
            &layout,
            args.region().clone(),
            clock.clone(),
            support::no_stops(),
        );
        let read = || {
            let file = support::health(&layout);
            let reason = file["reason"].as_str().map(str::to_owned);
            (
                reason,
                file["at_ms"].as_u64(),
                file["started_at_ms"].as_u64(),
            )
        };
        health.write(Status::Starting).expect("starting");
        clock.advance(5);
        health
            .write(Status::Unhealthy(Reason::Stores))
            .expect("unhealthy");
        assert_eq!(
            read(),
            (Some("stores".to_owned()), Some(START + 5), Some(START))
        );
        let stores = support::inode(layout.health());
        clock.advance(5);
        health
            .write(Status::Unhealthy(Reason::Spool))
            .expect("unhealthy");
        assert_eq!(
            read(),
            (Some("spool".to_owned()), Some(START + 10), Some(START))
        );
        let spool = support::inode(layout.health());
        assert_ne!(stores, spool, "a new reason replaces the file");
        clock.advance(5);
        health
            .write(Status::Unhealthy(Reason::Spool))
            .expect("unhealthy");
        assert_eq!(
            read(),
            (Some("spool".to_owned()), Some(START + 10), Some(START))
        );
        assert_eq!(
            support::inode(layout.health()),
            spool,
            "a repeat writes nothing"
        );
        case.finish();
    }
}

mod sv_27_the_start_line_follows_the_settled_start {
    use super::*;

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn a_start_that_cannot_spawn_the_writer_returns_failure() {
        let case = Case::new("serve-writer-stack");
        let mut command = support::rerun("child", "ready", case.root(), &LINE);
        command.env("RUST_MIN_STACK", (1_u64 << 62).to_string());
        let ran = support::ran(command, "ready");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("listener"))
        );
        let out = String::from_utf8(ran.stdout).expect("UTF-8");
        for absent in ["@written healthy", "@stepped", tod::serve::STARTED] {
            assert!(!out.contains(absent), "{out}");
        }
        case.finish();
    }

    #[test]
    fn the_start_line_follows_the_settled_write_and_precedes_the_first_step() {
        let case = Case::new("serve-start-line");
        assert_eq!(tod::serve::STARTED, "tod serve: started on");
        let output = support::spawn("child", "ready", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        let marks: Vec<String> = out
            .lines()
            .filter_map(|line| match line.split_once('@') {
                Some((_, mark)) => Some(format!("@{mark}")),
                None => line.contains(tod::serve::STARTED).then(|| {
                    let address = support::started(line).map(|address| address.to_string());
                    let whole = format!("{} {}", tod::serve::STARTED, address.unwrap_or_default());
                    if line == whole {
                        tod::serve::STARTED.to_owned()
                    } else {
                        line.to_owned()
                    }
                }),
            })
            .collect();
        assert_eq!(
            marks,
            [
                "@written starting",
                "@written unhealthy",
                tod::serve::STARTED,
                "@stepped unhealthy"
            ],
            "{out}"
        );
        let (ahead, behind) = out.split_once('@').expect("a first mark");
        assert!(!ahead.contains("serve"), "ahead of the first mark: {out}");
        let address = out.lines().find_map(support::started);
        let address = address.expect("the start line's address");
        let whole = format!(
            "written starting\n@written unhealthy\n{} {address}\n@stepped unhealthy\n",
            tod::serve::STARTED
        );
        assert_eq!(behind, whole, "the four lines and no other: {out}");
        case.finish();
    }

    #[test]
    fn a_settled_line_that_is_written_and_then_fails_its_rename_prints_no_start_line() {
        let case = Case::new("serve-start-unpublished");
        let output = support::spawn("child", "unpublished", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        let (_, behind) = out.split_once('@').expect("a first mark");
        assert_eq!(
            behind, "written starting\n@written unhealthy\n",
            "no start line and no step: {out}"
        );
        assert!(case.layout().health().is_dir(), "the planted directory");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn at_starting_the_random_device_is_closed_and_var_tod_holds_the_file_alone() {
        let case = Case::new("serve-start-order");
        let output = support::spawn("child", "order", case.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        let marks = out.lines().filter_map(|line| line.split_once('@'));
        let marks: Vec<&str> = marks.map(|(_, mark)| mark).collect();
        assert_eq!(
            marks,
            ["starting 0 health.json", "stepped 1 data,health.json"],
            "the descriptors on the random device and the names of var/tod: {out}"
        );
        case.finish();
    }

    #[cfg(target_os = "linux")]
    fn stalled(case: &Case) -> (support::Child, std::io::PipeReader, usize) {
        use std::process::Stdio;
        use support::ERR;
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let mut command = support::rerun("child", "stalled", case.root(), &LINE);
        command
            .stdin(Stdio::piped())
            .stdout(writer)
            .stderr(Stdio::piped());
        let mut child = support::Child::start(command, "stalled");
        child.feed(support::keys().text().as_bytes());
        let filled = child.line(ERR, "@filled ");
        let filled: usize = filled["@filled ".len()..].parse().expect("a count");
        assert!(filled > 0, "the child filled its standard output");
        assert_eq!(child.line(ERR, "@waited "), "@waited 2");
        support::delivered(&case.layout(), &StoreClock::at(START), &["a"]);
        (child, reader, filled)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pending_start_line_at_exit_returns_failure() {
        let case = Case::new("serve-stalled-exit");
        let (mut child, reader, _) = stalled(&case);
        child.close_input();
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        drop(reader);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_standard_output_that_blocks_holds_the_start_line_and_not_the_worker() {
        use support::OUT;
        let case = Case::new("serve-stalled-out");
        let (mut child, reader, filled) = stalled(&case);
        child.attach(OUT, reader, filled + support::CAPTURE);
        let started = child.line(OUT, tod::serve::STARTED);
        let address = support::started(&started).expect("the start line's address");
        assert_eq!(started, format!("{} {address}", tod::serve::STARTED));
        child.close_input();
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(0), "{}", ran.status);
        let out = String::from_utf8(ran.stdout).expect("UTF-8");
        let lines = out.lines().filter(|line| support::started(line).is_some());
        assert_eq!(lines.count(), 1, "the start line, once");
        let body = out.strip_suffix(&format!("{started}\n"));
        let body = body.expect("the start line ends standard output");
        let run = body.len() - body.trim_end_matches('\n').len();
        assert_eq!(
            run, filled,
            "the line ends ahead of the start line are the whole fill"
        );
        case.finish();
    }
}

mod sv_10_the_start_reads_the_registration_it_set_up {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{
        Authority, CompartmentId, Key, Scope, ScopeId, SourceCursor, Timestamp,
    };

    fn refused(case: &Case) {
        let before = support::listing(case.layout().data());
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let rows = support::versioned(&support::open_records(&case.layout(), &clock));
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        assert_eq!(
            tod::serve::entry(support::line(), case.root(), host, support::tls()),
            1
        );
        assert_eq!(support::words_of(&written), ["starting", "unhealthy"]);
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(
            support::listing(case.layout().data()),
            before,
            "data is not rebuilt"
        );
        assert_eq!(
            support::versioned(&support::open_records(&case.layout(), &clock)),
            rows,
            "the refused start leaves each record at its version"
        );
    }

    fn compartment_file(case: &Case, clock: &StoreClock) -> std::path::PathBuf {
        let records = support::open_records(&case.layout(), clock);
        let compartment = CompartmentId::of(support::registered(&records));
        let hex: String = compartment
            .scope()
            .to_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        case.layout().data().join("blobs").join(format!("{hex}.db"))
    }

    #[test]
    fn a_registered_compartment_that_does_not_open_ends_the_start_unhealthy() {
        let case = Case::new("serve-compartment-mode");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let file = compartment_file(&case, &clock);
        let mode = |bits| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(bits));
        mode(0o640).expect("a group bit on the compartment's file");
        refused(&case);
        mode(0o600).expect("the compartment's file at mode 0600");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    #[test]
    fn a_registered_compartment_without_its_empty_blob_ends_the_start_unhealthy() {
        let case = Case::new("serve-compartment-absent");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let file = compartment_file(&case, &clock);
        std::fs::rename(&file, case.root().join("compartment.db")).expect("the file moves away");
        refused(&case);
        assert!(!file.exists(), "the start puts no blob of its own");
        case.finish();
    }

    #[test]
    fn a_registered_compartment_whose_file_holds_no_empty_blob_ends_the_start_unhealthy() {
        let case = Case::new("serve-compartment-payload");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let file = compartment_file(&case, &clock);
        let connection = rusqlite::Connection::open(&file).expect("the compartment opens");
        let removed = connection.execute("DELETE FROM blob", []);
        assert_eq!(removed.expect("the delete"), 1, "the blob of no bytes");
        drop(connection);
        refused(&case);
        let opened = tod::stores::open_on(case.layout().data(), clock.host());
        let opened = opened.expect("the stores open");
        let compartment = CompartmentId::of(support::registered(&opened.records));
        let empty = tod_core::records::ContentHash::of(&[]);
        assert_eq!(
            opened.blobs.get(compartment, &empty),
            Ok(None),
            "the refused start puts no blob of its own"
        );
        opened
            .blobs
            .put(compartment, &[])
            .expect("the blob of no bytes");
        drop(opened);
        assert_eq!(
            start(&case),
            0,
            "the control: with the blob the start opens"
        );
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    fn replanted(
        case: &Case,
        clock: &StoreClock,
        change: impl FnOnce(&mut tod_core::records::Scope),
    ) {
        let records = support::open_records(&case.layout(), clock);
        let id = support::registered(&records);
        let row = records
            .get(&Key::Scope(id))
            .expect("a read")
            .expect("the scope");
        let version = row.version();
        let Record::Scope(mut scope) = row.into_record() else {
            panic!("a scope")
        };
        change(&mut scope);
        records
            .commit(Transaction::new().put(Record::Scope(scope), Expect::Version(version)))
            .expect("the planted scope");
    }

    #[test]
    fn a_registered_scope_with_a_parent_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-parent");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let absent = ScopeId::mint(Timestamp::from_millis(START), 99).expect("a scope id");
        replanted(&case, &clock, |scope| scope.parent = Some(absent));
        let rows = support::rows(
            &support::open_records(&case.layout(), &clock),
            tod_core::ports::record_store::RecordKind::Scope,
        );
        refused(&case);
        let after = support::rows(
            &support::open_records(&case.layout(), &clock),
            tod_core::ports::record_store::RecordKind::Scope,
        );
        assert_eq!(rows, after, "the scope stays as planted");
        case.finish();
    }

    #[test]
    fn a_registered_scope_placed_under_another_scope_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-placement");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let other = ScopeId::mint(Timestamp::from_millis(START), 98).expect("a scope id");
        replanted(&case, &clock, |scope| scope.scope = other);
        refused(&case);
        case.finish();
    }

    fn recursored(case: &Case, clock: &StoreClock, change: impl FnOnce(&mut SourceCursor)) {
        let records = support::open_records(&case.layout(), clock);
        let key = Key::SourceCursor(support::source());
        let row = records.get(&key).expect("a read").expect("the cursor");
        let version = row.version();
        let Record::SourceCursor(mut cursor) = row.into_record() else {
            panic!("a cursor")
        };
        change(&mut cursor);
        records
            .commit(Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version)))
            .expect("the planted cursor");
    }

    #[test]
    fn a_registered_scope_with_no_read_grant_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-grant");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        replanted(&case, &clock, |scope| scope.authority = Authority::empty());
        refused(&case);
        case.finish();
    }

    #[test]
    fn shadow_reopen_accepts_an_additional_read_grant() {
        let case = Case::new("serve-scope-additional-read");
        let clock = StoreClock::at(START);
        drop(support::wired(&case, &clock));
        let other = ScopeId::mint(Timestamp::from_millis(START), 99).expect("a scope id");
        replanted(&case, &clock, |scope| {
            assert_ne!(scope.id, other);
            scope.authority = scope.authority.clone().with_read(CompartmentId::of(other));
        });
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    #[test]
    fn shadow_reopen_refuses_a_registered_publish_grant() {
        let case = Case::new("serve-scope-publish");
        let clock = StoreClock::at(START);
        drop(support::wired(&case, &clock));
        replanted(&case, &clock, |scope| {
            let destination =
                tod_core::records::DestinationId::new("other").expect("a destination");
            scope.authority = scope.authority.clone().with_publish(destination);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn shadow_reopen_refuses_a_missing_producer_lock() {
        let case = Case::new("serve-spool-lock");
        drop(support::wired(&case, &StoreClock::at(START)));
        let lock = case
            .layout()
            .data()
            .join(tod::serve::layout::SPOOL)
            .join(tod_intake_spool::LOCK_FILE);
        let saved = case.root().join("saved.lock");
        std::fs::rename(&lock, &saved).expect("move the lock while the spool is closed");
        assert_eq!(start(&case), 1);
        let (status, reason) = support::status(&case.layout());
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("spool"))
        );
        assert!(!lock.exists());
        std::fs::rename(saved, lock).expect("restore the lock");
        assert_eq!(start(&case), 0);
        case.finish();
    }

    #[test]
    fn a_registered_scope_of_another_compartment_ends_the_start_unhealthy() {
        let case = Case::new("serve-scope-compartment");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let other = ScopeId::mint(Timestamp::from_millis(START), 97).expect("a scope id");
        replanted(&case, &clock, |scope| {
            scope.compartment = CompartmentId::of(other);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn a_cursor_of_another_compartment_than_its_scopes_ends_the_start_unhealthy() {
        let case = Case::new("serve-cursor-compartment");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let other = ScopeId::mint(Timestamp::from_millis(START), 96).expect("a scope id");
        recursored(&case, &clock, |cursor| {
            cursor.compartment = CompartmentId::of(other);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn a_cursor_that_names_the_stores_own_scope_ends_the_start_unhealthy() {
        let case = Case::new("serve-cursor-store");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let own = CompartmentId::of(ScopeId::STORE);
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.authority = Authority::empty().with_read(own);
        let opened = tod::stores::open_on(case.layout().data(), clock.host());
        let opened = opened.expect("the stores open");
        opened
            .records
            .commit(Transaction::new().put(Record::Scope(row), Expect::Absent))
            .expect("the planted row of the store's own scope");
        opened.blobs.put(own, &[]).expect("the blob of no bytes");
        drop(opened);
        recursored(&case, &clock, |cursor| {
            (cursor.scope, cursor.compartment) = (ScopeId::STORE, own);
        });
        refused(&case);
        case.finish();
    }

    #[test]
    fn a_second_registered_source_ends_the_start_unhealthy_until_its_cursor_is_removed() {
        use tod_core::ports::record_store::RecordKind;
        use tod_core::records::{SourceCursor, SourceId};
        let case = Case::new("serve-second-source");
        let clock = StoreClock::at(START);
        assert_eq!(start(&case), 0);
        let records = support::open_records(&case.layout(), &clock);
        let scope = support::registered(&records);
        let other = SourceId::new("other").expect("a source");
        let (compartment, at) = (CompartmentId::of(scope), Timestamp::from_millis(START));
        let cursor = SourceCursor::new(other.clone(), 60_000, scope, compartment, at);
        records
            .commit(Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent))
            .expect("the planted cursor");
        let rows =
            |records: &dyn RecordStore| RecordKind::ALL.map(|kind| support::rows(records, kind));
        let planted = rows(&records);
        let cursors = support::rows(&records, RecordKind::SourceCursor);
        assert_eq!(cursors.len(), 2, "the intake's cursor and the planted one");
        drop(records);
        refused(&case);
        let records = support::open_records(&case.layout(), &clock);
        assert_eq!(
            rows(&records),
            planted,
            "the refused start writes no record"
        );
        drop(records);
        let file = case.layout().data().join("records");
        let connection = rusqlite::Connection::open(file.join(tod_store_sqlite::FILE_NAME));
        let removed = connection.expect("a connection of the case").execute(
            "DELETE FROM record WHERE kind = ?1 AND key = ?2",
            rusqlite::params![
                RecordKind::SourceCursor.code(),
                Key::SourceCursor(other).to_bytes()
            ],
        );
        assert_eq!(removed.expect("the delete"), 1, "the planted cursor's row");
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }
}

mod the_guard_of_a_test_child {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;
    use support::{Child, OUT};

    fn role(case: &Case, role: &str) -> Command {
        let mut command = support::rerun("guarded", role, case.root(), &[]);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    #[test]
    fn the_case_name_has_the_scratch_timestamp_and_counter() {
        assert!(support::case_name("child-role-42-120-0", "42"));
        for (time, count) in [
            ("", "0"),
            ("12", ""),
            ("x", "0"),
            ("12", "a"),
            ("+12", "0"),
            ("012", "0"),
            ("12", "18446744073709551616"),
        ] {
            let name = format!("child-role-42-{time}-{count}");
            assert!(!support::case_name(&name, "42"), "{name}");
        }
    }

    #[test]
    fn a_parked_fixture_exits_when_its_parents_input_closes() {
        let case = Case::new("guard-parent-end");
        let mut child = Child::start(role(&case, "park"), "park");
        assert_eq!(child.line(support::ERR, "@park"), "@park");
        child.close_input();
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
        case.finish();
    }

    #[test]
    fn a_buffered_line_is_refused_at_expiry() {
        let case = Case::new("guard-buffered");
        let mut command = role(&case, "park");
        command.stdout(Stdio::null());
        let mut child = Child::start(command, "park");
        child.attach(OUT, &b"@one\n@two\n"[..], support::CAPTURE);
        assert_eq!(child.line(OUT, "@one"), "@one");
        child.expire();
        let stopped = child
            .read_line(OUT, "@two")
            .expect_err("the deadline passed");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        case.finish();
    }

    #[test]
    fn a_queued_line_is_refused_at_expiry() {
        use std::io::Read;
        struct End(std::sync::mpsc::Sender<()>);
        impl Read for End {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                self.0.send(()).expect("the test receives the fence");
                Ok(0)
            }
        }
        let case = Case::new("guard-queued");
        let mut command = role(&case, "park");
        command.stdout(Stdio::null());
        let mut child = Child::start(command, "park");
        let (send, queued) = std::sync::mpsc::channel();
        child.attach(OUT, (&b"@queued\n"[..]).chain(End(send)), support::CAPTURE);
        queued
            .recv_timeout(support::DEADLINE)
            .expect("the line is queued");
        child.expire();
        let stopped = child
            .read_line(OUT, "@queued")
            .expect_err("the deadline passed");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        case.finish();
    }

    #[test]
    fn a_child_that_writes_past_a_pipes_bound_is_killed_and_reaped() {
        let case = Case::new("guard-bound");
        let mut child = Child::start(role(&case, "flood out"), "flood out");
        let stopped = child
            .read_line(OUT, "@")
            .expect_err("a read past the bound");
        assert!(stopped.why.contains("past the bound of pipe 0"));
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        let child = Child::start(role(&case, "flood err"), "flood err");
        let stopped = child.settled().expect_err("a capture past the bound");
        assert!(stopped.why.contains("past the bound of pipe 1"));
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        for (role, pipe) in [("pour out", "pipe 0"), ("pour err", "pipe 1")] {
            let child = Child::start(self::role(&case, role), role);
            let stopped = child.settled().expect_err("a capture past the bound");
            assert!(stopped.why.contains(pipe), "{stopped:?}");
            assert_eq!(
                stopped.status.signal(),
                Some(9),
                "{role}: a child that writes on is killed, and its pipe stays open until then"
            );
        }
        case.finish();
    }

    struct Flood {
        child: u32,
        alive_at_drop: Arc<Mutex<Option<bool>>>,
    }

    impl std::io::Read for Flood {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            out.fill(b'x');
            Ok(out.len())
        }
    }

    impl Drop for Flood {
        fn drop(&mut self) {
            let alive = support::signal(self.child, 0);
            *self
                .alive_at_drop
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(alive);
        }
    }

    #[test]
    fn a_pipe_past_its_bound_stays_open_until_the_child_is_reaped() {
        let case = Case::new("guard-held");
        let mut command = role(&case, "park");
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = Child::start(command, "park");
        let alive_at_drop = Arc::new(Mutex::new(None));
        let flood = Flood {
            child: child.id(),
            alive_at_drop: Arc::clone(&alive_at_drop),
        };
        child.attach(OUT, flood, 1);
        let stopped = child.settled().expect_err("a stream past its bound");
        assert!(stopped.why.contains("past the bound of pipe 0"));
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        let alive = *alive_at_drop.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            alive,
            Some(false),
            "the guard closes the stream once the child is reaped, so no child meets a closed pipe"
        );
        case.finish();
    }

    #[test]
    fn a_child_at_its_deadline_is_killed_and_reaped_while_another_writer_holds_its_pipe() {
        let case = Case::new("guard-deadline");
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let kept = writer.try_clone().expect("a second writer");
        let mut command = role(&case, "park");
        command.stdout(writer).stderr(Stdio::piped());
        let mut child = Child::within(command, "park", Duration::ZERO);
        child.attach(OUT, reader, support::CAPTURE);
        let stopped = child.settled().expect_err("a child past its deadline");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert_eq!(stopped.status.signal(), Some(9), "{}", stopped.status);
        drop(kept);
        case.finish();
    }

    #[test]
    fn a_child_that_outlives_its_pipes_returns_its_exit_code() {
        let shells = ["/bin/sh", "/usr/bin/sh"].map(Path::new);
        let shell = shells.into_iter().find(|shell| shell.is_file());
        let mut command = Command::new(shell.expect("a shell stands at a fixed system path"));
        command
            .args(["-c", "exec >&- 2>&-; read hold; exit 23"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let ran = Child::start(command, "mute").ended();
        assert_eq!(ran.status.code(), Some(23), "{ran:?}");
        assert_eq!((ran.stdout.len(), ran.stderr.len()), (0, 0), "{ran:?}");
    }

    #[test]
    fn a_child_alive_behind_its_pipes_at_its_deadline_is_stopped() {
        let shells = ["/bin/sh", "/usr/bin/sh"].map(Path::new);
        let shell = shells.into_iter().find(|shell| shell.is_file());
        let mut command = Command::new(shell.expect("a shell stands at a fixed system path"));
        command
            .args(["-c", "exec >&- 2>&-; read hold; exit 23"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "mute");
        child.drained().expect("both pipes end");
        child.expire();
        let stopped = child
            .settled()
            .expect_err("the deadline passed behind the pipes' end");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
    }

    #[test]
    fn a_wait_for_a_state_ends_at_the_child_s_deadline_as_a_failed_case() {
        let case = Case::new("guard-until");
        let mut child = Child::within(role(&case, "park"), "park", Duration::ZERO);
        let waited = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            child.until("a state that never comes", || false);
        }));
        let refused = waited.expect_err("the deadline ends the wait");
        let message = refused
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(
            message.contains("ran past its deadline")
                && message.ends_with(" before a state that never comes"),
            "{message}"
        );
        drop(child);
        let mut child = Child::within(role(&case, "park"), "park", Duration::ZERO);
        let stopped = child
            .reached(|| false)
            .expect_err("the deadline ends the wait");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        drop(child);
        let mut child = Child::within(role(&case, "park"), "park", Duration::ZERO);
        let mut asked = false;
        let late = child.reached(|| {
            asked = true;
            true
        });
        let stopped = late.expect_err("a state past the deadline ends the wait");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert!(!asked, "the wait asks for no state past the deadline");
        drop(child);
        case.finish();
    }

    #[test]
    fn a_wait_for_a_state_ends_at_the_child_s_end_as_a_failed_case() {
        let mut command = shell("echo gone >&2; exit 7");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "gone");
        let stopped = child
            .reached(|| false)
            .expect_err("the child's end ends the wait");
        assert_eq!(
            stopped.why, "the child of the role gone ended",
            "{stopped:?}"
        );
        assert_eq!(stopped.status.code(), Some(7), "{stopped:?}");
        assert!(
            !child.signal(0),
            "the guard sends no signal behind the child's end"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_signal_for_a_child_that_ended_and_stands_unreaped_is_not_sent() {
        let mut command = shell("exit 7");
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "gone");
        child.drained().expect("both pipes end");
        child.wait_for_zombie().expect("an unreaped child");
        assert!(
            !child.signal(0),
            "the guard sends no signal behind the child's end"
        );
        let ran = child.ended();
        assert_eq!(ran.status.code(), Some(7), "{ran:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_wait_for_a_state_takes_a_state_that_stands_behind_the_child_s_end() {
        let case = Case::new("guard-behind");
        let made = case.root().join("made");
        let mut command = shell("touch \"$0\"");
        command
            .arg(&made)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::start(command, "made");
        child.wait_for_zombie().expect("an unreaped child");
        let mut first = true;
        let waited = child.reached(|| {
            if std::mem::take(&mut first) {
                return false;
            }
            made.exists()
        });
        waited.expect("a state that stands behind the child's end");
        drop(child);
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn waiting_for_a_zombie_obeys_the_child_deadline() {
        let mut command = shell("read line");
        command.stdin(Stdio::piped());
        let mut child = Child::start(command, "reading");
        child.expire_in(Duration::from_millis(25));
        let stopped = child
            .wait_for_zombie()
            .expect_err("the live child times out");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert_eq!(stopped.status.signal(), Some(9));
    }

    fn shell(script: &str) -> Command {
        let shells = ["/bin/sh", "/usr/bin/sh"].map(Path::new);
        let shell = shells.into_iter().find(|shell| shell.is_file());
        let mut command = Command::new(shell.expect("a shell stands at a fixed system path"));
        command.args(["-c", script]);
        command
    }

    fn refusal(panicked: Box<dyn std::any::Any + Send>) -> String {
        let formatted = panicked.downcast_ref::<String>().cloned();
        let fixed = panicked
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned());
        formatted.or(fixed).unwrap_or_default()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fill_of_a_regular_file_is_refused_ahead_of_its_first_write() {
        let case = Case::new("guard-fill");
        let path = case.root().join("kept");
        std::fs::write(&path, "kept\n").expect("a regular file");
        let file = std::fs::OpenOptions::new().append(true).open(&path);
        let file = file.expect("the file opens for appending");
        let filled = std::panic::catch_unwind(|| support::fill(&file));
        let refused = refusal(filled.expect_err("the fill refuses a regular file"));
        assert!(refused.ends_with(" names a pipe"), "{refused}");
        assert_eq!(std::fs::read(&path).expect("the file reads"), b"kept\n");
        drop(file);
        let null = std::fs::OpenOptions::new().write(true).open("/dev/null");
        let null = null.expect("the null device opens");
        let filled = std::panic::catch_unwind(|| support::fill(&null));
        let refused = refusal(filled.expect_err("the fill refuses a character device"));
        assert!(refused.ends_with(" names a pipe"), "{refused}");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fill_of_a_full_pipe_or_past_its_budget_is_refused() {
        use std::io::Read;
        use std::os::fd::AsFd;
        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        let filled = support::fill(&writer);
        let again = std::panic::catch_unwind(|| support::fill(&writer));
        let refused = refusal(again.expect_err("a full pipe takes no byte"));
        assert!(refused.ends_with(" takes a byte"), "{refused}");
        let mut bytes = vec![0; filled];
        reader
            .read_exact(&mut bytes)
            .expect("the filled bytes read");
        let budget = std::panic::catch_unwind(|| support::fill_within(writer.as_fd(), 8));
        let refused = refusal(budget.expect_err("the budget ends the fill"));
        assert!(refused.ends_with(" fills within 8 bytes"), "{refused}");
        drop(writer);
        let mut rest = Vec::new();
        reader
            .read_to_end(&mut rest)
            .expect("the pipe reads to its end");
        assert_eq!(rest, b"\n".repeat(8), "the budget's bytes alone");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_started_inside_a_watch_holds_no_descriptor_of_its_queue() {
        let case = Case::new("guard-watch-queue");
        let mut command = shell("for fd in /proc/$$/fd/*; do readlink \"$fd\"; done");
        command.stdin(Stdio::null());
        let end = case.root().join("watch-end");
        let (ran, _) = support::watch::during(&end, &[], support::watch::OPEN, || {
            support::ran(command, "listing")
        });
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(!out.is_empty() && !out.contains("inotify"), "{ran:?}");
        case.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_watch_record_of_a_queue_overflow_fails_the_watch() {
        let record: Vec<u8> = [u32::MAX, 0x4000, 0, 0]
            .iter()
            .flat_map(|word| word.to_ne_bytes())
            .collect();
        let decoded = std::panic::catch_unwind(|| {
            support::watch::decode(&record, &[], &[], &mut Vec::new());
        });
        let refused = decoded.expect_err("an overflow record fails the watch");
        assert_eq!(
            refusal(refused),
            "the inotify queue overflowed and lost events"
        );
    }

    #[test]
    fn an_unread_stdin_stops_the_write_at_the_childs_deadline() {
        let (reader, release) = std::io::pipe().expect("a separate control pipe");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "read hold <&2"])
            .stderr(reader)
            .stdin(Stdio::piped());
        let mut child = Child::within(command, "ignore stdin", Duration::ZERO);
        let pid = child.id();
        let (send, recv) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let _ = send.send(child.write_input(&vec![b'x'; 4 * 1024 * 1024]));
        });
        let stopped = recv.recv_timeout(support::DEADLINE);
        drop(release);
        writer
            .join()
            .expect("the writer ends when the control pipe closes");
        let stopped = stopped
            .expect("the guard responded")
            .expect_err("the write must time out");
        assert!(stopped.why.contains("ran past its deadline"));
        assert_eq!(stopped.status.signal(), Some(9));
        assert!(!support::signal(pid, 0), "the guard reaps the child");
    }

    #[test]
    fn a_write_that_is_pending_when_a_live_deadline_expires_stops_at_the_deadline() {
        let (reader, release) = std::io::pipe().expect("a separate control pipe");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "read first; echo \"@read $first\"; read hold <&2"])
            .stderr(reader)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = Child::start(command, "stop reading");
        let pid = child.id();
        child.feed(b"taken\n");
        assert_eq!(child.line(OUT, "@read "), "@read taken");
        let (send, recv) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            child.expire_in(Duration::from_millis(500));
            let _ = send.send(child.write_input(&vec![b'x'; 4 * 1024 * 1024]));
        });
        let stopped = recv.recv_timeout(support::DEADLINE);
        drop(release);
        writer
            .join()
            .expect("the writer ends when the control pipe closes");
        let stopped = stopped
            .expect("the guard responded")
            .expect_err("the write must time out");
        assert!(stopped.why.contains("ran past its deadline"), "{stopped:?}");
        assert_eq!(stopped.status.signal(), Some(9));
        assert!(!support::signal(pid, 0), "the guard reaps the child");
    }
}

fn line_with<'a>(option: &str, value: &'a str) -> Vec<&'a str> {
    let mut words = LINE.to_vec();
    let at = words.iter().position(|word| *word == option);
    words[at.expect("the option's word") + 1] = value;
    words
}

fn admitted_form() -> Vec<Vec<u8>> {
    let body = r#"{"v":1,"feed":"mail","id":"a"}"#;
    let principal = "x-tod-principal: arn:case:iam::role/front";
    vec![
        format!("POST /v1/intake HTTP/1.1\r\nHost: localhost\r\n{principal}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
            .into_bytes(),
        format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\n{principal}\r\n\r\n").into_bytes(),
    ]
}

mod sv_27_the_listeners_rows {
    use super::*;

    fn written_by(case: &Case, words: &[&str], tls: tod::serve::Tls) -> (u8, Vec<&'static str>) {
        let (stops, written) = support::written();
        let clock = StoreClock::at(START);
        let host = support::host(&clock, support::done_at_first_wait(), stops);
        let status = tod::serve::entry(support::words(words), case.root(), host, tls);
        (status, support::words_of(&written))
    }

    #[test]
    fn a_key_that_the_tls_library_refuses_ends_unhealthy_with_listener_at_status_1() {
        let (keys, other) = (support::keys(), support::keys());
        let junk =
            "-----BEGIN CERTIFICATE-----\nbm90IGEgY2VydGlmaWNhdGU=\n-----END CERTIFICATE-----\n";
        let refused = [
            (other.key_pem.clone(), keys.chain_pem.clone()),
            ("not a key".to_owned(), keys.chain_pem.clone()),
            (keys.key_pem.clone(), String::new()),
            (keys.key_pem.clone(), "not a chain".to_owned()),
            (keys.key_pem.clone(), format!("{junk}{}", keys.chain_pem)),
            (keys.key_pem.clone(), format!("{}{junk}", keys.chain_pem)),
        ];
        for (key_pem, chain_pem) in refused {
            let case = Case::new("serve-row-key");
            let tls = tod::serve::Tls { key_pem, chain_pem };
            let (status, written) = written_by(&case, &LINE, tls);
            assert_eq!(status, 1);
            assert_eq!(
                support::status(&case.layout()),
                support::unhealthy("listener")
            );
            assert_eq!(
                written,
                ["starting", "unhealthy"],
                "no version reads healthy"
            );
            assert!(
                case.layout().data().is_dir(),
                "the listener is built behind the open of data"
            );
            case.finish();
        }
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn worker_or_announcer_spawn_failure_ends_unhealthy_with_listener_and_releases_workers() {
        use std::process::{Command, Stdio};
        const STACK: usize = 1 << 30;
        let marks = |out: &str| -> Vec<String> {
            let marks = out.lines().filter_map(|line| line.split_once('@'));
            marks.map(|(_, mark)| mark.to_owned()).collect()
        };

        let fits = Case::new("serve-row-workers-fit");
        let output = support::spawn("child", "stacks", fits.root(), &LINE);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("UTF-8");
        assert_eq!(
            marks(&out),
            [
                "fit 9",
                "written starting none",
                "written unhealthy gate",
                "stepped",
                "released 9"
            ],
            "{out}"
        );
        assert!(out.contains(tod::serve::STARTED), "{out}");
        assert_eq!(support::status(&fits.layout()), support::gate());
        fits.finish();

        for (name, stacks) in [("serve-row-workers", 5), ("serve-row-announcer", 10)] {
            let case = Case::new(name);
            let child = support::rerun("child", "stacks", case.root(), &LINE);
            let limit = format!("ulimit -v {} && exec \"$0\" \"$@\"", stacks * STACK / 1024);
            let mut limited = Command::new("/bin/sh");
            limited
                .args(["-c", &limit])
                .arg(child.get_program())
                .args(child.get_args())
                .envs(
                    child
                        .get_envs()
                        .filter_map(|(name, value)| Some((name, value?))),
                )
                .env("RUST_MIN_STACK", STACK.to_string())
                .current_dir(case.root())
                .stdin(Stdio::null());
            let output = support::ran(limited, "stacks");
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let out = String::from_utf8(output.stdout).expect("UTF-8");
            let marks = marks(&out);
            let fit = marks.first().and_then(|mark| mark.strip_prefix("fit "));
            let fit: usize = fit
                .and_then(|fit| fit.parse().ok())
                .expect("the child's count");
            if name == "serve-row-announcer" {
                assert_eq!(fit, 8, "all workers fit, but the announcer cannot: {out}");
            } else {
                assert!(fit < 8, "{fit} stacks fit, so a worker is refused: {out}");
            }
            assert_eq!(marks.last(), Some(&format!("released {fit}")), "{out}");
            assert_eq!(
                marks[1..marks.len() - 1],
                [
                    "written starting none",
                    "written unhealthy gate",
                    "written unhealthy listener"
                ],
                "{out}"
            );
            assert!(!out.contains(tod::serve::STARTED), "{out}");
            assert_eq!(
                support::status(&case.layout()),
                support::unhealthy("listener")
            );
            case.finish();
        }
    }

    #[test]
    fn a_bind_that_fails_ends_unhealthy_with_listener_at_status_1() {
        let case = Case::new("serve-row-bind");
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let words = line_with("--port", &port);
        let (status, written) = written_by(&case, &words, support::tls());
        assert_eq!(status, 1);
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("listener")
        );
        assert_eq!(
            written,
            ["starting", "unhealthy"],
            "no version reads healthy"
        );
        drop(taken);
        case.finish();
    }

    #[test]
    fn the_unwired_start_writes_starting_then_unhealthy_with_gate_and_no_version_reads_healthy() {
        let case = Case::new("serve-row-unwired");
        let (status, written) =
            written_by(&case, &line_with("--bind", "127.0.0.2"), support::tls());
        assert_eq!(status, 0);
        assert_eq!(written, ["starting", "unhealthy"]);
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }

    #[test]
    fn the_unwired_gate_binds_127_0_0_1_refuses_every_request_and_the_process_stays_up() {
        let case = Case::new("serve-row-gate");
        let keys = support::keys();
        let words = line_with("--bind", "127.0.0.2");
        let mut up = support::Up::start(CHILD, case.root(), &words, &keys.text());
        let address = up.address().expect("the child's start line");
        assert_eq!(
            address.ip(),
            std::net::Ipv4Addr::LOCALHOST,
            "--bind 127.0.0.2 binds 127.0.0.1"
        );
        assert_ne!(address.port(), 0);
        assert_eq!(support::status(&case.layout()), support::gate());
        let (direct, certified) = (support::client(&keys, false), support::client(&keys, true));
        for probe in support::probes() {
            let answer = support::exchange(address, &direct, &probe);
            assert!(
                support::refused(&answer),
                "{:?}: {answer:?}",
                String::from_utf8_lossy(&probe)
            );
        }
        for request in admitted_form() {
            let answer = support::exchange(address, &certified, &request);
            assert!(
                support::refused(&answer),
                "{:?}: {answer:?}",
                String::from_utf8_lossy(&request)
            );
        }
        assert!(up.running(), "the process stays up");
        assert_eq!(support::status(&case.layout()), support::gate());
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }
}

mod jn_4_the_deployments_reads {
    use super::*;

    #[test]
    fn the_health_read_the_address_and_the_eight_probes_each_with_its_failing_control() {
        let case = Case::new("serve-deployment-reads");
        let keys = support::keys();
        let mut up = support::Up::start(CHILD, case.root(), &LINE, &keys.text());
        let address = up.address().expect("the child's start line");
        assert_eq!(address.ip(), std::net::Ipv4Addr::LOCALHOST);
        let text = std::fs::read_to_string(case.layout().health()).expect("the health file");
        let pasted = text.lines().collect::<Vec<_>>().join(" ");
        let read: serde_json::Value =
            serde_json::from_str(&pasted).expect("the pasted line parses");
        assert_eq!(
            (&read["status"], &read["reason"]),
            (&"unhealthy".into(), &"gate".into())
        );
        let two = format!("{text}{text}");
        let pasted = two.lines().collect::<Vec<_>>().join(" ");
        assert!(
            serde_json::from_str::<serde_json::Value>(&pasted).is_err(),
            "a file of two lines fails the paste"
        );
        let probes = support::probes();
        assert_eq!(probes.len(), 8);
        let client = support::client(&keys, false);
        for probe in probes {
            let answer = support::exchange(address, &client, &probe);
            assert!(
                support::refused(&answer),
                "{:?}: {answer:?}",
                String::from_utf8_lossy(&probe)
            );
        }
        let stand_ins = [
            &b"HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"[..],
            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\nx",
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            b"",
        ];
        for stand_in in stand_ins {
            assert!(
                !support::refused(stand_in),
                "the probe's reader fails {stand_in:?}"
            );
        }
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }
}

mod ep_14_no_request_text_and_no_key {
    use std::io::{Read, Write};

    use rustls::pki_types::PrivateKeyDer;
    use rustls::pki_types::pem::PemObject;

    use super::*;

    const MARKER: &str = "marker-3a9d61f0-request-text";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn base64(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let digit = |word: u32, at: u32| char::from(DIGITS[(word >> (18 - 6 * at) & 63) as usize]);
        let (groups, _) = bytes.as_chunks::<3>();
        let words = groups
            .iter()
            .map(|[a, b, c]| u32::from_be_bytes([0, *a, *b, *c]));
        words
            .flat_map(|word| (0..4).map(move |at| digit(word, at)))
            .collect()
    }

    fn spellings(marker: &[u8]) -> Vec<Vec<u8>> {
        let mut spellings = vec![marker.to_vec(), hex(marker).into_bytes()];
        spellings.push(hex(marker).to_ascii_uppercase().into_bytes());
        for lead in 0..3 {
            let led = [&[0_u8; 2][..lead], marker].concat();
            let text = base64(&led[..led.len() / 3 * 3]);
            spellings.push(text.as_bytes()[4 * lead.min(1)..].to_vec());
        }
        spellings
    }

    fn needles(key_pem: &str) -> Vec<Vec<u8>> {
        let der = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).expect("the key");
        let der = der.secret_der().to_vec();
        let mut needles = spellings(MARKER.as_bytes());
        needles.push(der.clone());
        needles.push(hex(&der).into_bytes());
        needles.push(hex(&der).to_ascii_uppercase().into_bytes());
        let body = key_pem.lines().filter(|line| !line.starts_with("-----"));
        needles.extend(
            body.filter(|line| line.len() >= 16)
                .map(|line| line.as_bytes().to_vec()),
        );
        needles
    }

    fn found(bytes: &[u8], needles: &[Vec<u8>]) -> bool {
        needles.iter().any(|needle| {
            bytes
                .windows(needle.len())
                .any(|window| window == needle.as_slice())
        })
    }

    /// The scan accepts files up to `SCANNED` bytes and reads one extra byte to detect an oversized file.
    const SCANNED: u64 = 16 * 1024 * 1024;

    fn leaking_stream(output: &support::Ran, searched: &[Vec<u8>]) -> Option<&'static str> {
        [("stdout", &output.stdout), ("stderr", &output.stderr)]
            .into_iter()
            .find_map(|(name, bytes)| found(bytes, searched).then_some(name))
    }

    #[test]
    fn the_stdout_scan_finds_a_binary_needle_through_the_child_guard() {
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", r"printf 'prefix\377\000\r\n'"]);
        let up = support::Up::guard(command, "binary stdout", "");
        let ran = up.finish();
        assert!(ran.status.success());
        let searched = [b"\xff\0\r\n".to_vec()];
        assert_eq!(leaking_stream(&ran, &searched), Some("stdout"));
    }

    fn kind(kind: std::fs::FileType) -> &'static str {
        use std::os::unix::fs::FileTypeExt;
        if kind.is_symlink() {
            "a link"
        } else if kind.is_fifo() {
            "a FIFO"
        } else if kind.is_socket() {
            "a socket"
        } else if kind.is_block_device() || kind.is_char_device() {
            "a device"
        } else {
            "an entry of another kind"
        }
    }

    /// `scanned` returns the files that `support::files_under` lists under `root` and that hold a needle.
    ///
    /// # Errors
    ///
    /// `scanned` returns the path and the kind of a listed entry that `symlink_metadata` reports as other than a
    /// regular file, the path of a file whose open handle differs in device or inode from the listed entry, and
    /// the path of a file longer than `SCANNED`.
    fn scanned(root: &Path, needles: &[Vec<u8>]) -> Result<Vec<std::path::PathBuf>, String> {
        use std::os::unix::fs::MetadataExt;
        let mut files = Vec::new();
        support::files_under(root, &mut files);
        let mut held = Vec::new();
        for file in files {
            let (at, listed) = (
                file.display(),
                std::fs::symlink_metadata(&file).expect("an entry under the root"),
            );
            if !listed.is_file() {
                let kind = kind(listed.file_type());
                return Err(format!(
                    "{at}: {kind}, where the scan reads regular files alone"
                ));
            }
            let opened = std::fs::File::open(&file).expect("a file under the root");
            let read = opened.metadata().expect("the open file");
            if (read.dev(), read.ino()) != (listed.dev(), listed.ino()) {
                return Err(format!("{at}: another file than the listed one opened"));
            }
            let mut bytes = Vec::new();
            let taken = opened.take(SCANNED + 1).read_to_end(&mut bytes);
            if taken.expect("a file under the root") as u64 > SCANNED {
                return Err(format!("{at}: longer than the scan's {SCANNED} bytes"));
            }
            if found(&bytes, needles) {
                held.push(file);
            }
        }
        Ok(held)
    }

    fn files_holding(root: &Path, needles: &[Vec<u8>]) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        support::files_under(root, &mut files);
        assert!(files.len() > 5, "the start wrote its files: {files:?}");
        scanned(root, needles).unwrap_or_else(|refused| panic!("{refused}"))
    }

    #[test]
    fn the_marker_and_the_key_stand_in_no_output_and_no_file_under_the_root() {
        let case = Case::new("serve-marker");
        let keys = support::keys();
        let mut searched = needles(&keys.key_pem);
        let mut up = support::Up::start(CHILD, case.root(), &LINE, &keys.text());
        let address = up.address().expect("the child's start line");
        let mut plain = std::net::TcpStream::connect(address).expect("a connection");
        let _ = write!(plain, "GET /v1/health HTTP/1.1\r\nX-Note: {MARKER}\r\n\r\n");
        let _ = plain.read_to_end(&mut Vec::new());
        let client = support::client(&keys, false);
        let unparsed =
            format!("GET /v1/health HTTP/1.1\r\nX-Note: {MARKER}\r\nX {MARKER}: v\r\n\r\n");
        assert!(support::exchange(address, &client, unparsed.as_bytes()).is_empty());
        let refused = format!(
            "POST /v1/intake HTTP/1.1\r\nX-Note: {MARKER}\r\nAuthorization: {MARKER}\r\nContent-Length: {}\r\n\r\n{MARKER}",
            MARKER.len()
        );
        let answer = support::exchange(address, &client, refused.as_bytes());
        assert!(support::refused(&answer), "expected an empty refusal");
        assert!(!found(&answer, &searched), "the refusal holds no marker");
        let output = up.finish();
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(leaking_stream(&output, &searched), None);
        assert_eq!(
            files_holding(case.root(), &searched),
            Vec::<std::path::PathBuf>::new()
        );

        let other = support::keys();
        searched.extend(needles(&other.key_pem));
        let refused_key = Case::new("serve-marker-key");
        let input = format!("{}\n{}\n", other.key_pem, keys.chain_pem);
        let output = support::spawn_with(CHILD, CHILD, refused_key.root(), &LINE, &input);
        assert_eq!(output.status.code(), Some(1), "a refused key");
        assert_eq!(leaking_stream(&output, &searched), None);
        assert_eq!(
            files_holding(refused_key.root(), &searched),
            Vec::<std::path::PathBuf>::new()
        );

        let control = case.layout().tod().join("control");
        std::fs::write(&control, MARKER).expect("the control's file");
        assert_eq!(
            files_holding(case.root(), &searched),
            std::slice::from_ref(&control)
        );
        let line = keys.key_pem.lines().nth(1).expect("a body line");
        assert!(
            found(line.as_bytes(), &searched),
            "the control: the key's base64 is found"
        );
        for lead in 0..3 {
            let note = format!("{}{MARKER}\r\n\r\n", "x".repeat(lead));
            let shown = hex(note.as_bytes());
            for shown in [shown.to_ascii_uppercase(), shown] {
                assert!(
                    found(shown.as_bytes(), &searched),
                    "the control: the marker's hexadecimal digits are found"
                );
            }
            let encoded = base64(&note.as_bytes()[..note.len() / 3 * 3]);
            assert!(
                found(encoded.as_bytes(), &searched),
                "the control: the marker's base64 is found behind {lead} bytes"
            );
        }
        refused_key.finish();
        case.finish();
    }

    const MKFIFO: [&str; 2] = ["/usr/bin/mkfifo", "/bin/mkfifo"];

    #[test]
    fn a_link_and_a_fifo_under_the_root_each_fail_the_scan_with_the_path_and_the_kind() {
        let (case, outside) = (Case::new("serve-scan"), Case::new("serve-scan-outside"));
        let needles = vec![MARKER.as_bytes().to_vec()];
        let (kept, target) = (case.root().join("kept"), outside.root().join("target"));
        std::fs::write(&kept, MARKER).expect("a file under the root");
        std::fs::write(&target, MARKER).expect("a file outside the root");
        let scan = |planted: &Path, kind: &str| {
            let (root, needles) = (case.root().to_path_buf(), needles.clone());
            let (done, scans) = std::sync::mpsc::channel();
            std::thread::spawn(move || done.send(scanned(&root, &needles)));
            let scan = scans.recv_timeout(support::DEADLINE);
            let refused = format!(
                "{}: {kind}, where the scan reads regular files alone",
                planted.display()
            );
            assert_eq!(scan.expect("the scan returns"), Err(refused));
            std::fs::remove_file(planted).expect("the planted entry is removed");
        };
        let held = std::slice::from_ref(&kept);
        assert_eq!(scanned(case.root(), &needles).as_deref(), Ok(held));
        let link = case.root().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("a link out of the root");
        scan(&link, "a link");
        let fifo = case.root().join("fifo");
        let mkfifo = MKFIFO
            .into_iter()
            .find(|program| Path::new(program).is_file());
        let mkfifo = mkfifo.expect("mkfifo stands at a fixed system path");
        let made = std::process::Command::new(mkfifo).arg(&fifo).status();
        assert!(
            made.expect("mkfifo runs").success(),
            "mkfifo makes the FIFO"
        );
        scan(&fifo, "a FIFO");
        assert_eq!(scanned(case.root(), &needles).as_deref(), Ok(held));
        outside.finish();
        case.finish();
    }
}

#[test]
fn a_dropped_up_reaps_a_child_that_never_reaches_its_start_line() {
    let case = Case::new("serve-up-dropped");
    let up = support::Up::start(CHILD, case.root(), &LINE, "");
    let pid = up.id();
    assert!(
        support::signal(pid, 0),
        "the child runs, blocked on its input"
    );
    drop(up);
    assert!(!support::signal(pid, 0), "the child is reaped");
    case.finish();
}

#[test]
fn an_up_whose_child_writes_past_a_pipes_bound_ends_with_the_guards_failure() {
    use std::os::unix::process::ExitStatusExt;
    let case = Case::new("serve-up-flood");
    for (role, pipe) in [("flood out", "pipe 0"), ("flood err", "pipe 1")] {
        let command = support::rerun("guarded", role, case.root(), &[]);
        let mut up = support::Up::guard(command, role, "");
        let stopped = up.address().expect_err("a capture past the bound");
        let bound = format!("wrote past the bound of {pipe}");
        assert!(stopped.why.contains(&bound), "{role}: {}", stopped.why);
        assert_eq!(
            stopped.status.signal(),
            Some(9),
            "{role}: {}",
            stopped.status
        );
    }
    case.finish();
}

/// CQ-17 of the catalog of `tod serve`: a root has one owning process. A holder is the entry in a child of this
/// binary that holds its root at its wait or at a stop point of its set-up; a second process is the built binary
/// for the four commands and the entry in a second child for a second start.
#[cfg(target_os = "linux")]
mod cq_17_a_root_has_one_owning_process {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use support::watch::{self, Event};
    use support::{Child, OUT, Ran};
    use tod::stores;
    use tod_core::ports::record_store::{Record, RecordStore, Versioned};
    use tod_core::records::{EventStatus, Key, ScopeId};

    /// Linux assigns SIGSTOP 19 and SIGCONT 18 on x86, arm, aarch64, and riscv.
    const SIGSTOP_SIGCONT: (i32, i32) = match std::env::consts::ARCH.as_bytes() {
        [b'm', b'i', b'p', b's', ..] => (23, 25),
        b"sparc" | b"sparc64" => (17, 19),
        _ => (19, 18),
    };
    const SIGSTOP: i32 = SIGSTOP_SIGCONT.0;
    const SIGCONT: i32 = SIGSTOP_SIGCONT.1;
    const TASK: &str = "0123456789abcdef0123456789abcdef";

    fn holder(case: &Case, role: &str) -> Child {
        let mut command = support::rerun("child", role, case.root(), &LINE);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut holder = Child::start(command, role);
        holder.feed(support::keys().text().as_bytes());
        holder
    }

    fn released(mut holder: Child) {
        holder.close_input();
        let ran = holder.ended();
        assert_eq!(ran.status.code(), Some(0), "the released holder: {ran:?}");
    }

    fn command(word: &str, root: &Path) -> Ran {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg(word).arg(root).stdin(Stdio::null());
        if word == "cancel" {
            command.arg(TASK);
        }
        support::ran(command, word)
    }

    fn refused(ran: &Ran, word: &str) {
        assert_eq!(ran.status.code(), Some(3), "{word}: {ran:?}");
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(err, format!("tod {word}: the service holds the root\n"));
        assert!(ran.stdout.is_empty(), "{word}: {ran:?}");
    }

    fn succeeded(ran: &Ran, what: &str) {
        assert_eq!(ran.status.code(), Some(0), "{what}: {ran:?}");
    }

    fn queue(case: &Case, beside: &[&Path]) -> watch::Queue {
        let data = case.layout().data().to_path_buf();
        let parts = ["records", "blobs", "spool"].map(|part| data.join(part));
        let mut dirs: Vec<PathBuf> = beside.iter().map(|dir| dir.to_path_buf()).collect();
        dirs.push(data);
        dirs.extend(parts);
        watch::Queue::new(dirs, watch::ALL_EVENTS)
    }

    fn watched<T>(case: &Case, beside: &[&Path], run: impl FnOnce() -> T) -> (T, Vec<Event>) {
        let mut queue = queue(case, beside);
        (run(), queue.drain())
    }

    fn second_start(case: &Case, file: &Path) -> Ran {
        let mode = |file: &Path| {
            let found = std::fs::symlink_metadata(file).expect("the health file's metadata");
            std::os::unix::fs::MetadataExt::mode(&found)
        };
        let (var, end) = ([case.root().join("var")], case.root().join("watch-end"));
        let before = mode(file);
        let (second, named) = watch::during(&end, &var, watch::NAMES, || {
            support::spawn("child", CHILD, case.root(), &LINE)
        });
        assert_eq!(
            named,
            Vec::new(),
            "the second start makes and removes no entry of var"
        );
        assert_eq!(
            mode(file),
            before,
            "the second start leaves the health file's mode"
        );
        second
    }

    fn second_refused(ran: &Ran) {
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let err = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(err, "tod serve: another process holds the root\n");
        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(!out.contains(tod::serve::STARTED), "{out}");
    }

    /// Before the first start creates `data`, `staging` returns the path to the sole empty directory named
    /// `setup-` followed by 32 lowercase hexadecimal digits under `var/tod`.
    fn staging(case: &Case) -> PathBuf {
        let layout = case.layout();
        let (tod, data) = (layout.tod(), layout.data());
        let found = std::fs::symlink_metadata(data).map_err(|error| error.kind());
        assert_eq!(found.err(), Some(std::io::ErrorKind::NotFound), "no data");
        let names: Vec<String> = support::listing(tod)
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| name.starts_with("setup-"))
            .collect();
        let [name] = &names[..] else {
            panic!("one staging directory: {names:?}")
        };
        let hex = &name["setup-".len()..];
        let lower = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        assert!(hex.len() == 32 && hex.bytes().all(lower), "{name}");
        let path = tod.join(name);
        let kind = std::fs::symlink_metadata(&path).expect("the staging directory");
        assert!(
            kind.is_dir() && support::listing(&path).is_empty(),
            "{name}"
        );
        path
    }

    fn paused(records: &dyn RecordStore) -> bool {
        let row = records.get(&Key::Scope(ScopeId::STORE));
        let row = row.expect("the store's scope row reads");
        matches!(row.map(Versioned::into_record), Some(Record::Scope(scope)) if scope.paused_at.is_some())
    }

    #[test]
    fn each_command_beside_a_live_holder_ends_at_status_3_and_opens_no_entry_of_the_data_directory()
    {
        let case = Case::new("serve-own-commands");
        let data = case.layout().data().to_path_buf();
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        let mut queue = queue(&case, &[]);
        for part in ["records", "blobs", "spool"] {
            let path = data.join(part);
            let mode = std::fs::metadata(&path)
                .expect("a store directory")
                .permissions();
            std::fs::set_permissions(&path, mode).expect("reapply its mode");
            let mask = watch::ATTRIB | watch::IS_DIR;
            let mut control = queue.drain();
            control.sort();
            assert_eq!(
                control,
                [
                    (data.clone(), mask, part.to_owned()),
                    (path, mask, String::new())
                ]
            );
        }
        for word in ["status", "pause", "resume", "cancel"] {
            let refusal = command(word, &data);
            let events = queue.drain();
            refused(&refusal, word);
            assert_eq!(
                events,
                watch::looked(&data),
                "{word}: the lease's look alone"
            );
        }
        released(holder);
        let teardown = queue.drain();
        assert!(
            teardown.contains(&(
                data.clone(),
                watch::CLOSE_NOWRITE | watch::IS_DIR,
                String::new()
            )),
            "the holder's lease closes: {teardown:?}"
        );
        let control = command("status", &data);
        let events = queue.drain();
        succeeded(&control, "the control");
        let records = data.join("records");
        assert!(
            events.iter().any(|(path, mask, name)| *path == records
                && mask & watch::OPEN != 0
                && name == tod_store_sqlite::FILE_NAME),
            "the control: the watch sees the open of the record store's file: {events:?}"
        );
        let closes = watch::CLOSE_WRITE | watch::CLOSE_NOWRITE;
        let engine = events.iter().rposition(|(path, mask, name)| {
            *path == records && name == tod_store_sqlite::FILE_NAME && mask & closes != 0
        });
        let lease = events
            .iter()
            .rposition(|(path, mask, name)| *path == data && name.is_empty() && mask & closes != 0);
        assert!(
            matches!((engine, lease), (Some(engine), Some(lease)) if engine < lease),
            "the control: the record store closes ahead of the lease: {events:?}"
        );
        case.finish();
    }

    #[test]
    fn a_second_start_beside_a_live_holder_ends_at_status_1_and_writes_and_opens_nothing() {
        let case = Case::new("serve-own-second");
        let layout = case.layout();
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        let health = std::fs::read(layout.health()).expect("the holder's health file");
        let listed = support::listing(layout.tod());
        let (second, events) = watched(&case, &[layout.tod()], || {
            second_start(&case, layout.health())
        });
        second_refused(&second);
        assert_eq!(
            std::fs::read(layout.health()).expect("the holder's health file"),
            health,
            "the holder's health file keeps its bytes"
        );
        assert_eq!(support::status(&layout), support::gate());
        assert_eq!(support::listing(layout.tod()), listed, "names with inodes");
        assert_eq!(
            events,
            watch::looked(layout.tod()),
            "the second start's lock of var/tod alone"
        );
        let scope = support::registered(&support::open_records(&layout, &StoreClock::at(START)));
        let ((), events) = watched(&case, &[layout.tod()], || released(holder));
        closed_in_order(&events, layout.tod(), layout.data(), scope);
        case.finish();
    }

    #[test]
    fn a_pause_the_binary_commits_on_a_stopped_root_holds_the_next_arrival_until_a_resume() {
        let case = Case::new("serve-own-stopped");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let data = layout.data().to_path_buf();
        let mut first = holder(&case, "hold");
        first.line(OUT, "@waiting");
        released(first);
        let pause = command("pause", &data);
        succeeded(&pause, "the pause");
        let line = String::from_utf8_lossy(&pause.stdout);
        assert!(
            line.starts_with("status at_ms=")
                && line.contains(" paused=yes paused_at_ms=")
                && line.ends_with(" sources=-\n"),
            "{line}"
        );
        support::append(&layout, &["a"]);
        let mut paused_service = holder(&case, "hold");
        paused_service.line(OUT, "@waiting");
        let records = support::open_records(&layout, &clock);
        let events = support::events(&records);
        let delivery = tod_core::records::DeliveryId::new(
            support::source(),
            tod_core::records::DeliveryKey::new("a").expect("a delivery key"),
        );
        assert!(
            matches!(&events[..], [event] if event.delivery_id == delivery && event.status == EventStatus::Pending && event.task.is_none()),
            "{events:?}"
        );
        assert!(
            support::tasks(&records).is_empty(),
            "no task under the pause"
        );
        drop(records);
        released(paused_service);
        succeeded(&command("resume", &data), "the resume");
        assert_eq!(start(&case), 0);
        support::delivered(&layout, &clock, &["a"]);
        case.finish();
    }

    #[test]
    fn a_killed_holder_leaves_its_lease_to_the_next_process_and_a_stopped_holder_keeps_it() {
        let case = Case::new("serve-own-kill");
        let data = case.layout().data().to_path_buf();
        let mut first = holder(&case, "hold");
        first.line(OUT, "@waiting");
        refused(&command("status", &data), "status");
        let killed = first.kill();
        assert_eq!(killed.status.signal(), Some(9), "{killed:?}");
        succeeded(&command("status", &data), "behind the kill");
        assert_eq!(start(&case), 0, "the next start takes both locks");
        assert_eq!(support::status(&case.layout()), support::gate());
        let mut stopped = holder(&case, "hold");
        stopped.line(OUT, "@waiting");
        let id = stopped.id();
        assert!(stopped.signal(SIGSTOP), "the stop signal is sent");
        stopped
            .reached_alive(|| support::process_state(id) == 'T')
            .unwrap_or_else(|failed| panic!("{} before the holder's stop", failed.why));
        refused(&command("status", &data), "status");
        assert_eq!(
            support::process_state(id),
            'T',
            "the holder is still stopped"
        );
        assert!(stopped.signal(SIGCONT), "the signal to go on is sent");
        released(stopped);
        succeeded(&command("status", &data), "behind the holder's end");
        case.finish();
    }

    #[test]
    fn a_first_start_holds_the_lease_behind_its_rename_and_behind_its_staging_directory_s_making() {
        let case = Case::new("serve-own-renamed");
        let data = case.layout().data().to_path_buf();
        let mut first = holder(&case, "hold renamed");
        first.line(OUT, "@held renamed");
        refused(&command("status", &data), "status");
        released(first);
        assert_eq!(support::status(&case.layout()), support::gate());
        succeeded(&command("status", &data), "behind the start's end");
        case.finish();
        let case = Case::new("serve-own-staging");
        let mut first = holder(&case, "hold staging");
        first.line(OUT, "@held staging");
        let staging = staging(&case);
        refused(&command("status", &staging), "status");
        released(first);
        succeeded(
            &command("status", case.layout().data()),
            "behind the start's end",
        );
        case.finish();
    }

    #[test]
    fn a_second_first_start_beside_a_first_start_that_builds_writes_nothing() {
        let case = Case::new("serve-own-two-first");
        let layout = case.layout();
        let mut first = holder(&case, "hold staging");
        first.line(OUT, "@held staging");
        staging(&case);
        let health = std::fs::read(layout.health()).expect("the first start's health file");
        let listed = support::listing(layout.tod());
        let tod = [layout.tod().to_path_buf()];
        let end = case.root().join("watch-end");
        let (second, events) = watch::during(&end, &tod, watch::USES | watch::NAMES, || {
            second_start(&case, layout.health())
        });
        second_refused(&second);
        assert_eq!(
            events,
            watch::looked(layout.tod()),
            "the second start's lock of var/tod alone"
        );
        assert_eq!(
            std::fs::read(layout.health()).expect("the first start's health file"),
            health
        );
        assert_eq!(
            support::listing(layout.tod()),
            listed,
            "no second staging directory and no data"
        );
        released(first);
        assert_eq!(support::status(&layout), support::gate());
        case.finish();
    }

    #[test]
    fn a_second_start_leaves_the_temporary_health_file_of_a_first_start_in_place() {
        let case = Case::new("serve-own-temporary");
        let layout = case.layout();
        let mut first = holder(&case, "hold written");
        first.line(OUT, "@held written");
        let written = std::fs::read(layout.health_new()).expect("the first start's temporary file");
        let listed = support::listing(layout.tod());
        let tod = [layout.tod().to_path_buf()];
        let end = case.root().join("watch-end");
        let (second, events) = watch::during(&end, &tod, watch::USES | watch::NAMES, || {
            second_start(&case, layout.health_new())
        });
        second_refused(&second);
        assert_eq!(
            events,
            watch::looked(layout.tod()),
            "the second start's lock of var/tod alone"
        );
        assert_eq!(
            std::fs::read(layout.health_new()).expect("the first start's temporary file"),
            written
        );
        assert_eq!(
            support::listing(layout.tod()),
            listed,
            "the temporary file keeps its name and its inode"
        );
        released(first);
        assert_eq!(support::status(&layout), support::gate());
        case.finish();
    }

    #[test]
    fn a_start_beside_a_held_data_directory_ends_unhealthy_with_stores_and_opens_no_store() {
        let case = Case::new("serve-own-held-data");
        let layout = case.layout();
        assert_eq!(start(&case), 0);
        let lease = stores::lock(layout.data()).expect("the case's lease");
        let beside_the_health_file = || {
            let mut listed = support::listing(layout.tod());
            listed.retain(|(name, _)| name != tod::serve::layout::HEALTH);
            listed
        };
        let listed = beside_the_health_file();
        let (tod, end) = ([layout.tod().to_path_buf()], case.root().join("watch-end"));
        let ((beside, events), named) = watch::during(&end, &tod, watch::NAMES, || {
            watched(&case, &[], || {
                let mut child = holder(&case, "hold published");
                child.line(OUT, "@published");
                let live = support::health(&layout);
                assert_eq!(live["status"], "starting");
                assert_eq!(live["pid"], child.id());
                assert!(live["reason"].is_null(), "{live}");
                child.close_input();
                child.ended()
            })
        });
        assert_eq!(beside.status.code(), Some(1), "{beside:?}");
        assert!(beside.stderr.is_empty(), "{beside:?}");
        let out = String::from_utf8_lossy(&beside.stdout);
        let written: Vec<&str> = out
            .lines()
            .filter_map(|line| line.find("@written ").map(|at| &line[at..]))
            .collect();
        assert_eq!(written, ["@written starting", "@written unhealthy"]);
        let (status, reason) = support::status(&layout);
        assert_eq!(
            (status.as_str(), reason.as_str()),
            ("unhealthy", Some("stores"))
        );
        assert_eq!(
            events,
            watch::looked(layout.data()),
            "the lease's look alone"
        );
        assert_eq!(
            beside_the_health_file(),
            listed,
            "the refused start leaves no entry beside data and the health file"
        );
        let health = [tod::serve::layout::HEALTH, tod::serve::layout::HEALTH_NEW];
        assert!(
            named
                .iter()
                .all(|(_, _, name)| health.contains(&name.as_str())),
            "the refused start makes and removes no entry of var/tod but the health file's: {named:?}"
        );
        drop(lease);
        assert_eq!(start(&case), 0);
        assert_eq!(support::status(&layout), support::gate());
        case.finish();
    }

    #[test]
    fn a_start_refused_at_either_lock_ends_ahead_of_its_bind_of_a_taken_port() {
        let case = Case::new("serve-own-taken-port");
        let layout = case.layout();
        let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
        let port = taken.local_addr().expect("the port").port().to_string();
        let words = line_with("--port", &port);
        let mut holder = holder(&case, "hold");
        holder.line(OUT, "@waiting");
        second_refused(&support::spawn("child", CHILD, case.root(), &words));
        released(holder);
        let lease = stores::lock(layout.data()).expect("the case's lease");
        let beside = support::spawn("child", "ready", case.root(), &words);
        assert_eq!(beside.status.code(), Some(1), "{beside:?}");
        assert_eq!(support::status(&layout), support::unhealthy("stores"));
        drop(lease);
        let control = support::spawn("child", "ready", case.root(), &words);
        assert_eq!(control.status.code(), Some(1), "{control:?}");
        assert_eq!(
            support::status(&layout),
            support::unhealthy("listener"),
            "the control: a start that reaches its bind meets the taken port"
        );
        case.finish();
    }

    #[test]
    fn a_command_held_inside_its_run_keeps_the_lease_to_its_end() {
        let case = Case::new("serve-own-held-command");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        assert_eq!(start(&case), 0);
        let data = layout.data().to_path_buf();
        let records = support::open_records(&layout, &clock);
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let filled = support::fill(&writer);
        let mut pause = Command::new(env!("CARGO_BIN_EXE_tod"));
        pause
            .arg("pause")
            .arg(&data)
            .stdin(Stdio::null())
            .stdout(writer)
            .stderr(Stdio::piped());
        let mut pause = Child::start(pause, "pause");
        pause.until("the pause's commit", || paused(&records));
        drop(records);
        refused(&command("status", &data), "status");
        let (pause_run, events) = watched(&case, &[], || {
            pause.attach(OUT, reader, filled + support::CAPTURE);
            pause.ended()
        });
        succeeded(&pause_run, "the held pause");
        let lease = last_close(&events, &data, "");
        let records = last_close(&events, &data.join("records"), tod_store_sqlite::FILE_NAME);
        let blob = last_close(
            &events,
            &data.join("blobs"),
            &format!("{}.db", ScopeId::STORE),
        );
        assert!(
            records < lease && blob < lease,
            "the pause's databases close ahead of its lease: {events:?}"
        );
        let out = String::from_utf8(pause_run.stdout).expect("UTF-8");
        let line = out.trim_start_matches('\n');
        assert_eq!(
            out.len() - line.len(),
            filled,
            "the filled bytes come first"
        );
        assert!(
            line.starts_with("status at_ms=") && line.contains(" paused=yes "),
            "{line}"
        );
        case.finish();
    }

    #[test]
    fn a_command_meets_the_lease_of_its_own_root_alone() {
        let case = Case::new("serve-own-root");
        let layout = case.layout();
        assert_eq!(start(&case), 0);
        let data = layout.data().to_path_buf();
        let alias = case.root().join("alias");
        std::os::unix::fs::symlink(&data, &alias).expect("a link to data");
        let lease = stores::lock(&data).expect("the case's lease");
        refused(&command("status", &data), "status");
        let (via, events) = watched(&case, &[], || command("status", &alias));
        refused(&via, "status");
        assert_eq!(
            events,
            watch::looked(&data),
            "through a link: the lease's look alone"
        );
        drop(lease);
        let linked = command("status", &alias);
        assert_eq!(linked.status.code(), Some(1), "{linked:?}");
        let err = String::from_utf8_lossy(&linked.stderr);
        assert_eq!(err, "tod status: the stores did not open\n");
        assert!(linked.stdout.is_empty(), "{linked:?}");
        let lock = stores::lock(layout.tod()).expect("the lock of var/tod");
        succeeded(
            &command("status", &data),
            "beside the lock of var/tod alone",
        );
        drop(lock);
        let mode = |bits: u32| {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(bits);
            std::fs::set_permissions(&data, mode).expect("the mode of data");
        };
        mode(0o300);
        let denied = std::fs::File::open(&data).map(drop);
        let denied = denied.map_err(|error| error.kind());
        if denied == Err(std::io::ErrorKind::PermissionDenied) {
            let unread = command("status", &data);
            mode(0o700);
            assert_eq!(unread.status.code(), Some(1), "{unread:?}");
            let err = String::from_utf8_lossy(&unread.stderr);
            assert_eq!(err, "tod status: the stores did not open\n");
            assert!(unread.stdout.is_empty(), "{unread:?}");
        } else {
            mode(0o700);
            assert_eq!(denied, Ok(()), "the case's own open of data at mode 0300");
            eprintln!(
                "passed over: data at mode 0300: this process opens a directory of mode 0300"
            );
        }
        let absent = command("status", &case.root().join("absent"));
        assert_eq!(absent.status.code(), Some(1), "{absent:?}");
        let err = String::from_utf8_lossy(&absent.stderr);
        assert_eq!(err, "tod status: the stores did not open\n");
        assert!(absent.stdout.is_empty(), "{absent:?}");
        case.finish();
    }

    #[test]
    fn a_command_whose_stores_do_not_open_releases_the_lease_ahead_of_its_line() {
        let case = Case::new("serve-own-failed-open");
        let root = case.root().join("no-stores");
        std::fs::create_dir(&root).expect("a directory with no stores");
        let err = case.root().join("err");
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        let file = options.open(&err).expect("the command's standard error");
        let mut kept = file.try_clone().expect("a handle of the case on that file");
        let mut status = Command::new(env!("CARGO_BIN_EXE_tod"));
        status.arg("status").arg(&root).stdin(Stdio::null());
        status.stdout(Stdio::piped()).stderr(file);
        let paths = [root.clone(), err.clone()];
        let end = case.root().join("watch-end");
        let (ran, events) = watch::during(&end, &paths, watch::USES, || {
            Child::start(status, "status").ended()
        });
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(ran.stdout.is_empty(), "{ran:?}");
        let expected = "tod status: the stores did not open\n";
        let mut line = String::new();
        std::io::Seek::rewind(&mut kept).expect("the handle rewinds");
        let bound = u64::try_from(expected.len() + 1).expect("a small bound");
        std::io::Read::read_to_string(&mut std::io::Read::take(&kept, bound), &mut line)
            .expect("the command's line");
        assert_eq!(line, expected);
        assert_eq!(line, "tod status: the stores did not open\n");
        let close = watch::looked(&root).pop().expect("the lease's close");
        let closes: Vec<usize> = (0..events.len())
            .filter(|at| events[*at] == close)
            .collect();
        let written = events
            .iter()
            .position(|(path, mask, _)| *path == err && mask & watch::MODIFY != 0);
        assert!(
            matches!((&closes[..], written), ([released], Some(written)) if *released < written),
            "the root's one close comes ahead of the line's write: {events:?}"
        );
        case.finish();
    }

    #[test]
    fn the_wired_value_closes_its_stores_then_the_lease_then_the_service_s_lock() {
        let case = Case::new("serve-own-drop-order");
        let wired = support::wired(&case, &StoreClock::at(START));
        let layout = case.layout();
        let (tod, data) = (layout.tod(), layout.data());
        let scope = support::registered(&*wired.opened.records);
        let ((), events) = watched(&case, &[tod], || drop(wired));
        closed_in_order(&events, tod, data, scope);
        case.finish();
    }

    fn last_close(events: &[Event], dir: &Path, file: &str) -> usize {
        let closes = watch::CLOSE_WRITE | watch::CLOSE_NOWRITE;
        events
            .iter()
            .rposition(|(path, mask, name)| path == dir && name == file && mask & closes != 0)
            .unwrap_or_else(|| panic!("no close for {} in {events:?}", dir.join(file).display()))
    }

    /// The final close events for `data` and `tod` mark release of the lease and the service lock, respectively.
    fn closed_in_order(events: &[Event], tod: &Path, data: &Path, scope: ScopeId) {
        let closes = watch::CLOSE_WRITE | watch::CLOSE_NOWRITE;
        let lease = last_close(events, data, "");
        let lock = last_close(events, tod, "");
        let parts = ["records", "blobs", "spool"].map(|part| data.join(part));
        let handles = [
            last_close(events, data, "sink.jsonl"),
            last_close(events, &parts[0], tod_store_sqlite::FILE_NAME),
            last_close(events, &parts[1], &format!("{scope}.db")),
            last_close(events, &parts[2], tod_intake_spool::FILE_NAME),
        ];
        assert!(
            handles.into_iter().all(|at| at < lease)
                && lease < lock
                && !events[lease..]
                    .iter()
                    .any(|(path, mask, _)| parts.contains(path) && mask & closes != 0),
            "the sink and the stores close, then the lease, then the service's lock: {events:?}"
        );
    }
}

mod a_chunk_through_the_wiring_reaches_the_file_adapters_batch {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tod::serve::layout::Layout;
    use tod::serve::run::Stepper;
    use tod::serve::wire;
    use tod_blob_fs::{Durability, FsBlobStore};
    use tod_core::port_error::PortError;
    use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
    use tod_core::ports::runner::Runner;
    use tod_core::ports::wiring::Ports;
    use tod_core::records::{CompartmentId, ContentHash, DeliveryId};

    /// `PutByPut` exercises the default `BlobStore::put_batch`, which calls `put` once a payload.
    struct PutByPut(Arc<FsBlobStore>);

    impl BlobStore for PutByPut {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.0.put(compartment, bytes)
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            self.0.get(compartment, hash)
        }
    }

    /// The commit hook observes only the connection adopted for `compartment`.
    fn counted(blobs: &Path, compartment: CompartmentId) -> (Arc<FsBlobStore>, Arc<AtomicUsize>) {
        let file = blobs.join(format!("{}.db", compartment.scope()));
        let mut connection =
            rusqlite::Connection::open(file).expect("the compartment's file opens");
        let commits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&commits);
        connection
            .commit_hook(Some(move || {
                seen.fetch_add(1, Ordering::SeqCst);
                false
            }))
            .expect("the commit hook");
        let handle = Arc::new(FsBlobStore::open(blobs).expect("a second handle"));
        handle
            .adopt(compartment, connection)
            .expect("the adopted connection");
        (handle, commits)
    }

    fn chunk(name: &str) -> Vec<String> {
        (0..30).map(|nth| format!("{name}-{nth}")).collect()
    }

    fn commits_in_one_step(
        layout: &Layout,
        ports: Ports,
        runner: Arc<dyn Runner>,
        ids: &[String],
        commits: &AtomicUsize,
    ) -> usize {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        support::append(layout, &ids);
        let mut stepper = Stepper::new(ports, runner).expect("a worker");
        let before = commits.load(Ordering::SeqCst);
        let stepped = stepper.step();
        let after = commits.load(Ordering::SeqCst);
        assert!(
            matches!(&stepped, Stepped::Paused(took) if took.stored == ids.len()),
            "the step took in the whole chunk: {stepped:?}"
        );
        after - before
    }

    #[test]
    fn a_chunk_is_one_commit_through_the_wiring_and_one_a_payload_through_the_ports_default() {
        let case = Case::new("serve-chunk-batch");
        let clock = StoreClock::at(START);
        let mut wired = support::wired(&case, &clock);
        let layout = wired.layout.clone();
        let compartment = CompartmentId::of(support::registered(&*wired.opened.records));
        let (handle, commits) = counted(&layout.data().join("blobs"), compartment);
        assert_eq!(handle.durability(), Durability::Full);
        wired.opened.blobs = Arc::clone(&handle);
        support::pause(&layout, &clock);
        let (host_clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
        let ports = wire::service_ports(&wired.opened, &wired.fixed, host_clock, entropy);
        let mut control = ports.clone();
        control.blob_store = Arc::new(PutByPut(handle));
        let (through_wiring, through_default) = (chunk("wired"), chunk("default"));
        let runner = wired.fixed.runner.clone();
        assert_eq!(
            commits_in_one_step(&layout, ports, runner.clone(), &through_wiring, &commits),
            1,
            "one commit for the chunk through the wiring's ports"
        );
        assert_eq!(
            commits_in_one_step(&layout, control, runner, &through_default, &commits),
            30,
            "one commit a payload through the port's default batch"
        );
        drop(wired);
        let stores = tod::stores::open_on(layout.data(), clock.host()).expect("the stores open");
        let events = support::events(&stores.records);
        assert_eq!(events.len(), 60, "{events:?}");
        let mut hashes = BTreeSet::new();
        for id in through_wiring.iter().chain(&through_default) {
            let arrival = support::arrival(id);
            let delivery = DeliveryId::new(support::source(), arrival.key().clone());
            let found: Vec<_> = events
                .iter()
                .filter(|event| event.delivery_id == delivery)
                .collect();
            assert_eq!(found.len(), 1, "{id}: {events:?}");
            let (hash, home) = (found[0].payload_hash, found[0].compartment);
            assert_eq!(home, compartment, "{id}: the registered compartment");
            assert_eq!(hash, ContentHash::of(arrival.payload()), "{id}");
            assert!(hashes.insert(hash), "{id}: a hash of its own");
            let bound = arrival.payload().len() as u64;
            match stores.blobs.get_within(home, &hash, bound).expect("a read") {
                BoundedBlob::Within(stored) => assert_eq!(stored, arrival.payload(), "{id}"),
                answer @ (BoundedBlob::Longer(_) | BoundedBlob::Absent) => {
                    panic!("{id}: {answer:?} within {bound} bytes under {home:?} and {hash:?}")
                }
            }
        }
        drop(stores);
        case.finish();
    }
}

mod the_state_directories_at_the_entry {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        let found = std::fs::symlink_metadata(path).expect("the directory reads");
        found.permissions().mode() & 0o7777
    }

    fn set(dir: &Path, mode: u32) {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).expect("a mode");
    }

    #[test]
    fn a_var_or_var_tod_with_a_bit_for_a_group_or_others_ends_the_start_with_nothing_written() {
        for (at, opened) in [("var", 0o750), ("var/tod", 0o705)] {
            let case = Case::new("serve-state-dirs");
            let dir = case.root().join(at);
            support::private_dirs(&dir);
            set(&dir, opened);
            let (stops, written) = support::written();
            let clock = StoreClock::at(START);
            let host = support::host(&clock, support::done_at_first_wait(), stops);
            assert_eq!(
                tod::serve::entry(support::line(), case.root(), host, support::tls()),
                1,
                "{at}"
            );
            assert_eq!(
                support::words_of(&written),
                Vec::<&str>::new(),
                "{at}: no write"
            );
            assert!(!case.layout().health().exists(), "{at}: no health file");
            assert_eq!(mode(&dir), opened, "{at}: the mode stands");
            assert_eq!(
                support::listing(&dir),
                Vec::new(),
                "{at}: nothing is made in it"
            );
            set(&dir, 0o700);
            assert_eq!(start(&case), 0, "{at}: the control starts");
            assert_eq!(support::status(&case.layout()), support::gate(), "{at}");
            case.finish();
        }
    }
}

mod the_set_ups_syncs_at_the_entry {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;
    use tod::serve::layout::{HEALTH, SINK, SPOOL};

    type Identity = (u64, u64);

    thread_local! {
        static CALLS: RefCell<Vec<Identity>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: Cell<usize> = const { Cell::new(0) };
        static ASKS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    fn asked(dir: &Path) -> Option<String> {
        ASKS.with_borrow_mut(|asks| asks.push(dir.to_path_buf()));
        Some(tod::serve::host::XFS.to_owned())
    }

    fn failing(file: &std::fs::File) -> std::io::Result<()> {
        let found = file.metadata()?;
        let calls = CALLS.with_borrow_mut(|calls| {
            calls.push((found.dev(), found.ino()));
            calls.len()
        });
        if calls == FAIL_AT.get() {
            return Err(std::io::Error::other("a planted failed sync"));
        }
        file.sync_all()
    }

    fn start_failing(case: &Case, at: usize) -> (u8, Vec<Identity>) {
        FAIL_AT.set(at);
        CALLS.with_borrow_mut(Vec::clear);
        ASKS.with_borrow_mut(Vec::clear);
        let clock = StoreClock::at(START);
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns.sync = failing;
        host.fns.file_system = asked;
        let status = tod::serve::entry(support::line(), case.root(), host, support::tls());
        (status, CALLS.take())
    }

    fn identity(path: &Path) -> Identity {
        let found = std::fs::symlink_metadata(path).expect("the name reads");
        (found.dev(), found.ino())
    }

    fn names(dir: &Path) -> Vec<String> {
        let listing = support::listing(dir);
        sv_05_setup_acts_by_what_it_finds::names(&listing)
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    fn tree(dir: &Path) -> Vec<(PathBuf, Identity)> {
        let mut tree = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(path) = pending.pop() {
            let found = std::fs::symlink_metadata(&path).expect("the name reads");
            if found.is_dir() {
                for entry in std::fs::read_dir(&path).expect("a listing") {
                    pending.push(entry.expect("an entry").path());
                }
            }
            tree.push((path, (found.dev(), found.ino())));
        }
        tree.sort();
        tree
    }

    #[test]
    fn a_failed_sync_of_the_sink_or_of_the_staging_directory_ends_the_start_with_sink() {
        for at in [1, 2] {
            let case = Case::new("serve-sync-sink");
            let (status, calls) = start_failing(&case, at);
            assert_eq!(status, 1, "sync {at}");
            assert_eq!(
                support::status(&case.layout()),
                support::unhealthy("sink"),
                "sync {at}"
            );
            let tod = case.layout().tod().to_path_buf();
            let left = names(&tod);
            let staging = left.iter().find(|name| name.starts_with("setup-"));
            let staging = tod.join(staging.expect("one staging directory"));
            assert_eq!(left.len(), 2, "{left:?}: the health file and one leftover");
            assert!(left.contains(&HEALTH.to_owned()), "{left:?}");
            assert_eq!(names(&staging), [SINK], "sync {at}: the sink's file alone");
            let handed = [identity(&staging.join(SINK)), identity(&staging)];
            assert_eq!(
                calls,
                handed[..at],
                "sync {at}: the failed call is the last"
            );
            assert_eq!(start(&case), 0, "sync {at}: the next start");
            assert_eq!(
                support::status(&case.layout()),
                support::gate(),
                "sync {at}"
            );
            case.finish();
        }
    }

    #[test]
    fn a_failed_sync_of_var_tod_ends_the_start_with_stores_and_leaves_data_as_it_stands() {
        let case = Case::new("serve-sync-tod");
        let layout = case.layout();
        let (status, calls) = start_failing(&case, 3);
        assert_eq!(status, 1, "a first start");
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores"),
            "a first start"
        );
        assert_eq!(
            names(layout.data()),
            ["blobs", "records", SINK, SPOOL],
            "data stands whole"
        );
        let handed = [
            layout.data().join(SINK),
            layout.data().to_path_buf(),
            layout.tod().to_path_buf(),
        ];
        assert_eq!(
            calls,
            handed.map(|path| identity(&path)),
            "the failed call is the last"
        );
        let asked = ASKS.take();
        assert_eq!(asked, [layout.tod()], "no ask behind the failed sync");
        assert_eq!(start(&case), 0, "the next start");
        assert_eq!(support::status(&layout), support::gate());
        let before = tree(layout.data());
        let (status, calls) = start_failing(&case, 1);
        assert_eq!(status, 1, "a standing root");
        assert_eq!(
            support::status(&case.layout()),
            support::unhealthy("stores"),
            "a standing root"
        );
        assert_eq!(
            calls,
            [identity(layout.tod())],
            "the failed call is the last"
        );
        assert_eq!(
            ASKS.take(),
            Vec::<PathBuf>::new(),
            "no ask on a standing root"
        );
        assert_eq!(
            tree(layout.data()),
            before,
            "no name or inode under data changes"
        );
        assert_eq!(start(&case), 0, "the next start on the standing root");
        assert_eq!(support::status(&layout), support::gate());
        case.finish();
    }
}
