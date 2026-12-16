#![forbid(unsafe_code)]

mod race;
mod sweep;
mod work;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let texts: Vec<&str> = args.iter().map(String::as_str).collect();
    match texts.as_slice() {
        ["work", store, phase, dir, acks] => {
            work::run(store, phase, &PathBuf::from(dir), &PathBuf::from(acks));
            ExitCode::SUCCESS
        }
        ["check", store, dir, acks] => {
            work::check(store, &PathBuf::from(dir), &PathBuf::from(acks));
            ExitCode::SUCCESS
        }
        ["sweep", rest @ ..] => sweep::run(rest),
        ["race", rest @ ..] => race::run(rest),
        _ => {
            eprintln!(
                "usage: tod-syncfault sweep [--store S] [--data M] [--names M] [--exit M] [--shape M] [--fail N] [--tail K] [--cut ahead,behind] [--skip WINDOW] [--events [--spread N]] [--quiet WORD] [--kernel skip] | race ..."
            );
            ExitCode::from(2)
        }
    }
}
