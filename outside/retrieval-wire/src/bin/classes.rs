use std::collections::BTreeMap;
use std::io::Read;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sync {
    phase: &'static str,
    file: &'static str,
    call: &'static str,
    class: &'static str,
    micros: u64,
    writes: u64,
    bytes: u64,
}

#[derive(Default)]
struct File {
    length: u64,
    grew: bool,
    writes: u64,
    bytes: u64,
}

fn kind(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let under = |dir: &str| path.contains(dir);
    if path.ends_with("/spool/spool.db-wal") {
        "spool-log"
    } else if path.ends_with("/stores/records/store.db-wal") {
        "store-log"
    } else if under("/stores/blobs/") && name.ends_with(".db-wal") {
        match name.starts_with(".new-") {
            true => "blob-new-log",
            false => "blob-log",
        }
    } else if name.ends_with("-journal") {
        "journal"
    } else if path.ends_with("/spool/spool.db") {
        "spool-main"
    } else if path.ends_with("/stores/records/store.db") {
        "store-main"
    } else if under("/stores/blobs/") && name.ends_with(".db") {
        "blob-main"
    } else if name.ends_with("-shm") {
        "index"
    } else if name.ends_with(".lock") || name.ends_with("LAYOUT") {
        "small-file"
    } else {
        "directory"
    }
}

/// `strace -y` prints the path in angle brackets behind the call's first descriptor.
fn path_of(line: &str) -> Option<&str> {
    let open = line.find('(')?;
    let from = open + line[open..].find('<')? + 1;
    let to = from + line[from..].find('>')?;
    Some(&line[from..to])
}

fn call_of(line: &str) -> Option<&str> {
    let open = line.find('(')?;
    line[..open].rsplit(' ').next()
}

fn last_numbers(line: &str) -> Vec<u64> {
    let Some(end) = line.rfind(") = ") else {
        return Vec::new();
    };
    let args = line[..end].rsplit(", ").take(2);
    let mut found: Vec<u64> = args.filter_map(|cell| cell.trim().parse().ok()).collect();
    found.reverse();
    found
}

fn answer(line: &str) -> Option<u64> {
    let from = line.rfind(") = ")? + 4;
    line[from..].split(' ').next()?.parse().ok()
}

fn micros(line: &str) -> u64 {
    let Some(from) = line.rfind('<') else {
        return 0;
    };
    let seconds = line[from + 1..].trim_end().trim_end_matches('>');
    (seconds.parse::<f64>().unwrap_or(0.0) * 1_000_000.0).round() as u64
}

fn syncs(trace: &str) -> Vec<Sync> {
    let mut files: BTreeMap<String, File> = BTreeMap::new();
    let mut found = Vec::new();
    let (mut phase, mut store_seen, mut pushed) = ("set-up", false, 0_u64);
    for line in trace.lines() {
        let (Some(call), path) = (call_of(line), path_of(line)) else {
            continue;
        };
        match (call, path) {
            ("pwrite64", Some(path)) => {
                let [len, off] = last_numbers(line)[..] else {
                    continue;
                };
                let file = files.entry(path.to_owned()).or_default();
                (file.writes, file.bytes) = (file.writes + 1, file.bytes + len);
                if off + len > file.length {
                    (file.length, file.grew) = (off + len, true);
                }
            }
            ("write", Some(path)) => {
                let len = answer(line).unwrap_or(0);
                let file = files.entry(path.to_owned()).or_default();
                (file.writes, file.bytes) = (file.writes + 1, file.bytes + len);
                (file.length, file.grew) = (file.length + len, true);
            }
            ("ftruncate", Some(path)) => {
                let Some(&to) = last_numbers(line).last() else {
                    continue;
                };
                let file = files.entry(path.to_owned()).or_default();
                file.grew |= to > file.length;
                file.length = to;
            }
            ("unlinkat", _) => {
                if let Some(name) = line.split('"').nth(1) {
                    files.remove(name);
                }
            }
            ("fdatasync" | "fsync", Some(path)) => {
                let name = kind(path);
                let file = files.entry(path.to_owned()).or_default();
                let class = match (file.grew, file.writes) {
                    (true, _) => "grew",
                    (false, 0) => "none",
                    (false, _) => "inside",
                };
                if phase == "set-up" && name == "spool-log" && class != "none" && store_seen {
                    phase = "push";
                }
                store_seen |= name == "store-log";
                pushed += u64::from(name == "spool-log" && phase == "push");
                if phase == "push" && name == "store-log" && pushed >= 100 {
                    phase = "take-in";
                }
                found.push(Sync {
                    phase,
                    file: name,
                    call: if call == "fsync" {
                        "fsync"
                    } else {
                        "fdatasync"
                    },
                    class,
                    micros: micros(line),
                    writes: file.writes,
                    bytes: file.bytes,
                });
                (file.grew, file.writes, file.bytes) = (false, 0, 0);
            }
            _ => {}
        }
    }
    found
}

fn at(sorted: &[u64], share: usize) -> u64 {
    sorted.get(sorted.len() * share / 100).copied().unwrap_or(0)
}

fn rows(found: &[Sync]) -> Vec<String> {
    let mut order: Vec<(&str, &str, &str, &str)> = Vec::new();
    let mut groups: BTreeMap<(&str, &str, &str, &str), Vec<&Sync>> = BTreeMap::new();
    for sync in found {
        let key = (sync.phase, sync.file, sync.call, sync.class);
        if !groups.contains_key(&key) {
            order.push(key);
        }
        groups.entry(key).or_default().push(sync);
    }
    let mut lines = Vec::new();
    for key in order {
        let group = &groups[&key];
        let mut micros: Vec<u64> = group.iter().map(|sync| sync.micros).collect();
        micros.sort_unstable();
        let count = micros.len() as f64;
        let sum = |of: fn(&Sync) -> u64| group.iter().map(|sync| of(sync)).sum::<u64>() as f64;
        lines.push(format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.1}\t{:.1}\t{:.0}",
            key.0,
            key.1,
            key.2,
            key.3,
            micros.len(),
            at(&micros, 10),
            at(&micros, 50),
            at(&micros, 90),
            micros.last().copied().unwrap_or(0),
            micros.iter().filter(|micros| **micros < 1_400).count(),
            sum(|sync| sync.micros) / 1_000.0,
            sum(|sync| sync.writes) / count,
            sum(|sync| sync.bytes) / count,
        ));
    }
    lines
}

fn main() {
    let mut trace = String::new();
    let read = match std::env::args().nth(1) {
        Some(path) => std::fs::read_to_string(&path).map(|text| trace = text),
        None => std::io::stdin().read_to_string(&mut trace).map(drop),
    };
    if read.is_err() {
        eprintln!(
            "classes [a trace of `strace -f -ttt -T -y -s 0` over the writes, truncations and syncs]"
        );
        std::process::exit(2);
    }
    println!(
        "phase\tfile\tcall\tclass\tsyncs\ttenth\tmedian\tninetieth\tgreatest\tunder 1400\tsum ms\twrites a sync\tbytes a sync"
    );
    for line in rows(&syncs(&trace)) {
        println!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::{Sync, rows, syncs};

    const ROOT: &str = "/scratch/burst-0";

    fn write(file: &str, len: u64, off: u64) -> String {
        format!("7 1.0 pwrite64(5<{ROOT}/{file}>, \"\"..., {len}, {off}) = {len} <0.000010>")
    }

    fn sync(file: &str, seconds: &str) -> String {
        format!("7 1.0 fdatasync(5<{ROOT}/{file}>) = 0 <{seconds}>")
    }

    fn classes(lines: &[String]) -> Vec<(&'static str, &'static str, u64)> {
        let found = syncs(&lines.join("\n"));
        found
            .iter()
            .map(|sync| (sync.file, sync.class, sync.micros))
            .collect()
    }

    #[test]
    fn a_sync_is_classed_by_the_offsets_of_the_writes_since_the_sync_before() {
        let log = "spool/spool.db-wal";
        let lines = [
            write(log, 32, 0),
            sync(log, "0.001882"),
            write(log, 4120, 32),
            write(log, 4120, 4152),
            sync(log, "0.001901"),
            write(log, 32, 0),
            sync(log, "0.000856"),
            write(log, 4120, 32),
            sync(log, "0.000979"),
            sync(log, "0.000006"),
            write(log, 4120, 8272),
            sync(log, "0.001933"),
        ];
        assert_eq!(
            classes(&lines),
            [
                ("spool-log", "grew", 1882),
                ("spool-log", "grew", 1901),
                ("spool-log", "inside", 856),
                ("spool-log", "inside", 979),
                ("spool-log", "none", 6),
                ("spool-log", "grew", 1933),
            ],
            "a write past the greatest length so far lengthens; a write under it stays inside"
        );
    }

    #[test]
    fn a_truncation_and_a_removal_start_a_files_length_again() {
        let log = "stores/records/store.db-wal";
        let lines = [
            write(log, 8240, 0),
            sync(log, "0.002"),
            format!("7 1.0 ftruncate(5<{ROOT}/{log}>, 0) = 0 <0.000010>"),
            write(log, 4120, 0),
            sync(log, "0.002"),
            format!("7 1.0 unlinkat(AT_FDCWD</scratch>, \"{ROOT}/{log}\", 0) = 0 <0.000019>"),
            write(log, 4120, 0),
            sync(log, "0.002"),
        ];
        let found = classes(&lines);
        assert_eq!(
            found.iter().map(|row| row.1).collect::<Vec<_>>(),
            ["grew", "grew", "grew"],
            "behind a truncation to 0 and behind a removal the first write lengthens the file again"
        );
    }

    #[test]
    fn the_phases_and_the_kinds_follow_the_bursts_files() {
        let (spool, store) = ("spool/spool.db-wal", "stores/records/store.db-wal");
        let blob = "stores/blobs/0123abcd.db-wal";
        let mut lines = vec![write(store, 32, 0), sync(store, "0.002")];
        for n in 0..100 {
            lines.push(write(spool, 4120, 32 + n * 4120));
            lines.push(sync(spool, "0.0019"));
        }
        lines.extend([write(store, 4120, 32), sync(store, "0.0023")]);
        lines.extend([write(blob, 536, 0), sync(blob, "0.0021")]);
        lines.extend([write(spool, 4120, 32), sync(spool, "0.0012")]);
        let found = syncs(&lines.join("\n"));
        let phases: Vec<&str> = found.iter().map(|sync| sync.phase).collect();
        assert_eq!(
            phases[0], "set-up",
            "the store's first sync stands ahead of the pushes"
        );
        assert!(
            phases[1..101].iter().all(|phase| *phase == "push"),
            "the spool's appends"
        );
        assert_eq!(
            phases[101..],
            ["take-in"; 3],
            "from the store's commit behind 100 appends"
        );
        let last = found.last().cloned();
        let expected = Sync {
            phase: "take-in",
            file: "spool-log",
            call: "fdatasync",
            class: "inside",
            micros: 1200,
            writes: 1,
            bytes: 4120,
        };
        assert_eq!(
            last,
            Some(expected),
            "an acknowledgement writes inside the spool's log"
        );
        assert_eq!(
            found[102].file, "blob-log",
            "a compartment's log is a kind of its own"
        );
        let table = rows(&found);
        assert_eq!(
            table.len(),
            5,
            "one row for each phase, file, call and class"
        );
        assert!(
            table[1]
                .starts_with("push\tspool-log\tfdatasync\tgrew\t100\t1900\t1900\t1900\t1900\t0\t"),
            "the pushes' row: {}",
            table[1]
        );
    }
}
