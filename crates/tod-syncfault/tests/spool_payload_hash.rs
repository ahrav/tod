use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{ContentHash, DeliveryKey, EventKind, Position, SourceId, Timestamp};
use tod_intake_spool::IntakeSpool;

fn letters(key: &str, count: usize) -> Vec<u8> {
    let mut bytes = format!("{key}:").into_bytes();
    let fill = key.bytes().fold(0_u8, u8::wrapping_add) % 26;
    bytes.resize(bytes.len() + count, b'a' + fill);
    bytes
}

fn arrival(key: &str, count: usize) -> Arrival {
    let kind = EventKind::new("feed.mail").expect("an event kind");
    let key = DeliveryKey::new(key).expect("a delivery key");
    Arrival::new(key.clone(), kind, Vec::new(), letters(key.as_str(), count))
}

fn source() -> SourceId {
    SourceId::new("feed").expect("a source's name")
}

fn now() -> Timestamp {
    Timestamp::from_millis(1_800_000_000_000)
}

fn micros(time: Duration) -> f64 {
    time.as_secs_f64() * 1e6
}

fn mean_median_least(times: &mut [Duration]) -> (f64, f64, f64) {
    times.sort();
    let total: Duration = times.iter().sum();
    let mean = micros(total) / times.len() as f64;
    (mean, micros(times[times.len() / 2]), micros(times[0]))
}

fn layout_and_columns(dir: &Path) -> (i64, String) {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
    let file =
        Connection::open_with_flags(dir.join("spool.db"), flags).expect("open the spool's file");
    let layout = file.query_row("PRAGMA user_version", [], |row| row.get(0));
    let mut columns = file
        .prepare("SELECT name FROM pragma_table_info('delivery')")
        .expect("name the columns");
    let names = columns.query_map([], |row| row.get::<_, String>(0));
    let names: Vec<String> = names.expect("read the columns").flatten().collect();
    (layout.expect("read the layout number"), names.join(","))
}

#[test]
fn appends_and_reads_timed_under_the_directory_named_by_the_environment() {
    let Ok(dir) = std::env::var("SPOOL_COST_DIR") else {
        return;
    };
    let word =
        |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let sizes = word("SPOOL_COST_SIZES", "200 2000 16000 262144 1048576");
    let count: usize = word("SPOOL_COST_COUNT", "200").parse().expect("a count");
    let tag = word("SPOOL_COST_TAG", "-");
    for size in sizes
        .split(' ')
        .map(|size| size.parse::<usize>().expect("a size"))
    {
        let at = PathBuf::from(&dir).join(format!("cost-{}-{size}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        let spool = IntakeSpool::create(&at, now()).expect("create the spool");
        let arrivals: Vec<Arrival> = (0..count)
            .map(|nth| arrival(&format!("k{nth}"), size))
            .collect();
        let mut hashing = Vec::with_capacity(count);
        for arrival in &arrivals {
            let begun = Instant::now();
            std::hint::black_box(ContentHash::of(arrival.payload()));
            hashing.push(begun.elapsed());
        }
        let mut appends = Vec::with_capacity(count);
        for arrival in &arrivals {
            let begun = Instant::now();
            spool
                .append(&source(), arrival)
                .expect("the spool takes the delivery");
            appends.push(begun.elapsed());
        }
        let mut after: Position = spool.acked(&source()).expect("the acknowledged position");
        let (mut reads, mut acks, mut read) = (Vec::new(), Vec::new(), 0);
        while read < count {
            let begun = Instant::now();
            let batch = spool.read(&source(), after, 30).expect("read a batch");
            reads.push(begun.elapsed());
            for (arrival, fed) in batch.arrivals().iter().zip(&arrivals[read..]) {
                assert_eq!(arrival.payload(), fed.payload());
            }
            read += batch.arrivals().len();
            after = batch.position();
            let begun = Instant::now();
            spool.ack(&source(), after).expect("acknowledge the batch");
            acks.push(begun.elapsed());
        }
        let per_read: Duration = reads.iter().sum::<Duration>() / count as u32;
        let bytes = fs::metadata(at.join("spool.db")).map_or(0, |file| file.len());
        let (layout, _) = layout_and_columns(&at);
        let hash = mean_median_least(&mut hashing);
        let append = mean_median_least(&mut appends);
        let ack = mean_median_least(&mut acks);
        println!(
            "COST\t{tag}\tlayout={layout}\tsize={size}\tcount={count}\tappend_us mean={:.1} median={:.1} min={:.1}\t\
             read_us_a_delivery={:.2}\tack_us mean={:.1} median={:.1}\thash_us mean={:.2} median={:.2}\tfile_bytes={bytes}",
            append.0,
            append.1,
            append.2,
            micros(per_read),
            ack.0,
            ack.1,
            hash.0,
            hash.1
        );
        drop(spool);
        fs::remove_dir_all(&at).expect("remove the spool");
    }
}

#[test]
fn a_spool_under_the_directory_named_by_the_environment_is_made_or_read() {
    let Ok(dir) = std::env::var("SPOOL_CROSS_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let step = std::env::var("SPOOL_CROSS").unwrap_or_default();
    let fed = [("c0", 2_000), ("c1", 16_000), ("c2", 300_000)];
    if step == "make" {
        let spool = IntakeSpool::create(&dir, now()).expect("create the spool");
        for (key, size) in fed {
            let appended = spool.append(&source(), &arrival(key, size));
            appended.expect("the spool takes the delivery");
        }
        drop(spool);
        let (layout, columns) = layout_and_columns(&dir);
        println!("CROSS\tmake\tlayout={layout}\tcolumns={columns}");
        return;
    }
    let (layout, columns) = layout_and_columns(&dir);
    println!("CROSS\t{step}\tfound layout={layout}\tcolumns={columns}");
    let spool = match IntakeSpool::open(&dir) {
        Ok(spool) => spool,
        Err(error) => {
            println!("CROSS\t{step}\topen refused: {error}");
            return;
        }
    };
    let acked = spool.acked(&source()).expect("the acknowledged position");
    match spool.read(&source(), acked, 100) {
        Ok(batch) => {
            let read = batch.arrivals();
            let same = |(arrival, (key, size)): &(&Arrival, (&str, usize))| {
                arrival.payload() == letters(key, *size)
            };
            let whole = read.iter().zip(fed).filter(same).count();
            println!(
                "CROSS\t{step}\tread {} deliveries, {whole} with the bytes that were fed",
                read.len()
            );
        }
        Err(error) => println!("CROSS\t{step}\tread refused: {:?} {error}", error.kind()),
    }
    let more = [format!("{step}-0"), format!("{step}-1")];
    let appended: Vec<String> = more
        .iter()
        .map(|key| match spool.append(&source(), &arrival(key, 16_000)) {
            Ok(_) => "ok".to_owned(),
            Err(error) => format!("{:?}", error.kind()),
        })
        .collect();
    let again = spool.read(&source(), acked, 100);
    let count = again.as_ref().map_or(0, |batch| batch.arrivals().len());
    let (layout, columns) = layout_and_columns(&dir);
    println!(
        "CROSS\t{step}\tappends {}\tthen read {count} deliveries\tlayout={layout}\tcolumns={columns}",
        appended.join(",")
    );
}
