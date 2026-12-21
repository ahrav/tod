mod cells;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use retrieval_port::frames::READ;
use retrieval_port::seeded::principals;
use retrieval_socket::desk::wall;
use retrieval_socket::link::{Mend, Sending, Wait};
use retrieval_socket::relay::{DEAF, Knob};
use retrieval_socket::remote::Hand;
use retrieval_socket::scene::{Scene, entry, query};
use tod_core::identity::Identity;
use tod_core::ports::retrieval::{Fault, MemoryKey, SourceName, Staging};

use crate::cells::{Cell, Lay, Staged, outcomes, provider, relay};

fn threads() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"));
    line.map_or_else(String::new, |count| count.trim().to_owned())
}

fn staging(staged: Staged, who: Identity) -> Staging {
    let notes = SourceName::new("notes").expect("a source name");
    let key = |key: &str| MemoryKey::new(key).expect("a key");
    match staged {
        Staged::Again(k) => Staging::Record(entry(who, "notes", k, "qzvkt again")),
        Staged::Delete(k) => Staging::Delete(who.workspace(), notes, key(k)),
        Staged::Hide(k) => Staging::Hide(who, notes, key(k)),
        Staged::Take => Staging::TakeSource(who, notes),
        Staged::Down => Staging::Available(false),
        Staged::SourceDown => Staging::Fault(who.workspace(), notes, Fault::Down),
        Staged::Lag => Staging::Fault(who.workspace(), notes, Fault::Lag),
        Staged::Restart => Staging::Restart,
    }
}

fn play(program: &Path, dir: &Path, cell: &Cell, deadline: u64, group: u64, margin: u64) -> String {
    let people = [principals()[0]];
    let margin = (group == 3).then(|| Duration::from_millis(margin));
    let mut scene = match group {
        0 | 1 => Scene::new(
            program,
            dir,
            &people,
            Arc::new(wall),
            Wait::Clock,
            Mend::Fresh,
        ),
        _ => Scene::relayed(
            program,
            dir,
            &people,
            Mend::Fresh,
            margin,
            Sending::ByDeadline,
        ),
    };
    let lay = |scene: &Scene| {
        scene.record(0, "notes", "k1", "qzvkt one");
        scene.record(0, "notes", "k2", "qzvkt two");
    };
    lay(&scene);
    let asked = query("qzvkt", 8, deadline, &["notes"]);
    let mut calls = vec![scene.timed(0, &asked)];
    let (from, read) = (scene.remote.log().len(), scene.hook.reads());
    let mut deaf = false;
    match &cell.lay {
        Lay::Hooks(hooks) => {
            for (at, staged) in hooks.clone() {
                let held = dir.to_owned();
                scene.hook.ahead(at, move || {
                    let hand = Hand::open(&held);
                    for staged in staged {
                        hand.lay(&staging(staged, people[0]));
                    }
                });
            }
        }
        Lay::Provider(kind, value) => {
            (0..cell.read).for_each(|_| scene.remote.arm(0, READ, 0));
            scene.remote.arm(*kind, READ, *value);
        }
        Lay::Each(kind, value) => (0..2).for_each(|_| scene.remote.arm(*kind, READ, *value)),
        Lay::Relay(kind, value) => {
            let relay = scene.relay.as_ref().expect("a relayed scene");
            (0..cell.read).for_each(|_| relay.arm(0, READ, 0));
            relay.arm(*kind, READ, *value);
            deaf = *kind == DEAF;
        }
    }
    scene.desk.blobs.taken();
    let before = threads();
    calls.push(scene.timed(0, &asked));
    let behind = threads();
    let entries = scene.desk.blobs.taken().join(" // ");
    let log = scene.remote.log();
    let sent = log
        .iter()
        .skip(from)
        .filter(|(tag, _)| *tag == READ)
        .count();
    let reads = scene.hook.reads() - read;
    if deaf {
        Knob::open(dir).hear();
    }
    let dead = !scene.remote.alive();
    if dead {
        scene.remote.again();
        lay(&scene);
    } else {
        scene.remote.lay(&Staging::Available(true));
        scene.remote.lay(&Staging::ClearFaults);
    }
    calls.push(scene.timed(0, &asked));
    std::thread::sleep(Duration::from_millis(250));
    calls.push(scene.timed(0, &asked));
    let told = |(text, micros): &(String, u128)| format!("{text}\t{:.1}", *micros as f64 / 1000.0);
    let calls: Vec<String> = calls.iter().map(told).collect();
    let later = threads();
    format!(
        "{}\t{reads}\t{sent}\t{dead}\t{before}\t{behind}\t{later}\t{entries}",
        calls.join("\t")
    )
}

fn main() {
    let mut args = std::env::args().skip(1);
    let base = PathBuf::from(args.next().expect("a directory for the plays"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, repeats, group, margin) = (number(300), number(1), number(0), number(100));
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    let cells = match group {
        0 => outcomes(),
        1 => provider(deadline),
        _ => relay(deadline),
    };
    println!(
        "cell\tplay\tfirst\tms\tfaulted\tms\tnext\tms\tlater\tms\tReads asked\tReads at the provider\tdied\tthreads ahead\tthreads behind\tthreads at the end\tgap entry of the faulted call\tdeadline {deadline} group {group}"
    );
    for (place, cell) in cells.into_iter().enumerate() {
        for repeat in 0..repeats {
            let dir = base.join(format!("g{group}c{place}r{repeat}"));
            std::fs::create_dir_all(&dir).expect("the play's directory");
            let (row, rows) = mpsc::channel();
            let (program, held, name) = (program.clone(), dir.clone(), cell.name.clone());
            let cell = cell.clone();
            std::thread::spawn(move || {
                row.send(play(&program, &held, &cell, deadline, group, margin))
            });
            let bound = Duration::from_millis(10 * deadline + 10_000);
            match rows.recv_timeout(bound) {
                Ok(row) => println!("{name}\t{repeat}\t{row}"),
                Err(_) => println!("{name}\t{repeat}\tno return in {} ms", bound.as_millis()),
            }
        }
    }
}
