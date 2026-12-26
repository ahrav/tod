use std::ffi::OsString;
use std::path::Path;

use tod_sandbox_unit::unit::Unit;

fn unit(wrap: &[OsString]) -> Unit<'_> {
    Unit {
        name: "tod-session-0123",
        run_max_ms: 600_000,
        hidden: Path::new("/srv/tod/data"),
        cover: Path::new("/srv/tod/agent"),
        seen: &[],
        place: Path::new("/srv/tod/agent/work/0123"),
        wrap,
        command: &[],
    }
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn a_sessions_unit_is_spelled_with_every_control_ahead_of_its_command() {
    let seen = ["/srv/tod/agent/sessions/0123", "/opt/tod/bin/tod"].map(Path::new);
    let wrap = words(&["/usr/bin/unshare", "--pid", "--kill-child"]);
    let command = words(&["/opt/tod/bin/tod", "link", "A=$HOME", "a b", "100%"]);
    let spelled = Unit {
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
        "TasksMax=256",
        "--",
        "/usr/bin/env",
        "-i",
        "/usr/bin/unshare",
        "--pid",
        "--kill-child",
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
        let (seen, mut units) = ([path], [(); 4].map(|()| unit(&wrap)));
        units[0].hidden = path;
        units[1].cover = path;
        units[2].seen = &seen;
        units[3].place = path;
        for unit in units {
            assert_eq!(unit.words(), None, "{unit:?}");
        }
    }
}

#[test]
fn a_path_to_be_seen_that_is_itself_covered_hidden_or_the_place_is_refused() {
    let wrap = words(&["/usr/bin/unshare"]);
    let good = unit(&wrap);
    let covers = ["/run", "/tmp", "/var/tmp", "/dev/shm", "/dev/mqueue"].map(Path::new);
    let homes = ["/home", "/root", "/run/user"].map(Path::new);
    let named = [good.hidden, good.cover, good.place];
    for path in covers.into_iter().chain(homes).chain(named) {
        let seen = [path];
        let spelled = Unit {
            seen: &seen,
            ..unit(&wrap)
        };
        assert_eq!(spelled.words(), None, "{path:?}");
    }
}
