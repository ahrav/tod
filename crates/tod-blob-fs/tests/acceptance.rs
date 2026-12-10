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

            use rusqlite::{Connection, OpenFlags};
            use tod_blob_fs::{Durability, ErrorClass, FsBlobStore, MARKER, OpenError};
            use tod_core::port_error::{PortError, PortErrorKind};
            use tod_core::ports::blob_store::BlobStore;
            use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

            const ROLE: &str = "TOD_BLOB_FS_ROLE";
            const MODULE: &str = "acceptance::p1::repeated_payload_stored_once";
            const TOKEN: &str = "tod-blob-fs-protocol";
            const DEADLINE: Duration = Duration::from_secs(60);
            const MIB: usize = 1 << 20;

            fn seed() -> u64 {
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

            fn case_dir(case: &str) -> PathBuf {
                PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                    .join("tod-blob-fs")
                    .join(format!("{case}-{}", seed()))
            }

            fn fresh_case(case: &str) -> PathBuf {
                let dir = case_dir(case);
                if dir.exists() {
                    let mut pending = vec![dir.clone()];
                    while let Some(at) = pending.pop() {
                        fs::set_permissions(&at, Permissions::from_mode(0o700))
                            .expect("let the last run's directory be removed");
                        for entry in fs::read_dir(&at).expect("read the last run's directory") {
                            let path = entry.expect("read an entry").path();
                            if fs::symlink_metadata(&path).is_ok_and(|found| found.is_dir()) {
                                pending.push(path);
                            }
                        }
                    }
                    fs::remove_dir_all(&dir).expect("remove the case's directory before use");
                }
                fs::create_dir_all(dir.parent().expect("the cases' directory"))
                    .expect("make the cases' directory");
                owner_dir(&dir);
                dir
            }

            fn owner_dir(dir: &Path) {
                DirBuilder::new()
                    .mode(0o700)
                    .create(dir)
                    .expect("make an owner-only directory");
                fs::set_permissions(dir, Permissions::from_mode(0o700)).expect("set 0700");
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

            fn create(root: &Path) -> FsBlobStore {
                FsBlobStore::create(root, Durability::Full).expect("create a store")
            }

            fn open(root: &Path) -> FsBlobStore {
                FsBlobStore::open(root).expect("open the store")
            }

            fn engine_open(path: &Path) -> Connection {
                Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                    .expect("open a compartment's file without the create flag")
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
                let read = |path| {
                    fs::read(path)
                        .ok()
                        .map(|bytes| (bytes.len(), hash_of(&bytes)))
                };
                paths.iter().map(read).collect()
            }

            struct Running {
                child: Child,
                what: String,
            }

            impl Running {
                fn start(case: &str, role: &str, stdin: Stdio) -> Self {
                    let child = Command::new(std::env::current_exe().expect("the test binary"))
                        .args(["--exact", &format!("{MODULE}::{case}"), "--nocapture"])
                        .arg("--test-threads=1")
                        .env(ROLE, role)
                        .env("TOD_SEED", seed().to_string())
                        .stdin(stdin)
                        .stdout(Stdio::piped())
                        .stderr(Stdio::inherit())
                        .spawn()
                        .expect("start a child process");
                    Self {
                        child,
                        what: format!("{case}, role {role}"),
                    }
                }

                fn protocol(&mut self) -> Protocol {
                    let stdout = self.child.stdout.take().expect("the child's output pipe");
                    let (send, lines) = mpsc::channel();
                    let reader = thread::spawn(move || {
                        for line in BufReader::new(stdout).lines() {
                            let Ok(line) = line else { break };
                            if send.send(line).is_err() {
                                break;
                            }
                        }
                    });
                    Protocol { lines, reader }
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
                    protocol.finish();
                    assert!(status.success(), "{}: the child succeeds", self.what);
                }
            }

            impl Drop for Running {
                fn drop(&mut self) {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                }
            }

            struct Protocol {
                lines: mpsc::Receiver<String>,
                reader: JoinHandle<()>,
            }

            impl Protocol {
                fn expect(&self, word: &str, what: &str) {
                    let end = Instant::now() + DEADLINE;
                    let wanted = format!("{TOKEN} {word};");
                    loop {
                        let left = end.saturating_duration_since(Instant::now());
                        match self.lines.recv_timeout(left) {
                            Ok(line) if line.contains(&wanted) => return,
                            Ok(_) => {}
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                panic!("{what}: no line {word} before the deadline")
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                panic!("{what}: the child ended before {word}")
                            }
                        }
                    }
                }

                fn finish(self) {
                    let end = Instant::now() + DEADLINE;
                    loop {
                        let left = end.saturating_duration_since(Instant::now());
                        match self.lines.recv_timeout(left) {
                            Ok(_) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                panic!("the child's pipe reaches its end within the deadline")
                            }
                        }
                    }
                    self.reader
                        .join()
                        .expect("the reader reads the pipe to its end");
                }
            }

            fn report(word: &str) {
                let mut out = std::io::stdout().lock();
                writeln!(out, "{TOKEN} {word};").expect("write a protocol line");
                out.flush().expect("flush a protocol line");
            }

            fn block() -> ! {
                let _ = std::io::stdin().read_to_end(&mut Vec::new());
                std::process::exit(3)
            }

            fn hash_of(bytes: &[u8]) -> ContentHash {
                ContentHash::of(bytes)
            }

            fn kind(result: Result<impl std::fmt::Debug, PortError>) -> PortErrorKind {
                result.expect_err("the call fails").kind()
            }

            struct Schedule {
                compartments: [CompartmentId; 3],
                payloads: Vec<Vec<u8>>,
                first: Vec<(usize, usize)>,
                repeats: Vec<(usize, usize)>,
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
                    let mut places: Vec<usize> = (0..count)
                        .map(|i| if i < 3 { i } else { draws.within(0, 2) })
                        .collect();
                    draws.shuffle(&mut places);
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
                    Self {
                        compartments,
                        payloads,
                        first,
                        repeats,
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
                        let held: BTreeSet<usize> = self
                            .first
                            .iter()
                            .filter(|&&(place, _)| place == at)
                            .map(|&(_, payload)| payload)
                            .collect();
                        for (payload, bytes) in self.payloads.iter().enumerate() {
                            let found = store.get(self.compartments[at], &hash_of(bytes));
                            let shared = self
                                .payloads
                                .iter()
                                .enumerate()
                                .any(|(other, same)| held.contains(&other) && same == bytes);
                            let expected = shared.then(|| bytes.clone());
                            assert_eq!(
                                found,
                                Ok(expected),
                                "payload {payload} in compartment {at}: the exact bytes, or none for a hash the compartment never took"
                            );
                        }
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
                let dir = case_dir("repeats_write_nothing");
                let root = dir.join("root");
                if role().as_deref() == Some("first") {
                    let store = open(&root);
                    for &pair in &schedule.first {
                        schedule.put(&store, pair);
                    }
                    return;
                }
                let dir = fresh_case("repeats_write_nothing");
                drop(create(&root));
                Running::start("repeats_write_nothing", "first", Stdio::null()).succeeds();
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
                {
                    let store = open(&root);
                    for &pair in &schedule.repeats[..half] {
                        schedule.put(&store, pair);
                    }
                }
                {
                    let store = open(&root);
                    for &pair in &schedule.repeats[half..] {
                        schedule.put(&store, pair);
                    }
                    schedule.check_reads(&store, &root);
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
                eprintln!("repeats_write_nothing: {allocated} of {bound} allocated bytes");
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            #[test]
            fn a_repeat_is_the_stores_knowledge() {
                let mut draws = Draws::new(2);
                let [home] = draws.compartments::<1>();
                let len = draws.within(1, 5000);
                let bytes = draws.bytes(len);
                let hash = hash_of(&bytes);
                let dir = fresh_case("a_repeat_is_the_stores_knowledge");
                let root = dir.join("root");
                {
                    let store = create(&root);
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
                fs::remove_dir_all(&dir).expect("remove the case's directory");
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
                let dir = fresh_case("a_flipped_byte_is_refused_and_repaired");
                let root = dir.join("root");
                {
                    let store = create(&root);
                    for bytes in others.iter().chain([&target]) {
                        assert_eq!(store.put(home, bytes), Ok(hash_of(bytes)));
                    }
                }
                let path = file_of(&root, home);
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
                assert_eq!(
                    kind(store.get(home, &hash)),
                    PortErrorKind::Refused,
                    "a row whose bytes do not match the hash is refused"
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
                fs::remove_dir_all(&dir).expect("remove the case's directory");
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

            fn killed_child(root: &Path, index: usize) -> ! {
                let plan = kill_plan();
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
                let root = case_dir(CASE).join("root");
                if let Some(role) = role() {
                    let index = role.strip_prefix("kill:").expect("a kill role");
                    killed_child(&root, index.parse().expect("an activation index"));
                }
                let dir = fresh_case(CASE);
                assert_eq!(
                    create(&root).put(plan.home, &plan.warm),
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
                        Running::start(CASE, &format!("kill:{index}"), Stdio::piped());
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
                    protocol.finish();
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
                    assert_eq!(store.get(plan.home, &hash), Ok(Some(bytes.clone())));
                    drop(store);
                    held.push(bytes.clone());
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
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            fn tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>, u32)> {
                let mut entries = Vec::new();
                let mut pending = vec![root.to_path_buf()];
                while let Some(path) = pending.pop() {
                    let Ok(found) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    let mode = found.permissions().mode();
                    if found.is_dir() {
                        for entry in fs::read_dir(&path).expect("read a fixture directory") {
                            pending.push(entry.expect("read a directory entry").path());
                        }
                        entries.push((path, None, mode));
                    } else {
                        entries.push((path.clone(), fs::read(&path).ok(), mode));
                    }
                }
                entries.sort();
                entries
            }

            #[test]
            fn refused_roots() {
                let unmarked_name = name_of(Draws::new(5).compartment());
                let dir = fresh_case("refused_roots");
                let made = dir.join("made");
                drop(create(&made));
                let marker = fs::read(made.join(MARKER)).expect("read the created marker");
                assert_eq!(
                    marker,
                    b"tod-blob-fs\nlayout 1\nhash blake3\ndurability full\n"
                );
                let root_with = |name: &str, marker: Option<&[u8]>| {
                    let root = dir.join(name);
                    owner_dir(&root);
                    if let Some(bytes) = marker {
                        owner_file(&root.join(MARKER), bytes);
                    }
                    root
                };
                let mut fixtures = vec![(dir.join("missing"), OpenError::NotDirectory)];
                owner_file(&dir.join("file"), b"no directory");
                fixtures.push((dir.join("file"), OpenError::NotDirectory));
                fixtures.push((root_with("empty", None), OpenError::NoMarker));
                let unmarked = root_with("unmarked", None);
                owner_file(&unmarked.join(&unmarked_name), b"rows");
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
                let group_root = root_with("group_root", Some(&marker));
                fs::set_permissions(&group_root, Permissions::from_mode(0o750)).expect("set 0750");
                fixtures.push((group_root, OpenError::ModeBits));
                let group_marker = root_with("group_marker", Some(&marker));
                fs::set_permissions(group_marker.join(MARKER), Permissions::from_mode(0o640))
                    .expect("set 0640");
                fixtures.push((group_marker, OpenError::ModeBits));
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
                let nosync = dir.join("nosync");
                drop(
                    FsBlobStore::create(&nosync, Durability::NoSync)
                        .expect("create a NoSync store"),
                );
                assert_eq!(open(&nosync).durability(), Durability::NoSync);
                let full = root_with("full", Some(b"x"));
                assert_eq!(
                    FsBlobStore::create(&full, Durability::Full).map(|_| ()),
                    Err(OpenError::PathExists)
                );
                fs::remove_dir_all(&dir).expect("remove the case's directory");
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
                let long_cut = draws.within(24, 1023);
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
                let scratch = dir.join("scratch");
                {
                    let store = create(&scratch);
                    for compartment in [home, other] {
                        assert_eq!(store.put(compartment, &payload), Ok(hash));
                    }
                }
                let base =
                    fs::read(file_of(&scratch, home)).expect("read a closed compartment file");
                let edited = |name: &str, sql: &str| {
                    let path = dir.join(name);
                    owner_file(&path, &base);
                    Connection::open(&path)
                        .and_then(|connection| connection.execute_batch(sql))
                        .expect("edit a copy of the compartment file");
                    fs::read(&path).expect("read the edited copy")
                };
                let foreign_path = dir.join("foreign.db");
                Connection::open(&foreign_path)
                    .and_then(|connection| {
                        connection.execute_batch(&format!(
                            "PRAGMA application_id = {foreign}; CREATE TABLE t (x BLOB);"
                        ))
                    })
                    .expect("make another application's database");
                let fixtures = [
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
                        "another application's database",
                        fs::read(&foreign_path).expect("read the foreign database"),
                        OpenError::ApplicationId { found: foreign },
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
                let root = dir.join("root");
                let store = create(&root);
                assert_eq!(store.put(working, &payload), Ok(hash));
                let path = file_of(&root, home);
                let names = engine_files(&path);
                for (what, bytes, reason) in fixtures {
                    owner_file(&path, &bytes);
                    let before = snapshot(&names);
                    assert_eq!(
                        store.adopt(home, engine_open(&path)),
                        Err(reason.clone()),
                        "{what}: adopt gives the exact reason"
                    );
                    let refused = store
                        .get(home, &hash)
                        .expect_err("a refused file gives no bytes");
                    assert_eq!(refused.kind(), PortErrorKind::Refused, "{what}");
                    assert!(
                        refused.detail().contains(&format!("{reason:?}")),
                        "{what}: {refused}"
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
                    let more = what.as_bytes();
                    assert_eq!(
                        store.put(working, more),
                        Ok(hash_of(more)),
                        "{what}: B works"
                    );
                    assert_eq!(store.get(working, &hash_of(more)), Ok(Some(more.to_vec())));
                    fs::remove_file(&path).expect("remove the fixture");
                }
                owner_file(&path, &base);
                fs::set_permissions(&path, Permissions::from_mode(0o640)).expect("set 0640");
                let before = snapshot(&names);
                for refused in [
                    store.get(home, &hash).map(|_| ()),
                    store.put(home, &payload).map(|_| ()),
                ] {
                    let refused = refused.expect_err("a file with a group bit is refused");
                    assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
                    assert!(refused.detail().contains("ModeBits"), "{refused}");
                }
                assert_eq!(
                    snapshot(&names),
                    before,
                    "a file with a group bit is unchanged"
                );
                fs::remove_file(&path).expect("remove the fixture");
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
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            #[test]
            fn leftovers_of_a_killed_building_stay() {
                const CASE: &str = "leftovers_of_a_killed_building_stay";
                const LEFTOVERS: [&str; 3] = ["empty", "tableless", "complete"];
                let mut draws = Draws::new(7);
                let [home] = draws.compartments::<1>();
                let len = draws.within(0, 3000);
                let payload = draws.bytes(len);
                let hash = hash_of(&payload);
                let root = case_dir(CASE).join("root");
                let templates = case_dir(CASE).join("templates");
                let leftover =
                    |pid: u32, counter: usize| root.join(format!(".new-{pid}-{counter}.db"));
                if role().as_deref() == Some("leftovers") {
                    for (counter, name) in LEFTOVERS.iter().enumerate() {
                        let bytes = fs::read(templates.join(name)).expect("read a template");
                        owner_file(&leftover(std::process::id(), counter), &bytes);
                    }
                    assert_eq!(open(&root).put(home, &payload), Ok(hash));
                    return;
                }
                let dir = fresh_case(CASE);
                owner_dir(&templates);
                let scratch = dir.join("scratch");
                assert_eq!(create(&scratch).put(home, &payload), Ok(hash));
                let tableless = templates.join("tableless");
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
                    fs::write(templates.join(name), bytes).expect("write a template");
                }
                drop(create(&root));
                let running = Running::start(CASE, "leftovers", Stdio::null());
                let pid = running.child.id();
                running.succeeds();
                let mut names = vec![MARKER.to_owned(), name_of(home)];
                for (counter, bytes) in bytes.iter().enumerate() {
                    let path = leftover(pid, counter);
                    assert_eq!(
                        &fs::read(&path).expect("a leftover stays"),
                        bytes,
                        "{path:?}"
                    );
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
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            #[derive(Clone, Copy, PartialEq, Eq)]
            enum Fail {
                Commit,
                PageLimit,
            }

            fn quarantine(case: &str, fail: Fail) {
                let mut draws = Draws::new(if fail == Fail::Commit { 8 } else { 9 });
                let [home, second, never] = draws.compartments::<3>();
                let mut payload = |low, high| {
                    let len = draws.within(low, high);
                    draws.bytes(len)
                };
                let warm = payload(16, 256);
                let failing = match fail {
                    Fail::Commit => payload(16, 256),
                    Fail::PageLimit => payload(65_536, 70_000),
                };
                let later = payload(16, 256);
                let from_child = payload(16, 256);
                let root = case_dir(case).join("root");
                if role().as_deref() == Some("child") {
                    assert_eq!(open(&root).put(home, &from_child), Ok(hash_of(&from_child)));
                    return;
                }
                let dir = fresh_case(case);
                {
                    let store = create(&root);
                    for compartment in [home, second] {
                        assert_eq!(store.put(compartment, &warm), Ok(hash_of(&warm)));
                    }
                }
                let store = open(&root);
                let operations = Arc::new(AtomicU64::new(0));
                for compartment in [home, second] {
                    let mut connection = engine_open(&file_of(&root, compartment));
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
                    if compartment == home && fail == Fail::Commit {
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
                    store
                        .adopt(compartment, connection)
                        .expect("adopt a counted connection");
                }
                let (failed, class) = match fail {
                    Fail::Commit => (PortErrorKind::OutcomeUnknown, ErrorClass::Other),
                    Fail::PageLimit => (PortErrorKind::Unavailable, ErrorClass::Full),
                };
                let first = store
                    .put(home, &failing)
                    .expect_err("the failing put fails");
                assert_eq!(first.kind(), failed, "{first}");
                let fault = store.fault().expect("the handle names its fault");
                assert_eq!(fault.class, class, "{fault}");
                let mut details = vec![first.detail().to_owned(), fault.to_string()];
                for (compartment, bytes) in [
                    (home, &failing),
                    (home, &later),
                    (second, &later),
                    (never, &later),
                ] {
                    let before = operations.load(Ordering::SeqCst);
                    let error = store
                        .put(compartment, bytes)
                        .expect_err("a quarantined handle puts nothing");
                    assert_eq!(error.kind(), PortErrorKind::Unavailable);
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
                    assert_eq!(
                        store.get(compartment, &hash_of(&warm)),
                        Ok(Some(warm.clone()))
                    );
                }
                assert_eq!(store.get(home, &hash_of(&failing)), Ok(None));
                let other = open(&root);
                assert_eq!(
                    other.put(home, &failing),
                    Ok(hash_of(&failing)),
                    "a second handle puts"
                );
                assert_eq!(other.fault(), None);
                Running::start(case, "child", Stdio::null()).succeeds();
                for bytes in [&failing, &from_child] {
                    assert_eq!(store.get(home, &hash_of(bytes)), Ok(Some(bytes.clone())));
                }
                drop((store, other));
                assert_eq!(
                    rows(&root, home),
                    model_rows([&warm, &failing, &from_child])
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
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            #[test]
            fn quarantine_after_a_refused_commit() {
                quarantine("quarantine_after_a_refused_commit", Fail::Commit);
            }

            #[test]
            fn quarantine_after_a_page_limit() {
                quarantine("quarantine_after_a_page_limit", Fail::PageLimit);
            }

            #[test]
            fn two_processes_build_one_compartment() {
                const CASE: &str = "two_processes_build_one_compartment";
                let mut draws = Draws::new(10);
                let [home] = draws.compartments::<1>();
                let count = draws.within(1, 4);
                let shared: Vec<Vec<u8>> = (0..count)
                    .map(|_| {
                        let len = draws.within(0, 2000);
                        draws.bytes(len)
                    })
                    .collect();
                let own = [draws.bytes(MIB), draws.bytes(MIB)];
                let root = case_dir(CASE).join("root");
                if let Some(role) = role() {
                    let index: usize = role
                        .strip_prefix("race:")
                        .and_then(|index| index.parse().ok())
                        .expect("a race role");
                    let store = open(&root);
                    report("ready");
                    std::io::stdin()
                        .read_to_end(&mut Vec::new())
                        .expect("wait for the release");
                    for bytes in [&own[index]].into_iter().chain(&shared) {
                        assert_eq!(store.put(home, bytes), Ok(hash_of(bytes)));
                    }
                    return;
                }
                let dir = fresh_case(CASE);
                drop(create(&root));
                let (release, signal) = std::io::pipe().expect("make the release pipe");
                let mut children: Vec<Running> = (0..2)
                    .map(|index| {
                        let stdin = release.try_clone().expect("share the release pipe");
                        Running::start(CASE, &format!("race:{index}"), Stdio::from(stdin))
                    })
                    .collect();
                drop(release);
                let protocols: Vec<Protocol> = children.iter_mut().map(Running::protocol).collect();
                for (index, protocol) in protocols.iter().enumerate() {
                    protocol.expect("ready", &format!("racer {index}"));
                }
                drop(signal);
                for (child, protocol) in children.iter_mut().zip(protocols) {
                    let status = child.wait();
                    protocol.finish();
                    assert!(status.success(), "{}: the racer succeeds", child.what);
                }
                assert_eq!(rows(&root, home), model_rows(own.iter().chain(&shared)));
                let store = open(&root);
                for bytes in own.iter().chain(&shared) {
                    assert_eq!(store.get(home, &hash_of(bytes)), Ok(Some(bytes.clone())));
                }
                drop(store);
                let found: Vec<String> = files(&root).into_iter().map(|entry| entry.name).collect();
                let mut names = vec![MARKER.to_owned(), name_of(home)];
                names.sort();
                assert_eq!(found, names, "each builder removed its private name");
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            #[test]
            fn modes_are_owner_only() {
                let mut draws = Draws::new(11);
                let [home] = draws.compartments::<1>();
                let len = draws.within(1, 3000);
                let payload = draws.bytes(len);
                let dir = fresh_case("modes_are_owner_only");
                let control = dir.join("control");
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
                let root = dir.join("root");
                let store = create(&root);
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
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            #[test]
            fn a_damaged_page_quarantines_the_writer() {
                let mut draws = Draws::new(12);
                let [home, second] = draws.compartments::<2>();
                let large = draws.bytes(MIB);
                let len = draws.within(16, 256);
                let small = draws.bytes(len);
                let mut offset = draws.within(10_000, MIB - 10_000);
                let dir = fresh_case("a_damaged_page_quarantines_the_writer");
                let root = dir.join("root");
                {
                    let store = create(&root);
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
                let page = at - at % 1024;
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
                let later = draws.bytes(32);
                assert_eq!(kind(store.put(second, &later)), PortErrorKind::Unavailable);
                assert_eq!(store.get(second, &hash_of(&small)), Ok(Some(small.clone())));
                assert_eq!(store.get(home, &hash_of(&small)), Ok(Some(small.clone())));
                drop(store);
                assert_eq!(
                    open(&root).put(second, &later),
                    Ok(hash_of(&later)),
                    "a second handle puts"
                );
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }

            #[test]
            fn a_failed_sync_is_reported() {
                let mut draws = Draws::new(13);
                let [home, fresh] = draws.compartments::<2>();
                let len = draws.within(16, 256);
                let bytes = draws.bytes(len);
                let dir = fresh_case("a_failed_sync_is_reported");
                let probe = dir.join("probe");
                owner_dir(&probe);
                fs::set_permissions(&probe, Permissions::from_mode(0o300)).expect("set 0300");
                if fs::File::open(&probe).is_ok() {
                    eprintln!(
                        "a_failed_sync_is_reported: the process opens a directory without its read bit, so the case checks nothing"
                    );
                    fs::set_permissions(&probe, Permissions::from_mode(0o700)).expect("set 0700");
                    fs::remove_dir_all(&dir).expect("remove the case's directory");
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
                fs::set_permissions(&probe, Permissions::from_mode(0o700)).expect("set 0700");
                let root = dir.join("root");
                assert_eq!(create(&root).put(home, &bytes), Ok(hash_of(&bytes)));
                let installed = open(&root);
                assert_eq!(
                    installed.get(home, &hash_of(&bytes)),
                    Ok(Some(bytes.clone()))
                );
                let building = open(&root);
                fs::set_permissions(&root, Permissions::from_mode(0o300)).expect("set 0300");
                for (store, compartment) in [(&installed, home), (&building, fresh)] {
                    assert_eq!(
                        kind(store.put(compartment, &bytes)),
                        PortErrorKind::Unavailable
                    );
                    let fault = store
                        .fault()
                        .expect("a failed root sync quarantines the handle");
                    assert_eq!(fault.step, "sync the root", "{fault}");
                }
                fs::set_permissions(&root, Permissions::from_mode(0o700)).expect("set 0700");
                assert_eq!(
                    kind(building.put(fresh, &bytes)),
                    PortErrorKind::Unavailable
                );
                assert_eq!(
                    installed.get(home, &hash_of(&bytes)),
                    Ok(Some(bytes.clone()))
                );
                drop((installed, building));
                fs::remove_dir_all(&dir).expect("remove the case's directory");
            }
        }
    }
}
