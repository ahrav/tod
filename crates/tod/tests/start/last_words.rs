use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;

use tod::cli::Inputs;
use tod::peer::{LinkProcess, host};

use super::*;

const CANARY: &[u8] = b"canary-745";
const KEPT: usize = 2_048;
const OLDER: &[u8] = b"an older session's";

struct Failing(Sessions);

impl Failing {
    fn new(name: &str, acts: &[Act]) -> Self {
        let sessions = Sessions::new(name, acts);
        fs::write(file(&sessions), bundled().1.into_bytes()).expect("the inputs file");
        let dir = sessions.settings.sessions.with_file_name("errors");
        fs::create_dir(dir).expect("the directory of the error streams");
        Self(sessions)
    }

    fn beside(&self, name: &str) -> PathBuf {
        self.0.settings.sessions.with_file_name(name)
    }

    fn says(&self, word: &str) {
        let mut peer = arm(&self.0);
        assert_eq!(asked(&mut peer), Some(RunRequest::WakeContext));
        reply(&mut peer, &RunReply::WakeContext(bundled().0));
        assert!(matches!(asked(&mut peer), Some(RunRequest::Read(_))));
        reply(&mut peer, &RunReply::Refused(RunRefusal::Denied));
        assert_eq!(asked(&mut peer), None, "no step");
        assert_eq!(ended(peer), (Some(1), line(task(), word)));
    }

    /// `script` reads the path `word` as `$0`.
    fn runs(&mut self, script: &str, word: &Path, says: &str) {
        let word = word.to_str().expect("a UTF-8 path");
        self.0.settings.program = ["/bin/sh", "-c", script, word].map(str::to_owned).into();
        self.says(says);
    }

    fn kept(&self) -> Option<Vec<u8>> {
        fs::read(errors(&self.0)).ok()
    }
}

/// Findings 617 and 619: each of these ends gave the one line `failed`.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_line_of_a_failed_session_says_how_its_program_ended() {
    let mut failing = Failing::new("words-ends", &[]);
    let exits = [3; 100].into_iter().chain([4, 9]);
    let exits = exits.map(|status| (format!("exit {status}"), format!("exit-{status}"), None));
    // The program's output stays open until the program is a zombie, so the link's look finds it ended.
    let killed = "echo nine >&2; read -r ask; (while test -e /proc/$$ && ! grep -qs '^State:.Z' /proc/$$/status; do :; done) & kill -9 $$";
    let stays =
        "echo stays >&2; echo document >result.json; echo a line of plain text; exec sleep 600";
    let signals = [
        (killed.to_owned(), "signal-9".to_owned(), Some("nine\n")),
        (stays.to_owned(), "killed".to_owned(), Some("stays\n")),
    ];
    for (at, (script, end, kept)) in exits.chain(signals).enumerate() {
        failing = guarded(&format!("session {at}, {end}"), move || {
            failing.runs(&script, Path::new("/"), &format!("failed program={end}"));
            assert_eq!(failing.kept().as_deref(), kept.map(str::as_bytes), "{end}");
            failing
        });
    }
    failing.0.finish();
}

/// Finding 620: the last words of a program stood nowhere.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_last_2048_bytes_of_the_error_stream_take_the_place_of_the_task_s_older_file() {
    // SAFETY: `umask` takes a mask and returns the older one. The peer that makes the file inherits it.
    unsafe { libc::umask(0o022) };
    guarded("the built peer", || {
        let mut failing = Failing::new("words-file", &[Act::End("max_tokens".to_owned())]);
        let (file, spoken) = (errors(&failing.0), failing.beside("spoken"));
        fs::write(&file, OLDER).expect("the older file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("its mode");
        let older = File::open(&file).expect("the older file");
        failing.says("max_tokens");
        assert_eq!(failing.kept().as_deref(), Some(OLDER));
        let mut bytes: Vec<u8> = (0..=u8::MAX).cycle().take(5_000).collect();
        let cut = bytes.len() - KEPT;
        bytes[cut - 5..][..CANARY.len()].copy_from_slice(CANARY);
        fs::write(&spoken, &bytes).expect("the program's words");
        let (speaks, ended) = ("cat \"$0\" >&2; exit 3", "failed program=exit-3");
        failing.runs(speaks, &spoken, ended);
        assert_eq!(failing.kept().as_deref(), Some(&bytes[cut..]));
        let mode = fs::metadata(&file).expect("the file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let older = std::io::read_to_string(older).expect("the older file reads");
        assert_eq!(older.as_bytes(), OLDER, "the words stand in a new file");
        // `dd` makes the stream one of packets, where a read of fewer bytes than a packet loses the packet's rest.
        let packets = "dd if=\"$0\" bs=4096 oflag=direct 1>&2 2>/dev/null; exit 3";
        failing.runs(packets, &spoken, ended);
        assert_eq!(failing.kept().as_deref(), Some(&bytes[cut..]), "packets");
        failing.runs("exit 3", &spoken, ended);
        assert!(!file.exists(), "no file of an earlier session");
        fs::create_dir(&file).expect("a directory in the file's place");
        failing.runs(speaks, &spoken, ended);
        assert!(file.is_dir(), "a failed write changes nothing else");
        failing.0.finish();
    });
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_full_pipe_stops_no_program_and_a_process_left_behind_holds_no_link() {
    guarded("the built peer", || {
        let mut failing = Failing::new("words-stays", &[]);
        let (spoken, gate) = (failing.beside("spoken"), failing.beside("gate"));
        // A pipe of 16 pages of 64 KiB holds 1,048,576 bytes.
        let bytes: Vec<u8> = (0..=250).cycle().take(2_000_000).collect();
        fs::write(&spoken, &bytes).expect("the program's words");
        let ended = "failed program=exit-3";
        failing.runs("cat \"$0\" >&2; echo >wrote; exit 3", &spoken, ended);
        let place = failing.0.settings.working.join(task().to_string());
        assert!(place.join("wrote").exists(), "the program went on");
        let last = Some(&bytes[bytes.len() - KEPT..]);
        assert_eq!(failing.kept().as_deref(), last);
        let made = Command::new("mkfifo").arg(&gate).status();
        assert!(made.expect("the program mkfifo").success());
        let silent = [
            (
                "echo last >&2; timeout 60 cat \"$0\" </dev/null >/dev/null & exit 3",
                ended,
            ),
            // The process left behind holds the program's output too.
            (
                "echo last >&2; timeout 60 cat \"$0\" </dev/null & kill -9 $$",
                "failed program=signal-9",
            ),
        ];
        for (silent, ended) in silent {
            failing.runs(silent, &gate, ended);
            assert_eq!(failing.kept().as_deref(), Some(&b"last\n"[..]));
            let released = File::options().write(true).open(&gate);
            drop(released.expect("the process left behind"));
        }
        // The process left behind has written ahead of the program's end, and it writes until the link's exit closes the
        // pipe.
        let writes = "timeout 60 sh -c 'while echo y; do echo >spoke; done' </dev/null >&2 & until test -e spoke; do :; done; exit 3";
        failing.runs(writes, &gate, ended);
        assert!(failing.kept().is_some_and(|kept| kept.starts_with(b"y\n")));
        // The process left behind sends lines that the link takes, with no second between two of them.
        let sends = "echo last >&2; timeout 60 sh -c 'while echo \"{\\\"method\\\":\\\"m\\\"}\"; do :; done' </dev/null & exit 3";
        failing.runs(sends, &gate, ended);
        assert_eq!(failing.kept().as_deref(), Some(&b"last\n"[..]));
        failing.0.finish();
    });
}

/// A link that stands at the file's name is replaced and never followed.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_link_at_the_file_s_name_is_never_followed() {
    let mut failing = Failing::new("words-link", &[]);
    let other = failing.beside("other");
    std::os::unix::fs::symlink(&other, errors(&failing.0)).expect("a link");
    failing.runs("echo last >&2; exit 3", &other, "failed program=exit-3");
    assert!(!other.exists(), "the words stand behind the link");
    assert_eq!(failing.kept().as_deref(), Some(&b"last\n"[..]));
    failing.0.finish();
}

/// The image of the peer's link is a script that writes the frames of `<image>.frames` and ends by `<image>.end`.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_failed_frame_out_of_its_form_or_of_a_link_that_failed_leaves_the_older_file() {
    let name = "triage_arm::last_words::a_failed_frame_out_of_its_form_or_of_a_link_that_failed_leaves_the_older_file";
    if let Some((role, _)) = support::role() {
        let limit = |resource, most| {
            let (rlim_cur, rlim_max) = (most, most);
            let most = libc::rlimit { rlim_cur, rlim_max };
            // SAFETY: `setrlimit` reads `most` alone.
            unsafe { libc::setrlimit(resource, &raw const most) };
        };
        if role == "full" {
            // SAFETY: `signal` takes the system's own default action, which ends the process at a write past the limit.
            unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
            limit(libc::RLIMIT_FSIZE, 1_000);
        } else if role == "slot" {
            // The lowest free number is the one descriptor that the peer can still open.
            let free = File::open("/dev/null").expect("a file").as_raw_fd();
            limit(libc::RLIMIT_NOFILE, free as u64 + 1);
        } else if role == "unwaited" {
            // SAFETY: `signal` takes the system's own ignoring action, under which `wait` finds no child.
            unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        } else if role == "masked" {
            // SAFETY: `umask` takes a mask and returns the older one.
            unsafe { libc::umask(0o600) };
        }
        let root = std::env::current_dir().expect("the case's root");
        let (image, words) = (root.join("link"), Vec::new());
        let (dir, leaf, named) = match role.as_str() {
            "alias" => ("here", task(), task()),
            "moved" => ("dir", task(), task()),
            "other" => ("errors", crate::launch::other(), crate::launch::other()),
            "leaf" => ("errors", crate::launch::other(), task()),
            _ => ("errors", task(), task()),
        };
        let inputs = Inputs {
            file: root.join("inputs").join(task().to_string()),
            task: named,
            errors: Some(root.join(dir).join(leaf.to_string())),
        };
        let ended = host::run(LinkProcess { image, words }, None, Some(inputs), true);
        eprintln!("{}", ended.line().expect("an ending with no step"));
        exit(0);
    }
    let case = Case::new("words-frame");
    let at = |name: &str| case.root().join(name);
    let own = |dir: &str| at(dir).join(task().to_string());
    let beside = at("errors").join(crate::launch::other().to_string());
    for dir in ["inputs", "errors", "dir"] {
        fs::create_dir(at(dir)).expect("a directory");
    }
    let given = bundled().1.into_bytes();
    fs::write(own("inputs"), &given).expect("the inputs file");
    std::os::unix::fs::symlink("inputs", at("here")).expect("a second name of the directory");
    let script = "#!/bin/sh\ncat \"$0.frames\"\n. \"$0.end\"\n";
    fs::write(at("link"), script).expect("the link's script");
    fs::set_permissions(at("link"), fs::Permissions::from_mode(0o700)).expect("its mode");
    let replies = [
        RunReply::WakeContext(bundled().0),
        RunReply::Refused(RunRefusal::Denied),
    ];
    let replies = replies.map(|reply| wire::reply_frame(&reply).expect("the reply encodes"));
    fs::write(at("replies"), replies.concat()).expect("the peer's input");
    let frame = |kind: u8, words: &[u8]| {
        let length = u32::try_from(5 + words.len()).expect("a length of 32 bits");
        [&[5], &length.to_le_bytes()[..], &[kind, 3, 0, 0, 0], words].concat()
    };
    let (trailed, stopped) = (
        [&frame(0, CANARY)[..], b"x"].concat(),
        b"\x02\x01\0\0\0\x02",
    );
    let (stays, exited) = (Some(OLDER), "failed program=exit-3");
    let short = frame(0, CANARY)[..12].to_vec();
    let moved = "mv dir kept; ln -s errors dir; exit";
    for (role, frames, end, word, file) in [
        ("peer", frame(0, &[7; KEPT + 1]), "exit", "frame", stays),
        ("peer", frame(3, CANARY), "exit", "frame", stays),
        ("peer", trailed, "exit", "frame", stays),
        ("peer", vec![5], "exit", "frame", stays),
        ("peer", short, "exit", "frame", stays),
        ("peer", frame(0, CANARY), "exit 1", "frame", stays),
        ("peer", frame(0, CANARY), "kill -9 $$", "frame", stays),
        ("unwaited", frame(0, CANARY), "exit", "frame", stays),
        // The status of a link decides nothing behind a frame of another kind.
        ("peer", stopped.to_vec(), "exit 1", "max_tokens", stays),
        ("peer", frame(0, CANARY), "exit", exited, Some(CANARY)),
        ("full", frame(0, &[7; KEPT]), "exit", exited, None),
        ("masked", frame(0, CANARY), "exit", exited, Some(CANARY)),
        // The file's path names the run's inputs, and the task of the inputs is not the one that the line names.
        ("alias", frame(0, CANARY), "exit", exited, stays),
        ("other", frame(0, CANARY), "exit", exited, stays),
        // The path ends in the name of another task.
        ("leaf", frame(0, CANARY), "exit", exited, Some(CANARY)),
        // The inputs are read with the one free descriptor. The copy of the peer's input then takes it, so no link starts.
        ("slot", frame(0, CANARY), "exit", "unit", stays),
        ("moved", frame(0, CANARY), moved, exited, stays),
    ] {
        fs::write(at("link.frames"), frames).expect("the link's frames");
        fs::write(at("link.end"), end).expect("the link's end");
        fs::write(own("errors"), OLDER).expect("the older file");
        fs::write(&beside, OLDER).expect("the older file of another task");
        let mut peer = support::rerun(name, role, case.root(), &[]);
        peer.stdin(File::open(at("replies")).expect("the peer's input"));
        let ran = guarded("the peer", move || peer.stdout(Stdio::null()).output());
        let errors = String::from_utf8(ran.expect("the peer's exit").stderr);
        assert_eq!(errors.expect("a text"), line(task(), word), "{end}");
        let kept = fs::read(own("errors")).ok();
        assert_eq!(kept.as_deref(), file, "{role} {word} {end}");
        assert_eq!(own("errors").exists(), file.is_some(), "{role} {end}");
        let mode = fs::metadata(own("errors")).map(|found| found.permissions().mode() & 0o777);
        assert!(file != Some(CANARY) || mode.ok() == Some(0o600), "{role}");
        assert_eq!(fs::read(&beside).ok().as_deref(), Some(OLDER), "{role}");
        let inputs = fs::read(own("inputs")).expect("the inputs file");
        assert!(inputs == given, "{role}");
    }
    assert_eq!(fs::read(own("kept")).ok().as_deref(), Some(CANARY));
    case.finish();
}
