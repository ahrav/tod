use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

use destination_dir::scratch::Scratch;
use destination_dir::sequence::numbered;
use destination_dir::{DirDestination, Durability, WRITE_SUFFIX, head_at, held, receipt_of};
use tod_core::ports::destination::Destination;

const KILLS: usize = 20;

/// Kills a delivering process `KILLS` times in each mode, 40 to 135 ms after its start. Behind each kill a new
/// handle finds each delivery whose number the process printed, with its whole payload, and every write's
/// file in the directory states its own length. It returns the deliveries found and the private files left.
fn killed(mode: &str, durability: Durability) -> (usize, usize) {
    let scratch = Scratch::new("kill");
    let root = scratch.root();
    drop(DirDestination::create(&root, durability).expect("a new directory"));
    let mut first = 0;
    for kill in 0..KILLS {
        let mut child = Command::new(env!("CARGO_BIN_EXE_deliverer"))
            .args([root.as_os_str(), mode.as_ref(), first.to_string().as_ref()])
            .stdout(Stdio::piped())
            .spawn()
            .expect("the deliverer starts");
        std::thread::sleep(Duration::from_millis(40 + 5 * kill as u64));
        child.kill().expect("the deliverer is killed");
        let printed = BufReader::new(child.stdout.take().expect("a piped output"));
        let numbers: Vec<u64> = printed
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| line.parse().ok())
            .collect();
        child.wait().expect("the deliverer ends");

        let handle = DirDestination::open(&root, durability).expect("the directory opens");
        for n in &numbers {
            let (record, payload) = numbered(*n);
            assert_eq!(
                handle.lookup(&record),
                Ok(Some(receipt_of(record.id))),
                "delivery {n} is found behind the kill"
            );
            assert!(
                held(&root, record.id).expect("the directory reads") == [payload],
                "delivery {n} is held whole"
            );
        }
        first = numbers.last().map_or(first, |last| last + 1);
        // The delivery in flight at the kill is absent or whole, and a second delivery of it answers.
        let (record, payload) = numbered(first);
        handle.deliver(&record, &payload).expect("deliver answers");
        assert!(
            held(&root, record.id).expect("the directory reads") == [payload],
            "delivery {first} is held whole"
        );
        first += 1;
    }
    let mut private = 0;
    for entry in std::fs::read_dir(&root).expect("the directory reads") {
        let entry = entry.expect("an entry reads");
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(WRITE_SUFFIX) {
            assert!(
                matches!(head_at(&entry.path()), Ok(Some(_))),
                "{name} states its own length"
            );
        } else {
            private += usize::from(name.starts_with(".making-"));
        }
    }
    (first as usize, private)
}

#[test]
fn a_killed_delivery_leaves_each_write_whole_or_absent() {
    for (mode, durability) in [("full", Durability::Full), ("none", Durability::None)] {
        let (found, private) = killed(mode, durability);
        println!(
            "{mode}: {KILLS} kills, {found} deliveries found whole, {private} private files left"
        );
        assert!(found >= KILLS, "each round delivers");
    }
}
