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
        root: Path::new("/srv/tod/agent/root"),
        cover: Path::new("/srv/tod"),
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
    let seen = [
        "/opt/program",
        "/srv/tod/builds/0123/source",
        "/srv/tod/builds/0123/tod-sim",
    ]
    .map(Path::new);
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
        "ReadOnlyPaths=+/sys/fs/cgroup",
        "--property",
        "PrivateUsers=yes",
        "--property",
        "PrivateNetwork=yes",
        "--property",
        "PrivateIPC=yes",
        "--property",
        "KeyringMode=private",
        "--property",
        "SystemCallFilter=~@keyring",
        "--property",
        "SystemCallErrorNumber=ENOSYS",
        "--property",
        "PrivateDevices=yes",
        "--property",
        "ProtectSystem=strict",
        "--property",
        "ProtectHome=tmpfs",
        "--property",
        "RootDirectory=/srv/tod/agent/root",
        "--property",
        "MountAPIVFS=yes",
        "--property",
        "TemporaryFileSystem=/srv/tod:ro",
        "--property",
        "BindReadOnlyPaths=/usr",
        "--property",
        "BindReadOnlyPaths=/bin",
        "--property",
        "BindReadOnlyPaths=/sbin",
        "--property",
        "BindReadOnlyPaths=-/lib",
        "--property",
        "BindReadOnlyPaths=-/lib64",
        "--property",
        "BindReadOnlyPaths=-/etc/ld.so.cache",
        "--property",
        "BindReadOnlyPaths=/srv/tod/agent/sessions/0123",
        "--property",
        "BindReadOnlyPaths=/opt/tod/bin/tod",
        "--property",
        "BindReadOnlyPaths=/opt/program",
        "--property",
        "BindReadOnlyPaths=/srv/tod/builds/0123/source",
        "--property",
        "BindReadOnlyPaths=/srv/tod/builds/0123/tod-sim",
        "--property",
        "BindReadOnlyPaths=/srv/tod/agent/root/sys:/sys",
        "--property",
        "BindReadOnlyPaths=/sys/fs/cgroup",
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
        "TemporaryFileSystem=/dev/pts:ro",
        "--property",
        "TemporaryFileSystem=/dev/hugepages:ro",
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
        units[0].root = path;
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
    for cover in ["/srv/tod/", "/srv//tod", "/srv/./tod"] {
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

const FIXED: [&str; 7] = [
    "/run",
    "/tmp",
    "/var/tmp",
    "/dev/shm",
    "/dev/mqueue",
    "/dev/pts",
    "/dev/hugepages",
];
/// A path may stand below each of these and at none.
const HOMES: [&str; 4] = ["/home", "/root", "/run/user", "/sys"];

fn at_and_below(paths: &[&str]) -> Vec<String> {
    let both = |path: &&str| [(*path).to_owned(), format!("{path}/1000")];
    paths.iter().flat_map(both).collect()
}

#[test]
fn a_path_to_be_seen_stands_clear_of_each_cover() {
    let wrap = words(&["/usr/bin/unshare"]);
    let spelled = |path: &str| {
        let seen = [Path::new(path)];
        let spelled = Unit {
            seen: &seen,
            ..unit(&wrap)
        };
        spelled.words()
    };
    let mut refused = at_and_below(&FIXED);
    refused.extend(at_and_below(&[
        "/srv/tod",
        "/srv/tod/agent",
        "/srv/tod/data",
        "/srv/tod/builds2",
    ]));
    refused.push("/srv/tod/builds".to_owned());
    refused.extend(HOMES.map(str::to_owned));
    refused.extend(["/", "/srv", "/var", "/dev"].map(str::to_owned));
    for path in refused {
        assert_eq!(spelled(&path), None, "{path:?}");
    }
    for path in ["/opt/program", "/home/svc/program", "/run2/a", "/srv/tod2"] {
        let bind = OsString::from(format!("BindReadOnlyPaths={path}"));
        let words = spelled(path).unwrap_or_default();
        assert!(words.contains(&bind), "{path:?}");
    }
}

#[test]
fn a_root_a_place_and_a_session_stand_below_the_cover_and_an_image_stands_at_no_cover() {
    let wrap = words(&["/usr/bin/unshare"]);
    let good = unit(&wrap);
    for path in ["/srv/tod", "/srv/tod2/a", "/srv/other", "/srv"] {
        let path = Path::new(path);
        let mut units = [(); 3].map(|()| unit(&wrap));
        units[0].place = path;
        units[1].session = path;
        units[2].root = path;
        for unit in units {
            assert_eq!(unit.words(), None, "{unit:?}");
        }
    }
    let mut same = unit(&wrap);
    same.session = good.place;
    assert_eq!(same.words(), None, "the session's directory at the place");
    let own = [good.cover, good.place];
    let fixed = FIXED.into_iter().chain(HOMES).map(Path::new);
    for path in own.into_iter().chain(fixed) {
        let mut unit = unit(&wrap);
        unit.image = path;
        assert_eq!(unit.words(), None, "{unit:?}");
    }
    for path in ["/home/svc/bin/tod", "/tmp/target/tod", "/srv/tod/bin/tod"] {
        let mut unit = unit(&wrap);
        unit.image = Path::new(path);
        assert!(unit.words().is_some(), "{path:?}");
    }
    for (cover, place, spells) in [
        ("/tmp", "/tmp/0123", false),
        ("/var", "/var/tmp", false),
        ("/tmp/tod", "/tmp/tod/0123", true),
        ("/home/svc/tod", "/home/svc/tod/0123", true),
    ] {
        let cover = Path::new(cover);
        let spelled = Unit {
            cover,
            place: Path::new(place),
            root: &cover.join("root"),
            session: &cover.join("session"),
            ..unit(&wrap)
        };
        assert_eq!(spelled.words().is_some(), spells, "{spelled:?}");
    }
}

#[test]
fn a_wrapper_program_stands_below_a_path_that_the_unit_shows_and_below_no_cover() {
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
    covers.extend([
        "/srv/tod",
        "/srv/tod/agent",
        "/home/svc",
        "/home2",
        "/opt",
        "/etc",
        "",
    ]);
    for at in covers {
        assert!(!spelled(&format!("{at}/wrap")), "{at:?}");
        let around = format!("/usr/..{at}/wrap");
        assert!(!spelled(&around), "{around:?}");
    }
    for at in [
        "/usr",
        "/usr/bin",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/home/svc/program",
    ] {
        assert!(spelled(&format!("{at}/wrap")), "{at:?}");
    }
    for itself in ["/usr", "/home/svc/program"] {
        assert!(!spelled(itself), "{itself:?}");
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
        let rest = path
            .strip_prefix("/srv/tod")
            .expect("a path below the cover");
        let apart = Path::new("/opt").join(rest);
        let (seen, below, mut unit) = ([&*apart], path.join("work"), unit(&wrap));
        let (session, root) = (path.join("session"), path.join("root"));
        match field {
            0 => unit.root = path,
            1 => {
                (unit.cover, unit.place) = (path, &below);
                (unit.session, unit.root) = (&session, &root);
            }
            2 => unit.seen = &seen,
            _ => unit.place = path,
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
