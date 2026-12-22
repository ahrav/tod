//! `frames` verifies a write-ahead log's checksum chain. With an index file it also compares the log with the
//! engine's index header: the count of admitted frames, the salts and the last admitted frame's checksum.

use std::path::Path;

const LOG_HEADER: usize = 32;
const FRAME_HEADER: usize = 24;
const INDEX_HEADER: usize = 48;
const MAGIC: u32 = 0x377f_0682;

pub struct Chain {
    pub page: usize,
    pub whole: usize,
    /// `holds` counts consecutive frames from the start whose salts and running checksum match. A header
    /// checksum mismatch sets the count to 0.
    pub holds: usize,
    pub commit: usize,
    pub sums: Vec<(u32, u32)>,
    pub salts: [u8; 8],
    pub header: bool,
}

pub struct Index {
    pub frames: usize,
    pub sum: (u32, u32),
    pub salts: [u8; 8],
    pub same: bool,
}

fn big(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn native(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn sum(bytes: &[u8], swapped: bool, mut running: (u32, u32)) -> (u32, u32) {
    for pair in bytes.as_chunks::<8>().0 {
        let word = |at: usize| {
            let raw = [pair[at], pair[at + 1], pair[at + 2], pair[at + 3]];
            if swapped {
                u32::from_be_bytes(raw)
            } else {
                u32::from_le_bytes(raw)
            }
        };
        running.0 = running.0.wrapping_add(word(0)).wrapping_add(running.1);
        running.1 = running.1.wrapping_add(word(4)).wrapping_add(running.0);
    }
    running
}

#[must_use]
pub fn chain(bytes: &[u8]) -> Option<Chain> {
    if bytes.len() < LOG_HEADER || big(bytes, 0) & !1 != MAGIC {
        return None;
    }
    let swapped = big(bytes, 0) & 1 == 1;
    let page = usize::try_from(big(bytes, 8)).ok()?;
    if page == 0 {
        return None;
    }
    let mut running = sum(&bytes[..24], swapped, (0, 0));
    let header = (big(bytes, 24), big(bytes, 28)) == running;
    let mut salts = [0; 8];
    salts.copy_from_slice(&bytes[16..24]);
    let whole = (bytes.len() - LOG_HEADER) / (FRAME_HEADER + page);
    let (mut holds, mut commit, mut sums) = (0, 0, vec![running]);
    for frame in 0..whole {
        let at = LOG_HEADER + frame * (FRAME_HEADER + page);
        running = sum(&bytes[at..at + 8], swapped, running);
        let data = at + FRAME_HEADER;
        running = sum(&bytes[data..data + page], swapped, running);
        let stored = (big(bytes, at + 16), big(bytes, at + 20));
        if !header || bytes[at + 8..at + 16] != salts || stored != running {
            break;
        }
        holds = frame + 1;
        sums.push(running);
        if big(bytes, at + 4) != 0 {
            commit = holds;
        }
    }
    Some(Chain {
        page,
        whole,
        holds,
        commit,
        sums,
        salts,
        header,
    })
}

#[must_use]
pub fn index(bytes: &[u8]) -> Option<Index> {
    if bytes.len() < 2 * INDEX_HEADER {
        return None;
    }
    let mut salts = [0; 8];
    salts.copy_from_slice(&bytes[32..40]);
    Some(Index {
        frames: usize::try_from(native(bytes, 16)).ok()?,
        sum: (native(bytes, 24), native(bytes, 28)),
        salts,
        same: bytes[..INDEX_HEADER] == bytes[INDEX_HEADER..2 * INDEX_HEADER],
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn print(log: &Path, shm: Option<&Path>) -> bool {
    let bytes = std::fs::read(log).unwrap_or_default();
    let Some(read) = chain(&bytes) else {
        println!("LOG\tbytes={}\tno header", bytes.len());
        return false;
    };
    println!(
        "LOG\tbytes={}\tpage={}\tsequence={}\tsalts={}\theader={}",
        bytes.len(),
        read.page,
        big(&bytes, 12),
        hex(&read.salts),
        if read.header { "ok" } else { "bad" }
    );
    for frame in 0..read.whole {
        let at = LOG_HEADER + frame * (FRAME_HEADER + read.page);
        let salted = bytes[at + 8..at + 16] == read.salts;
        println!(
            "F\t{}\tpage={}\tcommit={}\tsalts={}\tchain={}\tstored={:08x}{:08x}",
            frame + 1,
            big(&bytes, at),
            big(&bytes, at + 4),
            if salted { "same" } else { "other" },
            if frame < read.holds { "ok" } else { "no" },
            big(&bytes, at + 16),
            big(&bytes, at + 20)
        );
    }
    println!(
        "END\tframes={}\tchain={}\tcommit={}",
        read.whole, read.holds, read.commit
    );
    let Some(shm) = shm else {
        return true;
    };
    let Some(index) = index(&std::fs::read(shm).unwrap_or_default()) else {
        println!("INDEX\tno header");
        return false;
    };
    println!(
        "INDEX\tframes={}\tsalts={}\tsum={:08x}{:08x}\tcopies={}",
        index.frames,
        hex(&index.salts),
        index.sum.0,
        index.sum.1,
        if index.same { "same" } else { "differ" }
    );
    let chained = read.holds >= index.frames;
    let summed = read.sums.get(index.frames) == Some(&index.sum);
    let salted = read.salts == index.salts;
    println!(
        "JUDGE\tchain={}\tsum={}\tsalts={}",
        if chained { "holds" } else { "breaks" },
        if summed { "same" } else { "differs" },
        if salted { "same" } else { "differ" }
    );
    true
}

/// `road` reads the log as the landed first-use step reads it: the running checksum over the header's first
/// 24 bytes and each admitted frame's first 8 bytes and page. It prints whether that sum equals the index
/// header's, the first admitted frame whose salts or stored checksum differ from the header's salts and the
/// running sum, and the counts of admitted frames by what their bytes 8 to 23 hold.
pub fn road(log: &Path, shm: &Path) -> bool {
    let bytes = std::fs::read(log).unwrap_or_default();
    let (Some(read), Some(index)) = (
        chain(&bytes),
        index(&std::fs::read(shm).unwrap_or_default()),
    ) else {
        println!("ROAD\tno header");
        return false;
    };
    let swapped = big(&bytes, 0) & 1 == 1;
    let admitted = index.frames.min(read.whole);
    let mut running = sum(&bytes[..24], swapped, (0, 0));
    let (mut first, mut zeros, mut other, mut stale) = (None, 0, 0, 0);
    for frame in 0..admitted {
        let at = LOG_HEADER + frame * (FRAME_HEADER + read.page);
        running = sum(&bytes[at..at + 8], swapped, running);
        let data = at + FRAME_HEADER;
        running = sum(&bytes[data..data + read.page], swapped, running);
        let salted = bytes[at + 8..at + 16] == read.salts;
        let stored = (big(&bytes, at + 16), big(&bytes, at + 20)) == running;
        if bytes[at + 8..at + 24].iter().all(|byte| *byte == 0) {
            zeros += 1;
        } else if !salted {
            other += 1;
        } else if !stored {
            stale += 1;
        }
        if first.is_none() && !(salted && stored) {
            first = Some(frame + 1);
        }
    }
    let covered = admitted == index.frames && running == index.sum && read.salts == index.salts;
    println!(
        "ROAD\tadmitted={}\tin_log={}\tcovered={}\tfirst={}\tzeros={zeros}\tother_salts={other}\tstale_sums={stale}",
        index.frames,
        read.whole,
        if covered { "same" } else { "differs" },
        first.map_or_else(|| "none".to_owned(), |frame| frame.to_string()),
    );
    true
}

/// `lay` copies into `device` each frame of `live` behind the device's own chain, up to the end of the live
/// chain, with the frame's bytes 8 to 23 replaced: 16 zero bytes where `kind` is `zeros`, and where it is
/// `other` the header's first salt less 1, its second salt with every bit inverted and the frame's stored
/// checksum with every bit inverted. Where `kind` is `same` the frame keeps its bytes. `count` bounds the frames
/// laid. It prints the two chain lengths and the count of frames laid.
pub fn lay(live: &Path, device: &Path, kind: &str, count: Option<usize>) -> bool {
    let cached = std::fs::read(live).unwrap_or_default();
    let mut held = std::fs::read(device).unwrap_or_default();
    let Some(whole) = chain(&cached) else {
        println!("LAY\tno header in the live log");
        return false;
    };
    let from = chain(&held).map_or(0, |read| read.holds);
    let frame = FRAME_HEADER + whole.page;
    let end = LOG_HEADER + whole.holds * frame;
    if held.len() < end {
        held.resize(end, 0);
    }
    if from == 0 {
        held[..LOG_HEADER].copy_from_slice(&cached[..LOG_HEADER]);
    }
    let last = count.map_or(whole.holds, |count| (from + count).min(whole.holds));
    for at in (from..last).map(|index| LOG_HEADER + index * frame) {
        held[at..at + frame].copy_from_slice(&cached[at..at + frame]);
        if kind == "same" {
            continue;
        }
        if kind == "zeros" {
            held[at + 8..at + 24].fill(0);
        } else {
            let first = big(&cached, 16).wrapping_sub(1);
            held[at + 8..at + 12].copy_from_slice(&first.to_be_bytes());
            for byte in &mut held[at + 12..at + 24] {
                *byte = !*byte;
            }
        }
    }
    std::fs::write(device, &held).expect("write the device's copy of the log");
    println!(
        "LAY\tdevice_chain={from}\tlive_chain={}\tlaid={}\tkind={kind}",
        whole.holds,
        last - from
    );
    true
}

/// `evict` writes the device's copy over the live log through a descriptor of its own and zeros the live
/// bytes behind the copy's end, so the live length stays. It prints the count of bytes that changed.
pub fn evict(live: &Path, device: &Path) -> bool {
    use std::os::unix::fs::FileExt;
    let cached = std::fs::read(live).unwrap_or_default();
    let mut held = std::fs::read(device).unwrap_or_default();
    held.resize(cached.len(), 0);
    let changed = cached.iter().zip(&held).filter(|(a, b)| a != b).count();
    let file = std::fs::OpenOptions::new().write(true).open(live);
    let written = file.and_then(|file| file.write_all_at(&held, 0));
    println!(
        "EVICT\tbytes={}\tchanged={changed}\twritten={}",
        held.len(),
        written.is_ok()
    );
    written.is_ok()
}

/// `twins` counts the frames of a log whose page number, commit mark and page equal those of an earlier
/// frame of the same log. It prints one line for each with the two frames' numbers and whether each holds the
/// header's salts, and the count beside the log's count of whole frames.
pub fn twins(log: &Path) -> bool {
    let bytes = std::fs::read(log).unwrap_or_default();
    let Some(read) = chain(&bytes) else {
        println!("TWINS\tno header");
        return false;
    };
    let mut seen = std::collections::HashMap::new();
    let mut twins = 0;
    for frame in 0..read.whole {
        let at = LOG_HEADER + frame * (FRAME_HEADER + read.page);
        let data = at + FRAME_HEADER;
        let covered = (&bytes[at..at + 8], &bytes[data..data + read.page]);
        if let Some(first) = seen.insert(covered, frame + 1) {
            let salted = |frame: usize| {
                let at = LOG_HEADER + (frame - 1) * (FRAME_HEADER + read.page);
                if bytes[at + 8..at + 16] == read.salts {
                    "same"
                } else {
                    "other"
                }
            };
            println!(
                "T\t{}\tsalts={}\tpage={}\tcommit={}\tearlier={first}\tsalts={}",
                frame + 1,
                salted(frame + 1),
                big(&bytes, at),
                big(&bytes, at + 4),
                salted(first)
            );
            twins += 1;
        }
    }
    println!("TWINS\tframes={}\ttwins={twins}", read.whole);
    true
}

/// What one write of a log laid over the bytes that stood at the same places ahead of it.
#[derive(Default)]
pub struct Places {
    /// The header's salts differ from the salts ahead of the write: the write started the log anew.
    pub restarted: bool,
    /// The count of frames in the header's chain.
    pub holds: usize,
    /// Frames of the header's chain that stand where a whole frame of other salts stood.
    pub over: usize,
    /// Of those, each frame whose first eight bytes and page equal the earlier frame's: its number, its page
    /// number, its commit mark, and whether the earlier frame's first salt is the header's less 1.
    pub equal: Vec<(usize, u32, u32, bool)>,
    /// Blocks of 4,096 bytes that the write changed and that stood whole ahead of it.
    pub blocks: usize,
    /// Of those, the blocks whose earlier bytes differ from the new bytes at bytes 8 to 23 of frames alone.
    pub blocks_equal: usize,
    /// The same two counts for sectors of 512 bytes, and the offset of each such sector.
    pub sectors: usize,
    pub sectors_equal: usize,
    pub sectors_at: Vec<usize>,
}

/// `places` compares a log's bytes ahead of a write (`before`) with its bytes behind it (`after`), place by
/// place. A device that kept the earlier bytes of a place holds the frames that `equal` lists under an earlier
/// generation's salts and checksum, with the first eight bytes and the page that the engine admitted.
#[must_use]
pub fn places(before: &[u8], after: &[u8]) -> Option<Places> {
    let read = chain(after)?;
    let frame = FRAME_HEADER + read.page;
    let mut found = Places {
        restarted: before.len() >= LOG_HEADER && before[16..24] != read.salts,
        holds: read.holds,
        ..Places::default()
    };
    for number in 1..=read.holds {
        let at = LOG_HEADER + (number - 1) * frame;
        let Some(earlier) = before.get(at..at + frame) else {
            break;
        };
        if earlier[8..16] == read.salts {
            continue;
        }
        found.over += 1;
        let new = &after[at..at + frame];
        if earlier[..8] == new[..8] && earlier[FRAME_HEADER..] == new[FRAME_HEADER..] {
            let previous = big(earlier, 8).wrapping_add(1) == big(&read.salts, 0);
            found
                .equal
                .push((number, big(new, 0), big(new, 4), previous));
        }
    }
    let end = (LOG_HEADER + read.holds * frame)
        .min(before.len())
        .min(after.len());
    let words = |at: usize| at >= LOG_HEADER && (8..24).contains(&((at - LOG_HEADER) % frame));
    let count = |size: usize, at: &mut Vec<usize>| {
        let (mut changed, mut equal) = (0, 0);
        for from in (0..end / size).map(|block| block * size) {
            let (old, new) = (&before[from..from + size], &after[from..from + size]);
            if old == new {
                continue;
            }
            changed += 1;
            let differ = old.iter().zip(new).enumerate();
            let mut other = differ.filter(|(at, (a, b))| a != b && !words(from + at));
            if other.next().is_none() {
                equal += 1;
                at.push(from);
            }
        }
        (changed, equal)
    };
    (found.blocks, found.blocks_equal) = count(4_096, &mut Vec::new());
    let mut sectors_at = Vec::new();
    (found.sectors, found.sectors_equal) = count(512, &mut sectors_at);
    found.sectors_at = sectors_at;
    Some(found)
}
