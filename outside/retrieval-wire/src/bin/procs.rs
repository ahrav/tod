use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use retrieval_wire::disk::Disk;
use retrieval_wire::files::{Crash, Files};
use retrieval_wire::lives::crash_row;
use retrieval_wire::start::{Start, WAYS, Way, life_of};

fn child(dir: PathBuf, way: Way, lives: u64, stop: Option<usize>) {
    let mut disk = Disk { dir };
    while disk.read("go").is_none() {
        std::thread::yield_now();
    }
    let who = std::process::id();
    if let Some(stop) = stop {
        let mut start = Start::of(way, who);
        if let Some(number) = start.number(&mut disk, Some(stop)) {
            println!("{number}");
            start.finish(&mut disk, Some(stop));
        }
        std::process::abort();
    }
    for _ in 0..lives {
        let mut tries = 0;
        let number = loop {
            let number = life_of(&mut disk, way, who, None, true).number;
            tries += 1;
            if number.is_some() || way != Way::Locked || tries > 100_000 {
                break number;
            }
            std::thread::yield_now();
        };
        match number {
            Some(number) => println!("{number}"),
            None => println!("none"),
        }
    }
}

fn spawn(disk: &Disk, way: usize, lives: u64, stop: Option<usize>) -> std::io::Result<Child> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("child").arg(&disk.dir).arg(way.to_string());
    command.arg(lives.to_string());
    command.args(stop.map(|stop| stop.to_string()));
    command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

fn numbers(child: Child) -> std::io::Result<Vec<Option<u64>>> {
    let out = child.wait_with_output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().map(|line| line.parse().ok()).collect())
}

fn race(way: usize, tag: &str, lives: u64) -> std::io::Result<(usize, usize, usize)> {
    let mut disk = Disk::made(tag)?;
    let children = [
        spawn(&disk, way, lives, None)?,
        spawn(&disk, way, lives, None)?,
    ];
    disk.cut("go");
    let [left, right] = children.map(numbers);
    let (left, right) = (left?, right?);
    disk.removed();
    let started = |numbers: &[Option<u64>]| numbers.iter().flatten().count();
    let twice = left
        .iter()
        .flatten()
        .filter(|number| right.contains(&Some(**number)));
    Ok((
        started(&left) + started(&right),
        twice.count(),
        left.len() + right.len(),
    ))
}

fn kill(way: usize, tag: &str, stop: usize) -> std::io::Result<(Option<u64>, Option<u64>)> {
    let mut disk = Disk::made(tag)?;
    disk.cut("go");
    numbers(spawn(&disk, way, 1, None)?)?;
    let second = numbers(spawn(&disk, way, 1, Some(stop))?)?;
    let third = numbers(spawn(&disk, way, 1, None)?)?;
    disk.removed();
    let first = |numbers: Vec<Option<u64>>| numbers.first().copied().flatten();
    Ok((first(second), first(third)))
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize| args.get(at).and_then(|arg| arg.parse::<u64>().ok());
    if args.first().map(String::as_str) == Some("child") {
        let way = WAYS[number(2).unwrap_or(0) as usize];
        let stop = number(4).map(|stop| stop as usize);
        child(PathBuf::from(&args[1]), way, number(3).unwrap_or(1), stop);
        return Ok(());
    }
    let (rounds, lives) = (number(0).unwrap_or(5), number(1).unwrap_or(100));
    println!("procs\tway\tstarts asked\tstarts made\tnumbers that both processes used");
    for (index, way) in WAYS.iter().enumerate() {
        let (mut made, mut twice, mut asked) = (0, 0, 0);
        for round in 0..rounds {
            let (started, both, all) = race(index, &format!("race-{index}-{round}"), lives)?;
            (made, twice, asked) = (made + started, twice + both, asked + all);
        }
        println!("procs\t{}\t{asked}\t{made}\t{twice}", way.name());
    }
    println!("kill\tway\tthe second process is ended before\tsecond\tthird\tthe made files say");
    for (index, way) in WAYS.iter().enumerate() {
        for stop in 0..way.ops().len() {
            let (second, third) = kill(index, &format!("kill-{index}-{stop}"), stop)?;
            let made = crash_row(*way, Crash::Death, Some(stop));
            let same = (made.second, made.third) == (second, third);
            let show = |number: Option<u64>| number.map_or("-".to_owned(), |n| n.to_string());
            println!(
                "kill\t{}\t{}\t{}\t{}\t{}",
                way.name(),
                way.ops()[stop].name(),
                show(second),
                show(third),
                if same { "the same" } else { "another outcome" }
            );
        }
    }
    Ok(())
}
