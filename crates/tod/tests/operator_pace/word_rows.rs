use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tod_intake_spool::IntakeSpool;

use super::{RANGE, WordRoot, binary, data, knob, manager, names_under, support, word_said};

fn sized(dir: &Path) -> Vec<(String, u64)> {
    let size = |name: &String| std::fs::metadata(dir.join(name)).map_or(0, |held| held.len());
    let names = names_under(dir);
    names
        .into_iter()
        .map(|name| {
            let bytes = size(&name);
            (name, bytes)
        })
        .collect()
}

fn spool_reads(dir: &Path) -> (String, u64) {
    let source = support::source();
    let read = || -> Result<(String, u64), String> {
        let spool = IntakeSpool::open(dir).map_err(|error| error.to_string())?;
        let left = spool.left(&source).map_err(|error| error.to_string())?;
        let last = spool
            .last(&source)
            .map_err(|error| error.to_string())?
            .get();
        let acked = spool
            .acked(&source)
            .map_err(|error| error.to_string())?
            .get();
        let unread = last - acked;
        Ok((
            format!("left={left} last={last} acked={acked} unread={unread}"),
            unread,
        ))
    };
    read().unwrap_or_else(|error| (format!("did not read: {error}"), 0))
}

fn held(kept: &Path, late: bool) {
    let label = if late {
        "word-late-holder"
    } else {
        "word-held"
    };
    let at = WordRoot::copied(label, kept);
    let d = data(at.root());
    at.to_its_end(label);
    let holder = (!late).then(|| IntakeSpool::open(&d.join("spool")).expect("the holder opens"));
    let ahead = names_under(&d);
    let release = AtomicBool::new(false);
    let said = std::thread::scope(|scope| {
        let lock = scope.spawn(|| {
            let seen = || names_under(&d).iter().any(|name| !ahead.contains(name));
            while late && !release.load(Ordering::SeqCst) && !seen() {
                std::hint::spin_loop();
            }
            let dir = std::fs::File::open(d.join("spool")).expect("the spool directory opens");
            let locked = late && dir.lock_shared().is_ok();
            while !release.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            locked
        });
        let said = word_said(&d, None);
        release.store(true, Ordering::SeqCst);
        let locked = lock.join().expect("the late holder ends");
        println!("{label}: a late holder took a shared lock of the spool directory: {locked}");
        said
    });
    at.told(
        &format!("{label}: while a second process holds the spool open"),
        &said,
    );
    let behind = names_under(&d);
    for name in behind.iter().filter(|name| !ahead.contains(name)) {
        println!(
            "{label}: the refused word left the new entry {name}, which holds {:?}",
            names_under(&d.join(name))
        );
    }
    println!(
        "{label}: names ahead of the refused word {ahead:?}; the spool behind it: {}",
        spool_reads(&d.join("spool")).0
    );
    drop(holder);
    let again = word_said(&d, None);
    at.told(&format!("{label}: once the holder has closed"), &again);
    let (unit, came) = at.up(label, "word-held");
    let (_, answers) = at.posts(&format!("{label}-new"), 8);
    let rested = at.at_rest(Duration::from_secs(60));
    let took = unit.stop();
    drop(unit);
    println!(
        "{label}: the start behind the word: came={came}; eight new keys answered {answers:?}; at rest \
         {rested}; its stop {took} ms; under data: {:?}",
        names_under(&d)
    );
    let third = word_said(&d, None);
    at.told(
        &format!("{label}: the word behind that start and its stop"),
        &third,
    );
    at.finish();
}

fn window(kept: &Path) {
    let label = "word-window";
    let at = WordRoot::copied(label, kept);
    let d = data(at.root());
    at.to_its_end(label);
    let (source, dir) = (support::source(), d.join("spool"));
    let tries = knob("TOD_WORDROWS_TRIES", 100);
    let wait = Duration::from_micros(knob("TOD_WORDROWS_WAIT_US", 0));
    let hold = Duration::from_micros(knob("TOD_WORDROWS_HOLD_US", 0));
    let delay = knob("TOD_WORDROWS_DELAY_US", 0);
    let mut tally: BTreeMap<String, u64> = BTreeMap::new();
    let mut shown = 0;
    for nth in 0..tries {
        let stood = spool_reads(&dir);
        let ready = if stood.1 > 0 || stood.0.starts_with(&format!("left={RANGE} ")) {
            let (unit, came) = at.up(label, "word-use");
            let (_, answers) = at.posts(&format!("{label}-use-{nth}"), 2);
            let rested = at.at_rest(Duration::from_secs(60));
            unit.stop();
            drop(unit);
            format!("a unit took two posts: came={came} {answers:?} rested={rested}")
        } else {
            "as it stood".to_owned()
        };
        let ahead = names_under(&d);
        let halt = AtomicBool::new(false);
        let (said, wrote) = std::thread::scope(|scope| {
            let writer = scope.spawn(|| {
                let from = Instant::now();
                let seen = || names_under(&d).iter().any(|name| !ahead.contains(name));
                while !halt.load(Ordering::SeqCst) && !seen() {
                    std::hint::spin_loop();
                }
                if halt.load(Ordering::SeqCst) {
                    return None;
                }
                std::thread::sleep(wait);
                let id = format!("{label}-late-{nth}");
                let spool = IntakeSpool::open(&dir).ok()?;
                let opened = from.elapsed().as_micros();
                std::thread::sleep(hold);
                let stood = names_under(&d);
                let put = match spool.append(&source, &support::arrival(&id)) {
                    Ok(put) => put,
                    Err(error) => {
                        println!(
                            "{label}: try {nth}: the handle opened {opened} us behind the writer's start \
                             and held {} us; under data at its append {stood:?}; the append answered \
                             {error:?}",
                            hold.as_micros()
                        );
                        return None;
                    }
                };
                if !hold.is_zero() {
                    println!(
                        "{label}: try {nth}: the handle opened {opened} us behind the writer's start and \
                         held {} us; under data at its append {stood:?}; the append answered position \
                         {}",
                        hold.as_micros(),
                        put.get()
                    );
                }
                Some((put.get(), from.elapsed().as_micros()))
            });
            let said = if delay > 0 {
                traced_word(&d, &at.side.dir.join("word.trace"), label, delay)
            } else {
                word_said(&d, None)
            };
            halt.store(true, Ordering::SeqCst);
            (said, writer.join().expect("the writer ends"))
        });
        let retired = said.1.iter().flat_map(|line| line.split(' '));
        let retired = retired
            .filter_map(|part| part.strip_prefix("retired="))
            .next();
        let retired: Option<PathBuf> = retired.map(|name| d.join(name));
        let old = retired.as_ref().map(|dir| spool_reads(dir));
        let new = spool_reads(&dir);
        let kind = match (&said.0, &wrote, &old) {
            (Some(0), Some(_), Some((_, 1..))) => {
                "the word ran and the retired spool holds the delivery unread"
            }
            (Some(0), Some(_), _) if new.1 > 0 => {
                "the word ran and the new spool holds the delivery"
            }
            (Some(0), Some(_), _) => "the word ran and neither spool reads the delivery unread",
            (Some(0), None, _) => "the word ran and the writer appended nothing",
            (_, _, _)
                if said
                    .2
                    .iter()
                    .any(|line| line.contains("another open handle")) =>
            {
                "the word refused: another open handle holds the spool"
            }
            (_, _, _) if said.2.iter().any(|line| line.contains("not acknowledged")) => {
                "the word refused: deliveries are not acknowledged"
            }
            _ => "another answer",
        };
        *tally.entry(kind.to_owned()).or_default() += 1;
        if shown < 6 || kind.contains("retired") && shown < 16 || kind == "another answer" {
            shown += 1;
            let held = retired.as_ref().map(|dir| names_under(dir));
            println!(
                "{label}: try {nth}: ready={ready:?}; the writer (position, us behind its start): {wrote:?}; \
                 the word: code={:?} out={:?} err={:?} in {} ms; the retired spool: {old:?}, its entries \
                 {held:?}; the spool: {new:?}, its entries {:?}",
                said.0,
                said.1,
                said.2,
                said.3,
                names_under(&dir)
            );
        }
    }
    println!(
        "{label}: {tries} tries of the word beside a writer that opens the spool, appends one delivery and \
         closes once a new entry stands under data, {} us behind its sight: {tally:#?}; under data: {} entries",
        wait.as_micros(),
        names_under(&d).len()
    );
    at.finish();
}

fn traced_word(
    named: &Path,
    trace: &Path,
    label: &str,
    delay_us: u64,
) -> (Option<i32>, Vec<String>, Vec<String>, u128) {
    let mut command = std::process::Command::new("strace");
    let calls = "trace=flock,renameat2,renameat,rename,fsync,readlink";
    if std::env::var("TOD_WORDROWS_TRACE").is_ok_and(|kind| kind == "bpf") {
        command.arg("--seccomp-bpf");
    }
    command.args(["-f", "-ttt", "-T", "-e", calls]);
    if let Ok(inject) = std::env::var("TOD_WORDROWS_INJECT") {
        command.args(["-e", &format!("inject={inject}")]);
    }
    if delay_us > 0 {
        command.args(["-e", &format!("inject=renameat2:delay_enter={delay_us}")]);
    }
    command.arg("-o");
    command.arg(trace).arg(env!("CARGO_BIN_EXE_tod"));
    command.arg("replace-spool").arg(named);
    let from = Instant::now();
    let output = command
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the tracer runs");
    let took = from.elapsed().as_millis();
    let lines = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes).into_owned();
        text.lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let traced = std::fs::read_to_string(trace).unwrap_or_default();
    let traced: Vec<&str> = traced.lines().collect();
    let exchange = traced
        .iter()
        .position(|line| line.contains("RENAME_EXCHANGE"));
    let from_line = exchange.map_or(traced.len().saturating_sub(12), |at| at.saturating_sub(6));
    for line in &traced[from_line..] {
        println!("{label}: traced: {line}");
    }
    (
        output.status.code(),
        lines(&output.stdout),
        lines(&output.stderr),
        took,
    )
}

fn spelled(kept: &Path, row: &str) {
    let label = format!("word-{row}");
    let at = WordRoot::copied(&label, kept);
    let d = data(at.root());
    at.to_its_end(&label);
    let inside = d.join("spool").join("inside");
    let (named, spelling) = match row {
        "link" => {
            let link = at.side.dir.join("link-to-data");
            std::os::unix::fs::symlink(&d, &link).expect("the link is made");
            (link, "a link to the root")
        }
        "mid-link" => {
            let link = at.side.dir.join("link-to-above");
            let above = d.parent().expect("a directory above data");
            std::os::unix::fs::symlink(above, &link).expect("the link is made");
            let last = d.file_name().expect("the name of data");
            (
                link.join(last),
                "a link to the directory above the root, then the root's name",
            )
        }
        "inside" => {
            std::fs::create_dir(&inside).expect("a directory inside the spool");
            (inside.join("..").join(".."), "<root>/spool/inside/../..")
        }
        "inside-link" => {
            let up = d.join("spool").join("up");
            std::os::unix::fs::symlink("..", &up).expect("a link inside the spool");
            (up.join("."), "<root>/spool/up/. where up is a link to ..")
        }
        "dot" => (d.join("."), "<root>/."),
        "plain" => (d.clone(), "<root>"),
        _ => (d.join("spool").join(".."), "<root>/spool/.."),
    };
    if std::env::var_os("TOD_WORDROWS_STATUS_FIRST").is_some() {
        let before = sized(&d.join("spool"));
        let said = binary(at.root(), &["status"]);
        println!(
            "{label}: ahead of the word the spool's files {before:?}; the status word: {said}; the \
             spool's files behind it {:?}",
            sized(&d.join("spool"))
        );
    }
    let ahead = names_under(&d);
    let said = if std::env::var_os("TOD_WORDROWS_TRACE").is_some() {
        traced_word(&named, &at.side.dir.join("word.trace"), &label, 0)
    } else {
        word_said(&named, None)
    };
    at.told(&format!("{label}: the root named as {spelling}"), &said);
    println!(
        "{label}: names ahead of the word {ahead:?}; the spool behind it: {}",
        spool_reads(&d.join("spool")).0
    );
    for name in names_under(&d) {
        if name.starts_with("spool-") {
            println!(
                "{label}: behind the word {name} holds {:?}",
                sized(&d.join(&name))
            );
        }
    }
    let again = word_said(&named, None);
    at.told(&format!("{label}: a second word by the same name"), &again);
    let (unit, came) = at.up(&label, "word-spelled");
    let (_, answers) = at.posts(&format!("{label}-new"), 8);
    let rested = at.at_rest(Duration::from_secs(60));
    let took = unit.stop();
    drop(unit);
    println!(
        "{label}: the start behind the word: came={came}; eight new keys answered {answers:?}; at rest \
         {rested}; its stop {took} ms; under data: {:?}",
        names_under(&d)
    );
    let third = word_said(&d, None);
    at.told(
        &format!("{label}: the word behind that start and its stop"),
        &third,
    );
    for name in names_under(&d) {
        if name.starts_with("spool") {
            println!(
                "{label}: behind the third word {name} holds {:?} and reads {}",
                sized(&d.join(&name)),
                spool_reads(&d.join(&name)).0
            );
        }
    }
    at.finish();
}

#[test]
fn the_word_is_said_beside_a_holder_of_the_spool_and_beside_a_late_writer() {
    let Some(kept) = std::env::var_os("TOD_WORD_ROOT").map(PathBuf::from) else {
        return;
    };
    let rows = std::env::var("TOD_WORDROWS").unwrap_or_default();
    if rows.is_empty() || !manager() {
        return;
    }
    for row in rows.split(',') {
        match row {
            "held" => held(&kept, false),
            "late-holder" => held(&kept, true),
            "link" | "through-spool" | "mid-link" | "inside" | "inside-link" | "dot" | "plain" => {
                spelled(&kept, row);
            }
            "window" => window(&kept),
            other => panic!("no such row: {other}"),
        }
    }
}
