use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{built_read, committed, shell};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Bytes,
    Edges,
    First,
}

#[derive(Default)]
pub(super) struct PageCuts {
    pub(super) written: u64,
    pub(super) laid: u64,
    pub(super) unread: u64,
    pub(super) places: u64,
    pub(super) states: u64,
    pub(super) told_pages: u64,
    pub(super) first_told: Option<(u64, Vec<u8>, String)>,
    pub(super) whole: BTreeMap<String, u64>,
    pub(super) mixed: BTreeMap<String, (u64, u64)>,
    pub(super) lines: Vec<String>,
}

impl PageCuts {
    pub(super) fn add(&mut self, other: PageCuts) {
        self.written += other.written;
        self.laid += other.laid;
        self.unread += other.unread;
        self.places += other.places;
        self.states += other.states;
        self.told_pages += other.told_pages;
        for (answer, count) in other.whole {
            *self.whole.entry(answer).or_default() += count;
        }
        for (answer, (states, places)) in other.mixed {
            let total = self.mixed.entry(answer).or_default();
            total.0 += states;
            total.1 += places;
        }
        let room = 60_usize.saturating_sub(self.lines.len());
        self.lines.extend(other.lines.into_iter().take(room));
    }
}

fn answer(copy: &Path) -> String {
    built_read(copy).map_or_else(|| "not read".to_owned(), |told| format!("{told:?}"))
}

/// `page_cuts_of` models a pass on a reflink copy of `main` and its existing `-wal` and `-shm` files in `scratch`.
pub(super) fn page_cuts_of(
    main: &Path,
    scratch: &Path,
    copied: usize,
    bound: Option<usize>,
    limit: Duration,
    label: &str,
    mode: Mode,
) -> PageCuts {
    let mut cuts = PageCuts::default();
    let _ = fs::remove_dir_all(scratch);
    let Some(name) = main.file_name() else {
        return cuts;
    };
    let copy = scratch.join(name);
    let mut laid = fs::create_dir_all(scratch).is_ok();
    for end in ["", "-wal", "-shm"] {
        let (source, target) = (main.display(), copy.display());
        let stands = Path::new(&format!("{source}{end}")).exists();
        let line = format!("cp --reflink=always {source}{end} {target}{end}");
        laid = laid && (!stands || shell(&line));
    }
    let log = fs::read(format!("{}-wal", copy.display())).unwrap_or_default();
    let Ok(file) = File::options().read(true).write(true).open(&copy) else {
        return cuts;
    };
    let mut header = [0_u8; 100];
    if !laid || file.read_exact_at(&mut header, 0).is_err() {
        return cuts;
    }
    let size = usize::from(u16::from_be_bytes([header[16], header[17]]));
    if size < 512 {
        return cuts;
    }
    let (order, _, _) = committed(&log, size as u64);
    let through = bound.unwrap_or(order.len()).min(order.len());
    let from = copied.min(through);
    let last: BTreeMap<u32, usize> = order[from..through].iter().copied().collect();
    let began = Instant::now();
    *cuts.whole.entry(answer(&copy)).or_default() += 1;
    for (nth, (number, at)) in last.iter().enumerate() {
        let place = (u64::from(*number) - 1) * size as u64;
        let new = &log[*at..*at + size];
        let mut old = vec![0_u8; size];
        let past_end = file.read_exact_at(&mut old, place).is_err();
        if past_end {
            old.fill(0);
        }
        if old == new {
            cuts.laid += 1;
            continue;
        }
        if began.elapsed() > limit {
            cuts.unread += 1;
            let _ = file.write_all_at(new, place);
            continue;
        }
        cuts.written += 1;
        let differ: Vec<usize> = (0..size).filter(|at| new[*at] != old[*at]).collect();
        let kind = |page: &[u8]| page[if *number == 1 { 100 } else { 0 }];
        let (first, end) = (differ[0], differ[differ.len() - 1]);
        let chosen: Vec<(usize, u64)> = if mode == Mode::Edges {
            let edges = (1..size / 512).map(|nth| nth * 512);
            let mixed = edges.filter(|cut| first < *cut && *cut <= end);
            mixed.map(|cut| (cut, 1)).collect()
        } else {
            let pairs = differ.windows(2);
            pairs
                .map(|pair| (pair[0] + 1, (pair[1] - pair[0]) as u64))
                .collect()
        };
        let all_places = if mode == Mode::Edges {
            size as u64 / 512 - 1
        } else {
            size as u64 - 1
        };
        cuts.places += all_places;
        let (mut mixed_places, mut told_here) = (0_u64, false);
        for (cut, run) in chosen {
            let made = [&new[..cut], &old[cut..]].concat();
            if file.write_all_at(&made, place).is_err() {
                continue;
            }
            let said = answer(&copy);
            cuts.states += 1;
            mixed_places += run;
            let said = if said == "None" {
                said
            } else {
                format!("{said} at a multiple of 512 bytes={}", cut % 512 == 0)
            };
            told_here |= said != "None";
            if said != "None" && cuts.first_told.is_none() {
                let line = format!(
                    "page {number} cut at byte {cut}, the {nth}th page of {} in page order",
                    last.len()
                );
                cuts.first_told = Some((place, made.clone(), line));
                if mode == Mode::First {
                    let _ = fs::remove_dir_all(scratch);
                    return cuts;
                }
            }
            if said != "None" && cuts.lines.len() < 60 {
                let (low, high) = (cut.saturating_sub(3), (cut + 3).min(size));
                cuts.lines.push(format!(
                    "{label}: page {number} (type {:02x} over {:02x}, past the main file's end={past_end}), \
                     the {nth}th page of {} in page order, cut at byte {cut} (the same page for {run} cut \
                     places; {} bytes of the page differ; the new image's bytes ahead of the cut {:02x?}, \
                     the main file's from it {:02x?}, where the new image holds {:02x?}): {said}",
                    kind(new),
                    kind(&old),
                    last.len(),
                    differ.len(),
                    &new[low..cut],
                    &old[cut..high],
                    &new[cut..high]
                ));
            }
            let total = cuts.mixed.entry(said).or_default();
            total.0 += 1;
            total.1 += run;
        }
        cuts.told_pages += u64::from(told_here);
        let whole = cuts.mixed.entry("a whole image".to_owned()).or_default();
        whole.1 += all_places - mixed_places;
        if file.write_all_at(new, place).is_err() {
            break;
        }
        *cuts.whole.entry(answer(&copy)).or_default() += 1;
    }
    drop(file);
    let _ = fs::remove_dir_all(scratch);
    cuts
}
