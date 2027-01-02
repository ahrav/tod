#![cfg(all(feature = "store-sqlite", feature = "blob-fs"))]

#[path = "../../tod-runner-child/tests/support/silence.rs"]
#[allow(
    dead_code,
    reason = "these cases use the bounded child and its pipe readers"
)]
mod silence;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use tod::session::{PROMPT_MAX, Settings, Unlaunched, launch};
use tod::stores::Scratch;
use tod_core::records::{TaskId, Timestamp};

struct Roots {
    scratch: Scratch,
    settings: Settings,
}

impl Roots {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name);
        let scratch = scratch.expect("a scratch directory");
        let root = |name: &str| {
            let root = scratch.path().join(name);
            fs::create_dir(&root).expect("a root");
            root
        };
        let settings = Settings {
            sessions: root("sessions"),
            working: root("working"),
            pairs: [("A", "1"), ("B", "x={port}")]
                .map(|(name, value)| (name.into(), value.into()))
                .into(),
            program: ["/bin/p", "C=2", "--"].map(String::from).into(),
        };
        Self { scratch, settings }
    }

    fn paths(&self, task: TaskId) -> (PathBuf, PathBuf) {
        let name = format!("{:032x}", u128::from_be_bytes(task.to_bytes()));
        let Settings {
            sessions, working, ..
        } = &self.settings;
        (sessions.join(&name), working.join(&name))
    }

    fn stood(&self, task: TaskId) -> [PathBuf; 3] {
        let (session, place) = self.paths(task);
        fs::create_dir(&session).expect("an old session directory");
        fs::create_dir(&place).expect("an old working place");
        let files = [
            session.join("prompt.md"),
            session.join("second"),
            place.join("result.json"),
        ];
        for file in &files {
            fs::write(file, "old").expect("an old file");
        }
        files
    }

    fn finish(self) {
        fs::remove_dir_all(self.scratch.path()).expect("the scratch directory is removed");
    }
}

fn task(draw: u128) -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
}

fn relative(path: &Path) -> PathBuf {
    let dir = std::env::current_dir().expect("the working directory");
    let up: PathBuf = dir.components().skip(1).map(|_| "..").collect();
    up.join(path.strip_prefix("/").expect("an absolute path"))
}

fn names(dir: &Path) -> Vec<OsString> {
    let entries = fs::read_dir(dir).expect("the directory lists");
    entries
        .map(|entry| entry.expect("an entry").file_name())
        .collect()
}

fn mode(path: &Path) -> u32 {
    let found = fs::symlink_metadata(path).expect("the path stands");
    found.permissions().mode()
}

fn assert_private(dir: &Path) {
    let inherited = mode(dir.parent().expect("a root")) & 0o2000;
    assert_eq!(mode(dir), 0o040_700 | inherited, "{}", dir.display());
}

const LAUNCHED: &str = "launched-under-022";
const CHILD_PACES: u32 = 5_000;

#[test]
fn a_launch_makes_two_private_directories_and_returns_the_peers_words_alone() {
    if std::env::args().any(|word| word == LAUNCHED) {
        launches_under_the_mask_022();
        println!("{LAUNCHED} to its end");
        return;
    }
    let case = "a_launch_makes_two_private_directories_and_returns_the_peers_words_alone";
    let mut command = std::process::Command::new("/bin/sh");
    command
        .args(["-c", "umask 022 && exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().expect("the test binary"))
        .args(["--exact", case, "--nocapture", LAUNCHED]);
    let child = silence::bounded(&mut command, CHILD_PACES).expect("the launch case ends in time");
    let out = String::from_utf8_lossy(&child.stdout);
    let err = String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success(), "{out} {err}");
    let line = format!("{LAUNCHED} to its end\n");
    assert!(out.contains(&line), "{out} {err}");
}

fn launches_under_the_mask_022() {
    let roots = Roots::new("session-launch");
    let wide = mode(&roots.settings.sessions) & 0o077;
    assert_eq!(wide, 0o055, "the mask leaves bits for the launch to narrow");
    let prompt = "é".repeat(PROMPT_MAX / 2);
    assert_eq!(prompt.len(), PROMPT_MAX);
    for task in [task(1), task(2)] {
        let words = launch(&roots.settings, task, prompt.as_bytes()).expect("a launch");
        let (session, place) = roots.paths(task);
        for dir in [&session, &place] {
            assert_private(dir);
        }
        assert_eq!(names(&session), ["prompt.md"]);
        let written = fs::read(session.join("prompt.md")).expect("the prompt");
        assert!(written == prompt.as_bytes(), "the prompt's bytes");
        assert!(names(&place).is_empty(), "an empty working place");
        let expected: [&OsStr; 9] = [
            "peer".as_ref(),
            session.as_ref(),
            place.as_ref(),
            "A=1".as_ref(),
            "B=x={port}".as_ref(),
            "--".as_ref(),
            "/bin/p".as_ref(),
            "C=2".as_ref(),
            "--".as_ref(),
        ];
        assert_eq!(words, expected);
    }
    roots.finish();
}

#[test]
fn a_launch_remakes_the_directories_of_an_earlier_session() {
    let roots = Roots::new("session-remade");
    roots.stood(task(1));
    let (session, place) = roots.paths(task(1));
    for dir in [&session, &place] {
        let wide = fs::Permissions::from_mode(0o755);
        fs::set_permissions(dir, wide).expect("a wide old directory");
    }
    launch(&roots.settings, task(1), b"new").expect("a launch");
    for dir in [&session, &place] {
        assert_private(dir);
    }
    assert_eq!(names(&session), ["prompt.md"]);
    let prompt = fs::read(session.join("prompt.md")).expect("the prompt");
    assert_eq!(prompt, b"new");
    assert!(names(&place).is_empty(), "an empty working place");
    roots.finish();
}

#[test]
fn a_symbolic_link_at_the_tasks_path_is_removed_and_its_target_keeps_its_files() {
    let roots = Roots::new("session-link");
    let target = roots.scratch.path().join("target");
    fs::create_dir(&target).expect("the link's target");
    fs::write(target.join("kept"), "kept").expect("a file of the target");
    let (_, place) = roots.paths(task(1));
    symlink(&target, &place).expect("a symbolic link");
    launch(&roots.settings, task(1), b"p").expect("a launch");
    let found = fs::symlink_metadata(&place).expect("the working place stands");
    assert!(found.is_dir(), "the link is gone: {found:?}");
    assert_private(&place);
    let kept = fs::read_to_string(target.join("kept")).expect("the target's file");
    assert_eq!(kept, "kept");
    roots.finish();
}

#[test]
fn a_file_at_the_tasks_path_fails_the_launch_and_no_working_place_is_made() {
    let roots = Roots::new("session-file");
    let (session, _) = roots.paths(task(1));
    fs::write(&session, "old").expect("a file at the session's path");
    let failed = launch(&roots.settings, task(1), b"p");
    let expected = Unlaunched::Directory(ErrorKind::NotADirectory);
    assert_eq!(failed, Err(expected));
    let kept = fs::read_to_string(&session).expect("the file stands");
    assert_eq!(kept, "old");
    let made = names(&roots.settings.working);
    assert!(made.is_empty(), "no working place: {made:?}");
    roots.finish();
}

#[test]
fn a_refused_launch_changes_nothing() {
    let long = vec![b'p'; PROMPT_MAX + 1];
    let mut roots = Roots::new("session-refused");
    let good = roots.settings.clone();
    let raw = good.working.join(OsStr::from_bytes(b"w\xff"));
    fs::create_dir(&raw).expect("a root that is no UTF-8");
    let working = |working| Settings {
        working,
        ..good.clone()
    };
    let program = |words: &[&str]| Settings {
        program: words.iter().copied().map(String::from).collect(),
        ..good.clone()
    };
    let pair = |name: &str| Settings {
        pairs: vec![(name.into(), "1".into())],
        ..good.clone()
    };
    let rows = [
        (&long[..], good.clone(), Unlaunched::Prompt),
        (b"p\xff", good.clone(), Unlaunched::Prompt),
        (b"p", working(raw), Unlaunched::WorkingRoot),
        (
            b"p",
            working(relative(&good.working)),
            Unlaunched::WorkingRoot,
        ),
        (b"p", program(&[]), Unlaunched::Words),
        (b"p", program(&["agent"]), Unlaunched::Words),
        (b"p", pair(""), Unlaunched::Words),
        (b"p", pair("A=B"), Unlaunched::Words),
        (b"p", pair("TOD_SESSION_TEST_NO_UNIT"), Unlaunched::Words),
    ];
    for (draw, (prompt, settings, refusal)) in (1..).zip(rows) {
        roots.settings = settings;
        let files = roots.stood(task(draw));
        let refused = launch(&roots.settings, task(draw), prompt);
        assert_eq!(refused, Err(refusal), "row {draw}");
        for file in files {
            let kept = fs::read_to_string(&file).expect("an old file stands");
            assert_eq!(kept, "old", "{}", file.display());
        }
    }
    roots.finish();
}

#[test]
fn no_source_file_names_the_module_of_the_launch_by_a_path() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut dirs, mut naming) = (vec![src.clone()], Vec::new());
    let word =
        |byte: Option<&u8>| byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("a source directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let text = fs::read(&path).expect("a source file reads");
            let named = text.windows(7).enumerate().any(|(at, found)| {
                let (ahead, behind) = (&text[..at], &text[at + 7..]);
                let alone = !word(ahead.last()) && !word(behind.first());
                let pathed = ahead.ends_with(b"::") || behind.starts_with(b"::");
                found == b"session" && alone && pathed
            });
            if named {
                naming.push(path);
            }
        }
    }
    naming.sort();
    let expected = [
        "serve/agent.rs",
        "serve/launch.rs",
        "serve/peer.rs",
        "triage/session.rs",
    ];
    assert_eq!(naming, expected.map(|file| src.join(file)));
}

#[cfg(all(
    not(feature = "runner-child"),
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]
#[test]
fn a_build_with_no_runner_refuses_the_word_peer_by_its_fixed_line() {
    use std::process::Command;

    for value in [None, Some("1")] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command
            .args(["peer", "s", "w", "--", "/bin/p"])
            .env_clear()
            .envs(value.map(|value| ("TOD_SESSION_TEST_NO_UNIT", value)));
        let ran = silence::bounded(&mut command, CHILD_PACES).expect("the built peer ends in time");
        let line = String::from_utf8(ran.stderr).expect("a text");
        assert_eq!(line, "tod peer: this build holds no child-process runner\n");
        assert_eq!(ran.stdout, b"", "{value:?}");
        assert_eq!(ran.status.code(), Some(1), "{value:?}");
    }
}

#[cfg(all(
    not(feature = "runner-child"),
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]
#[test]
fn a_build_with_no_runner_answers_unit_settings_and_an_inputs_file_by_the_same_fixed_line() {
    use std::process::Command;

    let unit = ["--wrap", "/w", "--hide", "/h", "--cover", "/c"];
    let inputs = ["--inputs", "/i/0123456789abcdef0123456789abcdef"];
    for options in [&unit[..], &inputs, &[&inputs[..], &unit].concat()] {
        for value in [None, Some("1")] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
            let words = [&["peer", "s", "w"], options, &["--", "/bin/p"]].concat();
            command.args(words).env_clear();
            command.envs(value.map(|value| ("TOD_SESSION_TEST_NO_UNIT", value)));
            let ran = silence::bounded(&mut command, CHILD_PACES);
            let ran = ran.expect("the built peer ends in time");
            let line = String::from_utf8(ran.stderr).expect("a text");
            let expected = "tod peer: this build holds no child-process runner\n";
            assert_eq!(line, expected, "{options:?} {value:?}");
            assert_eq!(ran.stdout, b"", "{options:?} {value:?}");
            assert_eq!(ran.status.code(), Some(1), "{options:?} {value:?}");
        }
    }
}
