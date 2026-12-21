#![deny(unsafe_code)]

mod chunk;
mod frames;
mod order;
mod pass;
mod price;
mod race;
mod root;
mod serve;
mod setup;
#[allow(unsafe_code)]
mod statements;
mod sweep;
mod work;
mod writes;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    statements::start();
    let code = run();
    statements::report();
    code
}

fn run() -> ExitCode {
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
        ["payloads", dir] => {
            root::payloads(&PathBuf::from(dir));
            ExitCode::SUCCESS
        }
        ["compare", whole, damaged] => {
            root::compare(&PathBuf::from(whole), &PathBuf::from(damaged));
            ExitCode::SUCCESS
        }
        ["parts", dir] => {
            root::parts(&PathBuf::from(dir));
            ExitCode::SUCCESS
        }
        ["dump", dir] => {
            root::dump(&PathBuf::from(dir));
            ExitCode::SUCCESS
        }
        ["fill", dir, groups, every] => {
            let count = |text: &str| text.parse().expect("a count");
            price::fill(&PathBuf::from(dir), count(groups), count(every));
            ExitCode::SUCCESS
        }
        ["price", dir, what] => {
            price::price(&PathBuf::from(dir), what);
            ExitCode::SUCCESS
        }
        ["writes", "list", log] => {
            writes::list(&PathBuf::from(log));
            ExitCode::SUCCESS
        }
        ["writes", "subsets", log, start, end] => {
            let entry = |text: &str| text.parse().expect("an entry's number");
            writes::subsets(&PathBuf::from(log), entry(start), entry(end));
            ExitCode::SUCCESS
        }
        ["writes", "apply", log, image, from, to, part, skip @ ..] => {
            let (log, image) = (PathBuf::from(log), PathBuf::from(image));
            let entry = |text: &str| text.parse().expect("an entry's number");
            let part = part.parse().expect("a count of sectors");
            let skip: Vec<usize> = skip.iter().map(|text| entry(text)).collect();
            writes::apply(&log, &image, entry(from), entry(to), part, &skip);
            ExitCode::SUCCESS
        }
        ["frames", "twins", log] => ExitCode::from(u8::from(!frames::twins(&PathBuf::from(log)))),
        ["frames", "road", log, shm] => {
            let read = frames::road(&PathBuf::from(log), &PathBuf::from(shm));
            ExitCode::from(u8::from(!read))
        }
        ["frames", "lay", live, device, kind, count] => {
            let count = count.parse().expect("a count of frames");
            let (live, device) = (PathBuf::from(live), PathBuf::from(device));
            ExitCode::from(u8::from(!frames::lay(&live, &device, kind, Some(count))))
        }
        ["frames", "lay", live, device, kind] => {
            let laid = frames::lay(&PathBuf::from(live), &PathBuf::from(device), kind, None);
            ExitCode::from(u8::from(!laid))
        }
        ["frames", "evict", live, device] => {
            let done = frames::evict(&PathBuf::from(live), &PathBuf::from(device));
            ExitCode::from(u8::from(!done))
        }
        ["frames", log] => ExitCode::from(u8::from(!frames::print(&PathBuf::from(log), None))),
        ["frames", log, shm] => {
            let read = frames::print(&PathBuf::from(log), Some(&PathBuf::from(shm)));
            ExitCode::from(u8::from(!read))
        }
        ["sweep", rest @ ..] => sweep::run(rest),
        ["chunk", rest @ ..] => chunk::run(rest),
        ["order", rest @ ..] => order::run(rest),
        ["pass", rest @ ..] => pass::run(rest),
        ["setup", rest @ ..] => setup::run(rest),
        ["serve", rest @ ..] => serve::serve(rest),
        ["feed", rest @ ..] => serve::feed(rest),
        ["ssm", "get-parameter", rest @ ..] => serve::client(rest),
        ["race", rest @ ..] => race::run(rest),
        _ => {
            eprintln!(
                "usage: tod-syncfault scratch DIR | root DIR | dump DIR | fill DIR GROUPS EVERY | price DIR open|quick|integrity|counts | writes list LOG | writes apply LOG IMAGE FROM TO PART [SKIP ..] | writes subsets LOG START END | frames LOG [INDEX] | probe DIR TASK work|claim|settle|cancel|reconcile | image synced|logs|mains DIR INTO | sweep [--store S] [--data M] [--names M] [--exit M] [--shape M] [--fail N] [--tail K] [--cut ahead,behind] [--skip WINDOW] [--events [--spread N]] [--quiet WORD] [--kernel skip] | race ..."
            );
            ExitCode::from(2)
        }
    }
}
