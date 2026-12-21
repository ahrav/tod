use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use retrieval_port::seeded::principals;
use retrieval_socket::desk::{Desk, list, wall};
use retrieval_socket::link::{Mend, Wait};
use retrieval_socket::scene::{Scene, entry, query};
use retrieval_socket::watched::Watched;
use tod_core::ports::retrieval::{InMemoryRetrieval, Retrieval};
use tod_kernel::{GatherQuery, Gathered, KernelError, Retriever};

const ROUNDS: usize = 5;
const CALLS: usize = 2_000;

fn timed(name: &str, mut gather: impl FnMut() -> Result<Gathered, KernelError>) {
    for round in 0..ROUNDS {
        let mut nanos: Vec<u128> = (0..CALLS)
            .map(|_| {
                let began = Instant::now();
                let gathered = gather();
                let spent = began.elapsed().as_nanos();
                assert!(matches!(gathered, Ok(Gathered::Whole { .. })), "{name}");
                spent
            })
            .collect();
        nanos.sort_unstable();
        let at = |part: usize| nanos[CALLS * part / 1_000];
        println!(
            "{name}\t{round}\t{}\t{}\t{}\t{}",
            at(500),
            at(900),
            at(990),
            nanos[CALLS - 1]
        );
    }
}

fn in_memory(asked: &GatherQuery, margin: Option<Duration>) {
    let people = [principals()[0]];
    let mut desk = Desk::new(None, &people, 9);
    let provider = Arc::new(InMemoryRetrieval::default());
    for key in ["k1", "k2"] {
        let _ = provider.record(entry(people[0], "notes", key, "qzvkt text"));
    }
    let store = desk.store.clone();
    let reading = move || store.now().expect("the store reads its clock");
    let (name, port): (&str, Arc<dyn Retrieval>) = match margin {
        None => ("the scripted provider, in memory", provider),
        Some(margin) => (
            "the scripted provider behind the wrapper, in memory",
            Arc::new(Watched::new(provider, Arc::new(reading), margin)),
        ),
    };
    let retriever = Retriever::new(Some(port), list());
    retriever.enable();
    timed(name, || desk.gather(&retriever, 0, asked));
}

fn main() {
    let base = PathBuf::from(std::env::args().nth(1).expect("a directory for the runs"));
    let program = std::env::current_exe().expect("the program's path");
    let program = program.with_file_name("provider");
    let asked = query("qzvkt", 8, 1_000, &["notes"]);
    let margin = Duration::from_millis(50);
    println!("port\tround\tmedian ns\tp90 ns\tp99 ns\tlongest ns");
    in_memory(&asked, None);
    in_memory(&asked, Some(margin));
    let people = [principals()[0]];
    for watched in [false, true] {
        let dir = base.join(if watched { "watched" } else { "plain" });
        std::fs::create_dir_all(&dir).expect("the run's directory");
        let reading = Arc::new(wall);
        let (name, mut scene) = if watched {
            let scene = Scene::watched(&program, &dir, &people, reading, Mend::Fresh, margin);
            ("my adapter behind the wrapper, over the socket", scene)
        } else {
            let scene = Scene::new(&program, &dir, &people, reading, Wait::Clock, Mend::Fresh);
            ("my adapter, over the socket", scene)
        };
        scene.record(0, "notes", "k1", "qzvkt one");
        scene.record(0, "notes", "k2", "qzvkt two");
        timed(name, || scene.desk.gather(&scene.retriever, 0, &asked));
    }
}
