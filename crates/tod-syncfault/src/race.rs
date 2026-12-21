//! `race` measures on a real file system whether a sync through a second descriptor covers a truncation
//! that another process has in flight. A store's first-use step reads whether the log holds bytes and then
//! syncs the log through a descriptor of its own; where the step reads an empty log while a peer's
//! truncation is still running, the device can hold the old log behind that sync.
//!
//! One trial takes three processes on one file. `make` writes and syncs the file. `wait` opens it, marks
//! itself ready, spins until the file reads as empty, syncs it and runs a program, which stops the device.
//! `truncate` cuts the file to zero length once `wait` is ready and syncs nothing. The file's length behind
//! a remount says whether the device held the truncation.

use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

fn until(mark: &Path) {
    let started = Instant::now();
    while !mark.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{} did not appear",
            mark.display()
        );
        std::hint::spin_loop();
    }
}

/// The mark that `truncate` writes behind the truncation's return.
fn cut(ready: &Path) -> std::path::PathBuf {
    let mut name = ready.as_os_str().to_owned();
    name.push(".cut");
    name.into()
}

fn make(path: &Path, bytes: u64) -> std::io::Result<()> {
    let file = File::create_new(path)?;
    let block = vec![0x5a_u8; 1 << 16];
    let mut at = 0;
    while at < bytes {
        let len = usize::try_from(bytes - at).map_or(block.len(), |left| left.min(block.len()));
        file.write_all_at(&block[..len], at)?;
        at += len as u64;
    }
    file.sync_all()?;
    File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()
}

/// Cuts the file to zero length once `ready` stands, marks the truncation's return and syncs nothing.
fn truncate(path: &Path, ready: &Path) -> std::io::Result<()> {
    let file = File::options().write(true).open(path)?;
    until(ready);
    file.set_len(0)?;
    fs::write(cut(ready), "")?;
    std::thread::sleep(Duration::from_secs(5));
    Ok(())
}

/// Waits until the file reads as empty, syncs it through this descriptor and runs `after`.
/// `length` reads the file's length; `byte` reads one byte at offset zero; `settled` waits for the
/// truncation's return and then reads the length.
fn wait(path: &Path, mode: &str, ready: &Path, after: &Path) -> std::io::Result<()> {
    let file = File::open(path)?;
    fs::write(ready, "")?;
    if mode == "settled" {
        until(&cut(ready));
    }
    let started = Instant::now();
    let mut reads = 0_u64;
    loop {
        reads += 1;
        let empty = if mode == "byte" {
            file.read_at(&mut [0], 0)? == 0
        } else {
            file.metadata()?.len() == 0
        };
        if empty {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the file never read as empty"
        );
    }
    file.sync_all()?;
    let synced = started.elapsed();
    let status = Command::new(after).status()?;
    println!(
        "{mode}: empty after {reads} reads, synced {} us after the first read, {} ended with {status}",
        synced.as_micros(),
        after.display()
    );
    Ok(())
}

pub fn run(args: &[&str]) -> ExitCode {
    let done = match args {
        ["make", path, bytes] => make(Path::new(path), bytes.parse().unwrap_or(0)),
        ["truncate", path, ready] => truncate(Path::new(path), Path::new(ready)),
        ["wait", path, mode, ready, after] => {
            wait(Path::new(path), mode, Path::new(ready), Path::new(after))
        }
        _ => {
            eprintln!(
                "usage: tod-syncfault race make <file> <bytes> | truncate <file> <ready mark> | wait <file> length|byte|settled <ready mark> <program>"
            );
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("race: {error}");
            ExitCode::FAILURE
        }
    }
}
