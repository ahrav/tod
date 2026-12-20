//! `list` prints the entries of a dm-log-writes log, `apply` writes entries into an image file, and
//! `subsets` prints the subsets of each flush window.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::Path;

const MAGIC: u64 = 0x006a_7366_7773_6872;
const FLAGS: [(u64, &str); 5] = [
    (1, "flush"),
    (2, "fua"),
    (4, "discard"),
    (8, "mark"),
    (16, "metadata"),
];
const FLUSH: u64 = 1;
const FUA: u64 = 2;
const DISCARD: u64 = 4;
const MARK: u64 = 8;

struct Entry {
    sector: u64,
    sectors: u64,
    flags: u64,
    mark: String,
    /// The byte offset of the entry's data in the log.
    data: u64,
}

struct Log {
    file: File,
    sector_size: u64,
    entries: Vec<Entry>,
}

fn word(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

fn read(path: &Path) -> Log {
    let file = File::open(path).expect("open the device log");
    let mut head = [0_u8; 32];
    file.read_exact_at(&mut head, 0)
        .expect("read the log's header");
    assert_eq!(word(&head, 0), MAGIC, "the log's magic number");
    let count = word(&head, 16);
    let sector_size = word(&head, 24) & 0xffff_ffff;
    let mut at = sector_size;
    let mut entries = Vec::new();
    let mut sector = vec![0_u8; usize::try_from(sector_size).expect("a sector size")];
    for _ in 0..count {
        file.read_exact_at(&mut sector, at).expect("read an entry");
        let (flags, length) = (word(&sector, 16), word(&sector, 24));
        let text = usize::try_from(length).expect("a mark's length");
        let mark = if flags & MARK == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(&sector[32..32 + text]).into_owned()
        };
        let entry = Entry {
            sector: word(&sector, 0),
            sectors: word(&sector, 8),
            flags,
            mark,
            data: at + sector_size,
        };
        at += sector_size;
        if flags & DISCARD == 0 {
            at += entry.sectors * sector_size;
        }
        entries.push(entry);
    }
    Log {
        file,
        sector_size,
        entries,
    }
}

/// `list` prints one tab-separated line per entry: zero-based index, first sector, sector count,
/// comma-separated flag names, and mark.
pub fn list(log: &Path) {
    let log = read(log);
    for (number, entry) in log.entries.iter().enumerate() {
        let named = FLAGS.iter().filter(|(bit, _)| entry.flags & bit != 0);
        let flags: Vec<&str> = named.map(|(_, name)| *name).collect();
        println!(
            "{number}\t{}\t{}\t{}\t{}",
            entry.sector,
            entry.sectors,
            flags.join(","),
            entry.mark
        );
    }
}

/// `apply` writes entries `from..to` into `image`, except the entries whose index `skip` holds. If
/// `part > 0`, `apply` then writes the first `min(part, entries[to].sectors)` sectors of entry `to`. A
/// discard entry writes zeros.
pub fn apply(log: &Path, image: &Path, from: usize, to: usize, part: u64, skip: &[usize]) {
    let log = read(log);
    let image = OpenOptions::new()
        .write(true)
        .open(image)
        .expect("open the image");
    let write = |entry: &Entry, sectors: u64| {
        let length = usize::try_from(sectors * log.sector_size).expect("an entry's length");
        let mut bytes = vec![0_u8; length];
        if entry.flags & DISCARD == 0 {
            log.file
                .read_exact_at(&mut bytes, entry.data)
                .expect("read an entry's data");
        }
        image
            .write_all_at(&bytes, entry.sector * log.sector_size)
            .expect("write into the image");
    };
    for (index, entry) in log.entries.iter().enumerate().take(to).skip(from) {
        if !skip.contains(&index) {
            write(entry, entry.sectors);
        }
    }
    if part > 0 {
        write(&log.entries[to], part.min(log.entries[to].sectors));
    }
    println!("applied\t{}\t{part}", to.saturating_sub(from));
}

/// `subsets` prints one line for each non-empty subset of each flush window between entries `start` and
/// `end`: the window's first entry, `skip:`, the subset's entries, and the flush entry. A window holds the
/// entries with sectors and without the FUA or mark flag since the previous flush. A window of more than
/// `BOUND` entries prints each single entry and each complement of a single entry.
pub fn subsets(log: &Path, start: usize, end: usize) {
    const BOUND: usize = 10;
    let log = read(log);
    let mut window: Vec<usize> = Vec::new();
    for (index, entry) in log.entries.iter().enumerate().take(end).skip(start + 1) {
        if entry.flags & FLUSH != 0 {
            let count = window.len();
            let mut sets: Vec<Vec<usize>> = if count <= BOUND {
                let masks = 1_usize..(1 << count);
                let pick = |mask: usize| (0..count).filter(move |at| mask & (1 << at) != 0);
                masks
                    .map(|mask| pick(mask).map(|at| window[at]).collect())
                    .collect()
            } else {
                eprintln!(
                    "the window ahead of entry {index} holds {count} entries: single entries alone"
                );
                let single = window.iter().map(|one| vec![*one]);
                let others = window.iter().map(|one| {
                    let rest = window.iter().copied().filter(|other| other != one);
                    rest.collect()
                });
                single.chain(others).collect()
            };
            sets.sort_by(|left, right| left.len().cmp(&right.len()).then(left.cmp(right)));
            for set in sets {
                let named: Vec<String> = set.iter().map(usize::to_string).collect();
                println!("{} skip:{}:{index}", window[0], named.join(","));
            }
            window.clear();
        } else if entry.sectors > 0 && entry.flags & (FUA | MARK) == 0 {
            window.push(index);
        }
    }
}
