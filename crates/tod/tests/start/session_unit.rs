use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tod::cli::{self, Line};
use tod::drill::kill;
use tod::link::{self, read_names};
use tod::peer::Hosting;
use tod::peer::unit::{LINK_PORT, SessionUnit};
use tod::stores::Scratch;
use tod_core::run::{RunReply, RunRequest};
use tod_runner_child::wire;
use tod_sandbox_unit::unit::Unit;

use crate::agent::{self, Act};
use crate::names::context;
use crate::peer::{guarded, task};
use crate::peer_loop::{QUIET, Sessions, VARIABLE};

const NAME: &str = "0123456789abcdef0123456789abcdef";
const CLIENT: &str = r#"#!/bin/sh
printf '%s\n' "$@" >"$0.words"
cat /proc/$$/environ >"$0.environment"
readlink /proc/$$/fd/2 >"$0.errors"
"#;
const SETTINGS: [&str; 10] = [
    "--wrap",
    "/usr/bin/unshare",
    "--wrap",
    "--pid",
    "--cover",
    "/srv/tod",
    "--show",
    "/opt/program",
    "--show",
    "/etc/program",
];

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn unit(session: &str, settings: &[&str]) -> SessionUnit {
    let places = ["peer", session, "/srv/tod/agent/work/0123"];
    let limit = ["--output-limit", "2000"];
    let program = ["A=1", "B={port}", "--", "/opt/program", "word"];
    let line = cli::line(words(&[&places[..], settings, &limit, &program].concat()));
    let Ok(Line::PeerWithUnit(words, unit)) = line else {
        panic!("the words of a peer with a unit's settings: {line:?}");
    };
    SessionUnit::new(kill::image(), words, unit)
}

fn assert_plain(path: &Path) {
    let path = path.to_str().expect("a UTF-8 path");
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-+@".contains(&byte);
    assert!(
        path.bytes().all(allowed),
        "this case needs a target directory whose path holds ASCII letters, digits and /._-+@ alone: {path}"
    );
}

struct Scripted {
    scratch: Scratch,
    client: PathBuf,
}

impl Scripted {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
        assert_plain(root);
        assert_plain(&kill::image());
        let scratch = Scratch::new(root, name).expect("a scratch directory");
        let client = scratch.path().join("client");
        fs::write(&client, CLIENT).expect("the client's script");
        let mode = fs::Permissions::from_mode(0o700);
        fs::set_permissions(&client, mode).expect("the script's mode");
        Self { scratch, client }
    }

    fn start(&self, unit: SessionUnit) -> io::Result<()> {
        self.start_resolved(SessionUnit {
            resolve: |path| Ok(path.to_owned()),
            ..unit
        })
    }

    fn start_resolved(&self, unit: SessionUnit) -> io::Result<()> {
        let unit = SessionUnit {
            client: self.client.clone(),
            user: || Ok(4242),
            ..unit
        };
        guarded("the scripted client", move || {
            let (input, mut output, client) = unit.start()?;
            drop(input);
            output.read_to_end(&mut Vec::new())?;
            SessionUnit::end(client).map(drop)
        })
    }

    fn wrote(&self, what: &str) -> Option<String> {
        fs::read_to_string(self.client.with_extension(what)).ok()
    }

    fn finish(self) {
        fs::remove_dir_all(self.scratch.path()).expect("the scratch directory is removed");
    }
}

#[test]
fn a_sessions_client_is_started_with_its_units_words_the_null_device_and_one_variable() {
    let session = format!("/srv/tod/agent/sessions/{NAME}");
    let hosting = unit(&session, &SETTINGS);
    assert_eq!(hosting.client, Path::new("/usr/bin/systemd-run"));
    let image = fs::read_link("/proc/self/exe").expect("the image's path");
    assert_plain(&image);
    let image = image.to_str().expect("a UTF-8 path");
    let scripted = Scripted::new("unit-client");
    scripted.start(hosting).expect("the client runs");
    let name = format!("tod-session-{NAME}");
    let place = "/srv/tod/agent/work/0123";
    let properties = [
        "NoNewPrivileges=yes",
        "ProtectControlGroups=yes",
        "ReadOnlyPaths=+/sys/fs/cgroup",
        "PrivateUsers=yes",
        "PrivateNetwork=yes",
        "PrivateIPC=yes",
        "KeyringMode=private",
        "SystemCallFilter=~@keyring",
        "SystemCallErrorNumber=ENOSYS",
        "PrivateDevices=yes",
        "ProtectSystem=strict",
        "ProtectHome=tmpfs",
        "RootDirectory=/srv/tod/agent/root",
        "MountAPIVFS=yes",
        "TemporaryFileSystem=/srv/tod:ro",
        "BindReadOnlyPaths=/usr",
        "BindReadOnlyPaths=/bin",
        "BindReadOnlyPaths=/sbin",
        "BindReadOnlyPaths=-/lib",
        "BindReadOnlyPaths=-/lib64",
        "BindReadOnlyPaths=-/etc/ld.so.cache",
        &format!("BindReadOnlyPaths={session}"),
        &format!("BindReadOnlyPaths={image}"),
        "BindReadOnlyPaths=/opt/program",
        "BindReadOnlyPaths=/etc/program",
        "BindReadOnlyPaths=/srv/tod/agent/root/sys:/sys",
        "BindReadOnlyPaths=/sys/fs/cgroup",
        "TemporaryFileSystem=/run:ro",
        "TemporaryFileSystem=/tmp:ro",
        "TemporaryFileSystem=/var/tmp:ro",
        "TemporaryFileSystem=/dev/shm:ro",
        "TemporaryFileSystem=/dev/mqueue:ro",
        "TemporaryFileSystem=/dev/pts:ro",
        "TemporaryFileSystem=/dev/hugepages:ro",
        "TemporaryFileSystem=/srv/tod/agent/work/0123:size=1073741824",
        "WorkingDirectory=/srv/tod/agent/work/0123",
        "RuntimeMaxSec=600000ms",
        "KillSignal=SIGKILL",
        "MemoryMax=4294967296",
        "MemorySwapMax=0",
        "OOMPolicy=continue",
        "TasksMax=256",
        "LimitCORE=0",
    ]
    .map(|property| format!("--property\n{property}\n"));
    let command = [
        image,
        "link",
        &session,
        place,
        "--port",
        "8470",
        "--output-limit",
        "2000",
        "A=1",
        "B={port}",
        "--",
        "/opt/program",
        "word",
    ];
    let expected = format!(
        "--user\n--quiet\n--unit={name}\n--description={name}\n--wait\n--pipe\n--collect\n{}--\n/usr/bin/env\n-i\n/usr/bin/unshare\n--pid\n/usr/bin/env\n-i\n{}\n",
        properties.concat(),
        command.join("\n"),
    );
    assert_eq!(scripted.wrote("words"), Some(expected.clone()));
    let seen = ["/opt/program", "/etc/program"].map(Path::new);
    let spelled = Unit {
        name: &name,
        run_max_ms: 600_000,
        root: Path::new("/srv/tod/agent/root"),
        cover: Path::new("/srv/tod"),
        session: Path::new(&session),
        image: Path::new(image),
        seen: &seen,
        place: Path::new(place),
        wrap: &words(&["/usr/bin/unshare", "--pid"]),
        command: &words(&command),
    };
    let spelled = spelled.words().expect("the adapter spells the unit");
    let spelled = spelled
        .iter()
        .map(|word| format!("{}\n", word.to_str().expect("a text")));
    assert_eq!(spelled.collect::<String>(), expected);
    let environment = Some("XDG_RUNTIME_DIR=/run/user/4242\0".to_owned());
    assert_eq!(scripted.wrote("environment"), environment);
    assert_eq!(scripted.wrote("errors"), Some("/dev/null\n".to_owned()));
    // `expected` names the cover and no path below `errors`, so the unit of a launch that passes one shows nothing of it.
    let (inputs, errors) = (["inputs", "errors"])
        .map(|part| format!("/srv/tod/agent/{part}/{NAME}"))
        .into();
    assert!(Path::new(&errors).starts_with("/srv/tod/agent"));
    let own = [
        "peer", &session, place, "--inputs", &inputs, "--errors", &errors,
    ];
    let line = cli::line(words(&[&own[..], &SETTINGS, &command[6..]].concat()));
    let Ok(Line::PeerForTriage(own, Some(unit), _)) = line else {
        panic!("the words of a launch: {line:?}");
    };
    let launched = SessionUnit::new(kill::image(), own, unit);
    fs::remove_file(scripted.client.with_extension("words")).expect("the first start's words");
    scripted.start(launched).expect("the client runs");
    assert_eq!(scripted.wrote("words"), Some(expected));
    scripted.finish();
}

/// The case supplies dollar-free words behind `--`, so `MANAGER` hands them to `exec` verbatim.
const MANAGER: &str = r#"#!/bin/sh
while [ $# -gt 0 ] && [ "$1" != -- ]; do shift; done
shift
exec "$@" 2>"$0.errors"
"#;
const WRAPPER: &str = r#"export TOD_SESSION_TEST_NO_UNIT=1
exec "$@"
"#;

#[test]
fn a_wrapper_that_sets_the_test_variable_and_runs_its_words_starts_a_live_link() {
    let scripted = Scripted::new("unit-wrapped");
    let at = |path: &str| {
        let path = scripted.scratch.path().join(path).into_os_string();
        path.into_string().expect("a UTF-8 path")
    };
    let session = at(&format!("tod/agent/sessions/{NAME}"));
    let place = at("tod/agent/work/0123");
    for dir in [&session, &place] {
        fs::create_dir_all(dir).expect("a directory");
    }
    let prompt = Path::new(&session).join("prompt.md");
    fs::write(prompt, "Say what failed.").expect("the prompt");
    fs::write(&scripted.client, MANAGER).expect("the manager's script");
    let wrapper = at("wrapper");
    fs::write(&wrapper, WRAPPER).expect("the wrapper's script");
    let left = Command::new("/bin/sh")
        .args([&wrapper, "/usr/bin/env"])
        .env_clear()
        .output()
        .expect("the wrapper runs");
    let left = String::from_utf8(left.stdout).expect("the environment it leaves");
    let set = format!("{VARIABLE}=1");
    assert!(left.lines().any(|pair| pair == set), "the control: {left}");
    let line = [
        "peer",
        &session,
        &place,
        "--wrap",
        "/bin/sh",
        "--wrap",
        &wrapper,
        "--cover",
        &at("tod"),
        "--",
        "/usr/bin/touch",
        "started",
    ];
    let line = cli::line(words(&line));
    let Ok(Line::PeerWithUnit(words, unit)) = line else {
        panic!("the words of a peer with a unit's settings: {line:?}");
    };
    let hosting = SessionUnit {
        client: scripted.client.clone(),
        user: || Ok(4242),
        resolve: |path| Ok(path.to_owned()),
        ..SessionUnit::new(env!("CARGO_BIN_EXE_tod").into(), words, unit)
    };
    let held = TcpListener::bind(("127.0.0.1", LINK_PORT));
    let taken = held
        .as_ref()
        .map_or_else(io::Error::kind, |_| ErrorKind::AddrInUse);
    assert_eq!(taken, ErrorKind::AddrInUse, "the link's port is taken");
    let (names, rest, status) = guarded("the link behind the wrapper", move || {
        let (input, mut output, mut link) = hosting.start().expect("the link starts");
        let names = read_names(&mut output);
        drop(input);
        let mut rest = Vec::new();
        output.read_to_end(&mut rest).expect("the output's end");
        (names, rest, link.wait().expect("the link's exit").code())
    });
    let own = link::names::own().expect("the names of this process");
    assert_eq!((names, rest, status), (Ok(own), Vec::new(), Some(1)));
    let errors = scripted.wrote("errors");
    let unadmitted = "tod link: the peer admitted no session\n";
    assert_eq!(errors.as_deref(), Some(unadmitted), "no bind was tried");
    let started = Path::new(&place).join("started").exists();
    assert!(!started, "no program runs ahead of the answer");
    scripted.finish();
}

#[test]
fn a_unit_out_of_its_form_starts_no_client() {
    let scripted = Scripted::new("unit-refused");
    let session = format!("/srv/tod/agent/sessions/{NAME}");
    let relative = [&["--wrap", "unshare"], &SETTINGS[4..]].concat();
    let around = [&["--wrap", "/usr/../tmp/unshare"], &SETTINGS[4..]].concat();
    let narrow = |cover| [&SETTINGS[..5], &[cover], &SETTINGS[6..]].concat();
    let opened = |path| [&SETTINGS[..], &["--show", path]].concat();
    let place = "/srv/tod/agent/work/0123";
    let refused = [
        unit("/srv/tod/agent/sessions/other", &SETTINGS),
        unit(&session, &relative),
        unit(&session, &around),
        unit(&session, &narrow("/srv/tod/agent/sessions")),
        unit(&session, &narrow("/srv/tod/agent/work")),
        unit(&format!("{place}/{NAME}"), &narrow(place)),
        unit(
            &format!("/srv/tod/agent/../agent/sessions/{NAME}"),
            &SETTINGS,
        ),
        unit(&session, &opened("/srv/tod/agent/sessions")),
        unit(&session, &opened("/srv/tod/data/records")),
        unit(&session, &opened("/srv/tod")),
        unit(&session, &opened("/opt/../srv/tod/data")),
        unit(&session, &opened("/run/user/1000")),
        unit(&session, &opened("/tmp/program")),
        unit(&session, &opened("/var/tmp/program")),
        unit(&session, &opened("/dev/shm/program")),
        unit(&session, &opened("/dev/mqueue/program")),
    ];
    let with_image = |unit| SessionUnit {
        image: "/bin/cp".into(),
        ..unit
    };
    for refused in refused.map(with_image) {
        let settings = format!("{:?} {:?}", refused.words, refused.settings);
        let found = scripted.start(refused).map_err(|error| error.kind());
        assert_eq!(found, Err(ErrorKind::InvalidInput), "{settings}");
    }
    assert_eq!(scripted.wrote("words"), None, "no client ran");
    let good = with_image(unit(&session, &SETTINGS));
    scripted.start(good).expect("the control's client runs");
    assert!(scripted.wrote("words").is_some(), "the control");
    scripted.finish();
}

#[test]
fn a_path_that_stands_behind_a_link_or_does_not_resolve_starts_no_client() {
    let scripted = Scripted::new("unit-links");
    let root = scripted.scratch.path().canonicalize();
    let root = root.expect("the scratch directory's own path");
    let at = |path: &str| {
        let path = root.join(path).into_os_string();
        path.into_string().expect("a UTF-8 path")
    };
    for dir in [
        "tod/agent/root",
        "tod/agent/sessions",
        "tod/agent/work",
        "other",
    ] {
        fs::create_dir_all(at(&format!("{dir}/{NAME}"))).expect("a directory");
    }
    for (link, target) in [
        ("tod/agent/linked", "other"),
        ("alias", "tod"),
        ("shown", "tod/agent/sessions"),
    ] {
        symlink(at(target), at(link)).expect("a link");
    }
    let unit = |session: &str, place: &str, cover: &str, show: &str| {
        let [session, place] = [session, place].map(|dir| at(&format!("{dir}/{NAME}")));
        let settings = ["--wrap", "/usr/bin/unshare", "--cover"];
        let words = words(&[&["peer", &session, &place][..], &settings, &[&at(cover)]].concat());
        let show = ["--show", show, "--", "/opt/program"].map(OsString::from);
        let line = cli::line(words.into_iter().chain(show));
        let Ok(Line::PeerWithUnit(words, unit)) = line else {
            panic!("the words of a peer with a unit's settings: {line:?}");
        };
        SessionUnit::new("/bin/cp".into(), words, unit)
    };
    let (sessions, work) = ("tod/agent/sessions", "tod/agent/work");
    let linked = "tod/agent/linked";
    let covered = SessionUnit {
        resolve: |path| {
            let cover = path.ends_with("tod");
            Ok(if cover { "/data".into() } else { path.into() })
        },
        ..unit(sessions, work, "tod", "/usr")
    };
    let rooted = SessionUnit {
        resolve: |path| {
            let rooted = path.ends_with("tod/agent/root");
            Ok(if rooted { "/data".into() } else { path.into() })
        },
        ..unit(sessions, work, "tod", "/usr")
    };
    let shown = SessionUnit {
        resolve: |path| {
            let shown = path == Path::new("/usr");
            Ok(if shown { "/data".into() } else { path.into() })
        },
        ..unit(sessions, work, "tod", "/usr")
    };
    for (refused, kind) in [
        (unit(linked, work, "tod", "/usr"), ErrorKind::InvalidInput),
        (
            unit(sessions, linked, "tod", "/usr"),
            ErrorKind::InvalidInput,
        ),
        (
            unit("alias/agent/sessions", "alias/agent/work", "alias", "/usr"),
            ErrorKind::InvalidInput,
        ),
        (
            unit(sessions, work, "tod", &at("shown")),
            ErrorKind::InvalidInput,
        ),
        (covered, ErrorKind::InvalidInput),
        (rooted, ErrorKind::InvalidInput),
        (shown, ErrorKind::InvalidInput),
        (
            unit(sessions, work, "tod", &at("absent")),
            ErrorKind::NotFound,
        ),
    ] {
        let words = format!("{:?} {:?}", refused.words, refused.settings);
        let found = scripted.start_resolved(refused);
        assert_eq!(found.map_err(|error| error.kind()), Err(kind), "{words}");
    }
    assert_eq!(scripted.wrote("words"), None, "no client ran");
    let plain = unit(sessions, work, "tod", "/usr");
    let ran = scripted.start_resolved(plain);
    ran.expect("the client of the same paths with no link");
    assert!(scripted.wrote("words").is_some(), "the control");
    scripted.finish();
}

#[test]
fn a_sessions_unit_reads_its_two_host_facts_from_the_process() {
    let scripted = Scripted::new("unit-facts");
    let mut unit = unit("/srv/session", &SETTINGS);
    let made = fs::metadata(&scripted.client).expect("a file of this process");
    assert_eq!((unit.user)().expect("the user's id"), made.uid());
    unit.settings.cover = scripted.scratch.path().into();
    let absent = unit.own_names().expect("a live launch");
    assert!(absent.is_err(), "a root that does not stand");
    let root = scripted.scratch.path().join("agent/root");
    fs::create_dir_all(&root).expect("the sessions' root");
    let names = ["user", "mnt", "net", "pid"].map(|kind| {
        let name = fs::read_link(format!("/proc/self/ns/{kind}")).expect("a namespace");
        format!("{}\n", name.display())
    });
    let made = fs::metadata(&root).expect("the sessions' root");
    let root = format!(
        "root:[{}:{}]\nkeys:absent\nrun:bare\n",
        made.dev(),
        made.ino()
    );
    let own = unit.own_names().expect("a live launch").expect("the names");
    assert_eq!(String::from_utf8(own), Ok(names.concat() + &root));
    fs::remove_dir(scripted.scratch.path().join("agent/root")).expect("the root leaves");
    symlink("/", scripted.scratch.path().join("agent/root")).expect("a link to `/`");
    let same = unit.own_names().expect("a live launch");
    assert!(same.is_err(), "the peer's own `/` as the root");
    scripted.finish();
}

const UNSTARTED: [&str; 4] = ["--wrap", "unshare", "--cover", "agent"];
const REFUSED: &str = "tod peer: no session with unit settings runs inside a test\n";

/// `built` writes a wake context and the reply to a step into the peer's input and closes it. It returns the peer's
/// status, standard output and standard error, and panics if the working place holds a file of the scripted program.
fn built(options: &[&str], value: Option<&'static str>) -> (Option<i32>, Vec<u8>, String) {
    let options = words(options);
    guarded("the built peer", move || {
        let acts = [Act::Result(QUIET.into()), Act::End("end_turn".into())];
        let sessions = Sessions::new("peer-unit", &acts);
        let mut line = sessions.words(task());
        let place = PathBuf::from(&line[2]);
        line.splice(3..3, options);
        let mut child = Command::new(env!("CARGO_BIN_EXE_tod"))
            .args(line)
            .env_clear()
            .envs(value.map(|value| (VARIABLE, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the built peer starts");
        let replies = [context(), RunReply::Stepped];
        let replies = replies.map(|reply| wire::reply_frame(&reply).expect("the reply encodes"));
        let mut input = child.stdin.take().expect("a piped input");
        let _ = input.write_all(&replies.concat());
        drop(input);
        let ran = child.wait_with_output().expect("the peer's exit");
        for file in [agent::REPORT, "result.json"] {
            assert!(!place.join(file).exists(), "{file} of a program");
        }
        sessions.finish();
        let errors = String::from_utf8(ran.stderr).expect("a text");
        (ran.status.code(), ran.stdout, errors)
    })
}

/// `unread` calls `judge` with an absent inputs file and with a FIFO. `unread` keeps a writer of the FIFO open, so a
/// peer that reads the FIFO waits until the hang guard fails the case.
fn unread(judge: impl FnOnce(&str, &str)) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let scratch = Scratch::new(root, "unit-inputs").expect("a scratch directory");
    let absent = scratch.path().join("missing").join(NAME);
    let fifo = scratch.path().join(NAME);
    let made = Command::new("mkfifo").arg(&fifo).status();
    assert!(made.expect("the program mkfifo").success());
    let held = fs::File::options().read(true).write(true).open(&fifo);
    let held = held.expect("the FIFO opens");
    judge(
        absent.to_str().expect("a UTF-8 path"),
        fifo.to_str().expect("a UTF-8 path"),
    );
    drop(held);
    fs::remove_dir_all(scratch.path()).expect("the scratch directory is removed");
}

#[test]
fn the_built_peer_refuses_a_units_settings_at_1_alone_and_hosts_nothing_where_no_unit_starts() {
    let asked = wire::request_frame(&RunRequest::WakeContext).expect("the request encodes");
    let unit = format!("tod peer: task {} ended with no result: unit\n", task());
    for (value, output, line) in [
        #[cfg(feature = "test-no-unit")]
        (Some("1"), &[][..], REFUSED),
        #[cfg(not(feature = "test-no-unit"))]
        (Some("1"), asked.as_slice(), unit.as_str()),
        (None, asked.as_slice(), unit.as_str()),
        (Some("0"), asked.as_slice(), unit.as_str()),
    ] {
        let expected = (Some(1), output.to_vec(), line.to_owned());
        assert_eq!(built(&UNSTARTED, value), expected, "{value:?}");
    }
}

#[test]
fn the_built_peer_refuses_a_triage_line_with_a_unit_inside_a_test_ahead_of_its_inputs_file() {
    let launched = |inputs: &str, value| {
        let behind = ["--show", "program", "--output-limit", "2000"];
        built(
            &[&["--inputs", inputs], &UNSTARTED[..], &behind].concat(),
            value,
        )
    };
    unread(|absent, fifo| {
        if cfg!(feature = "test-no-unit") {
            for inputs in [absent, fifo] {
                let refused = (Some(1), Vec::new(), REFUSED.to_owned());
                assert_eq!(launched(inputs, Some("1")), refused, "{inputs}");
            }
        }
        let host = format!("tod peer: task {NAME} ended with no result: host\n");
        let read = (Some(1), Vec::new(), host);
        assert_eq!(launched(absent, None), read, "the read outside a test");
        #[cfg(not(feature = "test-no-unit"))]
        assert_eq!(launched(absent, Some("1")), read, "the variable at 1");
    });
}

#[test]
fn the_built_peer_reads_a_line_out_of_its_form_as_its_usage_ahead_of_the_refusal_inside_a_test() {
    let usage = (Some(2), Vec::new(), format!("{}\n", cli::PEER_USAGE));
    let trailed = [&UNSTARTED[..], &["word"]].concat();
    for options in [&UNSTARTED[2..], &trailed] {
        assert_eq!(built(options, Some("1")), usage, "{options:?}");
    }
}

#[test]
fn the_built_peer_refuses_an_inputs_file_with_no_unit_outside_a_test_ahead_of_its_read() {
    unread(|absent, fifo| {
        let line = "tod peer: no session runs outside a test\n";
        let refused = (Some(1), Vec::new(), line.to_owned());
        for inputs in [absent, fifo] {
            assert_eq!(built(&["--inputs", inputs], None), refused, "{inputs}");
        }
    });
    let usage = (Some(2), Vec::new(), format!("{}\n", cli::PEER_USAGE));
    let read = built(&["--inputs", "/i/none"], None);
    assert_eq!(read, usage, "a file that no task id names");
}

fn listed(root: &Path) -> Vec<(PathBuf, u64)> {
    let (mut found, mut dirs) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("a directory lists") {
            let path = entry.expect("an entry").path();
            let data = fs::symlink_metadata(&path).expect("an entry's metadata");
            if data.is_dir() {
                dirs.push(path.clone());
            }
            found.push((path, data.len()));
        }
    }
    found.sort();
    found
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_built_peer_that_refuses_a_units_settings_leaves_both_roots_as_the_launch_made_them() {
    unread(|absent, _| {
        for inputs in [&[][..], &["--inputs", absent]] {
            let options = words(&[inputs, &UNSTARTED[..]].concat());
            let (ran, before, after) = guarded("the built peer", move || {
                let acts = [Act::Result(QUIET.into()), Act::End("end_turn".into())];
                let sessions = Sessions::new("peer-unit-roots", &acts);
                let mut line = sessions.words(task());
                line.splice(3..3, options);
                let roots = [&sessions.settings.sessions, &sessions.settings.working];
                let before = roots.map(|root| listed(root));
                let ran = Command::new(env!("CARGO_BIN_EXE_tod"))
                    .args(line)
                    .env_clear()
                    .env(VARIABLE, "1")
                    .stdin(Stdio::null())
                    .output()
                    .expect("the built peer runs");
                let after = roots.map(|root| listed(root));
                sessions.finish();
                (ran, before, after)
            });
            let errors = String::from_utf8(ran.stderr).expect("a text");
            let refused = (Some(1), Vec::new(), REFUSED.to_owned());
            let found = (ran.status.code(), ran.stdout, errors);
            assert_eq!(found, refused, "{inputs:?}");
            assert!(before.iter().all(|root| !root.is_empty()), "{before:?}");
            assert_eq!(after, before, "{inputs:?}");
        }
    });
}

/// If `Writer::drop` opens the FIFO for reading and writing, a peer blocked in a read-only open can complete that open.
struct Writer<'a>(&'a Path);

impl Drop for Writer<'_> {
    fn drop(&mut self) {
        let _ = fs::File::options().read(true).write(true).open(self.0);
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_built_peer_refuses_a_triage_line_with_a_unit_inside_a_test_ahead_of_the_open_of_a_fifo() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let scratch = Scratch::new(root, "unit-inputs-unopened").expect("a scratch directory");
    let fifo = scratch.path().join(NAME);
    let made = Command::new("mkfifo").arg(&fifo).status();
    assert!(made.expect("the program mkfifo").success());
    let writer = Writer(&fifo);
    let inputs = fifo.to_str().expect("a UTF-8 path");
    let line = [&["--inputs", inputs], &UNSTARTED[..]].concat();
    let refused = (Some(1), Vec::new(), REFUSED.to_owned());
    assert_eq!(built(&line, Some("1")), refused);
    drop(writer);
    fs::remove_dir_all(scratch.path()).expect("the scratch directory is removed");
}

#[test]
fn the_built_peer_reads_a_value_with_a_byte_beside_the_1_as_outside_a_test() {
    let asked = wire::request_frame(&RunRequest::WakeContext).expect("the request encodes");
    let unit = format!("tod peer: task {} ended with no result: unit\n", task());
    for value in [" 1", "1 ", "1\n", "1x", "11", "+1"] {
        let expected = (Some(1), asked.clone(), unit.clone());
        assert_eq!(built(&UNSTARTED, Some(value)), expected, "{value:?}");
    }
}

#[test]
fn a_wrapper_word_that_holds_the_test_variables_name_is_refused_in_each_place_and_form() {
    let session = format!("/srv/tod/agent/sessions/{NAME}");
    let places = ["peer", &session, "/srv/tod/agent/work/0123"];
    let behind = ["--cover", "/srv/tod"];
    let program = ["A=1", "--", "/opt/program"];
    let line = |wrap: [&str; 3]| {
        let wrap = wrap.map(|word| ["--wrap", word]).concat();
        cli::line(words(&[&places[..], &wrap, &behind, &program].concat()))
    };
    let control = line(["/usr/bin/env", "A=1", "/usr/bin/unshare"]);
    assert!(matches!(control, Ok(Line::PeerWithUnit(..))), "{control:?}");
    for word in [
        "TOD_SESSION_TEST_NO_UNIT=1",
        "TOD_SESSION_TEST_NO_UNIT=",
        "TOD_SESSION_TEST_NO_UNIT",
        "/x/TOD_SESSION_TEST_NO_UNIT=1",
        "--setenv=TOD_SESSION_TEST_NO_UNIT=1",
        "A=1 TOD_SESSION_TEST_NO_UNIT=1",
    ] {
        for wrap in [
            [word, "/usr/bin/env", "--pid"],
            ["/usr/bin/env", word, "--pid"],
            ["/usr/bin/env", "--pid", word],
        ] {
            assert_eq!(line(wrap), Err(cli::PEER_USAGE), "{wrap:?}");
        }
    }
}

#[test]
fn a_sessions_client_words_hold_no_byte_of_a_file_in_the_session_directory() {
    let scripted = Scripted::new("unit-payload");
    let root = scripted.scratch.path().to_str().expect("a UTF-8 path");
    let session = format!("{root}/agent/sessions/{NAME}");
    let place = format!("{root}/agent/work/0123");
    let line = [
        "peer",
        &session,
        &place,
        "--wrap",
        "/usr/bin/unshare",
        "--cover",
        root,
        "A=1",
        "--",
        "/opt/program",
        "word",
    ];
    let spelled = || {
        let line = cli::line(words(&line));
        let Ok(Line::PeerWithUnit(words, unit)) = line else {
            panic!("the words of a peer with a unit's settings: {line:?}");
        };
        let hosting = SessionUnit::new(kill::image(), words, unit);
        scripted.start(hosting).expect("the client runs");
        scripted.wrote("words").expect("the client's words")
    };
    fs::create_dir_all(&session).expect("the session directory");
    let bare = spelled();
    let marker = "a-byte-of-the-session";
    for file in ["prompt.md", "bundle.json", "result.json"] {
        let written = fs::write(Path::new(&session).join(file), marker);
        written.expect("a file of the session");
    }
    let found = spelled();
    assert!(!found.contains(marker), "{found}");
    assert_eq!(found, bare, "the words behind the session's files");
    scripted.finish();
}

#[test]
fn the_units_wait_collects_its_client_and_says_whether_it_ended_with_success() {
    for script in ["exit 0", "exit 1", "kill -9 $$"] {
        let client = Command::new("/bin/sh").args(["-c", script]).spawn();
        let client = client.expect("a shell starts");
        let identity = crate::peer::identity::Identity::of(client.id());
        let waited = guarded("the wait for the client", move || SessionUnit::end(client));
        assert!(identity.gone(), "{script}: the client is collected");
        assert_eq!(waited.ok(), Some(script == "exit 0"), "{script}");
    }
}
