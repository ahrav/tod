use std::os::unix::fs::PermissionsExt;

use tod::cli::Inputs;
use tod::peer::{LinkProcess, host};

use super::*;

const CANARY: &[u8] = b"canary-745";
const KEPT: usize = 2_048;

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
    guarded("the built peer", || {
        let mut failing = Failing::new("words-ends", &[]);
        let none = Path::new("/");
        for _ in 0..100 {
            failing.runs("exit 3", none, "failed program=exit-3");
        }
        // The program's output stays open until the program is a zombie, so the link's look finds it ended.
        let killed =
            "read -r ask; (until grep -q '^State:.Z' /proc/$$/status; do :; done) & kill -9 $$";
        failing.runs(killed, none, "failed program=signal-9");
        let stays = "echo a line of plain text; exec sleep 600";
        failing.runs(stays, none, "failed program=killed");
        failing.0.finish();
    });
}

/// Finding 620: the last words of a program stood nowhere.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_last_2048_bytes_of_the_error_stream_take_the_place_of_the_task_s_older_file() {
    guarded("the built peer", || {
        let mut failing = Failing::new("words-file", &[Act::End("max_tokens".to_owned())]);
        let (file, spoken) = (errors(&failing.0), failing.beside("spoken"));
        fs::write(&file, "an older session's").expect("the older file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("its mode");
        failing.says("max_tokens");
        assert_eq!(failing.kept(), Some(b"an older session's".to_vec()));
        let mut bytes: Vec<u8> = (0..=u8::MAX).cycle().take(5_000).collect();
        let cut = bytes.len() - KEPT;
        bytes[cut - 5..][..CANARY.len()].copy_from_slice(CANARY);
        fs::write(&spoken, &bytes).expect("the program's words");
        let (speaks, ended) = ("cat \"$0\" >&2; exit 3", "failed program=exit-3");
        failing.runs(speaks, &spoken, ended);
        assert_eq!(failing.kept().as_deref(), Some(&bytes[cut..]));
        let mode = fs::metadata(&file).expect("the file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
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
        let bytes: Vec<u8> = (0..=250).cycle().take(300_000).collect();
        fs::write(&spoken, &bytes).expect("the program's words");
        let ended = "failed program=exit-3";
        failing.runs("cat \"$0\" >&2; echo >wrote; exit 3", &spoken, ended);
        let place = failing.0.settings.working.join(task().to_string());
        assert!(place.join("wrote").exists(), "the program went on");
        assert_eq!(
            failing.kept().as_deref(),
            Some(&bytes[bytes.len() - KEPT..])
        );
        let made = Command::new("mkfifo").arg(&gate).status();
        assert!(made.expect("the program mkfifo").success());
        let silent = "echo last >&2; cat \"$0\" </dev/null >/dev/null & exit 3";
        failing.runs(silent, &gate, ended);
        drop(
            File::options()
                .write(true)
                .open(&gate)
                .expect("the process left behind"),
        );
        // `yes` writes until the link's exit closes the pipe.
        failing.runs("yes </dev/null >&2 & exit 3", &gate, ended);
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
    failing.0.finish();
}

/// The image of the peer's link is a script that writes the frames of `<image>.frames`.
#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_failed_frame_out_of_its_form_ends_the_session_as_frame_and_writes_no_file() {
    let name = "triage_arm::last_words::a_failed_frame_out_of_its_form_ends_the_session_as_frame_and_writes_no_file";
    if support::role().is_some() {
        let root = std::env::current_dir().expect("the case's root");
        let link = LinkProcess {
            image: root.join("link"),
            words: Vec::new(),
        };
        let inputs = Inputs {
            file: root.join("inputs"),
            task: task(),
            errors: Some(root.join("errors")),
        };
        let ended = host::run(link, None, Some(inputs), true);
        eprintln!("{}", ended.line().expect("an ending with no step"));
        exit(0);
    }
    let case = Case::new("words-frame");
    let at = |name: &str| case.root().join(name);
    fs::write(at("inputs"), bundled().1.into_bytes()).expect("the inputs file");
    fs::write(at("link"), "#!/bin/sh\nexec cat \"$0.frames\"\n").expect("the link's script");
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
    for (frames, word, file) in [
        (frame(0, &[7; KEPT + 1]), "frame", None),
        (frame(3, CANARY), "frame", None),
        ([&frame(0, CANARY)[..], b"x"].concat(), "frame", None),
        (frame(0, CANARY), "failed program=exit-3", Some(CANARY)),
    ] {
        fs::write(at("link.frames"), &frames).expect("the link's frames");
        let mut peer = support::rerun(name, "peer", case.root(), &[]);
        peer.stdin(File::open(at("replies")).expect("the peer's input"));
        let ran = guarded("the peer", move || peer.stdout(Stdio::null()).output());
        let errors = String::from_utf8(ran.expect("the peer's exit").stderr);
        assert_eq!(errors.expect("a text"), line(task(), word), "{frames:?}");
        assert_eq!(fs::read(at("errors")).ok().as_deref(), file, "{frames:?}");
    }
    case.finish();
}
