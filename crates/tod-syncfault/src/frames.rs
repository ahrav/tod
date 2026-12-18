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
