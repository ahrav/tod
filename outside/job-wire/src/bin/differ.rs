use job_wire::broken::FLAWS;
use job_wire::compare::{Report, compare};
use job_wire::rig;

fn value(args: &[String], name: &str, default: u64) -> u64 {
    let place = args.iter().position(|arg| arg == name);
    let text = place.and_then(|place| args.get(place + 1));
    text.map_or(default, |text| text.parse().expect("a number"))
}

fn line(label: &str, seed: u64, report: &Report) -> String {
    let first = report.first.as_ref().map_or_else(String::new, |first| {
        format!(
            "; first: sequence {} operation {} {:?}: in-memory {} | this {}",
            first.sequence, first.place, first.op, first.memory, first.other
        )
    });
    format!(
        "{label}: seed {seed}, {} sequences, {} differ, by first operation {:?}{first}",
        report.sequences, report.differ, report.kinds
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seed = value(&args, "--seed", 1);
    let sequences = value(&args, "--sequences", 1_000) as usize;
    let length = value(&args, "--length", 60) as usize;
    if !args.iter().any(|arg| arg == "--each-mutant") {
        let report = compare(&rig::memory, &rig::sound, seed, sequences, length);
        println!("{}", line("the sound pair", seed, &report));
        std::process::exit(i32::from(report.differ != 0));
    }
    let mut silent = Vec::new();
    for (flaw, _) in FLAWS {
        let report = compare(&rig::memory, &|| rig::broken(flaw), seed, sequences, length);
        if report.differ == 0 {
            silent.push(flaw);
        }
        println!("{}", line(&format!("{flaw:?}"), seed, &report));
    }
    println!(
        "{} of {} variants answer every sequence as the in-memory pair: {silent:?}",
        silent.len(),
        FLAWS.len()
    );
}
