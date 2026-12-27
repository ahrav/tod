use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::{Arc, Mutex};
use std::thread;

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::records::Timestamp;
use tod_model_cli::{ChildClient, ModelCli};

use crate::support::{ANSWER, REGIONS, forward, values};

pub const LONG: u64 = 60_000;

const START: Timestamp = Timestamp::from_millis(1_000);

pub struct Home(pub PathBuf);

impl Home {
    pub fn new(case: &str) -> Self {
        let name = format!("tod-model-cli-{case}-{}", process::id());
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).expect("a new directory");
        let path = path.canonicalize().expect("the directory's own path");
        fs::write(path.join("answer"), ANSWER).expect("the answer's file");
        Self(path)
    }

    pub fn client(&self, script: &str, deadline_ms: u64) -> (ChildClient, Arc<Stepped>) {
        let path = self.0.join("client");
        let drain = "trap '/bin/cat > /dev/null 2>&1' EXIT";
        let script = format!("#!/bin/sh\n{drain}\necho $$ > pid\necho >> starts\n{script}\n");
        // Writing the script in a separate shell keeps its write handle private to that shell while other test
        // threads spawn children.
        let write = r#"printf '%s' "$1" > "$0" && chmod 700 "$0""#;
        let written = Command::new("/bin/sh")
            .args(["-c", write])
            .args([path.as_os_str(), script.as_ref()])
            .status();
        assert!(written.is_ok_and(|status| status.success()));
        let clock = Arc::new(Stepped {
            clock: InMemoryClock::ticking(START),
            pid: self.0.join("pid"),
            end: START.as_millis() + 2 * deadline_ms,
            state: Mutex::new((START, None)),
        });
        let client = ChildClient {
            path,
            home: self.0.clone(),
            deadline_ms,
            clock: clock.clone(),
            attempts: Default::default(),
        };
        (client, clock)
    }

    pub fn hold(&self) -> File {
        let path = self.0.join("hold");
        let made = Command::new("/usr/bin/mkfifo").arg(&path).status();
        assert!(made.is_ok_and(|status| status.success()));
        let both = File::options().read(true).write(true).open(path);
        both.expect("a pipe that a reader waits on")
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect(name)
    }

    pub fn environment(&self) -> Vec<String> {
        let pairs = self.read("environment");
        pairs.split_terminator('\0').map(str::to_owned).collect()
    }

    pub fn child_is_gone(&self) -> bool {
        let pid = self.read("pid");
        !Path::new("/proc").join(pid.trim()).exists()
    }

    pub fn starts(&self) -> usize {
        fs::read_to_string(self.0.join("starts")).map_or(0, |starts| starts.lines().count())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if !thread::panicking() {
            fs::remove_dir_all(&self.0).expect("the directory goes");
        }
    }
}

pub struct Stepped {
    clock: InMemoryClock,
    pid: PathBuf,
    end: u64,
    state: Mutex<(Timestamp, Option<File>)>,
}

impl Stepped {
    pub fn holds(&self, file: File) {
        self.state.lock().unwrap().1 = Some(file);
    }

    pub fn passed(&self) -> u64 {
        self.state.lock().unwrap().0.as_millis() - START.as_millis()
    }
}

impl Clock for Stepped {
    fn now(&self) -> Timestamp {
        let mut state = self.state.lock().unwrap();
        let pid = fs::read_to_string(&self.pid).unwrap_or_default();
        if pid.ends_with('\n') {
            state.0 = self.clock.now();
        }
        if state.0.as_millis() >= self.end {
            state.1 = None;
        }
        state.0
    }
}

pub fn over(client: ChildClient) -> ModelCli {
    let clock = InMemoryClock::ticking(START);
    ModelCli::new(values(&REGIONS), Box::new(client), Arc::new(clock))
}

pub fn started(case: &str, body: &str) -> Home {
    let home = Home::new(case);
    let report = r#"printf '%s\n' "$@" > words
/bin/cat /proc/$$/environ > environment
pwd -P > directory
/usr/bin/readlink /proc/$$/fd/0 /proc/$$/fd/1 /proc/$$/fd/2 > descriptors
/bin/cat > body
/bin/cat answer"#;
    let (client, _) = home.client(report, LONG);
    let adapter = over(client);
    let answer = forward(&adapter, 1, body.as_bytes()).expect("an answer");
    assert_eq!(answer.output, ANSWER.as_bytes());
    home
}
