use std::fs;
use std::io::Write;
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::model_access::{
    ModelAccess, ModelError, ModelFault, ModelRequest, ProviderRequest,
};
use tod_core::records::{Cost, InstructionVersion, ModelVersion, Timestamp};
use tod_model_cli::{ChildClient, Client, Ending, Exchange, ModelCli};

use crate::budget::{FRAMING, called, forwarded, full, limited, refused};
use crate::home::{Home, LONG, Stepped, over, started};
use crate::support::{
    ANSWER, LIMIT, NEEDED, REGIONS, Scripted, adapter, answered, forward, id, model,
};

fn fault(client: ChildClient) -> ModelFault {
    let adapter = over(client);
    let body = NEEDED.to_owned() + &" ".repeat(200_000);
    let answer = forward(&adapter, 1, body.as_bytes());
    answer.expect_err("no answer").fault()
}

#[test]
fn a_child_is_told_to_make_one_attempt() {
    let environment = started("attempts", NEEDED).environment();
    let attempts = |pair: &&String| pair.starts_with("AWS_MAX_ATTEMPTS=");
    let attempts: Vec<_> = environment.iter().filter(attempts).collect();
    assert_eq!(attempts, ["AWS_MAX_ATTEMPTS=1"]);
}

#[test]
fn no_pager_stands_between_a_child_and_its_pipe() {
    let home = started("pager", NEEDED);
    let words = home.read("words");
    assert!(words.lines().any(|word| word == "--no-cli-pager"));
    let environment = home.environment();
    assert!(!environment.iter().any(|pair| pair.contains("PAGER=")));
    let descriptors = home.read("descriptors");
    let pipes = descriptors.lines().filter(|end| end.starts_with("pipe:["));
    assert_eq!(pipes.count(), 3, "{descriptors}");
}

#[test]
fn each_end_of_a_child_has_its_ending_and_its_class() {
    use Ending::{Exited, Killed};
    use ModelFault::{Throttled, Unknown};
    let throttled = r#"printf '{"Code":"ThrottlingException","Message":"m"}' >&2; exit 254"#;
    for (case, script, ending, class) in [
        ("throttled", throttled, Exited(254), Throttled),
        ("status", "/bin/cat answer; exit 255", Exited(255), Unknown),
        ("signal", "/bin/cat answer; kill -9 $$", Killed, Unknown),
    ] {
        let home = Home::new(case);
        let (client, _) = home.client(script, LONG);
        let exchange = client.attempt("region-a", &model(), NEEDED.as_bytes());
        assert_eq!(exchange.ending, ending, "{case}");
        assert_eq!(fault(client), class, "{case}");
        assert_eq!(home.starts(), 2, "{case}");
    }
}

#[test]
fn a_status_without_an_error_text_has_its_class_and_its_charge_by_both_methods() {
    use ModelFault::{Invalid, Server, Unauthorized};
    type Method = fn(&ModelCli, u128) -> Result<(), ModelError>;
    let hold = Cost::from_billionths(123);
    let client = Scripted::new();
    let adapter = adapter(&client, &REGIONS);
    let rows: [(&str, Method, i32, ModelFault, u64); 5] = [
        ("forward", forwarded, 252, Invalid, 0),
        ("forward", forwarded, 253, Unauthorized, 0),
        ("call", called, 252, Invalid, 0),
        ("call", called, 253, Unauthorized, 0),
        ("call", called, 254, Server, 123),
    ];
    for (draw, (name, method, status, class, charged)) in (1..).zip(rows) {
        client.ends(Exchange {
            ending: Ending::Exited(status),
            error: None,
            ..answered(ANSWER)
        });
        let fault = method(&adapter, draw).expect_err(name).fault();
        let got = (fault, fault.charge(hold).billionths());
        assert_eq!(got, (class, charged), "{name} {status}");
    }
    assert_eq!(client.sent().len(), 5);
}

#[test]
fn a_path_with_no_file_or_a_path_that_is_not_absolute_starts_nothing() {
    let home = Home::new("paths");
    let paths: [PathBuf; 3] = [home.0.join("absent"), "false".into(), "./client".into()];
    for path in paths {
        let (client, _) = home.client("/bin/cat answer", LONG);
        let shown = path.display().to_string();
        let clock = Arc::new(InMemoryClock::ticking(Timestamp::from_millis(1)));
        let client = ChildClient {
            path,
            clock: clock.clone(),
            ..client
        };
        let exchange = client.attempt("region-a", &model(), NEEDED.as_bytes());
        assert_eq!(exchange.ending, Ending::NotStarted, "{shown}");
        assert_eq!(exchange.error, None, "{shown}");
        let next = clock.now();
        assert_eq!(next, Timestamp::from_millis(2), "one reading: {shown}");
        assert_eq!(fault(client), ModelFault::Invalid, "{shown}");
    }
    assert_eq!(home.starts(), 0);
}

#[test]
fn a_model_or_a_region_in_the_form_of_an_address_is_invalid_and_starts_no_child() {
    const PLATFORMS: &str = "arn:aws:bedrock:region-a::inference-profile/global.model-1:0";
    let instructions = InstructionVersion::new("instructions-1").expect("a valid label");
    let home = Home::new("addresses");
    let one_call = |regions: &[&str]| {
        let (client, _) = home.client("/bin/cat answer", LONG);
        let units = NEEDED.len() as u64 + FRAMING + u64::from(LIMIT);
        limited(regions, units, Box::new(client)).0
    };
    let both = |adapter: &ModelCli, draw: u128, model: &str| {
        let model = &ModelVersion::new(model).expect("a valid label");
        let forwarded = ProviderRequest {
            body: NEEDED.as_bytes(),
            model,
            max_output: LIMIT,
        };
        let called = ModelRequest {
            prompt: NEEDED.as_bytes(),
            breakpoints: &[],
            model,
            instructions: &instructions,
            max_output: LIMIT,
        };
        let outcomes = [
            adapter.forward(id(draw), &forwarded),
            adapter.call(id(draw + 1), &called),
        ];
        outcomes.map(|outcome| outcome.map(drop).map_err(|error| refused(Err(error))))
    };
    let invalid = |detail: &str| Err((ModelFault::Invalid, detail.to_owned()));

    let region = invalid("a given region is outside its form");
    let adapter = one_call(&["file:///dev/null", "region-a"]);
    let outcomes = both(&adapter, 1, PLATFORMS);
    assert_eq!(outcomes, [region.clone(), region.clone()]);
    let look = adapter.room(1, LIMIT).map_err(|error| refused(Err(error)));
    assert_eq!(look.map(drop), region);
    assert_eq!(home.starts(), 0);

    let reference = invalid("the model reference is outside its form");
    let adapter = one_call(&["region-a"]);
    for (draw, model) in [
        (1, "file:///dev/null"),
        (3, "fileb:///dev/null"),
        (5, "global.model-1://0"),
        (11, "--version"),
        (13, "-model-1"),
        (15, "m\0x"),
    ] {
        let outcomes = both(&adapter, draw, model);
        assert_eq!(outcomes, [reference.clone(), reference.clone()], "{model}");
    }
    assert_eq!(home.starts(), 0);
    let spent = invalid("the correlation id is spent");
    assert_eq!(both(&adapter, 1, PLATFORMS), [spent.clone(), spent]);
    assert_eq!(both(&adapter, 7, PLATFORMS), [Ok(()), Err(full())]);
    let outcomes = both(&adapter, 9, "file:///dev/null");
    assert_eq!(outcomes, [reference.clone(), reference]);
    assert_eq!(home.starts(), 1);

    let past = "r".repeat(64);
    for wrong in [
        "fileb:///dev/null",
        "region-b://0",
        "",
        &past,
        "region-a-fips",
        "region-a-fipsb",
        "fips-region-a",
        "region-afips-b",
        "-region-b",
        "--debug",
        "region-b-",
        "Region-b",
        "region.b",
    ] {
        for regions in [["region-a", wrong], [wrong, "region-a"]] {
            let (client, _) = home.client("/bin/cat answer", LONG);
            let (adapter, _) = limited(&regions, u64::MAX, Box::new(client));
            for draw in [1, 3] {
                let outcomes = both(&adapter, draw, PLATFORMS);
                assert_eq!(outcomes, [region.clone(), region.clone()], "{regions:?}");
            }
            let outcomes = both(&adapter, 3, PLATFORMS);
            let spent = invalid("the correlation id is spent");
            assert_eq!(outcomes, [spent.clone(), spent], "{regions:?}");
        }
    }
    assert_eq!(home.starts(), 1);
    let adapter = one_call(&[&past[1..], "r", "region-1"]);
    assert_eq!(both(&adapter, 1, PLATFORMS), [Ok(()), Ok(())]);
    assert_eq!(home.starts(), 3);
}

#[test]
fn a_nul_at_either_end_of_a_model_is_invalid_and_takes_no_room() {
    let home = Home::new("nul");
    let (client, _) = home.client("/bin/cat answer", LONG);
    let units = NEEDED.len() as u64 + FRAMING + u64::from(LIMIT);
    let (adapter, _) = limited(&["region-a"], units, Box::new(client));
    let reference = "the model reference is outside its form".to_owned();
    for (draw, model) in [(1, "\0model-1"), (2, "model-1\0"), (3, "\0")] {
        let named = ModelVersion::new(model).expect("a valid label");
        let request = ProviderRequest {
            body: NEEDED.as_bytes(),
            model: &named,
            max_output: LIMIT,
        };
        let outcome = adapter.forward(id(draw), &request).map(drop);
        let invalid = (ModelFault::Invalid, reference.clone());
        assert_eq!(refused(outcome), invalid, "{model:?}");
    }
    assert_eq!(home.starts(), 0);
    let whole = forward(&adapter, 4, NEEDED.as_bytes()).map(drop);
    assert_eq!(whole, Ok(()), "the refused calls took no room");
    assert_eq!(home.starts(), 1);
}

#[test]
fn a_direct_attempt_outside_a_form_or_with_a_relative_home_starts_nothing() {
    let home = Home::new("direct");
    let (client, _) = home.client("/bin/cat answer", LONG);
    let ending = |client: &ChildClient, region: &str, model: &str| {
        let model = ModelVersion::new(model).expect("a valid label");
        client.attempt(region, &model, NEEDED.as_bytes()).ending
    };
    for (region, model) in [
        ("region-a", "file:///dev/null"),
        ("region-a", "fileb:///dev/null"),
        ("region-a", "--version"),
        ("region-b://0", "model-1"),
        ("region-a-fips", "model-1"),
    ] {
        let ending = ending(&client, region, model);
        assert_eq!(ending, Ending::NotStarted, "{region} {model}");
    }
    assert_eq!(home.starts(), 0);
    let named = "arn:aws:bedrock:region-a::inference-profile/global.model-1:0";
    assert_eq!(ending(&client, "region-a", named), Ending::Exited(0));
    assert_eq!(home.starts(), 1);
    let own = std::env::current_dir().expect("the case's own directory");
    let up: PathBuf = own.components().skip(1).map(|_| "..").collect();
    let client = ChildClient {
        home: up.join(home.0.strip_prefix("/").expect("an absolute home")),
        ..client
    };
    assert!(client.home.join("starts").exists(), "the same directory");
    let relative = ending(&client, "region-a", "model-1");
    assert_eq!(relative, Ending::NotStarted);
    assert_eq!(home.starts(), 1);
}

#[test]
fn a_child_that_never_ends_is_killed_and_reaped_at_the_deadline() {
    const DEADLINE: u64 = 50;
    let home = Home::new("deadline");
    let (client, clock) = home.client("read -r line < hold", DEADLINE);
    clock.holds(home.hold());
    assert_eq!(fault(client), ModelFault::Unknown);
    assert_eq!(clock.passed(), DEADLINE);
    assert!(home.child_is_gone());
}

#[test]
fn a_deadline_beyond_the_clock_range_ends_at_its_last_reading() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Last(AtomicUsize);
    impl Clock for Last {
        fn now(&self) -> Timestamp {
            let read = self.0.fetch_add(1, Ordering::Relaxed);
            assert!(read <= 1, "attempt continued beyond the last reading");
            Timestamp::from_millis(if read == 0 { u64::MAX - 1 } else { u64::MAX })
        }
    }
    let home = Home::new("last-reading");
    let _hold = home.hold();
    let (client, _) = home.client("read -r line < hold", 2);
    let client = ChildClient {
        clock: Arc::new(Last(AtomicUsize::new(0))),
        ..client
    };
    assert_eq!(fault(client), ModelFault::Unknown);
}

#[test]
fn a_limit_past_the_clocks_range_leaves_a_child_until_it_ends() {
    use std::io::Write;
    use std::sync::Mutex;
    struct Freeing(Mutex<(u32, fs::File)>);
    impl Clock for Freeing {
        fn now(&self) -> Timestamp {
            let mut state = self.0.lock().unwrap();
            state.0 += 1;
            if state.0 == 2 {
                state.1.write_all(b"\n").expect("the hold takes a line");
            }
            Timestamp::from_millis(2)
        }
    }
    let home = Home::new("far");
    let (client, _) = home.client("read -r line < hold\n/bin/cat answer", LONG);
    let client = ChildClient {
        deadline_ms: u64::MAX - 1,
        clock: Arc::new(Freeing(Mutex::new((0, home.hold())))),
        ..client
    };
    let exchange = client.attempt("region-a", &model(), NEEDED.as_bytes());
    assert_eq!(exchange.ending, Ending::Exited(0));
    assert_eq!(exchange.output, ANSWER.as_bytes());
}

#[test]
fn a_deadline_counts_from_the_reading_ahead_of_the_start() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Jumping(AtomicUsize);
    impl Clock for Jumping {
        fn now(&self) -> Timestamp {
            let read = self.0.fetch_add(1, Ordering::Relaxed);
            assert!(read <= 1, "the attempt went on at its deadline");
            Timestamp::from_millis(if read == 0 { 1_000 } else { 1_050 })
        }
    }
    let home = Home::new("counted");
    let _hold = home.hold();
    let (client, _) = home.client("read -r line < hold", 50);
    let client = ChildClient {
        clock: Arc::new(Jumping(AtomicUsize::new(0))),
        ..client
    };
    assert_eq!(fault(client), ModelFault::Unknown);
}

#[test]
fn a_file_put_in_place_at_the_first_reading_is_started() {
    use std::sync::Mutex;
    struct Placing(Mutex<Option<[PathBuf; 2]>>);
    impl Clock for Placing {
        fn now(&self) -> Timestamp {
            if let Some([aside, place]) = self.0.lock().unwrap().take() {
                fs::rename(aside, place).expect("the client's file moves into its place");
            }
            Timestamp::from_millis(1)
        }
    }
    let home = Home::new("ahead");
    let (client, _) = home.client("/bin/cat answer", LONG);
    let aside = home.0.join("aside");
    fs::rename(&client.path, &aside).expect("the client's file moves aside");
    let places = [aside, client.path.clone()];
    let client = ChildClient {
        clock: Arc::new(Placing(Mutex::new(Some(places)))),
        ..client
    };
    let exchange = client.attempt("region-a", &model(), NEEDED.as_bytes());
    assert_eq!(exchange.ending, Ending::Exited(0));
    assert_eq!(home.starts(), 1);
}

struct Broken(Arc<Stepped>);

impl Clock for Broken {
    fn now(&self) -> Timestamp {
        let now = self.0.now();
        assert!(self.0.passed() < 5, "the case's clock breaks");
        now
    }
}

#[test]
fn a_clock_that_panics_leaves_no_child() {
    let home = Home::new("panic");
    let (client, clock) = home.client("read -r line < hold", LONG);
    clock.holds(home.hold());
    let client = ChildClient {
        clock: Arc::new(Broken(clock)),
        ..client
    };
    let attempt = || client.attempt("region-a", &model(), NEEDED.as_bytes());
    assert!(catch_unwind(AssertUnwindSafe(attempt)).is_err());
    assert!(home.child_is_gone());
}

#[test]
fn a_pipe_held_past_the_childs_exit_keeps_the_attempt_until_it_ends_or_the_deadline() {
    const DEADLINE: u64 = 50;
    let home = Home::new("held");
    let behind = "( while [ -d /proc/$$ ]; do :; done; /bin/cat answer ) &";
    let (client, _) = home.client(behind, LONG);
    let adapter = over(client);
    let answer = forward(&adapter, 1, NEEDED.as_bytes()).expect("an answer");
    assert_eq!(answer.output, ANSWER.as_bytes());
    for (case, holder) in [
        ("held-both", "( read -r line < hold )"),
        ("held-output", "( read -r line < hold ) 2>/dev/null"),
        ("held-error", "( read -r line < hold ) >/dev/null"),
    ] {
        let home = Home::new(case);
        let (client, clock) = home.client(&format!("{holder} & exit 252"), DEADLINE);
        clock.holds(home.hold());
        assert_eq!(fault(client), ModelFault::Unknown, "{case}");
        assert_eq!(clock.passed(), DEADLINE, "{case}");
    }
}

#[test]
fn bytes_past_each_bound_are_read_and_dropped() {
    let home = Home::new("bounds");
    let unread = vec![b' '; 1_048_577];
    let flood = "printf a; /usr/bin/head -c 3145727 /dev/zero";
    let (client, _) = home.client(flood, LONG);
    let exchange = client.attempt("region-a", &model(), &unread);
    assert_eq!(exchange.ending, Ending::Exited(0));
    let held = (exchange.output.len(), exchange.output[0]);
    assert_eq!(held, (1_048_578, b'a'));
    let flood = "{ printf e; /usr/bin/head -c 1048575 /dev/zero; } >&2; exit 254";
    let (client, _) = home.client(flood, LONG);
    let exchange = client.attempt("region-a", &model(), &unread);
    assert_eq!(exchange.ending, Ending::Exited(254));
    assert_eq!(exchange.error.map(|held| held.len()), None);
}

#[test]
fn a_cut_error_text_charges_the_hold_and_a_whole_one_reads_its_code() {
    const OBJECT: &str = r#"{"Code":"ThrottlingException","Message":"m"}"#;
    let hold = Cost::from_billionths(123);
    for (case, length, behind, class, charged) in [
        ("error-cut", 16_385, "further text", ModelFault::Server, 123),
        ("error-past", 16_385, "", ModelFault::Server, 123),
        ("error-whole", 16_384, "", ModelFault::Throttled, 0),
    ] {
        let home = Home::new(case);
        let text = format!("{OBJECT:<length$}{behind}");
        fs::write(home.0.join("error"), text).expect("the error text's file");
        let (client, _) = home.client("/bin/cat error >&2; exit 254", LONG);
        let fault = fault(client);
        let got = (fault, fault.charge(hold).billionths());
        assert_eq!(got, (class, charged), "{case}");
    }
}

fn reader_of(pipe: &str) -> Option<i32> {
    let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
    let named = |path| fs::read_link(path).is_ok_and(|link| link.as_os_str() == pipe);
    let entry = table
        .map(|entry| entry.expect("an entry"))
        .find(|entry| named(entry.path()))?;
    let number = entry
        .file_name()
        .to_str()
        .and_then(|name| name.parse().ok());
    Some(number.expect("a descriptor's number"))
}

struct Unblocking {
    clock: Arc<Stepped>,
    pipe: PathBuf,
    state: Mutex<(u32, fs::File)>,
}

impl Clock for Unblocking {
    fn now(&self) -> Timestamp {
        let mut state = self.state.lock().unwrap();
        let pipe = fs::read_to_string(&self.pipe).unwrap_or_default();
        if let Some(pipe) = pipe.strip_suffix('\n') {
            let goes_on = match (state.0, reader_of(pipe)) {
                (0, Some(number)) => {
                    // SAFETY: `ChildStderr` keeps `number` open while its reader waits for more text. The child holds
                    // the write end and waits for the line that this clock writes after `try_clone_to_owned`.
                    let reader = unsafe { BorrowedFd::borrow_raw(number) };
                    let shared = reader.try_clone_to_owned().expect("a duplicate");
                    let unblocked = UnixStream::from(shared).set_nonblocking(true);
                    unblocked.expect("the pipe's read end takes the flag");
                    true
                }
                (1, None) => true,
                _ => false,
            };
            if goes_on {
                state.1.write_all(b"\n").expect("the hold takes a line");
                state.0 += 1;
            }
        }
        self.clock.now()
    }
}

fn with_a_failing_read(case: &str, status: i32) -> (Home, ChildClient) {
    let home = Home::new(case);
    let script = format!(
        r#"trap '' PIPE
/bin/cat answer
printf '{{"Code":"ThrottlingException","Message":"m"}}' >&2
/usr/bin/readlink /proc/$$/fd/2 > pipe
read -r line < hold
printf ' ' >&2
read -r line < hold
exit {status}"#
    );
    let (client, clock) = home.client(&script, LONG);
    let clock = Unblocking {
        clock,
        pipe: home.0.join("pipe"),
        state: Mutex::new((0, home.hold())),
    };
    let client = ChildClient {
        clock: Arc::new(clock),
        ..client
    };
    (home, client)
}

#[test]
fn a_failed_read_of_a_childs_error_text_keeps_its_status_and_gives_no_text() {
    use ModelFault::{Invalid, Server, Unauthorized};
    let hold = Cost::from_billionths(123);
    for (status, class, charged) in [
        (252, Invalid, 0),
        (253, Unauthorized, 0),
        (254, Server, 123),
    ] {
        let (_home, client) = with_a_failing_read(&format!("unread-{status}"), status);
        let exchange = client.attempt("region-a", &model(), NEEDED.as_bytes());
        assert_eq!(exchange.ending, Ending::Exited(status));
        assert_eq!(exchange.output, ANSWER.as_bytes(), "{status}");
        assert_eq!(exchange.error, None, "{status}");
        let (_home, client) = with_a_failing_read(&format!("charged-{status}"), status);
        let fault = fault(client);
        let got = (fault, fault.charge(hold).billionths());
        assert_eq!(got, (class, charged), "{status}");
    }
}

#[test]
fn each_child_gets_the_region_and_the_model_of_its_own_attempt() {
    let home = Home::new("each");
    let (client, _) = home.client(r#"printf '%s\n' "$@" > words"#, LONG);
    let other = tod_core::records::ModelVersion::new("model-2").expect("a valid label");
    for (region, model) in [("region-a", model()), ("region-b", other)] {
        let exchange = client.attempt(region, &model, NEEDED.as_bytes());
        assert_eq!(exchange.ending, Ending::Exited(0), "{region}");
        let words = home.read("words");
        let words: Vec<_> = words.lines().collect();
        let named = ["--region", region, "--model-id", model.as_str()];
        assert_eq!(words[15..19], named, "{words:?}");
    }
}

#[test]
fn a_body_as_long_as_a_frames_greatest_body_reaches_a_child_byte_for_byte() {
    let home = Home::new("long");
    let (client, _) = home.client("/bin/cat > body", LONG);
    let mut body = vec![b' '; tod_core::run::MAX_FRAME_BODY_LEN];
    body[..NEEDED.len()].copy_from_slice(NEEDED.as_bytes());
    *body.last_mut().expect("a last byte") = b'\n';
    let exchange = client.attempt("region-a", &model(), &body);
    assert_eq!(exchange.ending, Ending::Exited(0));
    let received = fs::read(home.0.join("body")).expect("the body's file");
    assert!(received == body, "{} bytes received", received.len());
}

#[test]
fn a_child_gets_no_variable_that_the_cases_own_process_holds_for_the_client() {
    const INNER: &str = "TOD_MODEL_CLI_INNER_CASE";
    const CASE: &str =
        "attempt::a_child_gets_no_variable_that_the_cases_own_process_holds_for_the_client";
    const HELD: [&str; 10] = [
        "AWS_PROFILE",
        "AWS_REGION",
        "AWS_DEFAULT_REGION",
        "AWS_ACCESS_KEY_ID",
        "AWS_SESSION_TOKEN",
        "AWS_ENDPOINT_URL",
        "AWS_MAX_ATTEMPTS",
        "AWS_RETRY_MODE",
        "AWS_PAGER",
        "PAGER",
    ];
    let Some(ran) = std::env::var_os(INNER) else {
        let home = Home::new("outer");
        let ran = home.0.join("ran");
        let inner = std::process::Command::new(std::env::current_exe().expect("the case's file"))
            .args(["--exact", CASE, "--nocapture"])
            .env(INNER, &ran)
            .envs(HELD.map(|name| (name, "marker-41c9")))
            .output()
            .expect("the case's file runs");
        let shown = String::from_utf8_lossy(&inner.stderr);
        assert!(inner.status.success(), "{shown}");
        assert!(ran.exists(), "the case ran in no process of its own");
        return;
    };
    let home = started("inner", NEEDED);
    let directory = home.0.to_str().expect("a UTF-8 path");
    let mut environment = home.environment();
    environment.sort();
    let want = [
        "AWS_CLI_SESSION_ID_DISABLED=true",
        "AWS_CONFIG_FILE=/dev/null",
        "AWS_MAX_ATTEMPTS=1",
        "AWS_METADATA_SERVICE_NUM_ATTEMPTS=1",
        "AWS_METADATA_SERVICE_TIMEOUT=1",
        "AWS_SHARED_CREDENTIALS_FILE=/dev/null",
        "BOTO_CONFIG=/dev/null",
        &format!("HOME={directory}"),
    ];
    assert_eq!(environment, want);
    fs::write(ran, "").expect("the outer case's file");
}

#[test]
fn a_client_that_closes_standard_input_ahead_of_the_bodys_end_gives_no_answer() {
    let home = Home::new("cut");
    let script = "/usr/bin/head -c 10 > part\nexec 0<&-\n/bin/cat answer";
    let (client, _) = home.client(script, LONG);
    assert_eq!(fault(client), ModelFault::Unknown);
}

#[test]
fn a_body_still_unread_behind_the_childs_exit_gives_no_answer_at_the_deadline() {
    const DEADLINE: u64 = 50;
    let home = Home::new("held-input");
    let holder = "( read -r line < hold ) > /dev/null 2>&1 &";
    let script = format!("exec 3<&0 0< /dev/null\n{holder}\n/bin/cat answer");
    let (client, clock) = home.client(&script, DEADLINE);
    clock.holds(home.hold());
    assert_eq!(fault(client), ModelFault::Unknown);
    assert_eq!(clock.passed(), DEADLINE);
}
