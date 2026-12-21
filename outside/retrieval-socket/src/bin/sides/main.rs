mod cells;

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use retrieval_port::seeded::principals;
use retrieval_socket::control::QUIT;
use retrieval_socket::desk::wall;
use retrieval_socket::link::{Reading, Wait, write_frame};
use retrieval_socket::scene::{Scene, query};
use tod_core::records::Timestamp;

use crate::cells::{Cell, Skew, cells};

fn clock(skew: Skew) -> Reading {
    let built = wall();
    let moved = |by: i64| Timestamp::from_millis(wall().as_millis().saturating_add_signed(by));
    match skew {
        Skew::Same => Arc::new(wall),
        Skew::Ahead(by) => Arc::new(move || moved(by.cast_signed())),
        Skew::Behind(by) => Arc::new(move || moved(-by.cast_signed())),
        Skew::Still => Arc::new(move || built),
    }
}

fn play(program: &Path, dir: &Path, cell: Cell, deadline: u64, margin: u64) -> String {
    let people = [principals()[0]];
    let reading = clock(cell.skew);
    let mut scene = match margin {
        0 => Scene::new(program, dir, &people, reading, Wait::Clock, cell.mend),
        margin => {
            let margin = Duration::from_millis(margin);
            Scene::watched(program, dir, &people, reading, cell.mend, margin)
        }
    };
    let lay = |scene: &Scene| {
        scene.record(0, "notes", "k1", "qzvkt one");
        scene.record(0, "notes", "k2", "qzvkt two");
    };
    lay(&scene);
    let asked = query("qzvkt", 8, deadline, &["notes"]);
    let mut calls = vec![scene.timed(0, &asked)];
    let from = scene.remote.log().len();
    if cell.kind != 0 {
        scene.remote.arm(cell.kind, cell.on, cell.value);
    }
    scene.desk.blobs.taken();
    calls.push(scene.timed(0, &asked));
    let entries = scene.desk.blobs.taken().join(" // ");
    let log = scene.remote.log();
    let tags: Vec<String> = log
        .iter()
        .skip(from)
        .map(|(tag, _)| tag.to_string())
        .collect();
    calls.push(scene.timed(0, &asked));
    let dead = !scene.remote.alive();
    if dead {
        scene.remote.again();
        lay(&scene);
    } else {
        std::thread::sleep(Duration::from_millis(250));
    }
    calls.extend([scene.timed(0, &asked), scene.timed(0, &asked)]);
    let told = |(text, micros): &(String, u128)| format!("{text}\t{:.1}", *micros as f64 / 1000.0);
    let calls: Vec<String> = calls.iter().map(told).collect();
    format!(
        "{}\t{}\t{dead}\t{entries}",
        calls.join("\t"),
        tags.join(",")
    )
}

fn main() {
    let mut args = std::env::args().skip(1);
    let base = PathBuf::from(args.next().expect("a directory for the plays"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, repeats, only) = (number(300), number(3), number(u64::MAX));
    let margin = number(0);
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    println!(
        "cell\tplay\tfirst\tms\tfaulted\tms\tnext\tms\tlater\tms\tlast\tms\trequests\tdied\tgap entry of the faulted call\tdeadline {deadline}"
    );
    for (place, cell) in cells(deadline).into_iter().enumerate() {
        for repeat in 0..repeats {
            if only != u64::MAX && only != place as u64 {
                continue;
            }
            let dir = base.join(format!("c{place}r{repeat}"));
            std::fs::create_dir_all(&dir).expect("the play's directory");
            let (row, rows) = mpsc::channel();
            let (program, held) = (program.clone(), dir.clone());
            std::thread::spawn(move || row.send(play(&program, &held, cell, deadline, margin)));
            let bound = Duration::from_millis(10 * deadline + 10_000);
            match rows.recv_timeout(bound) {
                Ok(row) => println!("{}\t{repeat}\t{row}", cell.name),
                Err(_) => {
                    println!(
                        "{}\t{repeat}\tno return in {} ms",
                        cell.name,
                        bound.as_millis()
                    );
                    if let Ok(mut control) = UnixStream::connect(dir.join("control.sock")) {
                        let _ = write_frame(&mut control, &[QUIT]);
                    }
                }
            }
        }
    }
}
