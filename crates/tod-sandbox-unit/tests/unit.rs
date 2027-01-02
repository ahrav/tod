use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::LazyLock;

use tod_sandbox_unit::unit::Unit;

static COMMAND: LazyLock<Vec<OsString>> = LazyLock::new(|| words(&["/opt/tod/bin/tod", "link"]));

fn unit(wrap: &[OsString]) -> Unit<'_> {
    Unit {
        name: "tod-session-0123",
        run_max_ms: 600_000,
        hidden: Path::new("/srv/tod/data"),
        cover: Path::new("/srv/tod/agent"),
        session: Path::new("/srv/tod/agent/sessions/0123"),
        image: Path::new("/opt/tod/bin/tod"),
        seen: &[],
        place: Path::new("/srv/tod/agent/work/0123"),
        wrap,
        command: &COMMAND,
    }
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn a_sessions_unit_is_spelled_with_every_control_ahead_of_its_command() {
    let seen = [Path::new("/opt/program")];
    let wrap = words(&["/usr/bin/unshare", "--pid", "--kill-child", "--wd=$HOME"]);
    let command = words(&["/opt/tod/bin/tod", "link", "A=$HOME", "a b", "100%"]);
    let spelled = Unit {
        session: Path::new("/srv/tod/agent/sessions/0123"),
        image: Path::new("/opt/tod/bin/tod"),
        seen: &seen,
        command: &command,
        ..unit(&wrap)
    };
    let expected = [
        "--user",
        "--quiet",
        "--unit=tod-session-0123",
        "--description=tod-session-0123",
        "--wait",
        "--pipe",
        "--collect",
        "--property",
        "NoNewPrivileges=yes",
        "--property",
        "ProtectControlGroups=yes",
        "--property",
        "ReadOnlyPaths=/sys/fs/cgroup",
        "--property",
        "PrivateUsers=yes",
        "--property",
        "PrivateNetwork=yes",
        "--property",
        "PrivateIPC=yes",
        "--property",
        "KeyringMode=private",
        "--property",
        "ProtectSystem=strict",
        "--property",
        "ProtectHome=tmpfs",
        "--property",
        "InaccessiblePaths=/srv/tod/data",
        "--property",
        "TemporaryFileSystem=/srv/tod/agent:ro",
        "--property",
        "BindReadOnlyPaths=/srv/tod/agent/sessions/0123",
        "--property",
        "BindReadOnlyPaths=/opt/tod/bin/tod",
        "--property",
        "BindReadOnlyPaths=/opt/program",
        "--property",
        "TemporaryFileSystem=/run:ro",
        "--property",
        "TemporaryFileSystem=/tmp:ro",
        "--property",
        "TemporaryFileSystem=/var/tmp:ro",
        "--property",
        "TemporaryFileSystem=/dev/shm:ro",
        "--property",
        "TemporaryFileSystem=/dev/mqueue:ro",
        "--property",
        "TemporaryFileSystem=/srv/tod/agent/work/0123:size=1073741824",
        "--property",
        "WorkingDirectory=/srv/tod/agent/work/0123",
        "--property",
        "RuntimeMaxSec=600000ms",
        "--property",
        "KillSignal=SIGKILL",
        "--property",
        "MemoryMax=4294967296",
        "--property",
        "MemorySwapMax=0",
        "--property",
        "OOMPolicy=continue",
        "--property",
        "TasksMax=256",
        "--property",
        "LimitCORE=0",
        "--",
        "/usr/bin/env",
        "-i",
        "/usr/bin/unshare",
        "--pid",
        "--kill-child",
        "--wd=$$HOME",
        "/usr/bin/env",
        "-i",
        "/opt/tod/bin/tod",
        "link",
        "A=$$HOME",
        "a b",
        "100%",
    ];
    assert_eq!(spelled.words(), Some(words(&expected)));
}

#[test]
fn a_wrapper_or_a_path_that_would_read_as_another_word_is_refused() {
    let wrap = words(&["/usr/bin/unshare"]);
    assert!(unit(&wrap).words().is_some(), "the control");
    for refused in [&[][..], &["unshare"], &["/a=b"]] {
        assert_eq!(unit(&words(refused)).words(), None, "{refused:?}");
    }
    let paths = [
        "srv/tod",
        "/srv tod",
        "/srv/tod:rw",
        "/srv/%h",
        "/srv/\"tod\"",
        "/srv/tod\\x",
        "/srv/tod/",
        "/srv/./tod",
        "/srv/tod/../other",
    ];
    for path in paths.map(Path::new) {
        let (seen, mut units) = ([path], [(); 6].map(|()| unit(&wrap)));
        units[0].hidden = path;
        units[1].cover = path;
        units[2].seen = &seen;
        units[3].place = path;
        units[4].session = path;
        units[5].image = path;
        for unit in units {
            assert_eq!(unit.words(), None, "{unit:?}");
        }
    }
}

#[test]
fn a_session_and_a_cover_out_of_their_form_are_refused_each_in_its_place() {
    let wrap = words(&["/usr/bin/unshare"]);
    let good = unit(&wrap);
    let spelled = |session: &Path, cover: &Path| {
        let spelled = Unit {
            session,
            cover,
            ..unit(&wrap)
        };
        spelled.words().is_some()
    };
    for byte in 0..=u8::MAX {
        let text = [&b"/srv/tod/agent/a"[..], &[byte], b"z"].concat();
        let session = Path::new(OsStr::from_bytes(&text));
        let admitted = byte.is_ascii_alphanumeric() || b"/._-+@".contains(&byte);
        assert_eq!(spelled(session, good.cover), admitted, "byte {byte}");
    }
    for cover in ["/srv/tod/agent/", "/srv/tod//agent", "/srv/./tod/agent"] {
        let cover = Path::new(cover);
        assert!(good.place.starts_with(cover) && good.session.starts_with(cover));
        assert!(!spelled(good.session, cover), "{cover:?}");
    }
}

#[test]
fn a_command_whose_first_word_env_would_read_as_a_pair_or_an_option_is_refused() {
    let wrap = words(&["/usr/bin/unshare"]);
    let spelled = |first: &str| {
        let command = words(&[first, "link"]);
        let spelled = Unit {
            command: &command,
            ..unit(&wrap)
        };
        spelled.words().is_some()
    };
    for first in ["A=1", "/a=b", "-u", "tod", ""] {
        assert!(!spelled(first), "{first:?}");
    }
    assert!(spelled("/opt/tod/bin/tod"), "the control");
    let mut empty = unit(&wrap);
    empty.command = &[];
    assert_eq!(empty.words(), None, "a command of no word");
}

const FIXED: [&str; 5] = ["/run", "/tmp", "/var/tmp", "/dev/shm", "/dev/mqueue"];
const HOMES: [&str; 3] = ["/home", "/root", "/run/user"];

fn at_and_below(paths: &[&str]) -> Vec<String> {
    let both = |path: &&str| [(*path).to_owned(), format!("{path}/1000")];
    paths.iter().flat_map(both).collect()
}

#[test]
fn a_path_to_be_seen_stands_clear_of_each_cover_and_of_the_hidden_directory() {
    let wrap = words(&["/usr/bin/unshare"]);
    let within = |hidden: &str, path: &str| {
        let seen = [Path::new(path)];
        let spelled = Unit {
            hidden: Path::new(hidden),
            seen: &seen,
            ..unit(&wrap)
        };
        spelled.words()
    };
    let spelled = |path: &str| within("/srv/tod/data", path);
    let apart = |path: &str| within("/data/tod", path);
    for path in ["/data", "/srv", "/srv/tod"] {
        assert_eq!(apart(path), None, "above one of the two alone: {path:?}");
    }
    assert!(apart("/opt/program").is_some(), "the control");
    let mut refused = at_and_below(&FIXED);
    refused.extend(at_and_below(&["/srv/tod/agent", "/srv/tod/data"]));
    refused.extend(HOMES.map(str::to_owned));
    refused.extend(["/srv", "/srv/tod", "/var", "/dev"].map(str::to_owned));
    for path in refused {
        assert_eq!(spelled(&path), None, "{path:?}");
    }
    for path in [
        "/opt/program",
        "/home/svc/program",
        "/run2/a",
        "/srv/tod/agent2",
    ] {
        let bind = OsString::from(format!("BindReadOnlyPaths={path}"));
        let words = spelled(path).unwrap_or_default();
        assert!(words.contains(&bind), "{path:?}");
    }
}

#[test]
fn a_hidden_directory_under_a_cover_and_a_cover_under_the_hidden_directory_are_refused() {
    let wrap = words(&["/usr/bin/unshare"]);
    let spelled = |hidden: &str| {
        let spelled = Unit {
            hidden: Path::new(hidden),
            ..unit(&wrap)
        };
        spelled.words()
    };
    let mut refused = at_and_below(&FIXED);
    refused.extend(at_and_below(&HOMES));
    refused.extend(at_and_below(&["/srv/tod/agent"]));
    refused.push("/srv/tod".to_owned());
    for path in refused {
        assert_eq!(spelled(&path), None, "{path:?}");
    }
    let mandatory = OsString::from("InaccessiblePaths=/home2/data");
    let words = spelled("/home2/data").unwrap_or_default();
    assert!(words.contains(&mandatory), "the control");
}

#[test]
fn a_place_and_a_session_stand_below_the_cover_and_an_image_outside_the_hidden_directory() {
    let wrap = words(&["/usr/bin/unshare"]);
    let good = unit(&wrap);
    for path in ["/srv/tod/agent", "/srv/tod/agent2/a", "/srv/other", "/srv"] {
        let path = Path::new(path);
        let mut units = [(); 2].map(|()| unit(&wrap));
        units[0].place = path;
        units[1].session = path;
        for unit in units {
            assert_eq!(unit.words(), None, "{unit:?}");
        }
    }
    let mut same = unit(&wrap);
    same.session = good.place;
    assert_eq!(same.words(), None, "the session's directory at the place");
    let own = [good.hidden, good.cover, good.place];
    let below = Path::new("/srv/tod/data/tod");
    let fixed = FIXED.into_iter().chain(HOMES).map(Path::new);
    for path in own.into_iter().chain([below]).chain(fixed) {
        let mut unit = unit(&wrap);
        unit.image = path;
        assert_eq!(unit.words(), None, "{unit:?}");
    }
    for path in ["/home/svc/bin/tod", "/tmp/target/tod"] {
        let mut unit = unit(&wrap);
        unit.image = Path::new(path);
        assert!(unit.words().is_some(), "{path:?}");
    }
    for (cover, place, session) in [
        ("/tmp", "/tmp/0123", "/tmp/sessions/0123"),
        ("/var", "/var/tmp", "/var/sessions/0123"),
    ] {
        let spelled = Unit {
            cover: Path::new(cover),
            place: Path::new(place),
            session: Path::new(session),
            ..unit(&wrap)
        };
        assert_eq!(spelled.words(), None, "{spelled:?}");
    }
}

#[test]
fn a_wrapper_program_that_the_units_own_covers_hide_is_refused() {
    let spelled = |wrapper: &str| {
        let wrap = words(&[wrapper]);
        let seen = [Path::new("/home/svc/program")];
        let spelled = Unit {
            seen: &seen,
            ..unit(&wrap)
        };
        spelled.words().is_some()
    };
    let mut covers = FIXED.to_vec();
    covers.extend(HOMES);
    covers.extend(["/srv/tod/agent", "/srv/tod/data", "/home/svc"]);
    for at in covers {
        assert!(!spelled(&format!("{at}/wrap")), "{at:?}");
        let around = format!("/usr/..{at}/wrap");
        assert!(!spelled(&around), "{around:?}");
    }
    for wrapper in ["/usr/bin/wrap", "/home2/wrap", "/home/svc/program/wrap"] {
        assert!(spelled(wrapper), "{wrapper:?}");
    }
    let later = words(&["/usr/bin/wrap", "--pid", "A=1", "../a b"]);
    assert!(unit(&later).words().is_some(), "later wrapper words");
}

#[test]
fn a_word_or_a_path_outside_utf_8_is_refused() {
    let raw = |text: &[u8]| OsStr::from_bytes(text).to_owned();
    let good = words(&["/usr/bin/unshare", "--pid"]);
    assert!(unit(&good).words().is_some(), "the control");
    let wraps = [
        vec![raw(b"/usr/bin/\xff")],
        vec![good[0].clone(), raw(b"--\xff")],
    ];
    for wrap in wraps {
        assert_eq!(unit(&wrap).words(), None, "{wrap:?}");
    }
    let command = [raw(b"\xff")];
    let mut spelled = unit(&good);
    spelled.command = &command;
    assert_eq!(spelled.words(), None, "a word of the command");
    let path = raw(b"/opt/\xff");
    let mut spelled = unit(&good);
    spelled.image = Path::new(&path);
    assert_eq!(spelled.words(), None, "a path");
}

#[test]
fn a_path_admits_ascii_letters_digits_and_six_marks_alone_and_no_word_out_of_utf8_is_spelled() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let wrap = words(&["/usr/bin/unshare"]);
    let spelled = |path: &Path, field: usize| {
        let (seen, below, mut unit) = ([path], path.join("work"), unit(&wrap));
        let session = path.join("session");
        match field {
            0 => unit.hidden = path,
            1 => (unit.cover, unit.place, unit.session) = (path, &below, &session),
            2 => unit.seen = &seen,
            _ => {
                (unit.hidden, unit.cover) = (Path::new("/srv/data"), Path::new("/srv/tod"));
                unit.place = path;
            }
        }
        unit.words().is_some()
    };
    for byte in 0..=u8::MAX {
        let text = [&b"/srv/tod/a"[..], &[byte], b"z"].concat();
        let path = Path::new(OsStr::from_bytes(&text));
        let admitted = byte.is_ascii_alphanumeric() || b"/._-+@".contains(&byte);
        for field in 0..4 {
            assert_eq!(spelled(path, field), admitted, "byte {byte}, field {field}");
        }
    }
    for letter in ["\u{e9}", "\u{df}", "\u{4e2d}"] {
        let path = format!("/srv/tod/{letter}");
        for field in 0..4 {
            assert!(!spelled(Path::new(&path), field), "{letter}, field {field}");
        }
    }
    let odd = OsString::from_vec(b"/usr/bin/\xff".to_vec());
    let plain = OsString::from("/usr/bin/unshare");
    let first = [odd.clone(), plain.clone()];
    let later = [plain.clone(), odd.clone()];
    assert_eq!(unit(&first).words(), None, "the first wrapper word");
    assert_eq!(unit(&later).words(), None, "a later wrapper word");
    let command = [plain, odd];
    let spelled = Unit {
        command: &command,
        ..unit(&wrap)
    };
    assert_eq!(spelled.words(), None, "a word of the command");
}
