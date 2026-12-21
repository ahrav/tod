use std::any::Any;
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use retrieval_port::set::{directory, load};
use retrieval_socket::control::QUIT;
use retrieval_socket::desk::wall;
use retrieval_socket::factory::Socketed;
use retrieval_socket::link::{Reading, write_frame};
use tod_core::ports::retrieval::conformance;
use tod_core::records::Timestamp;

fn clock(by: Option<i64>) -> Reading {
    let built = wall();
    match by {
        Some(by) => {
            Arc::new(move || Timestamp::from_millis(wall().as_millis().saturating_add_signed(by)))
        }
        None => Arc::new(move || built),
    }
}

fn said(panic: &(dyn Any + Send)) -> String {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
    text.unwrap_or("a panic with no text").replace('\n', " ")
}

fn main() {
    let base = PathBuf::from(std::env::args().nth(1).expect("a directory for the runs"));
    let margin = std::env::args().nth(2).and_then(|ms| ms.parse().ok());
    let margin: Option<Duration> = margin.map(Duration::from_millis);
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    std::panic::set_hook(Box::new(|_| {}));
    let clocks = [
        ("the reader's clock", Some(0)),
        ("300 ms behind", Some(-300)),
        ("300 ms ahead", Some(300)),
        ("2000 ms ahead", Some(2_000)),
        ("stands still", None),
    ];
    println!("the adapter's clock\tthe suite's verdict\tseconds");
    for (place, (name, by)) in clocks.into_iter().enumerate() {
        let dir = base.join(format!("k{place}"));
        std::fs::create_dir_all(&dir).expect("the run's directory");
        let (verdict, verdicts) = mpsc::channel();
        let (program, held) = (program.clone(), dir.clone());
        std::thread::spawn(move || {
            let set = load(&directory()).expect("the six files load");
            let made = match margin {
                Some(margin) => Socketed::watched(&program, &held, clock(by), margin),
                None => Socketed::with_clock(&program, &held, clock(by)),
            };
            let began = Instant::now();
            let played = catch_unwind(AssertUnwindSafe(|| conformance(&made, &set)));
            let told = match played {
                Ok(played) => format!("green, {} steps not played", played.not_played.len()),
                Err(panic) => format!("red: {}", said(panic.as_ref())),
            };
            verdict.send((told, began.elapsed().as_secs_f64()))
        });
        match verdicts.recv_timeout(Duration::from_secs(30)) {
            Ok((told, seconds)) => {
                println!("{name}\t{}\t{seconds:.1}", &told[..told.len().min(300)])
            }
            Err(_) => {
                println!("{name}\tno verdict in 30 s\t30.0");
                if let Ok(mut control) = UnixStream::connect(dir.join("control.sock")) {
                    let _ = write_frame(&mut control, &[QUIT]);
                }
            }
        }
    }
}
