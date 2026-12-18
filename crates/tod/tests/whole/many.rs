//! The host requests an exclusive lock on `spool.lock`; producer processes request shared locks on the same
//! file.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, SourceId};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::system_clock;

use crate::replace::{Producer, chain, gate_file, lock_file, write_chain};
use crate::{SPOOL, Shape};

const SPIN_MS: &str = "TOD_WHOLE_SPIN_MS";
const SPIN_FOR_MS: &str = "TOD_WHOLE_SPIN_FOR_MS";
const SPIN_ID: &str = "TOD_WHOLE_SPIN_ID";
const LOCK_FOR_MS: &str = "TOD_WHOLE_LOCK_FOR_MS";
const LOCK_PACES: &str = "TOD_WHOLE_LOCK_PACES";
const LOCK_PRODUCERS: &str = "TOD_WHOLE_LOCK_PRODUCERS";
const GIVE_UP: Duration = Duration::from_secs(2);

pub fn spin(root: &Path) {
    let id = crate::number(SPIN_ID).unwrap_or(0);
    let pace = Duration::from_millis(crate::number(SPIN_MS).unwrap_or(0) as u64);
    let lasts = Duration::from_millis(crate::number(SPIN_FOR_MS).unwrap_or(1_000) as u64);
    let source = SourceId::new(&format!("spin-{id}")).expect("a source name");
    let kind = EventKind::new("build").expect("a label");
    let mut producer = Producer::new(root);
    let started = Instant::now();
    let (mut count, mut refused) = (0_u64, 0_u64);
    let (mut inside, mut longest) = (Duration::ZERO, Duration::ZERO);
    while started.elapsed() < lasts {
        let key = DeliveryKey::new(&format!("spin-{id}-{count}")).expect("a delivery key");
        let arrival = Arrival::new(key, kind.clone(), vec![], b"spin".to_vec());
        let began = Instant::now();
        match producer.append(&source, &arrival) {
            Ok(_) => count += 1,
            Err(_) => refused += 1,
        }
        let took = began.elapsed();
        inside += took;
        longest = longest.max(took);
        if !pace.is_zero() {
            std::thread::sleep(pace);
        }
    }
    println!(
        "{count} {refused} {} {}",
        inside.as_micros(),
        longest.as_micros()
    );
}

fn listed(name: &str, unset: &[usize]) -> Vec<usize> {
    match std::env::var(name) {
        Ok(text) => text
            .split(',')
            .filter_map(|part| part.parse().ok())
            .collect(),
        Err(_) => unset.to_vec(),
    }
}

fn spread(times: &mut [Duration]) -> String {
    times.sort_unstable();
    let at = |part: usize| {
        let nth = (times.len() * part / 100).min(times.len().saturating_sub(1));
        times.get(nth).map_or(0, Duration::as_micros)
    };
    format!(
        "{} taken, median {} us, 90th {} us, longest {} us",
        times.len(),
        at(50),
        at(90),
        at(100)
    )
}

pub fn lock_beside_producers() {
    let run = crate::new_run();
    let shape = Shape::of_env();
    let lasts = Duration::from_millis(crate::number(LOCK_FOR_MS).unwrap_or(6_000) as u64);
    for producers in listed(LOCK_PRODUCERS, &[0, 1, 2, 4, 8]) {
        for pace in listed(LOCK_PACES, &[0, 5, 50]) {
            if producers == 0 && pace > 0 {
                continue;
            }
            let root = run.join(format!("lock-{producers}-{pace}"));
            fs::create_dir_all(&root).expect("the root's directory is made");
            let made = IntakeSpool::create(&root.join(SPOOL), system_clock());
            drop(made.expect("the spool is made"));
            let names = chain(&root);
            write_chain(&root, &names);
            let mut spinners = Vec::new();
            for id in 0..producers {
                let mut command = crate::role(&root, "spin", shape);
                command
                    .env(SPIN_ID, id.to_string())
                    .env(SPIN_MS, pace.to_string())
                    .env(SPIN_FOR_MS, lasts.as_millis().to_string())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                spinners.push(command.spawn().expect("a producer starts"));
            }
            std::thread::sleep(Duration::from_millis(400));
            let lock = lock_file(&root);
            let gate = gate_file(&root);
            let shut = || {
                if let Some(gate) = &gate {
                    gate.lock().expect("the holder shuts the gate");
                }
            };
            let open = || {
                if let Some(gate) = &gate {
                    gate.unlock().expect("the holder opens the gate");
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            let began = Instant::now();
            let (mut polled, mut blocked, mut holds) = (Vec::new(), Vec::new(), Vec::new());
            let mut given_up = 0;
            let hold = |holds: &mut Vec<Duration>| {
                let held = Instant::now();
                assert_eq!(chain(&root), names, "the list stands as the holder read it");
                write_chain(&root, &names);
                lock.unlock().expect("the holder frees the lock");
                holds.push(held.elapsed());
            };
            while began.elapsed() < lasts / 2 {
                let waited = Instant::now();
                shut();
                let mut taken = true;
                while lock.try_lock().is_err() {
                    if waited.elapsed() > GIVE_UP {
                        taken = false;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                if taken {
                    polled.push(waited.elapsed());
                    hold(&mut holds);
                } else {
                    given_up += 1;
                }
                open();
            }
            while began.elapsed() + Duration::from_millis(700) < lasts {
                let waited = Instant::now();
                shut();
                lock.lock().expect("the blocking call takes the lock");
                blocked.push(waited.elapsed());
                hold(&mut holds);
                open();
            }
            let (mut appends, mut refused, mut inside, mut longest) = (0, 0, 0, 0);
            for mut spinner in spinners {
                let mut told = String::new();
                let out = spinner.stdout.as_mut().expect("the producer's output");
                out.read_to_string(&mut told).expect("the producer's line");
                spinner.wait().expect("the producer is collected");
                let mut fields = told
                    .split_whitespace()
                    .map(|field| field.parse::<u64>().unwrap_or(0));
                appends += fields.next().unwrap_or(0);
                refused += fields.next().unwrap_or(0);
                inside += fields.next().unwrap_or(0);
                longest = longest.max(fields.next().unwrap_or(0));
            }
            let whole = lasts.as_micros() as f64 * producers.max(1) as f64;
            println!(
                "producers {producers}, pace {pace} ms: {appends} appends, {refused} refused, {:.2} of a \
                 producer's time inside a call, longest call {longest} us; tries each 5 ms: {}, {given_up} \
                 given up at 2 s; blocking call: {}; holds: {}",
                inside as f64 / whole,
                spread(&mut polled),
                spread(&mut blocked),
                spread(&mut holds)
            );
        }
    }
}
