use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tod_intake_spool::IntakeSpool;

use super::{RANGE, WordRoot, data, knob, manager, names_under, support, word_said};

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
                let put = spool.append(&source, &support::arrival(&id)).ok()?;
                Some((put.get(), from.elapsed().as_micros()))
            });
            let said = word_said(&d, None);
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
            println!(
                "{label}: try {nth}: ready={ready:?}; the writer (position, us behind its start): {wrote:?}; \
                 the word: code={:?} out={:?} err={:?} in {} ms; the retired spool: {old:?}; the spool: {new:?}",
                said.0, said.1, said.2, said.3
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

fn spelled(kept: &Path, row: &str) {
    let label = format!("word-{row}");
    let at = WordRoot::copied(&label, kept);
    let d = data(at.root());
    at.to_its_end(&label);
    let named = if row == "link" {
        let link = at.side.dir.join("link-to-data");
        std::os::unix::fs::symlink(&d, &link).expect("the link is made");
        link
    } else {
        d.join("spool").join("..")
    };
    let spelling = if row == "link" {
        "a link to the root"
    } else {
        "<root>/spool/.."
    };
    let ahead = names_under(&d);
    let said = word_said(&named, None);
    at.told(&format!("{label}: the root named as {spelling}"), &said);
    println!(
        "{label}: names ahead of the word {ahead:?}; the spool behind it: {}",
        spool_reads(&d.join("spool")).0
    );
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
            "link" | "through-spool" => spelled(&kept, row),
            "window" => window(&kept),
            other => panic!("no such row: {other}"),
        }
    }
}
