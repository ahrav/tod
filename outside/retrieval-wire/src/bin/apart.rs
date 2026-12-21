use std::path::PathBuf;
use std::sync::Arc;

use retrieval_wire::apart::scenes::scenes;
use retrieval_wire::host::Ports;

#[path = "apart/two.rs"]
mod two;

#[path = "apart/kernel.rs"]
mod kernel;

#[path = "apart/run.rs"]
mod run;

fn ports() -> std::io::Result<Ports> {
    Ok(Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system()?),
    })
}

fn served() -> std::io::Result<PathBuf> {
    let own = std::env::current_exe()?;
    Ok(own.with_file_name("served"))
}

fn scene_rows(tick: u64) -> std::io::Result<()> {
    println!(
        "scene\ttick ms\tscene\tstep\tverdict\tlacks recorded\treplies passed over\tBinds sent\trequests sent\ttook ms\ttags\tholds"
    );
    for row in scenes(&served()?, tick, &ports()?)? {
        println!(
            "scene\t{tick}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{}",
            row.scene,
            row.step,
            row.verdict,
            row.lacks,
            row.passed_over,
            row.binds,
            row.requests,
            row.took,
            row.tags,
            row.holds
        );
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize, default: u64| {
        args.get(at)
            .and_then(|arg| arg.parse().ok())
            .unwrap_or(default)
    };
    match args.first().map(String::as_str) {
        Some("scenes") => scene_rows(number(1, 8)),
        Some("narrowed") => narrowed_rows(number(1, 8)),
        Some("seeded") => run::seeded(&served()?, &ports()?, &run::Asked::of(&args)),
        Some("tagged") => run::tagged(&ports()?, &run::Asked::of(&args)),
        Some("two") => two::paired(&served()?, &ports()?, &run::Asked::of(&args)),
        Some("tie") => tie_rows(number(1, 200), number(2, 1), number(3, 8), number(4, 4)),
        _ => Err(std::io::Error::other(
            "usage: apart scenes [tick ms] | apart seeded [sequences] [seed] [threads] [tick ms] [principals]",
        )),
    }
}

fn tie_rows(rounds: u64, seed: u64, tick: u64, form: u64) -> std::io::Result<()> {
    use retrieval_wire::seeded::apart::{Form, tie};
    let form = Form::ALL[(form as usize).clamp(4, 11)];
    let served = retrieval_wire::apart::served::Served::spawn(&served()?, tick)?;
    let tally = tie::rounds(&served, &ports()?, form, (rounds, seed))?;
    println!("tie\tform\ttick ms\tseed\trounds\torder\trounds of that order\thanded");
    for (order, handed) in &tally {
        for (items, count) in handed {
            let keys: Vec<String> = items
                .iter()
                .map(|(source, key)| format!("{}/{}", source.0, key.0))
                .collect();
            println!(
                "tie\t{}\t{tick}\t{seed}\t{rounds}\t{}\t{count}\t{}",
                form.name(),
                order.name(),
                keys.join(" ")
            );
        }
    }
    Ok(())
}

fn narrowed_rows(tick: u64) -> std::io::Result<()> {
    let served = retrieval_wire::apart::served::Served::spawn(&served()?, tick)?;
    println!(
        "narrowed\ttick ms\tBind carries a request id\tplayed\tverdict\tlacks recorded\treplies passed over\trequests sent\ttook\ttags\tholds"
    );
    for (ids_on_bind, row) in retrieval_wire::apart::scenes::narrowed(&served, &ports()?)? {
        println!(
            "narrowed\t{tick}\t{ids_on_bind}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{}",
            row.step,
            row.verdict,
            row.lacks,
            row.passed_over,
            row.requests,
            row.took,
            row.tags,
            row.holds
        );
    }
    Ok(())
}
