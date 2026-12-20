#[path = "../../tod-store-sqlite/tests/acceptance/engine_mutex.rs"]
mod engine_mutex;
#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

#[test]
fn failed_building_waives_a_shell_exec_failure() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    let dir = scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "shell-exec", None);
    let sh = dir.made_file(dir.join("sh"));
    let ran = dir.made_file(dir.join("ran"));
    let program = dir.made_file(dir.join("program"));
    fs::write(
        &sh,
        b"#!/bin/sh\necho >> \"$PATH/ran\"\nexec \"$PATH/program\"\n",
    )
    .unwrap();
    fs::set_permissions(&sh, fs::Permissions::from_mode(0o700)).unwrap();
    let case = "acceptance::p1::repeated_payload_stored_once::a_failed_building_removes_its_files";
    let no_shell = "no shell starts the child";
    // The stub's `exec` ends its shell with 127 while `program` is absent and with 126 once `program` is
    // a file without an execute bit. Each run of the stub adds one byte to `ran`. In the third row the stub
    // runs the limited child before returning 126, and each run of the case ends with status 101 at the
    // parent's assertion that the child succeeds.
    let runs_the_child: &[u8] =
        b"#!/bin/sh\necho >> \"$PATH/ran\"\n[ $# = 0 ] || shift 2\n\"$@\"\nexit 126\n";
    let sends_done: &[u8] =
        b"#!/bin/sh\necho >> \"$PATH/ran\"\necho 'tod-blob-fs-protocol done;'\nexit 126\n";
    let reversed: &[u8] = b"#!/bin/sh\necho >> \"$PATH/ran\"\necho 'tod-blob-fs-protocol done;'\necho 'tod-blob-fs-protocol started;'\n";
    for (code, waiver, stub, runs) in [
        (127, Some(no_shell), None, 3),
        (126, Some(no_shell), None, 6),
        (126, None, Some(runs_the_child), 9),
        (126, None, Some(sends_done), 12),
        (
            0,
            Some("the child sends no completion frame"),
            Some(reversed),
            15,
        ),
    ] {
        if let Some(stub) = stub {
            fs::write(&sh, stub).unwrap();
        } else if code == 126 {
            fs::write(&program, b"").unwrap();
        }
        let alone = Command::new("sh")
            .env("PATH", &*dir)
            .output()
            .expect("the host starts the stub shell");
        assert_eq!(alone.status.code(), Some(code), "the stub shell's status");
        for waived in [true, false] {
            let mut run = Command::new(std::env::current_exe().unwrap());
            run.args(["--exact", case, "--nocapture"])
                .env("PATH", &*dir)
                .env_remove("TOD_BLOB_FS_ROLE")
                .env_remove("TOD_P1_WAIVED_ARMS");
            if waived {
                run.env("TOD_P1_WAIVED_ARMS", "failed-building");
            }
            let output = run.output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let arm = waiver
                .map(|reason| format!("{case}: the failed building and its cleanup: {reason}"));
            if waived && let Some(arm) = &arm {
                assert!(output.status.success(), "{stderr}");
                assert!(stderr.contains(&format!("passed over: {arm}")), "{stderr}");
                continue;
            }
            assert_eq!(output.status.code(), Some(101), "{stderr}");
            let message = if let Some(arm) = arm {
                format!("TOD_P1_WAIVED_ARMS does not list the key failed-building: {arm}")
            } else {
                "role limited: the child succeeds (exit status: 126)".to_owned()
            };
            assert!(
                stderr.contains(&message) && !stderr.contains("passed over: "),
                "{stderr}"
            );
            let left = stderr
                .lines()
                .find_map(|line| line.strip_prefix("the failed case's directory stays at "))
                .map(|quoted| PathBuf::from(quoted.trim_matches('"')))
                .expect("the failed case names the directory it leaves");
            assert!(left.starts_with(env!("CARGO_TARGET_TMPDIR")), "{left:?}");
            fs::remove_file(left.join("root/LAYOUT")).unwrap();
            fs::remove_dir(left.join("root")).unwrap();
            fs::remove_dir(&left).unwrap();
        }
        assert_eq!(
            fs::read(&ran).unwrap().len(),
            runs,
            "the stub shell ran alone and in each run of the case"
        );
    }
    dir.finish();
}

mod acceptance {
    mod p1 {
        mod repeated_payload_stored_once {
            use std::collections::BTreeSet;
            use std::fs::{self, DirBuilder, OpenOptions, Permissions};
            use std::io::{BufRead, BufReader, Read, Write};
            use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
            use std::os::unix::process::ExitStatusExt;
            use std::path::{Path, PathBuf};
            use std::process::{Child, Command, Stdio};
            use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
            use std::sync::{Arc, mpsc};
            use std::thread::{self, JoinHandle};
            use std::time::{Duration, Instant};

            use rusqlite::config::DbConfig;
            use rusqlite::{Connection, OpenFlags, params};
            use tod_blob_fs::{Durability, ErrorClass, FsBlobStore, OpenError};
            use tod_core::port_error::{PortError, PortErrorKind};
            use tod_core::ports::blob_store::BlobStore;
            use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

            use crate::engine_mutex::{self, waived_arm};
            use crate::scratch::Scratch;

            const ROLE: &str = "TOD_BLOB_FS_ROLE";
            /// The parent passes each child the path of the case's directory in this variable.
            const CASE_DIR: &str = "TOD_BLOB_FS_CASE_DIR";
            const MARKER: &str = "LAYOUT";
            const MODULE: &str = "acceptance::p1::repeated_payload_stored_once";
            const TOKEN: &str = "tod-blob-fs-protocol";
            const DEADLINE: Duration = Duration::from_secs(60);
            const MIB: usize = 1 << 20;
            /// `MODE_BITS` lists each group and other permission bit separately.
            const MODE_BITS: [u32; 6] = [0o040, 0o020, 0o010, 0o004, 0o002, 0o001];

            pub(super) fn seed() -> u64 {
                match std::env::var("TOD_SEED") {
                    Err(std::env::VarError::NotPresent) => 0,
                    Ok(text) => text.parse().expect("TOD_SEED must be a decimal u64"),
                    Err(error) => panic!("TOD_SEED is unreadable: {error}"),
                }
            }

            fn role() -> Option<String> {
                std::env::var(ROLE).ok()
            }

            struct Draws(u64);

            impl Draws {
                fn new(tag: u64) -> Self {
                    let mut draws = Self(seed() ^ tag.wrapping_mul(0xA24B_AED4_963E_E407));
                    draws.next();
                    draws
                }

                fn next(&mut self) -> u64 {
                    self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    let mut z = self.0;
                    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                    z ^ (z >> 31)
                }

                fn within(&mut self, low: usize, high: usize) -> usize {
                    let span = u64::try_from(high - low + 1).expect("a span fits u64");
                    low + usize::try_from(self.next() % span).expect("a draw fits usize")
                }

                fn bytes(&mut self, len: usize) -> Vec<u8> {
                    (0..len).map(|_| self.next().to_le_bytes()[0]).collect()
                }

                fn compartment(&mut self) -> CompartmentId {
                    let millis = self.next() % (1 << 40);
                    let scope =
                        ScopeId::mint(Timestamp::from_millis(millis), u128::from(self.next()))
                            .expect("a time under 2^40 milliseconds lies inside the id range");
                    CompartmentId::of(scope)
                }

                fn compartments<const N: usize>(&mut self) -> [CompartmentId; N] {
                    let drawn: [CompartmentId; N] = std::array::from_fn(|_| self.compartment());
                    let distinct: BTreeSet<_> = drawn.iter().collect();
                    assert_eq!(distinct.len(), N, "the drawn compartments are distinct");
                    drawn
                }

                fn shuffle<T>(&mut self, items: &mut [T]) {
                    for i in (1..items.len()).rev() {
                        items.swap(i, self.within(0, i));
                    }
                }
            }

            fn fresh_case(case: &str) -> Scratch {
                Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), case, Some(seed()))
            }

            /// The exit status of a child whose case directory resolves to no strict descendant of the
            /// scratch root.
            const OUTSIDE: i32 = 3;

            /// `child_dir` gives the case's directory the parent named, resolved, and ends the child with
            /// `OUTSIDE`, before it writes anything, where it does not resolve strictly beneath the resolved
            /// scratch root.
            fn child_dir() -> PathBuf {
                let named =
                    std::env::var_os(CASE_DIR).expect("the parent names the case's directory");
                let base = fs::canonicalize(env!("CARGO_TARGET_TMPDIR"))
                    .expect("resolve the scratch root");
                let dir = fs::canonicalize(&named).unwrap_or_else(|error| {
                    panic!("resolve the case's directory {named:?}: {error}")
                });
                if dir == base || !dir.starts_with(&base) {
                    eprintln!(
                        "the case's directory {named:?} resolves to no strict descendant of the scratch root {base:?}"
                    );
                    std::process::exit(OUTSIDE);
                }
                dir
            }

            fn made_store(dir: &Scratch, root: PathBuf, compartments: &[CompartmentId]) -> PathBuf {
                let root = dir.made_dir(root);
                dir.made_file(root.join(MARKER));
                for &compartment in compartments {
                    dir.made_database(file_of(&root, compartment));
                }
                root
            }

            fn owner_file(path: &Path, bytes: &[u8]) {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(path)
                    .expect("create an owner-only file");
                file.write_all(bytes).expect("write the fixture's bytes");
                file.set_permissions(Permissions::from_mode(0o600))
                    .expect("set 0600");
            }

            fn name_of(compartment: CompartmentId) -> String {
                let hex: String = compartment
                    .scope()
                    .to_bytes()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                format!("{hex}.db")
            }

            fn file_of(root: &Path, compartment: CompartmentId) -> PathBuf {
                root.join(name_of(compartment))
            }

            /// `create` makes a store at a root the case recorded, then records the root's device and inode.
            fn create(dir: &Scratch, root: &Path) -> FsBlobStore {
                let store = FsBlobStore::create(root, Durability::Full).expect("create a store");
                dir.made_dir(root);
                store
            }

            fn open(root: &Path) -> FsBlobStore {
                FsBlobStore::open(root).expect("open the store")
            }

            fn engine_open(path: &Path) -> Connection {
                Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                    .expect("open a compartment's file without the create flag")
            }

            /// `repaged` rewrites the closed compartment's file at `path` in pages of `page` bytes through a plain
            /// connection, with its rows, its header's numbers and its mode kept, for a case whose figures stand at
            /// that page size.
            fn repaged(path: &Path, page: i64) {
                let plain = engine_open(path);
                let mode: String = plain
                    .query_one("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
                    .expect("leave the write-ahead log");
                assert_eq!(mode, "delete", "the file leaves the write-ahead log");
                plain
                    .execute_batch(&format!("PRAGMA page_size = {page}; VACUUM;"))
                    .expect("rewrite the file's pages");
                let mode: String = plain
                    .query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0))
                    .expect("return to the write-ahead log");
                assert_eq!(mode, "wal", "the file returns to the write-ahead log");
                let found: i64 = plain
                    .query_one("PRAGMA page_size", [], |row| row.get(0))
                    .expect("read the page size back");
                assert_eq!(found, page, "the file is rewritten at {page}-byte pages");
                plain.close().expect("close the plain connection");
            }

            /// A caller of `adopt` checks the file length before its first schema load because that load
            /// deletes the adjacent log when the file holds 0 or 1 byte.
            fn assert_above_one_byte(path: &Path) {
                let len = fs::metadata(path)
                    .expect("read the compartment file's metadata")
                    .len();
                assert!(
                    len > 1,
                    "{path:?} holds {len} bytes: a caller of `adopt` checks the file's length before its first statement that loads the schema, which deletes the log beside a file of 0 or 1 bytes"
                );
            }

            type Rows = Vec<(Vec<u8>, usize)>;

            fn rows(root: &Path, compartment: CompartmentId) -> Rows {
                let connection = engine_open(&file_of(root, compartment));
                let mut statement = connection
                    .prepare("SELECT hash, length(data) FROM blob ORDER BY hash")
                    .expect("prepare the row read");
                statement
                    .query_map([], |row| {
                        let len: i64 = row.get(1)?;
                        Ok((
                            row.get(0)?,
                            usize::try_from(len).expect("a length is positive"),
                        ))
                    })
                    .expect("read the rows")
                    .collect::<Result<_, _>>()
                    .expect("read every row")
            }

            fn model_set(payloads: &[Vec<u8>]) -> BTreeSet<&Vec<u8>> {
                payloads.iter().collect()
            }

            fn model_rows<'a>(payloads: impl IntoIterator<Item = &'a Vec<u8>>) -> Rows {
                let distinct: BTreeSet<(Vec<u8>, usize)> = payloads
                    .into_iter()
                    .map(|bytes| (ContentHash::of(bytes).as_bytes().to_vec(), bytes.len()))
                    .collect();
                distinct.into_iter().collect()
            }

            #[derive(Debug, PartialEq, Eq)]
            struct Entry {
                name: String,
                len: u64,
                allocated: u64,
                content: ContentHash,
            }

            fn files(root: &Path) -> Vec<Entry> {
                let mut entries: Vec<Entry> = fs::read_dir(root)
                    .expect("read the root")
                    .map(|entry| {
                        let entry = entry.expect("read a root entry");
                        let found = fs::symlink_metadata(entry.path()).expect("stat an entry");
                        assert!(found.is_file(), "{:?} is a regular file", entry.file_name());
                        Entry {
                            name: entry.file_name().into_string().expect("a UTF-8 name"),
                            len: found.len(),
                            allocated: found.blocks() * 512,
                            content: hash_of(&fs::read(entry.path()).expect("read a root file")),
                        }
                    })
                    .collect();
                entries.sort_by(|a, b| a.name.cmp(&b.name));
                entries
            }

            fn snapshot(paths: &[PathBuf]) -> Vec<Option<(usize, ContentHash)>> {
                let read = |path: &PathBuf| match fs::symlink_metadata(path) {
                    Ok(found) if found.is_file() => {
                        let bytes = fs::read(path).expect("read a fixture file");
                        Some((bytes.len(), hash_of(&bytes)))
                    }
                    Ok(_) => panic!("{path:?} is no regular file"),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => panic!("stat {path:?}: {error}"),
                };
                paths.iter().map(read).collect()
            }

            struct Running {
                child: Child,
                what: String,
            }

            impl Running {
                fn start(case: &str, dir: &Path, role: &str, stdin: Stdio) -> Self {
                    let binary = Command::new(std::env::current_exe().expect("the test binary"));
                    Self::spawn(binary, case, dir, role, stdin).expect("start a child process")
                }

                /// The shell runs `setup` and then the test binary, so a child can start under a file size
                /// limit or a umask of its own.
                fn start_in_shell(
                    case: &str,
                    dir: &Path,
                    role: &str,
                    setup: &str,
                ) -> std::io::Result<Self> {
                    let mut shell = Command::new("sh");
                    shell
                        .arg("-c")
                        .arg(format!("{setup}; exec \"$0\" \"$@\""))
                        .arg(std::env::current_exe().expect("the test binary"));
                    Self::spawn(shell, case, dir, role, Stdio::null())
                }

                fn spawn(
                    mut command: Command,
                    case: &str,
                    dir: &Path,
                    role: &str,
                    stdin: Stdio,
                ) -> std::io::Result<Self> {
                    let child = command
                        .args(["--exact", &format!("{MODULE}::{case}"), "--nocapture"])
                        .arg("--test-threads=1")
                        .env(ROLE, role)
                        .env(CASE_DIR, dir)
                        .env("TOD_SEED", seed().to_string())
                        .stdin(stdin)
                        .stdout(Stdio::piped())
                        .stderr(Stdio::inherit())
                        .spawn()?;
                    Ok(Self {
                        child,
                        what: format!("{case}, role {role}"),
                    })
                }

                fn protocol(&mut self) -> Protocol {
                    let stdout = self.child.stdout.take().expect("the child's output pipe");
                    Protocol::new(stdout, DEADLINE)
                }

                fn wait(&mut self) -> std::process::ExitStatus {
                    let end = Instant::now() + DEADLINE;
                    loop {
                        if let Some(status) = self.child.try_wait().expect("poll a child") {
                            return status;
                        }
                        assert!(
                            Instant::now() < end,
                            "{}: the child ends within the deadline",
                            self.what
                        );
                        thread::sleep(Duration::from_millis(2));
                    }
                }

                fn succeeds(mut self) {
                    let protocol = self.protocol();
                    let status = self.wait();
                    protocol.finish(&self.what);
                    assert!(status.success(), "{}: the child succeeds", self.what);
                }
            }

            impl Drop for Running {
                fn drop(&mut self) {
                    let _ = self.child.kill();
                    let end = Instant::now() + Duration::from_secs(5);
                    while Instant::now() < end {
                        if !matches!(self.child.try_wait(), Ok(None)) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(2));
                    }
                    eprintln!("{}: the child outlived its cleanup's deadline", self.what);
                }
            }

            /// A child writes its protocol lines and the test harness's own lines, far below this bound.
            const OUTPUT_BUDGET: u64 = 64 * 1024;

            enum Output {
                Line(String),
                Overflow,
                Failed(String),
            }

            /// `Protocol` reads a child's output on a thread of its own. The thread queues lines until their
            /// bytes, delimiters included, pass `OUTPUT_BUDGET`, then queues `Overflow` and reads the rest
            /// to its end without keeping it, so the queue stays bounded and the child never blocks on a
            /// full pipe. Every wait checks one deadline before it takes the next message.
            struct Protocol {
                lines: mpsc::Receiver<Output>,
                reader: JoinHandle<()>,
                deadline: Duration,
            }

            impl Protocol {
                fn new(output: impl Read + Send + 'static, deadline: Duration) -> Self {
                    let (send, lines) = mpsc::channel();
                    let reader = thread::spawn(move || {
                        let mut output = BufReader::new(output);
                        let mut left = OUTPUT_BUDGET;
                        loop {
                            let mut line = Vec::new();
                            let message =
                                match (&mut output).take(left + 1).read_until(b'\n', &mut line) {
                                    Ok(0) => return,
                                    Ok(read) if read as u64 > left => Output::Overflow,
                                    Ok(read) => {
                                        left -= read as u64;
                                        match String::from_utf8(line) {
                                            Ok(line) => Output::Line(line),
                                            Err(error) => Output::Failed(error.to_string()),
                                        }
                                    }
                                    Err(error) => Output::Failed(error.to_string()),
                                };
                            let last = !matches!(message, Output::Line(_));
                            if send.send(message).is_err() || last {
                                drop(std::io::copy(&mut output, &mut std::io::sink()));
                                return;
                            }
                        }
                    });
                    Self {
                        lines,
                        reader,
                        deadline,
                    }
                }

                /// `next` gives the next line, or none once the pipe reached its end, and panics with
                /// `late` where the deadline passed, whether or not a message waits.
                fn next(&self, end: Instant, what: &str, late: &str) -> Option<String> {
                    let left = end.saturating_duration_since(Instant::now());
                    assert!(!left.is_zero(), "{what}: {late}");
                    match self.lines.recv_timeout(left) {
                        Ok(Output::Line(line)) => Some(line),
                        Ok(Output::Overflow) => {
                            panic!("{what}: the child's output passes {OUTPUT_BUDGET} bytes")
                        }
                        Ok(Output::Failed(error)) => {
                            panic!("{what}: the child's output fails to read: {error}")
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => panic!("{what}: {late}"),
                        Err(mpsc::RecvTimeoutError::Disconnected) => None,
                    }
                }

                fn expect(&self, word: &str, what: &str) {
                    let end = Instant::now() + self.deadline;
                    let wanted = format!("{TOKEN} {word};");
                    let late = format!("no line {word} before the deadline");
                    loop {
                        match self.next(end, what, &late) {
                            Some(line) if line.contains(&wanted) => return,
                            Some(_) => {}
                            None => panic!("{what}: the child ended before {word}"),
                        }
                    }
                }

                /// `told` returns the text after `{TOKEN} {word} ` up to the next `;` on the same line.
                fn told(&self, word: &str, what: &str) -> String {
                    let end = Instant::now() + self.deadline;
                    let wanted = format!("{TOKEN} {word} ");
                    let late = format!("no line {word} before the deadline");
                    loop {
                        let Some(line) = self.next(end, what, &late) else {
                            panic!("{what}: the child ended before {word}");
                        };
                        if let Some((_, rest)) = line.split_once(&wanted)
                            && let Some((value, _)) = rest.split_once(';')
                        {
                            return value.to_owned();
                        }
                    }
                }

                /// `frames` reads the pipe to its end in order. For each line equal to `{TOKEN} {word};\n`, it
                /// appends every matching entry of `words`.
                fn frames<'w>(&self, words: &[&'w str], what: &str) -> Vec<&'w str> {
                    let end = Instant::now() + self.deadline;
                    let late = "the child's pipe reaches its end within the deadline";
                    let mut held = Vec::new();
                    while let Some(line) = self.next(end, what, late) {
                        let is_frame = |word: &&str| line == format!("{TOKEN} {word};\n");
                        held.extend(words.iter().copied().filter(is_frame));
                    }
                    held
                }

                fn framed(&self, word: &str, what: &str) -> bool {
                    !self.frames(&[word], what).is_empty()
                }

                /// `after_first` returns true if `word` occurs in `frames` at or after the first occurrence of
                /// `first`.
                fn after_first(frames: &[&str], first: &str, word: &str) -> bool {
                    let mut run = frames.iter().skip_while(|&&held| held != first);
                    run.any(|&held| held == word)
                }

                fn finish(self, what: &str) {
                    let end = Instant::now() + self.deadline;
                    let late = "the child's pipe reaches its end within the deadline";
                    while self.next(end, what, late).is_some() {}
                    self.reader
                        .join()
                        .expect("the reader reads the pipe to its end");
                }
            }

            /// `Drained` gives its bytes and then reports, once, that its reader reached the end.
            struct Drained {
                bytes: std::io::Cursor<Vec<u8>>,
                ended: mpsc::Sender<()>,
            }

            impl Read for Drained {
                fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                    let read = self.bytes.read(buf)?;
                    if read == 0 {
                        let _ = self.ended.send(());
                    }
                    Ok(read)
                }
            }

            /// `drained` starts a protocol over `bytes` and returns once its reader has queued all of them.
            fn drained(bytes: Vec<u8>, deadline: Duration) -> Protocol {
                let (ended, end) = mpsc::channel();
                let bytes = std::io::Cursor::new(bytes);
                let protocol = Protocol::new(Drained { bytes, ended }, deadline);
                end.recv_timeout(DEADLINE)
                    .expect("the reader reaches the end of the bytes");
                protocol
            }

            fn panic_text(run: impl FnOnce()) -> String {
                let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
                    .expect_err("the wait fails");
                failed
                    .downcast_ref::<String>()
                    .cloned()
                    .expect("a formatted panic message")
            }

            #[test]
            fn a_protocol_wait_fails_at_its_deadline_with_lines_queued() {
                let what = "a put of 9 bytes killed at site 2";
                let mut queued = b"unrelated\n".repeat(200);
                queued.extend_from_slice(format!("{TOKEN} site 2;\n").as_bytes());
                let protocol = drained(queued.clone(), Duration::ZERO);
                let text = panic_text(|| protocol.expect("site 2", what));
                assert!(
                    text.contains(what) && text.contains("no line site 2 before the deadline"),
                    "{text}"
                );
                let protocol = drained(queued, Duration::ZERO);
                let text = panic_text(|| protocol.finish(what));
                assert!(
                    text.contains(what) && text.contains("reaches its end within the deadline"),
                    "{text}"
                );
            }

            #[test]
            fn a_protocol_fails_on_output_past_its_budget() {
                let budget = usize::try_from(OUTPUT_BUDGET).expect("the budget fits usize");
                let what = "a flooding child";
                let long = vec![b'x'; budget + 1];
                let mut short = b"x\n".repeat(budget);
                short.extend_from_slice(format!("{TOKEN} ready;\n").as_bytes());
                for (case, bytes) in [("one long line", long), ("many short lines", short)] {
                    let protocol = drained(bytes.clone(), DEADLINE);
                    let text = panic_text(|| protocol.expect("ready", what));
                    assert!(
                        text.contains(&format!("passes {OUTPUT_BUDGET} bytes")),
                        "{case}: {text}"
                    );
                    let protocol = drained(bytes, DEADLINE);
                    let text = panic_text(|| protocol.finish(what));
                    assert!(
                        text.contains(&format!("passes {OUTPUT_BUDGET} bytes")),
                        "{case}: {text}"
                    );
                }
                let mut fits = b"x\n".repeat(budget / 4);
                fits.extend_from_slice(format!("{TOKEN} ready;\n").as_bytes());
                drained(fits.clone(), DEADLINE).expect("ready", what);
                drained(fits, DEADLINE).finish(what);

                for (output, complete) in [
                    (format!("diagnostic: expected {TOKEN} done;\n"), false),
                    (format!("{TOKEN} done; trailing text\n"), false),
                    (format!("{TOKEN} done;"), false),
                    (format!("other output\n{TOKEN} done;\n"), true),
                ] {
                    let pipe = drained(output.as_bytes().to_vec(), DEADLINE);
                    assert_eq!(pipe.framed("done", what), complete, "{output:?}");
                }
                let order = format!("{TOKEN} done;\n{TOKEN} started;\n");
                let pipe = drained(order.into_bytes(), DEADLINE);
                assert_eq!(pipe.frames(&["started", "done"], what), ["done", "started"]);
                let twice = format!("{TOKEN} done;\n{TOKEN} started;\n{TOKEN} done;\n");
                let pipe = drained(twice.into_bytes(), DEADLINE);
                let held = pipe.frames(&["started", "done"], what);
                assert_eq!(held, ["done", "started", "done"]);
                for (held, complete) in [
                    (&[][..], false),
                    (&["started"][..], false),
                    (&["done", "started"][..], false),
                    (&["started", "done"][..], true),
                    (&["done", "started", "done"][..], true),
                ] {
                    let after = Protocol::after_first(held, "started", "done");
                    assert_eq!(after, complete, "{held:?}");
                }

                let mut malformed = b"x\xff\n".to_vec();
                malformed.extend_from_slice(format!("{TOKEN} ready;\n").as_bytes());
                let protocol = drained(malformed, DEADLINE);
                let text = panic_text(|| protocol.expect("ready", what));
                assert!(text.contains("the child's output fails to read"), "{text}");
            }

            fn report(word: &str) {
                let mut out = std::io::stdout().lock();
                writeln!(out, "\n{TOKEN} {word};").expect("write a protocol line");
                out.flush().expect("flush a protocol line");
            }

            fn block() -> ! {
                let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                std::process::exit(3)
            }

            fn page_size(file: &[u8]) -> usize {
                match u16::from_be_bytes([file[16], file[17]]) {
                    1 => 65_536,
                    size => usize::from(size),
                }
            }

            fn hash_of(bytes: &[u8]) -> ContentHash {
                ContentHash::of(bytes)
            }

            /// A text names no path when it holds neither the case's directory nor that directory's name.
            fn assert_no_path(text: &str, dir: &Path) {
                let name = dir.file_name().expect("a name").to_string_lossy();
                assert!(
                    !text.contains(&*dir.to_string_lossy()) && !text.contains(&*name),
                    "the text names no path: {text}"
                );
            }

            fn kind(result: Result<impl std::fmt::Debug, PortError>) -> PortErrorKind {
                result.expect_err("the call fails").kind()
            }

            struct Schedule {
                compartments: [CompartmentId; 3],
                payloads: Vec<Vec<u8>>,
                first: Vec<(usize, usize)>,
                repeats: Vec<(usize, usize)>,
                /// `fresh` has a length no scheduled payload has, so its put after the repeats writes a row.
                fresh: Vec<u8>,
            }

            impl Schedule {
                fn draw() -> Self {
                    let mut draws = Draws::new(1);
                    let compartments = draws.compartments::<3>();
                    let count = draws.within(4, 12);
                    let payloads: Vec<Vec<u8>> = (0..count)
                        .map(|i| {
                            let class = if i < 4 { i } else { draws.within(0, 3) };
                            let len = match class {
                                0 => 0,
                                1 => 1,
                                2 => draws.within(4032, 4160),
                                _ => draws.within(65_536, 131_072),
                            };
                            draws.bytes(len)
                        })
                        .collect();
                    let places: Vec<usize> = (0..count)
                        .map(|i| match i {
                            0 => 2,
                            2 => 0,
                            3 => 1,
                            _ => draws.within(0, 2),
                        })
                        .collect();
                    let mut first = Vec::new();
                    for (payload, &place) in places.iter().enumerate() {
                        if place != 1 {
                            first.push((0, payload));
                        }
                        if place != 0 {
                            first.push((1, payload));
                        }
                    }
                    draws.shuffle(&mut first);
                    let mut repeats = Vec::new();
                    for &pair in &first {
                        for _ in 0..draws.within(1, 5) {
                            repeats.push(pair);
                        }
                    }
                    draws.shuffle(&mut repeats);
                    let fresh_len = draws.within(16, 64);
                    let fresh = draws.bytes(fresh_len);
                    Self {
                        compartments,
                        payloads,
                        first,
                        repeats,
                        fresh,
                    }
                }

                fn put(&self, store: &FsBlobStore, (at, payload): (usize, usize)) {
                    let bytes = &self.payloads[payload];
                    assert_eq!(
                        store.put(self.compartments[at], bytes),
                        Ok(hash_of(bytes)),
                        "a put returns the hash of the exact bytes"
                    );
                }

                fn expected_rows(&self, at: usize) -> Rows {
                    model_rows(
                        self.first
                            .iter()
                            .filter(|&&(place, _)| place == at)
                            .map(|&(_, payload)| &self.payloads[payload]),
                    )
                }

                fn check_reads(&self, store: &FsBlobStore, root: &Path) {
                    for at in 0..2 {
                        let mut absent = 0;
                        for (payload, bytes) in self.payloads.iter().enumerate() {
                            let found = store.get(self.compartments[at], &hash_of(bytes));
                            let shared = self.first.iter().any(|&(place, other)| {
                                place == at && self.payloads[other] == *bytes
                            });
                            absent += usize::from(!shared);
                            let expected = shared.then(|| bytes.clone());
                            assert_eq!(
                                found,
                                Ok(expected),
                                "payload {payload} in compartment {at}: the exact bytes, or none for a hash the compartment never took"
                            );
                        }
                        assert!(absent > 0, "compartment {at} lacks a hash the other holds");
                    }
                    let untouched = self.compartments[2];
                    for bytes in &self.payloads {
                        assert_eq!(store.get(untouched, &hash_of(bytes)), Ok(None));
                    }
                    assert!(
                        !file_of(root, untouched).exists(),
                        "a get on a compartment with no put leaves no file"
                    );
                }
            }

            #[test]
            fn repeats_write_nothing() {
                let schedule = Schedule::draw();
                if role().as_deref() == Some("first") {
                    let store = open(&child_dir().join("root"));
                    for &pair in &schedule.first {
                        schedule.put(&store, pair);
                    }
                    return;
                }
                let dir = fresh_case("repeats_write_nothing");
                let root = made_store(&dir, dir.join("root"), &schedule.compartments);
                drop(create(&dir, &root));
                Running::start("repeats_write_nothing", &dir, "first", Stdio::null()).succeeds();
                for at in 0..2 {
                    assert_eq!(
                        rows(&root, schedule.compartments[at]),
                        schedule.expected_rows(at),
                        "after the first puts, compartment {at} holds one row for each distinct payload"
                    );
                }
                schedule.check_reads(&open(&root), &root);
                let before = files(&root);
                let mut names: Vec<String> = schedule.compartments[..2]
                    .iter()
                    .map(|&compartment| name_of(compartment))
                    .collect();
                names.push(MARKER.to_owned());
                names.sort();
                let found: Vec<&str> = before.iter().map(|entry| entry.name.as_str()).collect();
                assert_eq!(
                    found, names,
                    "the root holds the marker and one file for each compartment"
                );
                let (mut payload_bytes, mut row_count) = (0, 0);
                for at in 0..2 {
                    for (_, len) in schedule.expected_rows(at) {
                        payload_bytes += len as u64;
                        row_count += 1;
                    }
                }
                let allocated: u64 = before.iter().map(|entry| entry.allocated).sum();
                let bound = payload_bytes + 2048 * row_count + 16_384 * 2 + 4096;
                assert!(
                    allocated <= bound,
                    "{allocated} allocated bytes stay within {bound}"
                );
                let half = schedule.repeats.len() / 2;
                let log_bytes = || -> u64 {
                    schedule.compartments[..2]
                        .iter()
                        .map(|&compartment| {
                            let log = &engine_files(&file_of(&root, compartment))[1];
                            match fs::symlink_metadata(log) {
                                Ok(found) if found.is_file() => found.len(),
                                Ok(_) => panic!("the log {log:?} is no regular file"),
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
                                Err(error) => panic!("measure the log {log:?}: {error}"),
                            }
                        })
                        .sum()
                };
                {
                    let store = open(&root);
                    for &pair in &schedule.repeats[..half] {
                        schedule.put(&store, pair);
                    }
                    assert_eq!(
                        log_bytes(),
                        0,
                        "with the handle open, the repeats left no frame in a compartment's log"
                    );
                }
                {
                    let store = open(&root);
                    for &pair in &schedule.repeats[half..] {
                        schedule.put(&store, pair);
                    }
                    schedule.check_reads(&store, &root);
                    assert_eq!(
                        log_bytes(),
                        0,
                        "with the handle open, the repeats left no frame in a compartment's log"
                    );
                }
                for at in 0..2 {
                    assert_eq!(
                        rows(&root, schedule.compartments[at]),
                        schedule.expected_rows(at)
                    );
                }
                assert_eq!(
                    files(&root),
                    before,
                    "the repeats change no byte of any file"
                );
                {
                    let store = open(&root);
                    assert_eq!(
                        store.put(schedule.compartments[0], &schedule.fresh),
                        Ok(hash_of(&schedule.fresh))
                    );
                    assert!(
                        log_bytes() > 0,
                        "the control: a put of new bytes leaves frames in the open handle's log"
                    );
                }
                eprintln!("repeats_write_nothing: {allocated} of {bound} allocated bytes");
                dir.finish();
            }

            #[test]
            fn a_repeat_is_the_stores_knowledge() {
                let mut draws = Draws::new(2);
                let [home] = draws.compartments::<1>();
                let len = draws.within(1, 5000);
                let bytes = draws.bytes(len);
                let hash = hash_of(&bytes);
                let dir = fresh_case("a_repeat_is_the_stores_knowledge");
                let root = made_store(&dir, dir.join("root"), &[home]);
                {
                    let store = create(&dir, &root);
                    assert_eq!(store.put(home, &bytes), Ok(hash));
                    let deleted = engine_open(&file_of(&root, home))
                        .execute("DELETE FROM blob WHERE hash = ?1", [&hash.as_bytes()[..]])
                        .expect("delete the row through the case's own connection");
                    assert_eq!(deleted, 1, "the case deletes the payload's row");
                    assert_eq!(
                        store.put(home, &bytes),
                        Ok(hash),
                        "the same handle puts again"
                    );
                }
                assert_eq!(open(&root).get(home, &hash), Ok(Some(bytes.clone())));
                assert_eq!(
                    rows(&root, home),
                    model_rows([&bytes]),
                    "one row for the hash"
                );
                dir.finish();
            }

            #[test]
            fn a_flipped_byte_is_refused_and_repaired() {
                let mut draws = Draws::new(3);
                let [home] = draws.compartments::<1>();
                let count = draws.within(1, 3);
                let others: Vec<Vec<u8>> = (0..count)
                    .map(|_| {
                        let len = draws.within(0, 9000);
                        draws.bytes(len)
                    })
                    .collect();
                let len = draws.within(200, 900);
                let target = draws.bytes(len);
                let offset = draws.within(0, len - 1);
                let mask = u8::try_from(draws.within(1, 255)).expect("a mask fits a byte");
                let hash = hash_of(&target);
                let empty = Vec::new();
                let tiny = draws.bytes(1);
                let large_len = draws.within(65_536, 131_072);
                let large = draws.bytes(large_len);
                let changed = |bytes: &[u8], at: usize| {
                    let mut bytes = bytes.to_vec();
                    bytes[at] ^= mask;
                    bytes
                };
                let replaced: [(&str, &Vec<u8>, Vec<u8>); 9] = [
                    ("one byte under the hash of no bytes", &empty, vec![mask]),
                    (
                        "another payload under the hash of no bytes",
                        &empty,
                        target.clone(),
                    ),
                    (
                        "another byte for a payload of one byte",
                        &tiny,
                        changed(&tiny, 0),
                    ),
                    ("no bytes for a payload of one byte", &tiny, Vec::new()),
                    (
                        "a large payload's first byte changed",
                        &large,
                        changed(&large, 0),
                    ),
                    (
                        "a large payload's last byte changed",
                        &large,
                        changed(&large, large_len - 1),
                    ),
                    (
                        "a large payload cut by its last byte",
                        &large,
                        large[..large_len - 1].to_vec(),
                    ),
                    (
                        "a large payload cut to its first byte",
                        &large,
                        large[..1].to_vec(),
                    ),
                    ("no bytes for a large payload", &large, Vec::new()),
                ];
                let dir = fresh_case("a_flipped_byte_is_refused_and_repaired");
                let root = made_store(&dir, dir.join("root"), &[home]);
                {
                    let store = create(&dir, &root);
                    for bytes in others.iter().chain([&target]) {
                        assert_eq!(store.put(home, bytes), Ok(hash_of(bytes)));
                    }
                }
                let path = file_of(&root, home);
                repaged(&path, 1024);
                let mut file = fs::read(&path).expect("read the closed compartment file");
                let found: Vec<usize> = file
                    .windows(target.len())
                    .enumerate()
                    .filter(|(_, window)| *window == target.as_slice())
                    .map(|(at, _)| at)
                    .collect();
                assert_eq!(
                    found.len(),
                    1,
                    "the payload stands once, whole, in the file"
                );
                file[found[0] + offset] ^= mask;
                fs::write(&path, &file).expect("write the flipped byte");
                let store = open(&root);
                let refused = store
                    .get(home, &hash)
                    .expect_err("a row whose bytes do not match the hash gives no bytes");
                assert_eq!(
                    refused.kind(),
                    PortErrorKind::Refused,
                    "a row whose bytes do not match the hash is refused"
                );
                assert_no_path(refused.detail(), &dir);
                assert_eq!(store.fault(), None, "a refused row quarantines nothing");
                let mut flipped = target.clone();
                flipped[offset] ^= mask;
                let kept: Vec<u8> = engine_open(&path)
                    .query_row(
                        "SELECT data FROM blob WHERE hash = ?1",
                        [&hash.as_bytes()[..]],
                        |row| row.get(0),
                    )
                    .expect("the refused row stays");
                assert_eq!(
                    kept, flipped,
                    "the refusal leaves the damaged bytes as they were"
                );
                assert_eq!(
                    store.put(home, &target),
                    Ok(hash),
                    "the put repairs the row"
                );
                assert_eq!(store.get(home, &hash), Ok(Some(target.clone())));
                drop(store);
                let store = open(&root);
                for bytes in others.iter().chain([&target]) {
                    assert_eq!(store.get(home, &hash_of(bytes)), Ok(Some(bytes.clone())));
                }
                drop(store);
                assert_eq!(
                    rows(&root, home),
                    model_rows(others.iter().chain([&target]))
                );
                {
                    let store = open(&root);
                    for bytes in [&empty, &tiny, &large] {
                        assert_eq!(store.put(home, bytes), Ok(hash_of(bytes)));
                    }
                }
                for (what, payload, stored) in &replaced {
                    let key = hash_of(payload);
                    let updated = engine_open(&path)
                        .execute(
                            "UPDATE blob SET data = ?2 WHERE hash = ?1",
                            params![&key.as_bytes()[..], stored],
                        )
                        .expect("replace the row's bytes through the case's own connection");
                    assert_eq!(updated, 1, "{what}: the case replaces one row's bytes");
                    let store = open(&root);
                    assert_eq!(
                        kind(store.get(home, &key)),
                        PortErrorKind::Refused,
                        "{what}: the row is refused"
                    );
                    let kept: Vec<u8> = engine_open(&path)
                        .query_row(
                            "SELECT data FROM blob WHERE hash = ?1",
                            [&key.as_bytes()[..]],
                            |row| row.get(0),
                        )
                        .expect("the refused row stays");
                    assert_eq!(
                        &kept, stored,
                        "{what}: the refusal leaves the row as it was"
                    );
                    assert_eq!(
                        store.put(home, payload),
                        Ok(key),
                        "{what}: the put repairs the row"
                    );
                    assert_eq!(
                        store.get(home, &key),
                        Ok(Some((*payload).clone())),
                        "{what}"
                    );
                    drop(store);
                    assert_eq!(
                        open(&root).get(home, &key),
                        Ok(Some((*payload).clone())),
                        "{what}: a fresh handle reads the repaired row"
                    );
                }
                assert_eq!(
                    rows(&root, home),
                    model_rows(others.iter().chain([&target, &empty, &tiny, &large]))
                );
                dir.finish();
            }

            #[test]
            fn a_flipped_byte_on_the_stores_512_byte_pages_is_refused_and_repaired() {
                let mut draws = Draws::new(19);
                let [home] = draws.compartments::<1>();
                let len = draws.within(200, 400);
                let target = draws.bytes(len);
                let offset = draws.within(0, len - 1);
                let mask = u8::try_from(draws.within(1, 255)).expect("a mask fits a byte");
                let hash = hash_of(&target);
                let large_len = draws.within(1_024, 9_000);
                let large = draws.bytes(large_len);
                let key = hash_of(&large);
                let dir = fresh_case("a_flipped_byte_on_the_stores_512_byte_pages");
                let root = made_store(&dir, dir.join("root"), &[home]);
                {
                    let store = create(&dir, &root);
                    for bytes in [&target, &large] {
                        assert_eq!(store.put(home, bytes), Ok(hash_of(bytes)));
                    }
                }
                let path = file_of(&root, home);
                let mut file = fs::read(&path).expect("read the closed compartment file");
                assert_eq!(
                    u16::from_be_bytes([file[16], file[17]]),
                    512,
                    "the store builds the file at 512-byte pages"
                );
                let found: Vec<usize> = file
                    .windows(target.len())
                    .enumerate()
                    .filter(|(_, window)| *window == target.as_slice())
                    .map(|(at, _)| at)
                    .collect();
                assert_eq!(
                    found.len(),
                    1,
                    "the payload of {len} bytes stands once, whole, on its row's page"
                );
                file[found[0] + offset] ^= mask;
                fs::write(&path, &file).expect("write the flipped byte");
                let store = open(&root);
                let refused = store
                    .get(home, &hash)
                    .expect_err("a row whose bytes do not match the hash gives no bytes");
                assert_eq!(
                    refused.kind(),
                    PortErrorKind::Refused,
                    "a row whose bytes do not match the hash is refused"
                );
                assert_no_path(refused.detail(), &dir);
                assert_eq!(store.fault(), None, "a refused row quarantines nothing");
                let mut flipped = target.clone();
                flipped[offset] ^= mask;
                let kept = |key: &ContentHash| -> Vec<u8> {
                    engine_open(&path)
                        .query_row(
                            "SELECT data FROM blob WHERE hash = ?1",
                            [&key.as_bytes()[..]],
                            |row| row.get(0),
                        )
                        .expect("the refused row stays")
                };
                assert_eq!(
                    kept(&hash),
                    flipped,
                    "the refusal leaves the damaged bytes as they were"
                );
                assert_eq!(
                    store.put(home, &target),
                    Ok(hash),
                    "the put repairs the row"
                );
                assert_eq!(store.get(home, &hash), Ok(Some(target.clone())));
                drop(store);
                let mut changed = large.clone();
                changed[large_len - 1] ^= mask;
                let updated = engine_open(&path)
                    .execute(
                        "UPDATE blob SET data = ?2 WHERE hash = ?1",
                        params![&key.as_bytes()[..], &changed],
                    )
                    .expect("replace the row's bytes through the case's own connection");
                assert_eq!(updated, 1, "the case replaces one row's bytes");
                let store = open(&root);
                assert_eq!(
                    kind(store.get(home, &key)),
                    PortErrorKind::Refused,
                    "a payload of {large_len} bytes whose last byte changed on a continued page is refused"
                );
                assert_eq!(
                    kept(&key),
                    changed,
                    "the refusal leaves the continued pages as they were"
                );
                assert_eq!(store.put(home, &large), Ok(key), "the put repairs the row");
                assert_eq!(store.get(home, &key), Ok(Some(large.clone())));
                drop(store);
                let store = open(&root);
                for bytes in [&target, &large] {
                    assert_eq!(
                        store.get(home, &hash_of(bytes)),
                        Ok(Some(bytes.clone())),
                        "a fresh handle reads each repaired row"
                    );
                }
                drop(store);
                assert_eq!(rows(&root, home), model_rows([&target, &large]));
                let empty = Vec::new();
                let tiny = draws.bytes(1);
                let len = draws.within(65_536, 131_072);
                let long = draws.bytes(len);
                let mut first = long.clone();
                first[0] ^= mask;
                let mut last = long.clone();
                last[len - 1] ^= mask;
                let store = open(&root);
                for bytes in [&empty, &tiny, &long] {
                    assert_eq!(store.put(home, bytes), Ok(hash_of(bytes)));
                }
                drop(store);
                for (original, damaged) in [
                    (&empty, &[mask][..]),
                    (&empty, target.as_slice()),
                    (&tiny, &[tiny[0] ^ mask][..]),
                    (&tiny, &[][..]),
                    (&long, first.as_slice()),
                    (&long, last.as_slice()),
                    (&long, &long[..len - 1]),
                    (&long, &long[..1]),
                    (&long, &[][..]),
                ] {
                    let key = hash_of(original);
                    assert_eq!(
                        engine_open(&path)
                            .execute(
                                "UPDATE blob SET data = ?2 WHERE hash = ?1",
                                params![&key.as_bytes()[..], damaged],
                            )
                            .expect("replace the payload"),
                        1
                    );
                    let store = open(&root);
                    assert_eq!(kind(store.get(home, &key)), PortErrorKind::Refused);
                    assert_eq!(kept(&key), damaged);
                    assert_eq!(store.put(home, original), Ok(key));
                    assert_eq!(store.get(home, &key), Ok(Some(original.clone())));
                    drop(store);
                    assert_eq!(open(&root).get(home, &key), Ok(Some(original.clone())));
                }
                assert_eq!(
                    rows(&root, home),
                    model_rows([&target, &large, &empty, &tiny, &long])
                );
                dir.finish();
            }

            struct KillPlan {
                home: CompartmentId,
                warm: Vec<u8>,
                activations: Vec<(usize, Vec<u8>)>,
            }

            const SITES: [usize; 3] = [1, 2, 3];

            fn kill_plan() -> KillPlan {
                let mut draws = Draws::new(4);
                let [home] = draws.compartments::<1>();
                let len = draws.within(16, 64);
                let warm = draws.bytes(len);
                let small = draws.within(100, 900);
                let mut activations = Vec::new();
                for len in [small, MIB] {
                    for site in SITES {
                        activations.push((site, draws.bytes(len)));
                    }
                }
                KillPlan {
                    home,
                    warm,
                    activations,
                }
            }

            fn killed_child(root: &Path, plan: &KillPlan, index: usize) -> ! {
                let (site, bytes) = &plan.activations[index];
                let site = *site;
                let store = open(root);
                let mut connection = engine_open(&file_of(root, plan.home));
                if bytes.len() == MIB {
                    connection
                        .execute_batch("PRAGMA cache_size = 4")
                        .expect("shrink the page cache");
                }
                let armed = Arc::new(AtomicBool::new(false));
                let commit_armed = Arc::clone(&armed);
                connection
                    .commit_hook(Some(move || {
                        if site == 1 && commit_armed.load(Ordering::SeqCst) {
                            report("site 1");
                            block();
                        }
                        false
                    }))
                    .expect("install the commit hook");
                let log_armed = Arc::clone(&armed);
                connection
                    .wal_hook(Some(move |_: &mut rusqlite::hooks::Wal, _| {
                        if site == 2 && log_armed.load(Ordering::SeqCst) {
                            report("site 2");
                            block();
                        }
                        Ok(())
                    }))
                    .expect("install the log hook");
                store
                    .adopt(plan.home, connection)
                    .expect("adopt the hooked connection");
                armed.store(true, Ordering::SeqCst);
                let put = store.put(plan.home, bytes);
                armed.store(false, Ordering::SeqCst);
                assert_eq!(put, Ok(hash_of(bytes)), "the planned put succeeds");
                if site == 3 {
                    report("site 3");
                    block();
                }
                std::process::exit(0)
            }

            #[test]
            fn a_kill_leaves_a_payload_whole_or_absent() {
                const CASE: &str = "a_kill_leaves_a_payload_whole_or_absent";
                let plan = kill_plan();
                if let Some(role) = role() {
                    let index = role.strip_prefix("kill:").expect("a kill role");
                    let root = child_dir().join("root");
                    killed_child(&root, &plan, index.parse().expect("an activation index"));
                }
                let dir = fresh_case(CASE);
                let root = made_store(&dir, dir.join("root"), &[plan.home]);
                assert_eq!(
                    create(&dir, &root).put(plan.home, &plan.warm),
                    Ok(hash_of(&plan.warm))
                );
                let mut held = vec![plan.warm.clone()];
                let mut log_name = file_of(&root, plan.home).into_os_string();
                log_name.push("-wal");
                let log = PathBuf::from(log_name);
                let (mut reached, mut killed, mut reopened, mut checked) = (0, 0, 0, 0);
                for (index, (site, bytes)) in plan.activations.iter().enumerate() {
                    let what = format!("a put of {} bytes killed at site {site}", bytes.len());
                    let hash = hash_of(bytes);
                    let mut running =
                        Running::start(CASE, &dir, &format!("kill:{index}"), Stdio::piped());
                    running.what = format!("{}, {what}", running.what);
                    let protocol = running.protocol();
                    protocol.expect(&format!("site {site}"), &what);
                    reached += 1;
                    running.child.kill().expect("kill the child");
                    let status = running.wait();
                    assert_eq!(
                        status.signal(),
                        Some(9),
                        "{what}: the child died of signal 9"
                    );
                    protocol.finish(&running.what);
                    killed += 1;
                    let log_len = fs::metadata(&log).map_or(0, |found| found.len());
                    if *site == 1 && bytes.len() == MIB {
                        assert!(
                            log_len >= (MIB / 2) as u64,
                            "{what}: the transaction spilled {log_len} bytes into the log"
                        );
                    }
                    let store = open(&root);
                    reopened += 1;
                    for earlier in model_set(&held) {
                        assert_eq!(
                            store.get(plan.home, &hash_of(earlier)),
                            Ok(Some(earlier.clone())),
                            "{what}: an earlier acknowledged payload reads back whole"
                        );
                    }
                    let expected = (*site != 1).then(|| bytes.clone());
                    assert_eq!(
                        store.get(plan.home, &hash),
                        Ok(expected),
                        "{what}: the payload is whole or absent"
                    );
                    drop(store);
                    if *site != 1 {
                        held.push(bytes.clone());
                    }
                    assert_eq!(
                        rows(&root, plan.home),
                        model_rows(&held),
                        "{what}: the rows"
                    );
                    let store = open(&root);
                    assert_eq!(store.put(plan.home, bytes), Ok(hash), "{what}: a put again");
                    held.push(bytes.clone());
                    for earlier in model_set(&held) {
                        assert_eq!(
                            store.get(plan.home, &hash_of(earlier)),
                            Ok(Some(earlier.clone())),
                            "{what}: every acknowledged payload reads back whole after the retry"
                        );
                    }
                    drop(store);
                    assert_eq!(
                        rows(&root, plan.home),
                        model_rows(&held),
                        "{what}: the rows"
                    );
                    checked += 1;
                    eprintln!("{what}: the log held {log_len} bytes after the kill");
                }
                let planned = SITES.len() * 2;
                assert_eq!(
                    (reached, killed, reopened, checked),
                    (planned, planned, planned, planned)
                );
                dir.finish();
            }

            #[test]
            fn a_first_put_after_a_kill_rests_on_rows_that_the_image_holds() {
                const CASE: &str = "a_first_put_after_a_kill_rests_on_rows_that_the_image_holds";
                /// The case reads a file of at most `FILE` bytes whole, a cell of at most `CELL` bytes and
                /// fewer than `ROWS` rows. Its file holds two payloads, the longer of at most 900 bytes.
                const FILE: u64 = 1 << 20;
                const CELL: i32 = 1 << 16;
                const ROWS: usize = 16;
                let mut draws = Draws::new(18);
                let [home] = draws.compartments::<1>();
                let len = draws.within(16, 64);
                let warm = draws.bytes(len);
                let len = draws.within(100, 900);
                let plan = KillPlan {
                    home,
                    warm,
                    activations: vec![(2, draws.bytes(len))],
                };
                if role().as_deref() == Some("first-use") {
                    killed_child(&child_dir().join("root"), &plan, 0);
                }
                let dir = fresh_case(CASE);
                let root = made_store(&dir, dir.join("root"), &[plan.home]);
                assert_eq!(
                    create(&dir, &root).put(plan.home, &plan.warm),
                    Ok(hash_of(&plan.warm))
                );
                let path = file_of(&root, plan.home);
                let mut log_name = path.clone().into_os_string();
                log_name.push("-wal");
                let log = PathBuf::from(log_name);
                let log_len = || match fs::symlink_metadata(&log) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    found => {
                        let found = found.expect("read the log's entry");
                        assert!(found.is_file(), "the log is a regular file");
                        Some(found.len())
                    }
                };
                let cut = log_len().unwrap_or(0);
                assert_eq!(cut, 0, "the creating handle's close left no log");
                let bytes = &plan.activations[0].1;
                let mut running = Running::start(CASE, &dir, "first-use", Stdio::piped());
                let protocol = running.protocol();
                protocol.expect("site 2", "the child's put behind its commit's frames");
                running.child.kill().expect("kill the child");
                let status = running.wait();
                assert_eq!(status.signal(), Some(9), "the child died of signal 9");
                protocol.finish(&running.what);
                assert!(
                    log_len().is_some_and(|len| len > cut),
                    "the log holds the child's frames"
                );
                let store = open(&root);
                assert_eq!(
                    store.put(plan.home, bytes),
                    Ok(hash_of(bytes)),
                    "the put again"
                );
                assert_eq!(log_len(), Some(0), "the log holds no byte");
                let image = dir.owner_dir(dir.join("image"));
                let copy = dir.made_database(file_of(&image, plan.home));
                let file = fs::File::open(&path).expect("open the compartment's file");
                let entry = file.metadata().expect("read the open file's entry");
                let len = entry.len();
                assert!(
                    entry.is_file() && len <= FILE,
                    "{path:?} holds {len} bytes: the case reads a regular file of at most {FILE} bytes"
                );
                let mut kept = Vec::new();
                file.take(FILE)
                    .read_to_end(&mut kept)
                    .expect("read the compartment's file");
                owner_file(&copy, &kept);
                let mut copy_log = copy.clone().into_os_string();
                copy_log.push("-wal");
                owner_file(Path::new(&copy_log), &[]);
                let engine = engine_open(&copy);
                engine
                    .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, CELL)
                    .expect("set the reader's length limit");
                let check: String = engine
                    .query_row("PRAGMA integrity_check", [], |row| row.get(0))
                    .expect("check the image");
                assert_eq!(check, "ok", "the image is whole");
                let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = [&plan.warm, bytes]
                    .into_iter()
                    .map(|payload| (hash_of(payload).as_bytes().to_vec(), payload.clone()))
                    .collect();
                pairs.sort();
                let mut read = engine
                    .prepare(&format!(
                        "SELECT hash, data FROM blob ORDER BY hash LIMIT {ROWS}"
                    ))
                    .expect("prepare the image's read");
                let found: Vec<(Vec<u8>, Vec<u8>)> = read
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                    .expect("read the image")
                    .collect::<Result<_, _>>()
                    .expect("read every row of the image");
                assert!(found.len() < ROWS, "the image holds {ROWS} rows or more");
                assert_eq!(found, pairs, "the image holds each payload under its hash");
                drop(read);
                drop(engine);
                drop(store);
                dir.finish();
            }

            /// The batch of the kill case holds a stored payload, three new ones and the first of them again.
            struct BatchPlan {
                home: CompartmentId,
                warm: Vec<u8>,
                activations: Vec<(usize, [Vec<u8>; 3])>,
            }

            /// Cut 0 stands behind the second new row, cut 1 at the commit hook, cut 2 behind the commit's
            /// frames and cut 3 behind the return.
            const CUTS: [usize; 4] = [0, 1, 2, 3];

            /// The larger size reaches the log ahead of the commit on a page cache of 4 pages.
            const HALF_MIB: usize = MIB / 2;

            fn batch_plan() -> BatchPlan {
                let mut draws = Draws::new(17);
                let [home] = draws.compartments::<1>();
                let len = draws.within(16, 64);
                let warm = draws.bytes(len);
                let small = draws.within(100, 900);
                let mut activations = Vec::new();
                for len in [small, HALF_MIB] {
                    for cut in CUTS {
                        activations.push((cut, std::array::from_fn(|_| draws.bytes(len))));
                    }
                }
                BatchPlan {
                    home,
                    warm,
                    activations,
                }
            }

            fn batch_of<'a>(warm: &'a [u8], new: &'a [Vec<u8>; 3]) -> [&'a [u8]; 5] {
                [warm, &new[0], &new[1], &new[2], &new[0]]
            }

            fn batch_hashes(batch: &[&[u8]]) -> Vec<ContentHash> {
                batch.iter().map(|bytes| hash_of(bytes)).collect()
            }

            /// `regular_len` examines the directory entry at `path` itself and returns the file length for a regular
            /// file or 0 for a missing entry.
            fn regular_len(path: &Path) -> u64 {
                match fs::symlink_metadata(path) {
                    Ok(found) if found.is_file() => found.len(),
                    Ok(_) => panic!("{path:?} is no regular file"),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
                    Err(error) => panic!("measure {path:?}: {error}"),
                }
            }

            fn killed_batch(root: &Path, plan: &BatchPlan, index: usize) -> ! {
                let (cut, new) = &plan.activations[index];
                let cut = *cut;
                let store = open(root);
                let mut connection = engine_open(&file_of(root, plan.home));
                if new[0].len() == HALF_MIB {
                    connection
                        .execute_batch("PRAGMA cache_size = 4")
                        .expect("shrink the page cache");
                }
                let armed = Arc::new(AtomicBool::new(false));
                let row_armed = Arc::clone(&armed);
                let mut inserted = 0;
                connection
                    .update_hook(Some(
                        move |action: rusqlite::hooks::Action, _: &str, table: &str, _| {
                            let insert = action == rusqlite::hooks::Action::SQLITE_INSERT;
                            if cut == 0
                                && row_armed.load(Ordering::SeqCst)
                                && insert
                                && table == "blob"
                            {
                                inserted += 1;
                                if inserted == 2 {
                                    report("cut 0");
                                    block();
                                }
                            }
                        },
                    ))
                    .expect("install the update hook");
                let commit_armed = Arc::clone(&armed);
                connection
                    .commit_hook(Some(move || {
                        if cut == 1 && commit_armed.load(Ordering::SeqCst) {
                            report("cut 1");
                            block();
                        }
                        false
                    }))
                    .expect("install the commit hook");
                // An installed log hook replaces the engine's automatic checkpoint, so cut 2 alone installs one.
                if cut == 2 {
                    let log_armed = Arc::clone(&armed);
                    connection
                        .wal_hook(Some(move |_: &mut rusqlite::hooks::Wal, _| {
                            if log_armed.load(Ordering::SeqCst) {
                                report("cut 2");
                                block();
                            }
                            Ok(())
                        }))
                        .expect("install the log hook");
                }
                let passes: [Arc<AtomicU64>; 3] = Default::default();
                let (counted, pass_armed) = (passes.clone(), Arc::clone(&armed));
                connection
                    .authorizer(Some(move |context: rusqlite::hooks::AuthContext<'_>| {
                        if let rusqlite::hooks::AuthAction::Pragma {
                            pragma_name,
                            pragma_value: Some(mode),
                        } = context.action
                            && pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                            && pass_armed.load(Ordering::SeqCst)
                            && let Some(place) = ["NOOP", "FULL", "TRUNCATE"]
                                .iter()
                                .position(|name| mode.eq_ignore_ascii_case(name))
                        {
                            counted[place].fetch_add(1, Ordering::SeqCst);
                        }
                        rusqlite::hooks::Authorization::Allow
                    }))
                    .expect("install the authorizer");
                store
                    .adopt(plan.home, connection)
                    .expect("adopt the hooked connection");
                let batch = batch_of(&plan.warm, new);
                armed.store(true, Ordering::SeqCst);
                let put = store.put_batch(plan.home, &batch);
                armed.store(false, Ordering::SeqCst);
                assert_eq!(put, Ok(batch_hashes(&batch)), "the planned batch succeeds");
                if cut == 3 {
                    let [noop, full, truncate] =
                        passes.each_ref().map(|count| count.load(Ordering::SeqCst));
                    report(&format!(
                        "passes noop={noop} full={full} truncate={truncate}"
                    ));
                    report("cut 3");
                    block();
                }
                std::process::exit(0)
            }

            #[test]
            fn a_kill_leaves_a_batchs_new_payloads_all_stored_or_none() {
                const CASE: &str = "a_kill_leaves_a_batchs_new_payloads_all_stored_or_none";
                let plan = batch_plan();
                if let Some(role) = role() {
                    let index = role.strip_prefix("kill:").expect("a kill role");
                    let root = child_dir().join("root");
                    killed_batch(&root, &plan, index.parse().expect("an activation index"));
                }
                let dir = fresh_case(CASE);
                let root = made_store(&dir, dir.join("root"), &[plan.home]);
                assert_eq!(
                    create(&dir, &root).put(plan.home, &plan.warm),
                    Ok(hash_of(&plan.warm))
                );
                let mut held = vec![plan.warm.clone()];
                let main = file_of(&root, plan.home);
                let mut log_name = main.clone().into_os_string();
                log_name.push("-wal");
                let log = PathBuf::from(log_name);
                let (mut reached, mut killed, mut reopened, mut checked) = (0, 0, 0, 0);
                for (index, (cut, new)) in plan.activations.iter().enumerate() {
                    let len = new[0].len();
                    let what =
                        format!("a batch of three new payloads of {len} bytes killed at cut {cut}");
                    assert_eq!(
                        regular_len(&log),
                        0,
                        "{what}: the child starts with no frame in the log"
                    );
                    let main_before = regular_len(&main);
                    assert!(
                        main_before > 0,
                        "{what}: the compartment's file stands ahead of the child"
                    );
                    let mut running =
                        Running::start(CASE, &dir, &format!("kill:{index}"), Stdio::piped());
                    running.what = format!("{}, {what}", running.what);
                    let protocol = running.protocol();
                    let passes = (*cut == 3).then(|| protocol.told("passes", &what));
                    protocol.expect(&format!("cut {cut}"), &what);
                    reached += 1;
                    running.child.kill().expect("kill the child");
                    let status = running.wait();
                    assert_eq!(
                        status.signal(),
                        Some(9),
                        "{what}: the child died of signal 9"
                    );
                    protocol.finish(&running.what);
                    killed += 1;
                    let log_len = regular_len(&log);
                    if *cut < 2 && len == HALF_MIB {
                        assert!(
                            log_len >= HALF_MIB as u64,
                            "{what}: the transaction wrote {log_len} bytes into the log"
                        );
                    }
                    if *cut == 3 && len == HALF_MIB {
                        let grown = regular_len(&main)
                            .checked_sub(main_before)
                            .expect("the compartment's file keeps its length behind the kill");
                        assert!(
                            grown >= 3 * HALF_MIB as u64,
                            "{what}: the automatic checkpoint behind the commit grew the compartment's file by \
                             {grown} bytes"
                        );
                        assert_eq!(
                            passes.as_deref(),
                            Some("noop=1 full=0 truncate=0"),
                            "{what}: behind its commit the batch read the log once on the child's connection and \
                             prepared neither a full nor a truncating pass, so the copy that grew the file is the \
                             engine's automatic checkpoint, which the adopted connection keeps"
                        );
                    }
                    if *cut == 3 && len != HALF_MIB {
                        assert_eq!(
                            passes.as_deref(),
                            Some("noop=0 full=0 truncate=0"),
                            "{what}: under the byte gate the batch prepared no checkpoint statement on the child's \
                             connection"
                        );
                    }
                    let store = open(&root);
                    reopened += 1;
                    for earlier in model_set(&held) {
                        assert_eq!(
                            store.get(plan.home, &hash_of(earlier)),
                            Ok(Some(earlier.clone())),
                            "{what}: an earlier acknowledged payload reads back whole"
                        );
                    }
                    let committed = *cut >= 2;
                    for bytes in new {
                        assert_eq!(
                            store.get(plan.home, &hash_of(bytes)),
                            Ok(committed.then(|| bytes.clone())),
                            "{what}: the new payloads are all stored or none"
                        );
                    }
                    if committed {
                        held.extend(new.iter().cloned());
                    }
                    assert_eq!(
                        rows(&root, plan.home),
                        model_rows(&held),
                        "{what}: the rows"
                    );
                    let batch = batch_of(&plan.warm, new);
                    assert_eq!(
                        store.put_batch(plan.home, &batch),
                        Ok(batch_hashes(&batch)),
                        "{what}: the batch again on the same handle, beside the killed writer's log"
                    );
                    held.extend(new.iter().cloned());
                    for earlier in model_set(&held) {
                        assert_eq!(
                            store.get(plan.home, &hash_of(earlier)),
                            Ok(Some(earlier.clone())),
                            "{what}: every acknowledged payload reads back whole after the retry"
                        );
                    }
                    assert_eq!(
                        rows(&root, plan.home),
                        model_rows(&held),
                        "{what}: the rows beside the open handle"
                    );
                    drop(store);
                    checked += 1;
                    eprintln!("{what}: the log held {log_len} bytes after the kill");
                }
                assert_eq!(
                    regular_len(&log),
                    0,
                    "the last handle's close leaves no frame in the log"
                );
                let store = open(&root);
                for earlier in model_set(&held) {
                    assert_eq!(
                        store.get(plan.home, &hash_of(earlier)),
                        Ok(Some(earlier.clone())),
                        "every acknowledged payload reads back whole behind the last close"
                    );
                }
                drop(store);
                assert_eq!(
                    rows(&root, plan.home),
                    model_rows(&held),
                    "the rows behind the last close"
                );
                let planned = CUTS.len() * 2;
                assert_eq!(
                    (reached, killed, reopened, checked),
                    (planned, planned, planned, planned)
                );
                dir.finish();
            }

            fn tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>, u32)> {
                let mut entries = Vec::new();
                let mut pending = vec![root.to_path_buf()];
                while let Some(path) = pending.pop() {
                    let found = match fs::symlink_metadata(&path) {
                        Ok(found) => found,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(error) => panic!("stat {path:?}: {error}"),
                    };
                    let mode = found.permissions().mode();
                    if found.is_dir() {
                        for entry in fs::read_dir(&path).expect("read a fixture directory") {
                            pending.push(entry.expect("read a directory entry").path());
                        }
                        entries.push((path, None, mode));
                    } else {
                        let bytes = fs::read(&path).expect("read a fixture file");
                        entries.push((path.clone(), Some(bytes), mode));
                    }
                }
                entries.sort();
                entries
            }

            #[test]
            fn refused_roots() {
                let unmarked_name = name_of(Draws::new(5).compartment());
                let dir = fresh_case("refused_roots");
                let made = made_store(&dir, dir.join("made"), &[]);
                drop(create(&dir, &made));
                let marker = fs::read(made.join(MARKER)).expect("read the created marker");
                assert_eq!(
                    marker,
                    b"tod-blob-fs\nlayout 1\nhash blake3\ndurability full\n"
                );
                let root_with = |name: &str, marker: Option<&[u8]>| {
                    let root = dir.owner_dir(dir.join(name));
                    if let Some(bytes) = marker {
                        owner_file(&dir.made_file(root.join(MARKER)), bytes);
                    }
                    root
                };
                let mut fixtures = vec![(dir.join("missing"), OpenError::NotDirectory)];
                owner_file(&dir.made_file(dir.join("file")), b"no directory");
                fixtures.push((dir.join("file"), OpenError::NotDirectory));
                assert_eq!(
                    FsBlobStore::open(&dir.join("file").join("under")).map(|_| ()),
                    Err(OpenError::NotDirectory),
                    "a path under a regular file"
                );
                fixtures.push((root_with("empty", None), OpenError::NoMarker));
                let unmarked = root_with("unmarked", None);
                owner_file(&dir.made_file(unmarked.join(&unmarked_name)), b"rows");
                fixtures.push((unmarked, OpenError::NoMarker));
                let layout_2 = b"tod-blob-fs\nlayout 2\nhash blake3\ndurability full\n";
                fixtures.push((
                    root_with("layout_2", Some(layout_2)),
                    OpenError::MarkerLayout { found: 2 },
                ));
                let sha256 = b"tod-blob-fs\nlayout 1\nhash sha256\ndurability full\n";
                fixtures.push((root_with("sha256", Some(sha256)), OpenError::HashName));
                for len in 0..marker.len() {
                    let root = root_with(&format!("prefix_{len}"), Some(&marker[..len]));
                    fixtures.push((root, OpenError::Marker));
                }
                let unparsed: [(&str, &[u8], OpenError); 25] = [
                    (
                        "suffixed",
                        b"tod-blob-fsx\nlayout 1\nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "layout_01",
                        b"tod-blob-fs\nlayout 01\nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "layout_plus",
                        b"tod-blob-fs\nlayout +1\nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "layout_2_junk",
                        b"tod-blob-fs\nlayout 2\njunk",
                        OpenError::MarkerLayout { found: 2 },
                    ),
                    (
                        "durability_word",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability some\n",
                        OpenError::Marker,
                    ),
                    (
                        "trailing_line",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability full\nmore\n",
                        OpenError::Marker,
                    ),
                    (
                        "no_newline",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability full",
                        OpenError::Marker,
                    ),
                    (
                        "layout_0",
                        b"tod-blob-fs\nlayout 0\nhash blake3\ndurability full\n",
                        OpenError::MarkerLayout { found: 0 },
                    ),
                    (
                        "layout_plus_2",
                        b"tod-blob-fs\nlayout +2\nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "layout_largest",
                        b"tod-blob-fs\nlayout 18446744073709551615\nhash blake3\ndurability full\n",
                        OpenError::MarkerLayout { found: u64::MAX },
                    ),
                    (
                        "layout_past_largest",
                        b"tod-blob-fs\nlayout 18446744073709551616\nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "hash_suffixed",
                        b"tod-blob-fs\nlayout 1\nhash blake3x\ndurability full\n",
                        OpenError::HashName,
                    ),
                    (
                        "hash_upper_case",
                        b"tod-blob-fs\nlayout 1\nhash BLAKE3\ndurability full\n",
                        OpenError::HashName,
                    ),
                    (
                        "hash_no_utf8",
                        b"tod-blob-fs\nlayout 1\nhash blake3\xff\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "durability_suffixed",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability fullx\n",
                        OpenError::Marker,
                    ),
                    (
                        "durability_upper_case",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability FULL\n",
                        OpenError::Marker,
                    ),
                    (
                        "nosync_suffixed",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability nosyncx\n",
                        OpenError::Marker,
                    ),
                    (
                        "nosync_trailing_line",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability nosync\nmore\n",
                        OpenError::Marker,
                    ),
                    (
                        "nosync_trailing_newline",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability nosync\n\n",
                        OpenError::Marker,
                    ),
                    (
                        "carriage_returns",
                        b"tod-blob-fs\r\nlayout 1\r\nhash blake3\r\ndurability full\r\n",
                        OpenError::Marker,
                    ),
                    (
                        "first_line_trailing_space",
                        b"tod-blob-fs \nlayout 1\nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "layout_trailing_space",
                        b"tod-blob-fs\nlayout 1 \nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "layout_two_spaces",
                        b"tod-blob-fs\nlayout  1\nhash blake3\ndurability full\n",
                        OpenError::Marker,
                    ),
                    (
                        "hash_two_spaces",
                        b"tod-blob-fs\nlayout 1\nhash  blake3\ndurability full\n",
                        OpenError::HashName,
                    ),
                    (
                        "durability_trailing_tab",
                        b"tod-blob-fs\nlayout 1\nhash blake3\ndurability full\t\n",
                        OpenError::Marker,
                    ),
                ];
                for (name, bytes, reason) in unparsed {
                    fixtures.push((root_with(name, Some(bytes)), reason));
                }
                let marker_dir = root_with("marker_dir", None);
                dir.owner_dir(marker_dir.join(MARKER));
                fixtures.push((marker_dir, OpenError::Marker));
                for (name, root_mode, marker_mode) in [
                    ("group_root", 0o750, 0o600),
                    ("other_root", 0o701, 0o600),
                    ("group_marker", 0o700, 0o640),
                    ("other_marker", 0o700, 0o604),
                ] {
                    let root = root_with(name, Some(&marker));
                    fs::set_permissions(root.join(MARKER), Permissions::from_mode(marker_mode))
                        .expect("set the marker's mode");
                    fs::set_permissions(&root, Permissions::from_mode(root_mode))
                        .expect("set the root's mode");
                    fixtures.push((root, OpenError::ModeBits));
                }
                for bit in MODE_BITS {
                    let root = root_with(&format!("root_bit_{bit:03o}"), Some(&marker));
                    fs::set_permissions(&root, Permissions::from_mode(0o700 | bit))
                        .expect("set the root's mode");
                    fixtures.push((root, OpenError::ModeBits));
                    let root = root_with(&format!("marker_bit_{bit:03o}"), Some(&marker));
                    fs::set_permissions(root.join(MARKER), Permissions::from_mode(0o600 | bit))
                        .expect("set the marker's mode");
                    fixtures.push((root, OpenError::ModeBits));
                }
                let bit_no_marker = root_with("root_bit_no_marker", None);
                fs::set_permissions(&bit_no_marker, Permissions::from_mode(0o710))
                    .expect("set the root's mode");
                fixtures.push((bit_no_marker, OpenError::ModeBits));
                let bit_unparsed = root_with("marker_bit_unparsed", Some(b"x"));
                fs::set_permissions(bit_unparsed.join(MARKER), Permissions::from_mode(0o640))
                    .expect("set the marker's mode");
                fixtures.push((bit_unparsed, OpenError::ModeBits));
                let private_only = root_with("private_marker_only", None);
                owner_file(&dir.made_file(private_only.join(".new-LAYOUT")), &marker);
                fixtures.push((private_only.clone(), OpenError::NoMarker));
                let linked_marker = root_with("marker_link", None);
                std::os::unix::fs::symlink(
                    made.join(MARKER),
                    dir.made_file(linked_marker.join(MARKER)),
                )
                .expect("link the marker's name to a valid marker");
                fixtures.push((linked_marker, OpenError::Marker));
                for (root, reason) in fixtures {
                    let before = tree(&root);
                    assert_eq!(
                        FsBlobStore::open(&root).map(|_| ()),
                        Err(reason),
                        "{root:?}"
                    );
                    assert_eq!(tree(&root), before, "a refusal leaves {root:?} unchanged");
                }
                assert_eq!(open(&made).durability(), Durability::Full);
                assert_eq!(
                    FsBlobStore::create(&private_only, Durability::Full).map(|_| ()),
                    Err(OpenError::PathExists),
                    "a root that holds the marker's private name is no empty directory"
                );
                let nosync = made_store(&dir, dir.join("nosync"), &[]);
                let created = FsBlobStore::create(&nosync, Durability::NoSync)
                    .expect("create a NoSync store");
                dir.made_dir(&nosync);
                assert_eq!(
                    created.durability(),
                    Durability::NoSync,
                    "the handle that create returns has the mode create was given"
                );
                drop(created);
                assert_eq!(
                    fs::read(nosync.join(MARKER)).expect("read the NoSync marker"),
                    b"tod-blob-fs\nlayout 1\nhash blake3\ndurability nosync\n"
                );
                assert_eq!(open(&nosync).durability(), Durability::NoSync);
                for (parent, code) in [("absent", 2), ("file", 20)] {
                    assert_eq!(
                        FsBlobStore::create(&dir.join(parent).join("root"), Durability::Full)
                            .map(|_| ()),
                        Err(OpenError::Failed {
                            step: "make the root",
                            class: ErrorClass::Io,
                            code,
                        }),
                        "create under {parent}"
                    );
                }
                assert!(
                    !dir.join("absent").exists(),
                    "a failed create makes no parent"
                );
                let full = root_with("full", Some(b"x"));
                assert_eq!(
                    FsBlobStore::create(&full, Durability::Full).map(|_| ()),
                    Err(OpenError::PathExists)
                );
                let other = root_with("other", None);
                owner_file(&dir.made_file(other.join("note")), b"x");
                let before = tree(&other);
                assert_eq!(
                    FsBlobStore::create(&other, Durability::Full).map(|_| ()),
                    Err(OpenError::PathExists)
                );
                assert_eq!(
                    tree(&other),
                    before,
                    "a refused create leaves the directory as it was"
                );
                // The seed runs use the usual umask, 022, under which the new directory holds group and
                // other bits that `create` narrows to 0700. The assertion below checks that the directory
                // holds at least one group or other bit before `create`, so a umask that takes them all fails
                // the case where it would show no narrowing (the second delta round's C7).
                let given = made_store(&dir, dir.join("given"), &[]);
                DirBuilder::new()
                    .mode(0o755)
                    .create(&given)
                    .expect("make an empty directory");
                let given_dir = fs::symlink_metadata(&given).expect("read the new directory");
                assert!(
                    given_dir.is_dir() && given_dir.mode() & 0o700 == 0o700,
                    "the process's umask keeps the owner's bits of the new directory"
                );
                assert_ne!(
                    given_dir.mode() & 0o077,
                    0,
                    "the new directory holds a group or other bit for create to narrow"
                );
                drop(FsBlobStore::create(&given, Durability::NoSync).expect("create in it"));
                dir.made_dir(&given);
                let mode = fs::metadata(&given)
                    .expect("stat the root")
                    .permissions()
                    .mode();
                assert_eq!(
                    mode & 0o777,
                    0o700,
                    "create sets the given directory's mode"
                );
                assert_eq!(open(&given).durability(), Durability::NoSync);
                let link = dir.made_file(dir.join("link"));
                std::os::unix::fs::symlink(&made, &link).expect("link to a valid root");
                let made_before = tree(&made);
                let mut slashed = link.clone().into_os_string();
                slashed.push("/");
                for path in [link.clone(), PathBuf::from(&slashed)] {
                    assert_eq!(
                        FsBlobStore::open(&path).map(|_| ()),
                        Err(OpenError::NotDirectory),
                        "{path:?}"
                    );
                }
                let empty_target = root_with("empty_target", None);
                let empty_link = dir.made_file(dir.join("empty_link"));
                std::os::unix::fs::symlink(&empty_target, &empty_link)
                    .expect("link to an empty directory");
                let mut slashed = empty_link.into_os_string();
                slashed.push("/");
                assert_eq!(
                    FsBlobStore::create(Path::new(&slashed), Durability::Full).map(|_| ()),
                    Err(OpenError::PathExists)
                );
                assert_eq!(
                    tree(&empty_target),
                    vec![(empty_target.clone(), None, 0o40700)]
                );
                assert_eq!(tree(&made), made_before, "the link's target is unchanged");
                let mut made_slashed = made.clone().into_os_string();
                made_slashed.push("/");
                assert_eq!(
                    open(Path::new(&made_slashed)).durability(),
                    Durability::Full
                );
                dir.finish();
            }

            fn engine_files(path: &Path) -> Vec<PathBuf> {
                ["", "-wal", "-shm", "-journal"]
                    .iter()
                    .map(|suffix| {
                        let mut name = path.as_os_str().to_owned();
                        name.push(suffix);
                        PathBuf::from(name)
                    })
                    .collect()
            }

            #[test]
            fn refused_compartment_files() {
                const TOD_APPLICATION_ID: i64 = 0x546F_6442;
                let mut draws = Draws::new(6);
                let [home, working, other] = draws.compartments::<3>();
                let random_len = draws.within(2, 8192);
                let random = draws.bytes(random_len);
                let short_cut = draws.within(2, 23);
                let long_draw = draws.next();
                let foreign = loop {
                    let id = i64::from(draws.next() as u32 as i32);
                    if id != 0 && id != TOD_APPLICATION_ID {
                        break id;
                    }
                };
                let raised = i64::try_from(draws.within(2, 1000)).expect("a layout fits i64");
                let len = draws.within(1, 3000);
                let payload = draws.bytes(len);
                let hash = hash_of(&payload);
                let dir = fresh_case("refused_compartment_files");
                let scratch = made_store(&dir, dir.join("scratch"), &[home, other]);
                {
                    let store = create(&dir, &scratch);
                    for compartment in [home, other] {
                        assert_eq!(store.put(compartment, &payload), Ok(hash));
                    }
                }
                let base =
                    fs::read(file_of(&scratch, home)).expect("read a closed compartment file");
                let page = page_size(&base) as u64;
                let long_cut = 24 + usize::try_from(long_draw % (page - 24)).expect("a cut fits");
                let edited = |name: &str, sql: &str| {
                    let path = dir.made_database(dir.join(name));
                    owner_file(&path, &base);
                    Connection::open(&path)
                        .and_then(|connection| connection.execute_batch(sql))
                        .expect("edit a copy of the compartment file");
                    fs::read(&path).expect("read the edited copy")
                };
                let near = |at: usize| {
                    let mut bytes = home.scope().to_bytes();
                    bytes[at] ^= 1;
                    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                    format!("UPDATE meta SET compartment = X'{hex}';")
                };
                let foreign_path = dir.made_database(dir.join("foreign.db"));
                Connection::open(&foreign_path)
                    .and_then(|connection| {
                        connection.execute_batch(&format!(
                            "PRAGMA application_id = {foreign}; CREATE TABLE t (x BLOB);"
                        ))
                    })
                    .expect("make another application's database");
                let mut damaged_foreign = edited(
                    "damaged_foreign.db",
                    &format!("PRAGMA application_id = {foreign}; PRAGMA user_version = 0;"),
                );
                damaged_foreign[100] = 0xff;
                let fixtures = [
                    (
                        "a foreign application id and a damaged schema page",
                        damaged_foreign,
                        OpenError::Damaged { code: 11 },
                    ),
                    (
                        "zero bytes",
                        Vec::new(),
                        OpenError::ApplicationId { found: 0 },
                    ),
                    ("random bytes", random, OpenError::Damaged { code: 26 }),
                    (
                        "a short cut",
                        base[..short_cut].to_vec(),
                        OpenError::Damaged { code: 26 },
                    ),
                    (
                        "a long cut",
                        base[..long_cut].to_vec(),
                        OpenError::Damaged { code: 11 },
                    ),
                    (
                        "a cut of 2 bytes",
                        base[..2].to_vec(),
                        OpenError::Damaged { code: 26 },
                    ),
                    (
                        "a cut of 23 bytes",
                        base[..23].to_vec(),
                        OpenError::Damaged { code: 26 },
                    ),
                    (
                        "a cut of 24 bytes",
                        base[..24].to_vec(),
                        OpenError::Damaged { code: 11 },
                    ),
                    (
                        "a cut of one page less a byte",
                        base[..page_size(&base) - 1].to_vec(),
                        OpenError::Damaged { code: 11 },
                    ),
                    (
                        "another application's database",
                        fs::read(&foreign_path).expect("read the foreign database"),
                        OpenError::ApplicationId { found: foreign },
                    ),
                    (
                        "an application id one above the store's",
                        edited(
                            "id_above.db",
                            &format!("PRAGMA application_id = {};", TOD_APPLICATION_ID + 1),
                        ),
                        OpenError::ApplicationId {
                            found: TOD_APPLICATION_ID + 1,
                        },
                    ),
                    (
                        "an application id one below the store's",
                        edited(
                            "id_below.db",
                            &format!("PRAGMA application_id = {};", TOD_APPLICATION_ID - 1),
                        ),
                        OpenError::ApplicationId {
                            found: TOD_APPLICATION_ID - 1,
                        },
                    ),
                    (
                        "an application id that differs in a high bit",
                        edited(
                            "id_high.db",
                            &format!(
                                "PRAGMA application_id = {};",
                                TOD_APPLICATION_ID ^ 0x4000_0000
                            ),
                        ),
                        OpenError::ApplicationId {
                            found: TOD_APPLICATION_ID ^ 0x4000_0000,
                        },
                    ),
                    (
                        "the store's application id with its sign changed",
                        edited(
                            "id_negative.db",
                            &format!("PRAGMA application_id = {};", -TOD_APPLICATION_ID),
                        ),
                        OpenError::ApplicationId {
                            found: -TOD_APPLICATION_ID,
                        },
                    ),
                    (
                        "user_version 0",
                        edited("v0.db", "PRAGMA user_version = 0;"),
                        OpenError::NoLayout,
                    ),
                    (
                        "a raised layout",
                        edited("raised.db", &format!("PRAGMA user_version = {raised};")),
                        OpenError::NewerLayout { found: raised },
                    ),
                    (
                        "a negative user_version",
                        edited("negative.db", "PRAGMA user_version = -1;"),
                        OpenError::NoLayout,
                    ),
                    (
                        "layout 2",
                        edited("layout_2.db", "PRAGMA user_version = 2;"),
                        OpenError::NewerLayout { found: 2 },
                    ),
                    (
                        "the largest user_version",
                        edited("largest.db", "PRAGMA user_version = 2147483647;"),
                        OpenError::NewerLayout {
                            found: 2_147_483_647,
                        },
                    ),
                    (
                        "the journal mode DELETE",
                        edited("delete.db", "PRAGMA journal_mode = DELETE;"),
                        OpenError::JournalMode,
                    ),
                    (
                        "a dropped blob table",
                        edited("blob.db", "DROP TABLE blob;"),
                        OpenError::Schema,
                    ),
                    (
                        "a dropped meta table",
                        edited("meta.db", "DROP TABLE meta;"),
                        OpenError::Schema,
                    ),
                    (
                        "an added trigger",
                        edited(
                            "trigger.db",
                            "CREATE TRIGGER kept AFTER INSERT ON blob BEGIN SELECT 1; END;",
                        ),
                        OpenError::Schema,
                    ),
                    (
                        "the tables analyzed",
                        edited("analyze.db", "ANALYZE;"),
                        OpenError::Schema,
                    ),
                    (
                        "a changed CHECK",
                        edited(
                            "check.db",
                            "DROP TABLE blob; CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 33), data BLOB NOT NULL) STRICT;",
                        ),
                        OpenError::Schema,
                    ),
                    (
                        "a table text past the cell bound",
                        edited(
                            "padded.db",
                            &format!("CREATE TABLE pad (x /* {} */);", "p".repeat(4096)),
                        ),
                        OpenError::Schema,
                    ),
                    (
                        "the meta row deleted",
                        edited("row.db", "DELETE FROM meta;"),
                        OpenError::Meta,
                    ),
                    (
                        "another compartment's file",
                        fs::read(file_of(&scratch, other)).expect("read the other file"),
                        OpenError::Meta,
                    ),
                    (
                        "a meta row that differs in the id's first byte",
                        edited("near_first.db", &near(0)),
                        OpenError::Meta,
                    ),
                    (
                        "a meta row that differs in the id's last byte",
                        edited("near_last.db", &near(15)),
                        OpenError::Meta,
                    ),
                    (
                        "user_version 0 and the journal mode DELETE",
                        edited(
                            "v0_delete.db",
                            "PRAGMA user_version = 0; PRAGMA journal_mode = DELETE;",
                        ),
                        OpenError::NoLayout,
                    ),
                    (
                        "a raised layout and the journal mode DELETE",
                        edited(
                            "raised_delete.db",
                            &format!(
                                "PRAGMA user_version = {raised}; PRAGMA journal_mode = DELETE;"
                            ),
                        ),
                        OpenError::NewerLayout { found: raised },
                    ),
                    (
                        "the journal mode DELETE and a dropped meta table",
                        edited(
                            "delete_meta.db",
                            "PRAGMA journal_mode = DELETE; DROP TABLE meta;",
                        ),
                        OpenError::JournalMode,
                    ),
                    (
                        "a dropped blob table and the meta row deleted",
                        edited("blob_row.db", "DROP TABLE blob; DELETE FROM meta;"),
                        OpenError::Schema,
                    ),
                ];
                let root = made_store(&dir, dir.join("root"), &[working, home]);
                let store = create(&dir, &root);
                assert_eq!(store.put(working, &payload), Ok(hash));
                let path = file_of(&root, home);
                let names = engine_files(&path);
                let listing = || {
                    let mut names: Vec<_> = fs::read_dir(&root)
                        .expect("read the root")
                        .map(|entry| entry.expect("a root entry").file_name())
                        .collect();
                    names.sort();
                    names
                };
                let retried = open(&root);
                let check_peer =
                    |peer: &FsBlobStore,
                     what: &str,
                     reason: &str,
                     before: &[Option<(usize, ContentHash)>]| {
                        for refused in [
                            peer.get(home, &hash).map(|_| ()),
                            peer.put(home, &payload).map(|_| ()),
                        ] {
                            let refused = refused.expect_err("the peer refuses the fixture");
                            assert_eq!(refused.kind(), PortErrorKind::Refused, "{what}: {refused}");
                            assert!(refused.detail().contains(reason), "{what}: {refused}");
                        }
                        assert_eq!(
                            snapshot(&names),
                            before,
                            "{what}: the peer leaves the files unchanged"
                        );
                    };
                assert_eq!(
                    retried.get(working, &hash),
                    Ok(Some(payload.clone())),
                    "the handle holds another compartment's connection ahead of the refusals"
                );
                for (what, bytes, reason) in fixtures {
                    owner_file(&path, &bytes);
                    let before = snapshot(&names);
                    let listed = listing();
                    assert_eq!(
                        store.adopt(home, engine_open(&path)),
                        Err(reason.clone()),
                        "{what}: adopt gives the exact reason"
                    );
                    assert_eq!(
                        listing(),
                        listed,
                        "{what}: a refused adopt lists what it found"
                    );
                    let refused = store
                        .get(home, &hash)
                        .expect_err("a refused file gives no bytes");
                    assert_eq!(refused.kind(), PortErrorKind::Refused, "{what}");
                    assert!(
                        refused.detail().contains(&format!("{reason:?}")),
                        "{what}: {refused}"
                    );
                    assert_eq!(
                        listing(),
                        listed,
                        "{what}: a refused get lists what it found"
                    );
                    let case_name = dir
                        .file_name()
                        .expect("a name")
                        .to_string_lossy()
                        .into_owned();
                    assert!(
                        !refused.detail().contains(&*root.to_string_lossy())
                            && !refused.detail().contains(&case_name),
                        "{what}: the detail names no path: {refused}"
                    );
                    assert_eq!(
                        kind(store.put(home, &payload)),
                        PortErrorKind::Refused,
                        "{what}: a put into the refused file is refused"
                    );
                    assert_eq!(
                        snapshot(&names),
                        before,
                        "{what}: the file's bytes are unchanged"
                    );
                    assert_eq!(listing(), listed, "{what}: the root lists what it listed");
                    check_peer(&retried, what, &format!("{reason:?}"), &before);
                    assert_eq!(
                        listing(),
                        listed,
                        "{what}: the peer leaves the root listing unchanged"
                    );
                    let more = what.as_bytes();
                    assert_eq!(
                        store.put(working, more),
                        Ok(hash_of(more)),
                        "{what}: B works"
                    );
                    assert_eq!(store.get(working, &hash_of(more)), Ok(Some(more.to_vec())));
                    fs::remove_file(&path).expect("remove the fixture");
                }
                let rollback = edited("rollback.db", "PRAGMA journal_mode = DELETE;");
                for mode in ["truncate", "persist", "memory", "off"] {
                    owner_file(&path, &rollback);
                    let connection = engine_open(&path);
                    let set: String = connection
                        .query_row(&format!("PRAGMA journal_mode = {mode}"), [], |row| {
                            row.get(0)
                        })
                        .expect("set the connection's journal mode");
                    assert_eq!(set, mode, "the connection runs in the journal mode {mode}");
                    assert_eq!(
                        store.adopt(home, connection),
                        Err(OpenError::JournalMode),
                        "the journal mode {mode}"
                    );
                    for name in &names {
                        if name.exists() {
                            fs::remove_file(name).expect("remove the fixture");
                        }
                    }
                }
                let [log, shm, journal] = [&names[1], &names[2], &names[3]];
                owner_file(&path, &base);
                {
                    let writer = engine_open(&path);
                    writer
                        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                        .expect("keep the log at the writer's close");
                    writer
                        .execute_batch("PRAGMA user_version = 2")
                        .expect("commit a newer layout into the log");
                }
                let held = || snapshot(&[path.clone(), log.clone()]);
                let before = held();
                assert!(
                    before[0].is_some() && before[1].is_some_and(|(len, _)| len > 0),
                    "the file stands and the log holds the newer layout's frames"
                );
                assert_eq!(
                    store.adopt(home, engine_open(&path)),
                    Err(OpenError::NewerLayout { found: 2 })
                );
                assert!(
                    held() == before,
                    "a refused adopt leaves the file and its log"
                );
                assert_eq!(kind(store.get(home, &hash)), PortErrorKind::Refused);
                assert!(
                    held() == before,
                    "a refused get leaves the file and its log"
                );
                assert_eq!(kind(store.put(home, &payload)), PortErrorKind::Refused);
                assert!(
                    held() == before,
                    "a refused put leaves the file and its log"
                );
                for name in &names {
                    if name.exists() {
                        fs::remove_file(name).expect("remove the fixture");
                    }
                }
                for cut in [0, 1] {
                    owner_file(&path, &base);
                    {
                        let writer = engine_open(&path);
                        writer
                            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                            .expect("keep the log at the writer's close");
                        writer
                            .execute_batch("PRAGMA user_version = 2")
                            .expect("commit a newer layout into the log");
                    }
                    OpenOptions::new()
                        .write(true)
                        .open(&path)
                        .and_then(|file| file.set_len(cut))
                        .expect("cut the compartment's file");
                    let before = held();
                    assert!(
                        before[0].is_some() && before[1].is_some_and(|(len, _)| len > 0),
                        "{cut} bytes: the file stands and the log holds committed frames"
                    );
                    assert_eq!(
                        store.adopt(home, engine_open(&path)),
                        Err(OpenError::ApplicationId { found: 0 }),
                        "{cut} bytes and a log: adopt gives the exact reason"
                    );
                    assert!(
                        held() == before,
                        "{cut} bytes: a refused adopt leaves the file and its log"
                    );
                    for name in &names {
                        if name.exists() {
                            fs::remove_file(name).expect("remove the fixture");
                        }
                    }
                }
                owner_file(&path, &base);
                {
                    let writer = engine_open(&path);
                    writer
                        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                        .expect("keep the log at the writer's close");
                    writer
                        .execute_batch("PRAGMA user_version = 2")
                        .expect("commit a newer layout into the log");
                }
                let frames = fs::read(log).expect("read the log");
                assert!(!frames.is_empty(), "the log holds committed frames");
                let sparse = 1_u64 << 41;
                let grown = OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .and_then(|file| file.set_len(sparse));
                if let Err(error) = grown {
                    assert_eq!(
                        error.kind(),
                        std::io::ErrorKind::FileTooLarge,
                        "the file system refuses a sparse file of 2^41 bytes, so the case asserts that refusal alone: {error}"
                    );
                    waived_arm!(
                        "length",
                        "acceptance::p1::repeated_payload_stored_once::refused_compartment_files: a compartment file of 2^41 bytes is refused with its length: the host refuses a file of that length"
                    );
                } else {
                    let long = OpenError::Length { found: sparse };
                    assert_eq!(
                        store.adopt(home, engine_open(&path)),
                        Err(long.clone()),
                        "2^41 bytes and a log: adopt gives the exact reason"
                    );
                    for refused in [
                        store.get(home, &hash).map(|_| ()),
                        store.put(home, &payload).map(|_| ()),
                    ] {
                        let refused = refused.expect_err("a file of 2^41 bytes is refused");
                        assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
                        assert!(refused.detail().contains(&format!("{long:?}")), "{refused}");
                    }
                    assert_eq!(
                        fs::read(log).expect("read the log"),
                        frames,
                        "2^41 bytes: the refusals leave the log's bytes"
                    );
                    assert_eq!(
                        fs::symlink_metadata(&path).expect("stat the file").len(),
                        sparse,
                        "2^41 bytes: the refusals leave the file's length"
                    );
                }
                for name in &names {
                    if name.exists() {
                        fs::remove_file(name).expect("remove the fixture");
                    }
                }
                type Planted<'a> = (&'a str, &'a [(&'a PathBuf, u32, &'a [u8])], &'a str);
                let planted: [Planted<'_>; 11] = [
                    (
                        "one byte and a log",
                        &[(&path, 0o600, b"x"), (log, 0o600, b"frames")],
                        "ApplicationId",
                    ),
                    (
                        "a group bit on the file",
                        &[(&path, 0o640, &base)],
                        "ModeBits",
                    ),
                    (
                        "an other bit on the file",
                        &[(&path, 0o604, &base)],
                        "ModeBits",
                    ),
                    (
                        "a group bit on the log",
                        &[(&path, 0o600, &base), (log, 0o640, b"")],
                        "ModeBits",
                    ),
                    (
                        "a hot journal",
                        &[(&path, 0o600, &base), (journal, 0o600, b"\xd9\xd5")],
                        "Unsupported",
                    ),
                    (
                        "a protected log that holds bytes",
                        &[(&path, 0o600, &base), (log, 0o400, b"frames")],
                        "Unsupported",
                    ),
                    (
                        "a protected index that holds bytes",
                        &[(&path, 0o600, &base), (shm, 0o400, b"index")],
                        "Unsupported",
                    ),
                    (
                        "zero bytes and a log",
                        &[(&path, 0o600, b""), (log, 0o600, b"frames")],
                        "ApplicationId",
                    ),
                    (
                        "zero bytes with a group bit",
                        &[(&path, 0o640, b"")],
                        "ModeBits",
                    ),
                    (
                        "a hot journal with an other bit on the file",
                        &[(&path, 0o604, &base), (journal, 0o600, b"\xd9\xd5")],
                        "ModeBits",
                    ),
                    (
                        "a protected log with a group bit",
                        &[(&path, 0o600, &base), (log, 0o440, b"")],
                        "ModeBits",
                    ),
                ];
                for (what, files, reason) in planted {
                    for &(at, mode, bytes) in files {
                        owner_file(at, bytes);
                        fs::set_permissions(at, Permissions::from_mode(mode)).expect("set a mode");
                    }
                    let before = snapshot(&names);
                    for refused in [
                        store.get(home, &hash).map(|_| ()),
                        store.put(home, &payload).map(|_| ()),
                    ] {
                        let refused = refused.expect_err("the planted state is refused");
                        assert_eq!(refused.kind(), PortErrorKind::Refused, "{what}: {refused}");
                        assert!(refused.detail().contains(reason), "{what}: {refused}");
                    }
                    assert_eq!(snapshot(&names), before, "{what}: the files are unchanged");
                    check_peer(&retried, what, reason, &before);
                    for &(at, _, _) in files {
                        fs::set_permissions(at, Permissions::from_mode(0o600)).expect("set 0600");
                        fs::remove_file(at).expect("remove the fixture");
                    }
                }
                owner_file(&path, &base);
                assert_eq!(
                    retried.get(home, &hash),
                    Ok(Some(payload.clone())),
                    "the handle reads the file behind the refusals of its lazy open"
                );
                let written: &[u8] = b"written behind the refusals";
                assert_eq!(
                    retried.put(home, written),
                    Ok(hash_of(written)),
                    "the handle writes into the file behind the refusals of its lazy open"
                );
                assert_eq!(
                    open(&root).get(home, &hash_of(written)),
                    Ok(Some(written.to_vec())),
                    "a new handle reads what the handle wrote behind the refusals"
                );
                drop(retried);
                for name in &names {
                    if name.exists() {
                        fs::remove_file(name).expect("remove the fixture");
                    }
                }
                let mode = |at: &Path| {
                    fs::symlink_metadata(at)
                        .expect("stat an engine file")
                        .permissions()
                        .mode()
                        & 0o777
                };
                for masked in [0o400, 0o200, 0o000] {
                    for at in [log, shm] {
                        owner_file(&path, &base);
                        owner_file(at, b"");
                        fs::set_permissions(at, Permissions::from_mode(masked))
                            .expect("set a masked mode");
                        let reader = open(&root);
                        assert_eq!(
                            reader.get(home, &hash),
                            Ok(Some(payload.clone())),
                            "an empty {at:?} at {masked:03o}: the store opens"
                        );
                        assert_eq!(mode(at), 0o600, "an empty {at:?} at {masked:03o}: 0600");
                        drop(reader);
                        for name in &names {
                            if name.exists() {
                                fs::remove_file(name).expect("remove the fixture");
                            }
                        }
                    }
                }
                let warm = open(&root);
                assert_eq!(
                    warm.get(working, &hash),
                    Ok(Some(payload.clone())),
                    "the handle holds another compartment's connection ahead of the refusals"
                );
                for bit in MODE_BITS {
                    for at in [&path, log, shm] {
                        owner_file(&path, &base);
                        if at != &path {
                            owner_file(at, b"");
                        }
                        fs::set_permissions(at, Permissions::from_mode(0o600 | bit))
                            .expect("set one mode bit");
                        let before = snapshot(&names);
                        for refused in [
                            store.get(home, &hash).map(|_| ()),
                            store.put(home, &payload).map(|_| ()),
                        ] {
                            let refused = refused.expect_err("a mode bit is refused");
                            assert_eq!(
                                refused.kind(),
                                PortErrorKind::Refused,
                                "bit {bit:03o} on {at:?}: {refused}"
                            );
                            assert!(
                                refused.detail().contains("ModeBits"),
                                "bit {bit:03o} on {at:?}: {refused}"
                            );
                        }
                        assert_eq!(
                            snapshot(&names),
                            before,
                            "bit {bit:03o} on {at:?}: the files are unchanged"
                        );
                        check_peer(
                            &warm,
                            &format!("bit {bit:03o} on {at:?}"),
                            "ModeBits",
                            &before,
                        );
                        for made in [&path, at] {
                            if made.exists() {
                                fs::remove_file(made).expect("remove the fixture");
                            }
                        }
                    }
                }
                owner_file(&path, &base);
                fs::set_permissions(&path, Permissions::from_mode(0o200)).expect("set 0200");
                if fs::File::open(&path).is_ok() {
                    fs::set_permissions(&path, Permissions::from_mode(0o600)).expect("set 0600");
                    waived_arm!(
                        "denied-open",
                        "acceptance::p1::repeated_payload_stored_once::refused_compartment_files: the engine's failed open of a file without its read bit: the process reads a file without its read bit"
                    );
                } else {
                    let second = open(&root);
                    for failed in [
                        store.get(home, &hash).map(|_| ()),
                        store.put(home, &payload).map(|_| ()),
                        second.get(home, &hash).map(|_| ()),
                        second.put(home, &payload).map(|_| ()),
                        warm.get(home, &hash).map(|_| ()),
                        warm.put(home, &payload).map(|_| ()),
                    ] {
                        let failed = failed.expect_err("the engine cannot open the file");
                        assert_eq!(
                            failed.kind(),
                            PortErrorKind::Unavailable,
                            "a failed step names no defect of the file: {failed}"
                        );
                        assert_eq!(
                            failed.detail(),
                            "the compartment's file: open a compartment's file failed: other error, code 14"
                        );
                    }
                    assert_eq!(store.fault(), None, "a failed open quarantines nothing");
                    fs::set_permissions(&path, Permissions::from_mode(0o600)).expect("set 0600");
                    assert_eq!(
                        second.get(home, &hash),
                        Ok(Some(payload.clone())),
                        "the handle reads the file once the engine can open it"
                    );
                    drop(second);
                    assert!(
                        !log.try_exists().expect("stat the log")
                            && !shm.try_exists().expect("stat the index"),
                        "the warm handle retries without an existing log or index"
                    );
                    assert_eq!(
                        warm.get(home, &hash),
                        Ok(Some(payload.clone())),
                        "a handle that holds another compartment reads the file once the engine can open it"
                    );
                    drop(warm);
                }
                assert_eq!(
                    open(&root).get(home, &hash),
                    Ok(Some(payload.clone())),
                    "a handle reads the file once the engine can open it"
                );
                fs::remove_file(&path).expect("remove the fixture");
                let target = dir.made_file(dir.join("target.db"));
                owner_file(&target, &base);
                owner_file(&path, &base);
                std::os::unix::fs::symlink(&target, log).expect("link the log's name");
                let refused = store.get(home, &hash).expect_err("a linked log is refused");
                assert!(refused.detail().contains("NotRegularFile"), "{refused}");
                fs::remove_file(log).expect("remove the link");
                for sidecar in [log, shm] {
                    fs::hard_link(&target, sidecar).expect("link a second name to another file");
                    let before = fs::read(&target).expect("read the link's target");
                    for refused in [
                        store.get(home, &hash).map(|_| ()),
                        store.put(home, &payload).map(|_| ()),
                    ] {
                        let refused = refused.expect_err("a hard-linked engine file is refused");
                        assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
                        assert!(refused.detail().contains("linked engine file"), "{refused}");
                    }
                    assert_eq!(fs::read(&target).expect("read the target"), before);
                    fs::remove_file(sidecar).expect("remove the hard link");
                }
                fs::remove_file(&path).expect("remove the fixture");
                for (sidecar, bytes) in [(log, &b"frames"[..]), (shm, b""), (journal, b"\xd9\xd5")]
                {
                    owner_file(sidecar, bytes);
                    let before = tree(&root);
                    for refused in [
                        store.get(home, &hash).map(|_| ()),
                        store.put(home, &payload).map(|_| ()),
                    ] {
                        let refused =
                            refused.expect_err("an engine file beside no file is refused");
                        assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
                        assert!(refused.detail().contains("beside no file"), "{refused}");
                    }
                    assert_eq!(tree(&root), before, "{sidecar:?}: the root is unchanged");
                    fs::remove_file(sidecar).expect("remove the orphan");
                }
                fs::create_dir(&path).expect("make a directory at the compartment's name");
                for refused in [
                    store.get(home, &hash).map(|_| ()),
                    store.put(home, &payload).map(|_| ()),
                ] {
                    let refused = refused.expect_err("a directory is refused");
                    assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
                    assert!(refused.detail().contains("NotRegularFile"), "{refused}");
                }
                let mut names = vec![MARKER.to_owned(), name_of(home), name_of(working)];
                names.sort();
                let mut found: Vec<String> = fs::read_dir(&root)
                    .expect("read the root")
                    .map(|entry| {
                        entry
                            .expect("an entry")
                            .file_name()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .filter(|name| !name.ends_with("-wal") && !name.ends_with("-shm"))
                    .collect();
                found.sort();
                assert_eq!(found, names, "a refused compartment builds nothing");
                fs::remove_dir(&path).expect("remove the directory");
                drop(store);
                dir.finish();
            }

            #[test]
            fn leftovers_of_a_killed_building_stay() {
                const CASE: &str = "leftovers_of_a_killed_building_stay";
                const LEFTOVERS: [&str; 3] = ["empty", "tableless", "complete"];
                const ORPHANS: [(&str, &[u8]); 2] = [("-wal", b"frames"), ("-shm", b"index")];
                let mut draws = Draws::new(7);
                let [home] = draws.compartments::<1>();
                let len = draws.within(0, 3000);
                let payload = draws.bytes(len);
                let hash = hash_of(&payload);
                let sentinel_len = draws.within(1, 3000);
                let sentinel = draws.bytes(sentinel_len);
                let leftover = |root: &Path, pid: u32, counter: usize| {
                    root.join(format!(".new-{pid}-{counter}.db"))
                };
                if role().as_deref() == Some("leftovers") {
                    let (root, templates) =
                        (child_dir().join("root"), child_dir().join("templates"));
                    for (counter, name) in LEFTOVERS.iter().enumerate() {
                        let bytes = fs::read(templates.join(name)).expect("read a template");
                        owner_file(&leftover(&root, std::process::id(), counter), &bytes);
                    }
                    let orphan = leftover(&root, std::process::id(), LEFTOVERS.len());
                    for (suffix, bytes) in ORPHANS {
                        let mut name = orphan.clone().into_os_string();
                        name.push(suffix);
                        owner_file(Path::new(&name), bytes);
                    }
                    assert_eq!(open(&root).put(home, &payload), Ok(hash));
                    return;
                }
                let dir = fresh_case(CASE);
                let templates = dir.owner_dir(dir.join("templates"));
                let scratch = made_store(&dir, dir.join("scratch"), &[home]);
                assert_eq!(
                    create(&dir, &scratch).put(home, &sentinel),
                    Ok(hash_of(&sentinel))
                );
                let tableless = dir.made_database(templates.join("tableless"));
                Connection::open(&tableless)
                    .and_then(|connection| {
                        connection
                            .execute_batch("PRAGMA page_size = 1024; PRAGMA journal_mode = WAL;")
                    })
                    .expect("make a file with no table");
                let bytes = [
                    Vec::new(),
                    fs::read(&tableless).expect("read the tableless file"),
                    fs::read(file_of(&scratch, home)).expect("read a complete file"),
                ];
                for (name, bytes) in LEFTOVERS.iter().zip(&bytes) {
                    fs::write(dir.made_file(templates.join(name)), bytes)
                        .expect("write a template");
                }
                let root = made_store(&dir, dir.join("root"), &[home]);
                drop(create(&dir, &root));
                let running = Running::start(CASE, &dir, "leftovers", Stdio::null());
                let pid = running.child.id();
                for counter in 0..=LEFTOVERS.len() {
                    dir.made_database(leftover(&root, pid, counter));
                }
                running.succeeds();
                let mut names = vec![MARKER.to_owned(), name_of(home)];
                let published =
                    fs::metadata(file_of(&root, home)).expect("stat the published file");
                for (counter, bytes) in bytes.iter().enumerate() {
                    let path = leftover(&root, pid, counter);
                    assert_eq!(
                        &fs::read(&path).expect("a leftover stays"),
                        bytes,
                        "{path:?}"
                    );
                    let found = fs::metadata(&path).expect("stat a leftover");
                    assert_ne!(
                        (found.dev(), found.ino()),
                        (published.dev(), published.ino()),
                        "{path:?} is no name of the published file"
                    );
                    names.push(
                        path.file_name()
                            .expect("a name")
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                for (suffix, bytes) in ORPHANS {
                    let mut name = leftover(&root, pid, LEFTOVERS.len()).into_os_string();
                    name.push(suffix);
                    let path = PathBuf::from(name);
                    assert_eq!(fs::read(&path).expect("an orphan stays"), bytes, "{path:?}");
                    names.push(
                        path.file_name()
                            .expect("a name")
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                names.sort();
                let found: Vec<String> = files(&root).into_iter().map(|entry| entry.name).collect();
                assert_eq!(
                    found, names,
                    "the building used a name of its own and removed it"
                );
                assert_eq!(open(&root).get(home, &hash), Ok(Some(payload.clone())));
                assert_eq!(rows(&root, home), model_rows([&payload]));
                dir.finish();
            }

            #[derive(Clone, Copy, PartialEq, Eq)]
            enum Fail {
                Commit,
                PageLimit,
                /// The refused commit of a put whose transaction spilled into the log.
                SpilledCommit,
            }

            fn quarantine(case: &str, fail: Fail) {
                let mut draws = Draws::new(match fail {
                    Fail::Commit => 8,
                    Fail::PageLimit => 9,
                    Fail::SpilledCommit => 16,
                });
                let [home, second, never] = draws.compartments::<3>();
                let mut payload = |low, high| {
                    let len = draws.within(low, high);
                    draws.bytes(len)
                };
                let warm = payload(16, 256);
                let failing = match fail {
                    Fail::Commit => payload(16, 256),
                    Fail::PageLimit => payload(65_536, 70_000),
                    Fail::SpilledCommit => payload(MIB + 1, MIB + 4096),
                };
                let later = payload(16, 256);
                let from_child = payload(16, 256);
                // `cold` holds a file that the tested handle opens only after both refusal loops.
                let cold = draws.compartment();
                assert!(
                    ![home, second, never].contains(&cold),
                    "the drawn compartments are distinct"
                );
                if role().as_deref() == Some("child") {
                    let root = child_dir().join("root");
                    assert_eq!(open(&root).put(home, &from_child), Ok(hash_of(&from_child)));
                    return;
                }
                match fail {
                    Fail::Commit => engine_mutex::engine_count!(
                        "acceptance::p1::repeated_payload_stored_once::quarantine_after_a_refused_commit"
                    ),
                    Fail::SpilledCommit => engine_mutex::engine_count!(
                        "acceptance::p1::repeated_payload_stored_once::quarantine_after_a_refused_commit_of_a_spilled_put"
                    ),
                    Fail::PageLimit => engine_mutex::engine_count!(
                        "acceptance::p1::repeated_payload_stored_once::quarantine_after_a_page_limit"
                    ),
                }
                let dir = fresh_case(case);
                let root = made_store(&dir, dir.join("root"), &[home, second, never, cold]);
                {
                    let store = create(&dir, &root);
                    for compartment in [home, second, cold] {
                        assert_eq!(store.put(compartment, &warm), Ok(hash_of(&warm)));
                    }
                }
                let store = open(&root);
                let operations = Arc::new(AtomicU64::new(0));
                for compartment in [home, second] {
                    assert_above_one_byte(&file_of(&root, compartment));
                    // `SQLITE_OPEN_FULL_MUTEX` makes the `is_autocommit()` probe observable through
                    // `engine_mutex::entries()`.
                    let mut connection = Connection::open_with_flags(
                        file_of(&root, compartment),
                        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_FULL_MUTEX,
                    )
                    .expect("open a compartment's file with a mutex and without the create flag");
                    let counter = Arc::clone(&operations);
                    connection
                        .progress_handler(
                            1,
                            Some(move || {
                                counter.fetch_add(1, Ordering::SeqCst);
                                false
                            }),
                        )
                        .expect("install the progress handler");
                    if compartment == home && fail == Fail::SpilledCommit {
                        connection
                            .execute_batch("PRAGMA cache_size = 4")
                            .expect("shrink the page cache");
                    }
                    if compartment == home && fail != Fail::PageLimit {
                        let armed = AtomicBool::new(true);
                        connection
                            .commit_hook(Some(move || armed.swap(false, Ordering::SeqCst)))
                            .expect("install a commit hook that refuses once");
                    }
                    if compartment == home && fail == Fail::PageLimit {
                        let pages: i64 = connection
                            .query_row("PRAGMA page_count", [], |row| row.get(0))
                            .expect("read the page count");
                        connection
                            .query_row(
                                &format!("PRAGMA max_page_count = {}", pages + 2),
                                [],
                                |_| Ok(()),
                            )
                            .expect("set a page limit");
                    }
                    let entered = engine_mutex::entries();
                    assert!(connection.is_autocommit());
                    engine_mutex::assert_rose(entered, "the read of the transaction state");
                    store
                        .adopt(compartment, connection)
                        .expect("adopt a counted connection");
                }
                let before = operations.load(Ordering::SeqCst);
                assert_eq!(store.get(home, &hash_of(&warm)), Ok(Some(warm.clone())));
                assert!(
                    operations.load(Ordering::SeqCst) > before,
                    "the counter sees the handle's engine operations"
                );
                let (failed, class, step, code) = match fail {
                    Fail::Commit | Fail::SpilledCommit => (
                        PortErrorKind::OutcomeUnknown,
                        ErrorClass::Other,
                        "commit the payload",
                        531,
                    ),
                    Fail::PageLimit => (
                        PortErrorKind::Unavailable,
                        ErrorClass::Full,
                        "write the payload",
                        13,
                    ),
                };
                let first = store
                    .put(home, &failing)
                    .expect_err("the failing put fails");
                assert_eq!(first.kind(), failed, "{first}");
                let fault = store.fault().expect("the handle names its fault");
                assert_eq!(fault.class, class, "{fault}");
                if fail == Fail::SpilledCommit {
                    let log = &engine_files(&file_of(&root, home))[1];
                    let log_len = fs::metadata(log).map_or(0, |found| found.len());
                    assert!(
                        log_len >= (MIB / 2) as u64,
                        "the refused transaction spilled {log_len} bytes into the log"
                    );
                }
                assert_eq!(
                    (fault.step, fault.code),
                    (step, code),
                    "the fault names its step and the engine's extended code"
                );
                let text = format!("{step} failed: {class} error, code {code}");
                assert_eq!(fault.to_string(), text);
                assert_eq!(
                    first.detail(),
                    text,
                    "the failed put's detail is the step, the class and the code"
                );
                let shown = format!("{store:?}");
                assert!(
                    shown.starts_with("FsBlobStore") && shown.contains("Full"),
                    "{shown}"
                );
                let mut details = vec![first.detail().to_owned(), fault.to_string(), shown];
                for (compartment, bytes) in [
                    (home, &failing),
                    (home, &later),
                    (second, &later),
                    (never, &later),
                    (cold, &later),
                    (home, &warm),
                    (second, &warm),
                ] {
                    let before = operations.load(Ordering::SeqCst);
                    let entered = engine_mutex::entries();
                    let error = store
                        .put(compartment, bytes)
                        .expect_err("a quarantined handle puts nothing");
                    assert_eq!(error.kind(), PortErrorKind::Unavailable);
                    assert_eq!(
                        error.detail(),
                        format!("the handle is quarantined by its first fault: {text}")
                    );
                    assert_eq!(
                        engine_mutex::entries(),
                        entered,
                        "a refused put enters no mutex of the engine: {error}"
                    );
                    assert_eq!(
                        operations.load(Ordering::SeqCst),
                        before,
                        "no engine operation: {error}"
                    );
                    details.push(error.detail().to_owned());
                }
                assert!(
                    !file_of(&root, never).exists(),
                    "the quarantined handle builds no file"
                );
                for compartment in [home, second] {
                    let before = operations.load(Ordering::SeqCst);
                    assert_eq!(
                        store.get(compartment, &hash_of(&warm)),
                        Ok(Some(warm.clone()))
                    );
                    assert!(
                        operations.load(Ordering::SeqCst) > before,
                        "the counter sees this compartment's connection after the quarantine"
                    );
                }
                assert_eq!(store.get(home, &hash_of(&failing)), Ok(None));
                for compartment in [home, second, never, cold] {
                    let before = operations.load(Ordering::SeqCst);
                    let entered = engine_mutex::entries();
                    assert_eq!(
                        kind(store.put(compartment, &later)),
                        PortErrorKind::Unavailable,
                        "the quarantine outlasts the gets that answered"
                    );
                    assert_eq!(
                        engine_mutex::entries(),
                        entered,
                        "a refused put behind the gets enters no mutex of the engine"
                    );
                    assert_eq!(operations.load(Ordering::SeqCst), before);
                }
                let entered = engine_mutex::entries();
                assert_eq!(store.get(cold, &hash_of(&warm)), Ok(Some(warm.clone())));
                engine_mutex::assert_rose(
                    entered,
                    "the handle's first get from the cold compartment",
                );
                assert_eq!(store.fault(), Some(fault), "the fault stays");
                let other = open(&root);
                assert_eq!(
                    other.get(second, &hash_of(&later)),
                    Ok(None),
                    "the refused put into the second compartment stored nothing"
                );
                assert_eq!(
                    other.put(home, &failing),
                    Ok(hash_of(&failing)),
                    "a second handle puts"
                );
                assert_eq!(other.fault(), None);
                Running::start(case, &dir, "child", Stdio::null()).succeeds();
                for bytes in [&failing, &from_child] {
                    assert_eq!(store.get(home, &hash_of(bytes)), Ok(Some(bytes.clone())));
                }
                drop((store, other));
                assert_eq!(
                    rows(&root, home),
                    model_rows([&warm, &failing, &from_child])
                );
                assert_eq!(
                    rows(&root, cold),
                    model_rows([&warm]),
                    "the refused puts into the cold compartment stored nothing"
                );
                let path = root.to_string_lossy().into_owned();
                let name = dir
                    .file_name()
                    .expect("a name")
                    .to_string_lossy()
                    .into_owned();
                for detail in details {
                    assert!(
                        !detail.contains(&path) && !detail.contains(&name),
                        "{detail}"
                    );
                }
                dir.finish();
            }

            #[test]
            fn quarantine_after_a_refused_commit() {
                quarantine("quarantine_after_a_refused_commit", Fail::Commit);
            }

            #[test]
            fn quarantine_after_a_refused_commit_of_a_spilled_put() {
                quarantine(
                    "quarantine_after_a_refused_commit_of_a_spilled_put",
                    Fail::SpilledCommit,
                );
            }

            #[test]
            fn quarantine_after_a_page_limit() {
                quarantine("quarantine_after_a_page_limit", Fail::PageLimit);
            }

            #[test]
            fn two_processes_build_one_compartment() {
                const CASE: &str = "two_processes_build_one_compartment";
                /// For each pair of racers, the second starts its put this long after the release.
                /// A file published over a name loses rows that the case sees only where the second
                /// builder publishes after the first opened its file, so the pairs spread that moment.
                const STAGGERS: [Duration; 6] = [
                    Duration::ZERO,
                    Duration::from_millis(1),
                    Duration::from_millis(2),
                    Duration::from_millis(4),
                    Duration::from_millis(8),
                    Duration::from_millis(16),
                ];
                let mut draws = Draws::new(10);
                let homes = draws.compartments::<6>();
                let count = draws.within(1, 4);
                let shared: Vec<Vec<u8>> = (0..count)
                    .map(|_| {
                        let len = draws.within(0, 2000);
                        draws.bytes(len)
                    })
                    .collect();
                let own = [draws.bytes(MIB), draws.bytes(MIB)];
                if let Some(role) = role() {
                    let (pair, index) = role
                        .strip_prefix("race:")
                        .and_then(|role| role.split_once(':'))
                        .expect("a race role");
                    let pair: usize = pair.parse().expect("a pair's number");
                    let index: usize = index.parse().expect("a racer's number");
                    let store = open(&child_dir().join("root"));
                    report("ready");
                    std::io::copy(&mut std::io::stdin(), &mut std::io::sink())
                        .expect("wait for the release");
                    if index == 1 {
                        thread::sleep(STAGGERS[pair]);
                    }
                    for bytes in [&own[index]].into_iter().chain(&shared) {
                        assert_eq!(store.put(homes[pair], bytes), Ok(hash_of(bytes)));
                    }
                    return;
                }
                let dir = fresh_case(CASE);
                let root = made_store(&dir, dir.join("root"), &homes);
                drop(create(&dir, &root));
                let (release, signal) = std::io::pipe().expect("make the release pipe");
                let mut children: Vec<Running> = (0..STAGGERS.len() * 2)
                    .map(|racer| {
                        let stdin = release.try_clone().expect("share the release pipe");
                        let role = format!("race:{}:{}", racer / 2, racer % 2);
                        Running::start(CASE, &dir, &role, Stdio::from(stdin))
                    })
                    .collect();
                drop(release);
                let protocols: Vec<Protocol> = children.iter_mut().map(Running::protocol).collect();
                for (racer, protocol) in protocols.iter().enumerate() {
                    protocol.expect("ready", &format!("racer {racer}"));
                }
                drop(signal);
                for (child, protocol) in children.iter_mut().zip(protocols) {
                    let status = child.wait();
                    protocol.finish(&child.what);
                    assert!(status.success(), "{}: the racer succeeds", child.what);
                }
                let expected = model_rows(own.iter().chain(&shared));
                let lost: Vec<usize> = (0..homes.len())
                    .filter(|&pair| rows(&root, homes[pair]) != expected)
                    .collect();
                assert!(
                    lost.is_empty(),
                    "the rows are the distinct pairs of both processes; the pairs {lost:?} differ"
                );
                let store = open(&root);
                for home in homes {
                    for bytes in own.iter().chain(&shared) {
                        assert_eq!(store.get(home, &hash_of(bytes)), Ok(Some(bytes.clone())));
                    }
                }
                drop(store);
                let found: Vec<String> = files(&root).into_iter().map(|entry| entry.name).collect();
                let mut names: Vec<String> = homes.iter().map(|&home| name_of(home)).collect();
                names.push(MARKER.to_owned());
                names.sort();
                assert_eq!(found, names, "each builder removed its private name");
                dir.finish();
            }

            /// `owner_only_files` asserts 0700 on the root and 0600 on each file in it, read while a handle
            /// holds the compartment open.
            fn owner_only_files(root: &Path) {
                let mode = |found: fs::Metadata| found.permissions().mode() & 0o777;
                assert_eq!(
                    mode(fs::symlink_metadata(root).expect("stat the root")),
                    0o700,
                    "the root"
                );
                for entry in fs::read_dir(root).expect("read the root") {
                    let entry = entry.expect("read a root entry");
                    let found = fs::symlink_metadata(entry.path()).expect("stat a store file");
                    assert_eq!(mode(found), 0o600, "{:?}", entry.file_name());
                }
            }

            /// Children under a umask that takes the owner's write bit, and one that takes the owner's read
            /// bit, create the store, write, reopen it and write again, and find every file at 0600.
            #[test]
            fn modes_are_owner_only() {
                const CASE: &str = "modes_are_owner_only";
                const UMASKS: [&str; 2] = ["0277", "0477"];
                let mut draws = Draws::new(11);
                let [home] = draws.compartments::<1>();
                let len = draws.within(1, 3000);
                let payload = draws.bytes(len);
                if let Some(umask) = role()
                    .as_deref()
                    .and_then(|role| role.strip_prefix("umask:"))
                {
                    let root = child_dir().join(format!("root-{umask}"));
                    let store =
                        FsBlobStore::create(&root, Durability::Full).expect("create a store");
                    assert_eq!(store.put(home, &payload), Ok(hash_of(&payload)));
                    drop(store);
                    let store = open(&root);
                    assert_eq!(
                        store.get(home, &hash_of(&payload)),
                        Ok(Some(payload.clone()))
                    );
                    let more = draws.bytes(len);
                    assert_eq!(store.put(home, &more), Ok(hash_of(&more)));
                    let names: Vec<_> = fs::read_dir(&root)
                        .expect("read the root")
                        .map(|entry| entry.expect("a root entry").file_name())
                        .collect();
                    assert!(
                        names.len() >= 4,
                        "the marker, the file, its log and its index: {names:?}"
                    );
                    owner_only_files(&root);
                    return;
                }
                let dir = fresh_case(CASE);
                for umask in UMASKS {
                    let root = made_store(&dir, dir.join(format!("root-{umask}")), &[home]);
                    Running::start_in_shell(
                        CASE,
                        &dir,
                        &format!("umask:{umask}"),
                        &format!("umask {umask}"),
                    )
                    .expect("a shell starts the child under its umask")
                    .succeeds();
                    dir.made_dir(&root);
                    let store = open(&root);
                    assert_eq!(
                        store.get(home, &hash_of(&payload)),
                        Ok(Some(payload.clone()))
                    );
                    owner_only_files(&root);
                }
                let control = dir.made_file(dir.join("control"));
                fs::File::create(&control).expect("create a control file with no mode request");
                let mode = |path: &Path| {
                    fs::metadata(path)
                        .expect("stat a store file")
                        .permissions()
                        .mode()
                        & 0o777
                };
                if mode(&control) & 0o077 == 0 {
                    eprintln!(
                        "modes_are_owner_only: the umask leaves no group or other bit on a new file, so the case asserts the modes alone"
                    );
                }
                let root = made_store(&dir, dir.join("root"), &[home]);
                let store = create(&dir, &root);
                assert_eq!(store.put(home, &payload), Ok(hash_of(&payload)));
                assert_eq!(mode(&root), 0o700, "the root");
                let mut files = engine_files(&file_of(&root, home));
                files.truncate(3);
                files.push(root.join(MARKER));
                for path in files {
                    assert_eq!(
                        mode(&path),
                        0o600,
                        "{path:?}, read while the handle is open"
                    );
                }
                drop(store);
                dir.finish();
            }

            #[test]
            fn a_damaged_page_quarantines_the_writer() {
                let mut draws = Draws::new(12);
                let [home, second] = draws.compartments::<2>();
                let large = draws.bytes(MIB);
                let len = draws.within(16, 256);
                let small = draws.bytes(len);
                let mut offset = draws.within(10_000, MIB - 10_000);
                let later = draws.bytes(32);
                let dir = fresh_case("a_damaged_page_quarantines_the_writer");
                let root = made_store(&dir, dir.join("root"), &[home, second]);
                {
                    let store = create(&dir, &root);
                    for (compartment, bytes) in [(home, &large), (home, &small), (second, &small)] {
                        assert_eq!(store.put(compartment, bytes), Ok(hash_of(bytes)));
                    }
                }
                let path = file_of(&root, home);
                let mut file = fs::read(&path).expect("read the closed compartment file");
                let at = loop {
                    let window = &large[offset..offset + 64];
                    if let Some(at) = file.windows(64).position(|bytes| bytes == window) {
                        break at;
                    }
                    offset += 64;
                };
                let page = at - at % page_size(&file);
                file[page..page + 4].copy_from_slice(&[0xff; 4]);
                fs::write(&path, &file).expect("write the damaged overflow pointer");
                let store = open(&root);
                let error = store
                    .get(home, &hash_of(&large))
                    .expect_err("a damaged page fails the read");
                assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
                let fault = store
                    .fault()
                    .expect("the damaged read quarantines the handle");
                assert_eq!(fault.class, ErrorClass::Corrupt, "{fault}");
                assert_eq!(kind(store.put(second, &later)), PortErrorKind::Unavailable);
                assert_eq!(store.get(second, &hash_of(&small)), Ok(Some(small.clone())));
                assert_eq!(store.get(home, &hash_of(&small)), Ok(Some(small.clone())));
                assert_eq!(
                    kind(store.put(second, &later)),
                    PortErrorKind::Unavailable,
                    "the quarantine outlasts the gets that answered"
                );
                assert_eq!(store.fault(), Some(fault));
                drop(store);
                assert_eq!(open(&root).get(second, &hash_of(&later)), Ok(None));
                let earlier = open(&root);
                assert_eq!(
                    earlier.get(second, &hash_of(&small)),
                    Ok(Some(small.clone()))
                );
                let away = dir.join("away");
                fs::rename(&root, &away).expect("move the root away");
                assert_eq!(
                    kind(earlier.put(second, &later)),
                    PortErrorKind::Unavailable
                );
                fs::rename(&away, &root).expect("move the root back");
                let first = earlier.fault().expect("a failed root sync quarantines");
                assert_eq!(first.step, "sync the root", "{first}");
                assert_eq!(
                    kind(earlier.get(home, &hash_of(&large))),
                    PortErrorKind::Unavailable
                );
                assert_eq!(
                    earlier.fault(),
                    Some(first),
                    "a later damaged read leaves the first fault in place"
                );
                drop(earlier);
                assert_eq!(open(&root).get(second, &hash_of(&later)), Ok(None));
                assert_eq!(
                    open(&root).put(second, &later),
                    Ok(hash_of(&later)),
                    "a second handle puts"
                );
                dir.finish();
            }

            #[test]
            fn a_failed_sync_is_reported() {
                let mut draws = Draws::new(13);
                let [home, fresh] = draws.compartments::<2>();
                let len = draws.within(16, 256);
                let bytes = draws.bytes(len);
                let second = draws.bytes(len + 1);
                let third = draws.bytes(len + 2);
                let dir = fresh_case("a_failed_sync_is_reported");
                let moved = made_store(&dir, dir.join("moved"), &[home]);
                assert_eq!(create(&dir, &moved).put(home, &bytes), Ok(hash_of(&bytes)));
                let warmed = open(&moved);
                assert_eq!(warmed.get(home, &hash_of(&bytes)), Ok(Some(bytes.clone())));
                let away = dir.join("away");
                fs::rename(&moved, &away).expect("move the root away");
                assert_eq!(kind(warmed.put(home, &bytes)), PortErrorKind::Unavailable);
                fs::rename(&away, &moved).expect("move the root back");
                let fault = warmed
                    .fault()
                    .expect("a failed root sync quarantines the handle");
                assert_eq!(fault.step, "sync the root", "{fault}");
                drop(warmed);
                let probe = dir.owner_dir(dir.join("probe"));
                let given = made_store(&dir, dir.owner_dir(probe.join("given")), &[]);
                made_store(&dir, probe.join("root"), &[]);
                // Mode 0300 denies the owner the read permission that `create` needs to open `probe`'s handle.
                fs::set_permissions(&probe, Permissions::from_mode(0o300)).expect("set 0300");
                if fs::File::open(&probe).is_ok() {
                    fs::set_permissions(&probe, Permissions::from_mode(0o700)).expect("set 0700");
                    waived_arm!(
                        "sync",
                        "acceptance::p1::repeated_payload_stored_once::a_failed_sync_is_reported: the parent sync and the building handle's root sync: the process opens a directory without its read bit"
                    );
                    dir.finish();
                    return;
                }
                assert_eq!(
                    FsBlobStore::create(&probe.join("root"), Durability::Full).map(|_| ()),
                    Err(OpenError::Failed {
                        step: "sync the root's parent",
                        class: ErrorClass::Io,
                        code: 13,
                    })
                );
                assert_eq!(
                    FsBlobStore::create(&given, Durability::Full).map(|_| ()),
                    Err(OpenError::Failed {
                        step: "sync the root's parent",
                        class: ErrorClass::Io,
                        code: 13,
                    }),
                    "create syncs the parent of a directory it was given"
                );
                fs::set_permissions(&probe, Permissions::from_mode(0o700)).expect("set 0700");
                for failed in [probe.join("root"), given] {
                    assert_eq!(
                        FsBlobStore::open(&failed).map(|_| ()),
                        Err(OpenError::NoMarker),
                        "a create that failed before the marker's publication leaves no marker"
                    );
                    drop(FsBlobStore::create(&failed, Durability::Full).expect("a retry creates"));
                    dir.made_dir(&failed);
                    assert_eq!(open(&failed).durability(), Durability::Full);
                }
                let root = made_store(&dir, dir.join("root"), &[home, fresh]);
                assert_eq!(create(&dir, &root).put(home, &bytes), Ok(hash_of(&bytes)));
                let installed = open(&root);
                assert_eq!(
                    installed.get(home, &hash_of(&bytes)),
                    Ok(Some(bytes.clone()))
                );
                let building = open(&root);
                let synced = open(&root);
                assert_eq!(synced.put(home, &second), Ok(hash_of(&second)));
                fs::set_permissions(&root, Permissions::from_mode(0o300)).expect("set 0300");
                assert_eq!(
                    synced.put(home, &third),
                    Ok(hash_of(&third)),
                    "a handle syncs the root before its first put into a compartment and not again"
                );
                assert_eq!(synced.fault(), None);
                for (store, compartment) in [(&installed, home), (&building, fresh)] {
                    assert_eq!(
                        store.put(compartment, &bytes),
                        Ok(hash_of(&bytes)),
                        "a handle that opened the root before it lost its read bit syncs that handle"
                    );
                    assert_eq!(store.fault(), None);
                }
                fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("set 0700");
                assert_eq!(
                    installed.get(home, &hash_of(&bytes)),
                    Ok(Some(bytes.clone()))
                );
                drop((installed, building, synced));
                assert_eq!(
                    open(&root).get(fresh, &hash_of(&bytes)),
                    Ok(Some(bytes.clone())),
                    "the first put under the root without its read bit stored its row"
                );
                assert_eq!(rows(&root, home), model_rows([&bytes, &second, &third]));
                assert_eq!(rows(&root, fresh), model_rows([&bytes]));
                dir.finish();
            }

            #[test]
            fn a_filesystem_error_is_unavailable_and_the_handle_stays_usable() {
                const CASE: &str = "a_filesystem_error_is_unavailable_and_the_handle_stays_usable";
                const DENIED: i32 = 13;
                let mut draws = Draws::new(14);
                let [home, fresh] = draws.compartments::<2>();
                let len = draws.within(16, 256);
                let bytes = draws.bytes(len);
                let hash = hash_of(&bytes);
                let dir = fresh_case(CASE);
                let root = made_store(&dir, dir.join("root"), &[home, fresh]);
                assert_eq!(create(&dir, &root).put(home, &bytes), Ok(hash));
                let mode = |path: &Path, mode: u32| {
                    fs::set_permissions(path, Permissions::from_mode(mode)).expect("set a mode");
                };
                let probe = dir.owner_dir(dir.join("probe"));
                mode(&probe, 0o500);
                let unbound = fs::File::create(dir.made_file(probe.join("entry"))).is_ok();
                mode(&probe, 0o700);
                if unbound {
                    waived_arm!(
                        "filesystem-error",
                        "acceptance::p1::repeated_payload_stored_once::a_filesystem_error_is_unavailable_and_the_handle_stays_usable: every filesystem error the case plants: the process creates an entry in a directory without its write bit"
                    );
                    dir.finish();
                    return;
                }
                let denied = |step: &'static str| OpenError::Failed {
                    step,
                    class: ErrorClass::Io,
                    code: DENIED,
                };
                let store = open(&root);
                assert_eq!(store.get(home, &hash), Ok(Some(bytes.clone())));
                mode(&root, 0o500);
                let failed = store
                    .put(fresh, &bytes)
                    .expect_err("a root without its write bit takes no private file");
                assert_eq!(failed.kind(), PortErrorKind::Unavailable, "{failed}");
                assert_eq!(
                    failed.detail(),
                    "create a private file failed: I/O error, code 13"
                );
                assert_eq!(store.fault(), None, "a failed building quarantines nothing");
                mode(&root, 0o700);
                assert_eq!(
                    store.put(fresh, &bytes),
                    Ok(hash),
                    "the handle builds once the root takes entries"
                );
                drop(store);
                let reader = open(&root);
                mode(&root, 0o600);
                for failed in [
                    reader.get(home, &hash).map(|_| ()),
                    reader.put(home, &bytes).map(|_| ()),
                ] {
                    let failed = failed.expect_err("a root without its search bit shows no entry");
                    assert_eq!(failed.kind(), PortErrorKind::Unavailable, "{failed}");
                    assert_eq!(
                        failed.detail(),
                        "the compartment's file: read a compartment file's metadata failed: I/O error, code 13"
                    );
                }
                assert_eq!(reader.fault(), None);
                assert_eq!(
                    FsBlobStore::open(&root).map(|_| ()),
                    Err(denied("read the marker's metadata"))
                );
                mode(&root, 0o700);
                assert_eq!(
                    reader.get(home, &hash),
                    Ok(Some(bytes.clone())),
                    "the handle reads once the root shows its entries"
                );
                drop(reader);
                mode(&dir, 0o600);
                let hidden = FsBlobStore::open(&root).map(|_| ());
                mode(&dir, 0o700);
                assert_eq!(hidden, Err(denied("read the root's metadata")));
                let found: Vec<String> = files(&root).into_iter().map(|entry| entry.name).collect();
                let mut names = vec![MARKER.to_owned(), name_of(home), name_of(fresh)];
                names.sort();
                assert_eq!(found, names, "the failed calls left no entry in the root");
                for compartment in [home, fresh] {
                    assert_eq!(rows(&root, compartment), model_rows([&bytes]));
                }
                dir.finish();
            }

            /// The cleanup assertion requires a shell that starts the child and a file size limit that
            /// fails the child's building. A run that lacks either fails the case by the key
            /// `failed-building`; where `TOD_P1_WAIVED_ARMS` lists that key, the run ends before the
            /// cleanup assertion and writes the arm's line to standard error. Two children refuse their
            /// handoff and write nothing, so their panics reach standard error: one named the scratch
            /// root itself, and one whose probe name already exists.
            ///
            /// After creating its probe file, the limited child calls `report(STARTED)` to emit
            /// `{TOKEN} started;`. If the shell ends with status 126 or 127 and the pipe holds neither
            /// `{TOKEN} started;` nor `{TOKEN} done;`, the parent returns `None`. Either frame makes the
            /// parent retain exit code 126 or 127 in the returned status.
            ///
            /// After its assertions, the limited child calls `report(DONE)` to emit `{TOKEN} done;`. If the
            /// child succeeds but its pipe lacks `{TOKEN} done;`, the parent invokes `waived_arm!` with
            /// `failed-building`.
            /// The parent counts a `{TOKEN} done;` only at or after the first `{TOKEN} started;`.
            #[test]
            fn a_failed_building_removes_its_files() {
                const CASE: &str = "a_failed_building_removes_its_files";
                const UNBOUND: i32 = 4;
                const FIT: i32 = 5;
                const STARTED: &str = "started";
                const DONE: &str = "done";
                let mut draws = Draws::new(15);
                let [home] = draws.compartments::<1>();
                let len = draws.within(16, 256);
                let bytes = draws.bytes(len);
                let hash = hash_of(&bytes);
                if role().as_deref() == Some("limited") {
                    let dir = child_dir();
                    let root = dir.join("root");
                    let control = dir.join("control");
                    let mut probe = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&control)
                        .expect("create the probe file, whose name stands free");
                    report(STARTED);
                    let unbound = probe.write_all(&[0; 1 << 16]).is_ok();
                    drop(probe);
                    fs::remove_file(&control).expect("remove the probe file this child made");
                    if unbound {
                        std::process::exit(UNBOUND);
                    }
                    let store = open(&root);
                    for attempt in 0..2 {
                        let failed = match store.put(home, &bytes) {
                            Ok(returned) => {
                                assert_eq!(attempt, 0, "a building that failed fails again");
                                assert_eq!(
                                    returned, hash,
                                    "the building that fit returns the hash"
                                );
                                assert_eq!(
                                    store.get(home, &hash),
                                    Ok(Some(bytes.clone())),
                                    "the building that fit holds the payload"
                                );
                                std::process::exit(FIT);
                            }
                            Err(failed) => failed,
                        };
                        assert_eq!(failed.kind(), PortErrorKind::Unavailable, "{failed}");
                        assert!(failed.detail().contains(" failed: "), "{failed}");
                        assert_no_path(failed.detail(), &dir);
                        assert_eq!(
                            store.fault(),
                            None,
                            "attempt {attempt}: a failed building quarantines nothing"
                        );
                    }
                    assert_eq!(store.get(home, &hash), Ok(None));
                    report(DONE);
                    return;
                }
                let dir = fresh_case(CASE);
                let control = dir.made_file(dir.join("control"));
                let root = made_store(&dir, dir.join("root"), &[home]);
                drop(create(&dir, &root));
                let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
                let outside = base.join("control");
                assert!(!outside.exists(), "the scratch root holds no probe name");
                owner_file(&control, b"kept");
                // The scratch root itself is refused by `child_dir`'s guard, and the case's directory by the
                // probe name that exists there, which fails the child's test with the harness's status 101.
                for (at, code) in [(base, OUTSIDE), (&*dir, 101)] {
                    let mut refused = Running::start(CASE, at, "limited", Stdio::null());
                    let protocol = refused.protocol();
                    let status = refused.wait();
                    protocol.finish(&refused.what);
                    assert_eq!(
                        status.code(),
                        Some(code),
                        "{at:?}: the child refuses the handoff"
                    );
                }
                assert!(!outside.exists(), "a refused handoff writes nothing");
                assert_eq!(
                    fs::read(&control).expect("read the existing probe name"),
                    b"kept",
                    "a probe name that exists keeps its bytes"
                );
                fs::remove_file(&control).expect("free the probe name");
                // Ignoring SIGXFSZ lets the child observe EFBIG when it writes at the file size limit.
                let child =
                    Running::start_in_shell(CASE, &dir, "limited", "trap '' XFSZ; ulimit -f 16");
                let result = child.ok().and_then(|mut running| {
                    let protocol = running.protocol();
                    let status = running.wait();
                    let frames = protocol.frames(&[STARTED, DONE], &running.what);
                    protocol.finish(&running.what);
                    let framed = Protocol::after_first(&frames, STARTED, DONE);
                    (!frames.is_empty() || !matches!(status.code(), Some(126 | 127)))
                        .then_some((status, framed))
                });
                let Some((status, framed)) = result else {
                    waived_arm!(
                        "failed-building",
                        "acceptance::p1::repeated_payload_stored_once::a_failed_building_removes_its_files: the failed building and its cleanup: no shell starts the child"
                    );
                    dir.finish();
                    return;
                };
                if status.code() == Some(FIT) {
                    assert_eq!(
                        rows(&root, home),
                        model_rows([&bytes]),
                        "the building that fit under the limit holds the payload"
                    );
                }
                if matches!(status.code(), Some(UNBOUND | FIT)) {
                    waived_arm!(
                        "failed-building",
                        "acceptance::p1::repeated_payload_stored_once::a_failed_building_removes_its_files: the failed building and its cleanup: the child's file size limit fails no building"
                    );
                    dir.finish();
                    return;
                }
                assert!(
                    status.success(),
                    "{CASE}, role limited: the child succeeds ({status})"
                );
                if !framed {
                    waived_arm!(
                        "failed-building",
                        "acceptance::p1::repeated_payload_stored_once::a_failed_building_removes_its_files: the failed building and its cleanup: the child sends no completion frame"
                    );
                    dir.finish();
                    return;
                }
                let found: Vec<String> = files(&root).into_iter().map(|entry| entry.name).collect();
                assert_eq!(
                    found,
                    [MARKER],
                    "a failed building leaves no private file and no engine file beside one"
                );
                assert_eq!(open(&root).put(home, &bytes), Ok(hash));
                assert_eq!(rows(&root, home), model_rows([&bytes]));
                dir.finish();
            }
        }

        mod another_owner {
            use std::fs::{self, OpenOptions};
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            use std::path::{Path, PathBuf};
            use std::process::{Command, Stdio};

            use rusqlite::{Connection, OpenFlags};
            use tod_blob_fs::{Durability, FsBlobStore, OpenError};
            use tod_core::port_error::{PortError, PortErrorKind};
            use tod_core::ports::blob_store::BlobStore;
            use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

            use crate::engine_mutex::waived_arm;
            use crate::scratch::{Scratch, listing};

            use super::repeated_payload_stored_once::seed;

            const CASE: &str =
                "acceptance::p1::another_owner::a_file_or_a_log_of_another_owner_is_refused";
            const CHILD: &str = "TOD_BLOB_FS_OTHER_OWNER_ROOT";
            const PARENT_MOUNTS: &str = "TOD_BLOB_FS_OTHER_OWNER_PARENT_MOUNTS";
            const NAMESPACE: [&str; 3] = ["--user", "--map-root-user", "--mount"];
            const OTHER: &str = "/etc/passwd";
            const EMPTY: &str = "/proc/version";
            const PAYLOAD: &[u8] = b"the payload of a compartment of this process's user";
            const OWNER: &str = "refuse a file of another owner";

            fn compartment(draw: u128) -> CompartmentId {
                let scope = ScopeId::mint(Timestamp::from_millis(11), draw).expect("an id");
                CompartmentId::of(scope)
            }

            fn file_of(root: &Path, at: CompartmentId) -> PathBuf {
                let hex: String = at
                    .scope()
                    .to_bytes()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                root.join(hex + ".db")
            }

            fn log_of(root: &Path, at: CompartmentId) -> PathBuf {
                let mut name = file_of(root, at).into_os_string();
                name.push("-wal");
                PathBuf::from(name)
            }

            fn refused() -> PortError {
                let error = OpenError::Unsupported { check: OWNER };
                PortError::new(
                    PortErrorKind::Refused,
                    &format!("the compartment's file: {error}"),
                )
            }

            fn reads(store: &FsBlobStore, at: CompartmentId) {
                assert_eq!(
                    store.get(at, &ContentHash::of(PAYLOAD)),
                    Ok(Some(PAYLOAD.to_vec()))
                );
            }

            fn ran(program: &str, args: &[&std::ffi::OsStr]) -> bool {
                Command::new(program)
                    .args(args)
                    .stdout(Stdio::null())
                    .stderr(Stdio::inherit())
                    .status()
                    .is_ok_and(|status| status.success())
            }

            fn foreign(found: &fs::Metadata, own: u32) -> bool {
                found.is_file() && found.uid() != own && found.mode() & 0o077 != 0
            }

            fn bind(source: &str, target: &Path) {
                let bound = ran(
                    "mount",
                    &["--bind".as_ref(), source.as_ref(), target.as_ref()],
                );
                assert!(bound, "bind {source} over {}", target.display());
            }

            fn unmount(target: &Path) {
                assert!(
                    ran("umount", &[target.as_ref()]),
                    "unmount {}",
                    target.display()
                );
            }

            fn mounts() -> std::ffi::OsString {
                fs::read_link("/proc/self/ns/mnt")
                    .expect("read this process's mount namespace")
                    .into_os_string()
            }

            fn handed(named: &std::ffi::OsStr) -> PathBuf {
                let base = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).expect("resolve the base");
                let resolved = fs::canonicalize(named).expect("resolve the child's root");
                let map =
                    fs::read_to_string("/proc/self/uid_map").expect("read the child's user map");
                let fields = map.split_whitespace().collect::<Vec<_>>();
                let mapped = !fields.is_empty() && fields != ["0", "0", "4294967295"];
                let parent = std::env::var_os(PARENT_MOUNTS).expect("the parent's mount namespace");
                let own = mounts();
                assert!(
                    resolved.starts_with(&base) && resolved != base && mapped && own != parent,
                    "refused handoff: the root {named:?} beneath {base:?} in a mapped user namespace, with the mount namespace {own:?} apart from the parent's {parent:?}"
                );
                PathBuf::from(named)
            }

            fn child(root: &Path, [file, logged]: [CompartmentId; 2]) {
                let store = FsBlobStore::open(root).expect("open the store in the namespace");
                let own = fs::symlink_metadata(root).expect("read the root").uid();
                let main = file_of(root, file);
                bind(OTHER, &main);
                let found = fs::symlink_metadata(&main).expect("read the bound file");
                assert!(
                    foreign(&found, own),
                    "a file of another owner with a group or other bit"
                );
                let bound = listing(root);
                assert_eq!(store.get(file, &ContentHash::of(PAYLOAD)), Err(refused()));
                assert_eq!(store.put(file, b"refused"), Err(refused()));
                let caller = Connection::open_with_flags(&main, OpenFlags::SQLITE_OPEN_READ_WRITE)
                    .expect("open the caller's connection");
                assert_eq!(
                    store.adopt(file, caller),
                    Err(OpenError::Unsupported { check: OWNER })
                );
                assert_eq!(store.fault(), None);
                assert!(
                    listing(root) == bound,
                    "the root as found behind the refusals"
                );
                unmount(&main);
                reads(&store, file);
                let log = log_of(root, logged);
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&log)
                    .expect("make an empty log");
                bind(OTHER, &log);
                let found = fs::symlink_metadata(&log).expect("read the bound log");
                assert!(
                    foreign(&found, own),
                    "a log of another owner with a group or other bit"
                );
                let bound = listing(root);
                assert_eq!(store.get(logged, &ContentHash::of(PAYLOAD)), Err(refused()));
                assert_eq!(store.put(logged, b"refused"), Err(refused()));
                assert!(
                    listing(root) == bound,
                    "the root as found behind the log's refusals"
                );
                unmount(&log);
                reads(&store, logged);
                let empty = fs::symlink_metadata(EMPTY)
                    .is_ok_and(|found| foreign(&found, own) && found.len() == 0);
                if !empty {
                    eprintln!("passed over: {EMPTY} is no empty file of another owner");
                    return;
                }
                drop(store);
                let store = FsBlobStore::open(root).expect("open a second handle in the namespace");
                bind(EMPTY, &main);
                let found = fs::symlink_metadata(&main).expect("read the bound empty file");
                assert!(
                    foreign(&found, own) && found.len() == 0,
                    "an empty file of another owner with a group or other bit"
                );
                let bound = listing(root);
                assert_eq!(
                    store.get(file, &ContentHash::of(PAYLOAD)),
                    Err(refused()),
                    "the owner answers ahead of the file's length"
                );
                let caller = Connection::open_with_flags(&main, OpenFlags::SQLITE_OPEN_READ_WRITE)
                    .expect("open the caller's connection on the empty file");
                assert_eq!(
                    store.adopt(file, caller),
                    Err(OpenError::Unsupported { check: OWNER }),
                    "on adopt the owner answers ahead of the length bound"
                );
                assert_eq!(store.fault(), None);
                assert!(
                    listing(root) == bound,
                    "the root as found behind the empty file's refusals"
                );
                unmount(&main);
                reads(&store, file);
                if fs::symlink_metadata(&log).is_err() {
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&log)
                        .expect("make an empty log again");
                }
                bind(EMPTY, &log);
                let found = fs::symlink_metadata(&log).expect("read the bound empty log");
                assert!(
                    foreign(&found, own) && found.len() == 0,
                    "an empty log of another owner with a group or other bit"
                );
                let bound = listing(root);
                assert_eq!(
                    store.get(logged, &ContentHash::of(PAYLOAD)),
                    Err(refused()),
                    "an empty log of another owner"
                );
                assert_eq!(store.put(logged, b"refused"), Err(refused()));
                assert!(
                    listing(root) == bound,
                    "the root as found behind the empty log's refusals"
                );
                unmount(&log);
                reads(&store, logged);
            }

            #[test]
            fn a_file_or_a_log_of_another_owner_is_refused() {
                let seed = seed();
                let compartments = [compartment(14), compartment(15)];
                if let Some(named) = std::env::var_os(CHILD) {
                    child(&handed(&named), compartments);
                    return;
                }
                let dir = Scratch::new(
                    Path::new(env!("CARGO_TARGET_TMPDIR")),
                    "another-owner",
                    Some(seed),
                );
                let root = dir.made_dir(dir.join("root"));
                dir.made_file(root.join("LAYOUT"));
                for at in compartments {
                    dir.made_database(file_of(&root, at));
                }
                let store = FsBlobStore::create(&root, Durability::Full).expect("create a store");
                dir.made_dir(&root);
                for at in compartments {
                    assert_eq!(store.put(at, PAYLOAD), Ok(ContentHash::of(PAYLOAD)));
                }
                drop(store);
                let before = listing(&root);
                let own = fs::symlink_metadata(&*dir)
                    .expect("read the case's directory")
                    .uid();
                let other = fs::symlink_metadata(OTHER).is_ok_and(|found| foreign(&found, own));
                let probe = [
                    NAMESPACE.map(std::ffi::OsStr::new).as_slice(),
                    &["true".as_ref()],
                ]
                .concat();
                if other && ran("unshare", &probe) {
                    let run = Command::new("unshare")
                        .args(NAMESPACE)
                        .arg(std::env::current_exe().expect("the test binary"))
                        .args([CASE, "--exact", "--nocapture", "--test-threads=1"])
                        .env(CHILD, &root)
                        .env(PARENT_MOUNTS, mounts())
                        .stdin(Stdio::null())
                        .output()
                        .expect("run the child");
                    let out = String::from_utf8_lossy(&run.stdout);
                    assert!(
                        run.status.success() && out.contains("test result: ok. 1 passed"),
                        "the case in the namespace: {out}\n{}",
                        String::from_utf8_lossy(&run.stderr)
                    );
                    for line in String::from_utf8_lossy(&run.stderr).lines() {
                        if line.starts_with("passed over: ") {
                            eprintln!("{line}");
                        }
                    }
                    assert!(
                        listing(&root) == before,
                        "the root as found around the child"
                    );
                } else {
                    waived_arm!(
                        "other-owner",
                        "acceptance::p1::another_owner::a_file_or_a_log_of_another_owner_is_refused: a file of another owner at a compartment's names: the host gives no user namespace with a mount or no file of another owner to bind"
                    );
                }
                let store = FsBlobStore::open(&root).expect("open the store");
                for at in compartments {
                    reads(&store, at);
                }
                drop(store);
                dir.finish();
            }
        }
    }
}
