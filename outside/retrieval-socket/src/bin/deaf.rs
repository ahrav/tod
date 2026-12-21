use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use retrieval_port::seeded::principals;
use retrieval_socket::link::{Mend, Sending};
use retrieval_socket::relay::{DEAF, Knob};
use retrieval_socket::scene::{Scene, query};

fn threads() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"));
    line.and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("a directory for the play"));
    let mut number = |default: u64| args.next().and_then(|n| n.parse().ok()).unwrap_or(default);
    let (deadline, calls, margin, behind) = (number(20), number(3_000), number(0), number(50));
    let sending = [Sending::ByDeadline, Sending::Unbounded][usize::from(number(0) == 1)];
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    std::fs::create_dir_all(&dir).expect("the play's directory");
    let (row, rows) = mpsc::channel();
    let held = dir.clone();
    std::thread::spawn(move || {
        let people = [principals()[0]];
        let margin = (margin > 0).then(|| Duration::from_millis(margin));
        let mut scene = Scene::relayed(&program, &held, &people, Mend::Fresh, margin, sending);
        scene.record(0, "notes", "k1", "qzvkt one");
        let asked = query("qzvkt", 8, deadline, &["notes"]);
        let _ = row.send((0, scene.timed(0, &asked), threads()));
        let relay = scene.relay.as_ref().expect("a relayed scene");
        relay.arm(DEAF, 0, 0);
        for call in 1..=calls + 3 {
            let began = Instant::now();
            let _ = row.send((call, (format!("begins at {began:?}"), 0), threads()));
            let told = scene.timed(0, &asked);
            if row.send((call, told, threads())).is_err() {
                return;
            }
        }
        drop(scene);
        let _ = row.send((u64::MAX, (String::new(), 1), 0));
    });
    println!("call\tms\tthreads\tresult\tdeadline {deadline} margin {margin}");
    let bound = Duration::from_millis(deadline + margin + 3_000);
    let (mut last, mut slow, mut heard, mut returned) = (0, 0_u64, false, 0);
    loop {
        match rows.recv_timeout(bound) {
            Ok((u64::MAX, ..)) => break,
            Ok((_, (_, 0), _)) => {}
            Ok((call, (told, micros), count)) => {
                let ms = micros as f64 / 1000.0;
                slow += u64::from(margin > 0 && ms + 1.0 >= (deadline + margin) as f64);
                let shown = call < 3 || count != last || call % 500 == 0 || call >= calls;
                let shown = shown || ms > 1_000.0 || call < 400;
                returned = call;
                if shown || (heard && call > calls) {
                    println!("{call}\t{ms:.1}\t{count}\t{told}");
                }
                last = count;
                let end = if slow > 0 {
                    slow >= behind
                } else {
                    call >= calls
                };
                if end && !heard {
                    heard = true;
                    Knob::open(&dir).hear();
                    std::thread::sleep(Duration::from_millis(1_000));
                    println!(
                        "the relay reads again behind call {call}; threads behind one second: {}",
                        threads()
                    );
                }
            }
            Err(_) if !heard => {
                heard = true;
                let (waited, count) = (bound.as_millis(), threads());
                println!(
                    "call {} did not return in {waited} ms; threads {count}",
                    returned + 1
                );
                Knob::open(&dir).hear();
                println!("the relay reads again");
            }
            Err(_) => {
                println!(
                    "no return in {} ms behind the relay's reading again",
                    bound.as_millis()
                );
                break;
            }
        }
    }
    println!("threads at the end: {}", threads());
}
