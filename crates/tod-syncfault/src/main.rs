#![forbid(unsafe_code)]

mod race;
mod root;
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
        ["scratch", dir] => {
            sweep::scratch(&PathBuf::from(dir));
            ExitCode::SUCCESS
        }
        ["image", kind, dir, into] => {
            sweep::image_of(&PathBuf::from(dir), kind, &PathBuf::from(into));
            ExitCode::SUCCESS
        }
        ["root", dir] => {
            root::make(&PathBuf::from(dir));
            ExitCode::SUCCESS
        }
        ["probe", dir, task, verb] => {
            root::probe(&PathBuf::from(dir), task, verb);
            ExitCode::SUCCESS
        }
        ["dump", dir] => {
            root::dump(&PathBuf::from(dir));
            ExitCode::SUCCESS
        }
        ["sweep", rest @ ..] => sweep::run(rest),
        ["race", rest @ ..] => race::run(rest),
        _ => {
            eprintln!(
                "usage: tod-syncfault scratch DIR | root DIR | dump DIR | probe DIR TASK work|claim|settle|cancel|reconcile | image synced|logs|mains DIR INTO | sweep [--store S] [--data M] [--names M] [--exit M] [--shape M] [--fail N] [--tail K] [--cut ahead,behind] [--skip WINDOW] [--events [--spread N]] [--quiet WORD] [--kernel skip] | race ..."
            );
            ExitCode::from(2)
        }
    }
}
