use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::Instant;

use super::{Case, Side, build, built_read, data, free_port, knob, up_over};

const PAGE: usize = 4_096;
const KIND: i64 = 10;
const NAMES: [&str; 3] = ["store.db", "store.db-wal", "store.db-shm"];
const FILL: [u8; 20] = [
    0x88, 0x81, 0xA0, 0xA8, 0xF7, 0x85, 0xD2, 0x94, 0x1A, 0x01, 0xC2, 0xA4, 0x86, 0xAF, 0xA9, 0x34,
    0x00, 0xE0, 0xD4, 0x03,
];

struct Made {
    name: String,
    key: Vec<u8>,
    behind: usize,
    first: u8,
    old: (i64, usize),
    new: (i64, usize),
}

struct Cell {
    start: usize,
    size: usize,
    version_at: usize,
    width: usize,
}

fn body(first: u8, length: usize) -> Vec<u8> {
    let head = [&[first, 6][..], b"intake"].concat();
    let fill = FILL.iter().copied().cycle();
    head.into_iter().chain(fill).take(length).collect()
}

fn states() -> Vec<Made> {
    let mut made = Vec::new();
    let mut add = |name: &str, key: &[u8], old: (i64, usize), new: (i64, usize)| {
        for behind in [0, 3] {
            for first in [0x01, 0xC8] {
                made.push(Made {
                    name: format!(
                        "{name}; {behind} rows put behind it; the body's first byte {first:#04x}"
                    ),
                    key: key.to_vec(),
                    behind,
                    first,
                    old,
                    new,
                });
            }
        }
    };
    let plain = b"inlets";
    for (old, new) in [(255, 256), (555_007, 555_008), (65_535, 65_536)] {
        let name = format!("carry {old} to {new}, the body as long");
        add(&name, plain, (old, 71), (new, 71));
    }
    add(
        "32767 to 32768, the body as long",
        plain,
        (32_767, 71),
        (32_768, 71),
    );
    add("127 to 128, the body as long", plain, (127, 71), (128, 71));
    for less in 1..=4 {
        let name = format!("127 to 128, the body {less} shorter");
        add(&name, plain, (127, 71), (128, 71 - less));
    }
    for less in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 24, 32, 48] {
        let name = format!("554852 to 554853, the body {less} shorter");
        add(&name, plain, (554_852, 71), (554_853, 71 - less));
    }
    let repeats = b"inbox-aaaa";
    for more in 1..=3 {
        let name = format!("554852 to 554853, the body {more} longer");
        add(&name, plain, (554_852, 71), (554_853, 71 + more));
        let name = format!("554852 to 554853, a key that ends aaaa, the body {more} longer");
        add(&name, repeats, (554_852, 71), (554_853, 71 + more));
    }
    add(
        "127 to 128, a key that ends aaaa, the body as long",
        repeats,
        (127, 71),
        (128, 71),
    );
    made
}

fn copied(from: &Path, to: &Path) -> bool {
    let mut laid = fs::create_dir_all(to).is_ok();
    for name in NAMES {
        let _ = fs::remove_file(to.join(name));
        if from.join(name).exists() {
            laid = laid && fs::copy(from.join(name), to.join(name)).is_ok();
        }
    }
    laid
}

fn varint(bytes: &[u8], at: usize) -> Option<(u64, usize)> {
    let mut value = 0_u64;
    for nth in 0..9 {
        let byte = *bytes.get(at + nth)?;
        if nth == 8 {
            return Some(((value << 8) | u64::from(byte), at + 9));
        }
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some((value, at + nth + 1));
        }
    }
    None
}

fn cell_of(page: &[u8], key: &[u8]) -> Option<Cell> {
    if page.first() != Some(&13) {
        return None;
    }
    let two = |at: usize| {
        Some(usize::from(u16::from_be_bytes([
            *page.get(at)?,
            *page.get(at + 1)?,
        ])))
    };
    for nth in 0..two(3)? {
        let start = two(8 + 2 * nth)?;
        let (payload, behind) = varint(page, start)?;
        let (_, record) = varint(page, behind)?;
        let (header, mut next) = varint(page, record)?;
        let mut from = record + usize::try_from(header).ok()?;
        let mut found = Vec::new();
        for _ in 0..3 {
            let (kind, after) = varint(page, next)?;
            let length = match kind {
                0 | 8 | 9 => 0,
                1..=4 => kind,
                5 => 6,
                6 | 7 => 8,
                _ => kind.saturating_sub(12) / 2,
            };
            let length = usize::try_from(length).ok()?;
            found.push((from, length));
            (next, from) = (after, from + length);
        }
        let (key_at, key_length) = found[1];
        if page.get(key_at..key_at + key_length) == Some(key) {
            let size = record + usize::try_from(payload).ok()? - start;
            let (version_at, width) = found[2];
            return Some(Cell {
                start,
                size,
                version_at,
                width,
            });
        }
    }
    None
}

fn frames(log: &[u8]) -> BTreeMap<u32, usize> {
    let mut last = BTreeMap::new();
    let mut at = 32;
    while at + 24 + PAGE <= log.len() {
        let number = [log[at], log[at + 1], log[at + 2], log[at + 3]];
        last.insert(u32::from_be_bytes(number), at + 24);
        at += 24 + PAGE;
    }
    last
}

/// `laid` returns the main file as the checkpoint ahead of the update left it. `dir/cut` then holds that main file
/// with the update in its log, and `dir/newer` holds a main file one update later with the log of `dir/cut`.
fn laid(base: &Path, dir: &Path, made: &Made) -> rusqlite::Result<Vec<u8>> {
    let (live, cut, newer) = (dir.join("live"), dir.join("cut"), dir.join("newer"));
    assert!(copied(base, &live), "the base store is copied");
    let engine = rusqlite::Connection::open(live.join(NAMES[0]))?;
    engine.execute_batch("PRAGMA wal_autocheckpoint = 0")?;
    let insert = "INSERT INTO record (kind, key, version, body) VALUES (?1, ?2, ?3, ?4)";
    let update = "UPDATE record SET version = ?3, body = ?4 WHERE kind = ?1 AND key = ?2";
    let pass = || {
        engine.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            row.get::<_, i64>(0)
        })
    };
    let ahead = usize::try_from(knob("TOD_CUTROWS_AHEAD", 0)).unwrap_or(0);
    if ahead > 0 {
        engine.execute(insert, (KIND, b"aa-ahead".to_vec(), 3, body(0x01, ahead)))?;
    }
    engine.execute(
        insert,
        (KIND, &made.key, made.old.0, body(made.first, made.old.1)),
    )?;
    for nth in 0..made.behind {
        let key = format!("zz-behind-{nth}").into_bytes();
        engine.execute(insert, (KIND, key, 3, body(0x01, 60 + nth)))?;
    }
    assert_eq!(pass()?, 0, "the checkpoint ahead of the update ran");
    let old = fs::read(live.join(NAMES[0])).expect("the main file ahead of the update");
    let changed = engine.execute(
        update,
        (KIND, &made.key, made.new.0, body(made.first, made.new.1)),
    )?;
    assert_eq!(changed, 1, "the update changed the made row");
    assert!(
        copied(&live, &cut),
        "the pair with the update in its log is copied"
    );
    let later = made.new.0 + 1;
    engine.execute(
        update,
        (KIND, &made.key, later, body(made.first, made.new.1)),
    )?;
    assert_eq!(pass()?, 0, "the checkpoint behind the second update ran");
    assert!(
        copied(&cut, &newer),
        "the log of the first update is copied"
    );
    fs::copy(live.join(NAMES[0]), newer.join(NAMES[0])).expect("the later main file is laid");
    Ok(old)
}

fn engine_reads(cut: &Path, to: &Path, made: &Made) -> String {
    if !copied(cut, to) {
        return "the pair was not copied".to_owned();
    }
    let read = || -> rusqlite::Result<String> {
        let engine = rusqlite::Connection::open(to.join(NAMES[0]))?;
        let check: String = engine.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        let select = "SELECT version FROM record WHERE kind = ?1 AND key = ?2";
        let version: i64 = engine.query_row(select, (KIND, &made.key), |row| row.get(0))?;
        Ok(format!("integrity_check={check} version={version}"))
    };
    read().unwrap_or_else(|error| format!("the engine's read ended: {error}"))
}

fn said(main: &Path) -> String {
    match built_read(main) {
        None => "not read".to_owned(),
        Some(None) => "silent".to_owned(),
        Some(Some(word)) => word.to_owned(),
    }
}

struct Scan {
    lines: Vec<String>,
    spoke: Option<(u64, Vec<u8>)>,
    reads: u64,
}

fn scan(dir: &Path, old_main: &[u8], made: &Made, tally: &mut BTreeMap<String, u64>) -> Scan {
    let cut = dir.join("cut");
    let main = cut.join(NAMES[0]);
    let log = fs::read(cut.join(NAMES[1])).unwrap_or_default();
    let file = File::options().read(true).write(true).open(&main);
    let file = file.expect("the cut pair's main file opens");
    let mut scan = Scan {
        lines: Vec::new(),
        spoke: None,
        reads: 0,
    };
    for (number, at) in frames(&log) {
        let place = (usize::try_from(number).unwrap_or(1) - 1) * PAGE;
        let (Some(old), new) = (old_main.get(place..place + PAGE), &log[at..at + PAGE]) else {
            scan.lines
                .push(format!("page {number}: beyond the main file"));
            continue;
        };
        if old == new {
            continue;
        }
        let place = place as u64;
        let cells = (cell_of(old, &made.key), cell_of(new, &made.key));
        let at_version = cells.1.as_ref().map_or(0, |cell| cell.version_at);
        let shown = |cell: &Option<Cell>, page: &[u8]| {
            cell.as_ref().map_or_else(
                || "no cell".to_owned(),
                |cell| {
                    format!(
                        "cell at {} of {} bytes, version at {} as {:02x?}",
                        cell.start,
                        cell.size,
                        cell.version_at,
                        &page[cell.version_at..cell.version_at + cell.width]
                    )
                },
            )
        };
        scan.lines.push(format!(
            "page {number} of type {:#04x}: old: {}; new: {}",
            new[0],
            shown(&cells.0, old),
            shown(&cells.1, new)
        ));
        let orders = [("new-then-old", new, old), ("old-then-new", old, new)];
        for (order, front, back) in orders {
            let mut spoke = Vec::new();
            for cut in 0..=PAGE {
                let page = [&front[..cut], &back[cut..]].concat();
                file.write_all_at(&page, place)
                    .expect("the made page is written");
                let answer = said(&main);
                scan.reads += 1;
                let whole = if cut == 0 || cut == PAGE {
                    "a whole image"
                } else {
                    "a cut page"
                };
                *tally
                    .entry(format!("{order}, {whole}: {answer}"))
                    .or_default() += 1;
                if answer != "silent" {
                    spoke.push((cut, answer, page));
                }
            }
            if let Some((cut, _, page)) = spoke.first() {
                file.write_all_at(page, place)
                    .expect("the first told page is written");
                let engine = engine_reads(&dir.join("cut"), &dir.join("sound"), made);
                let by: Vec<String> = spoke
                    .iter()
                    .map(|(cut, answer, _)| {
                        let off = i64::try_from(*cut).unwrap_or(0)
                            - i64::try_from(at_version).unwrap_or(0);
                        format!("{cut} (version{off:+}) {answer}")
                    })
                    .collect();
                let sectors: Vec<usize> = spoke
                    .iter()
                    .map(|one| one.0)
                    .filter(|cut| cut % 512 == 0)
                    .collect();
                scan.lines.push(format!(
                    "page {number}, {order}: told at {} of {} cuts: {by:?}; of them at a multiple of 512: \
                     {sectors:?}; the engine's open of the pair cut at {cut}: {engine}",
                    spoke.len(),
                    PAGE - 1
                ));
                if order == "new-then-old" && scan.spoke.is_none() {
                    scan.spoke = Some((place, page.clone()));
                }
            } else {
                scan.lines.push(format!(
                    "page {number}, {order}: silent at each of {PAGE} cuts"
                ));
            }
        }
        file.write_all_at(old, place)
            .expect("the old page is written back");
    }
    scan
}

#[test]
fn the_built_read_is_tried_over_each_cut_of_a_leaf_between_two_images_of_a_made_row() {
    let label = "cut-rows";
    if std::env::var_os("TOD_CUTROWS_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("cut-rows-root"), Case::new("cut-rows-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    build(root, &side);
    let store = data(root).join("records");
    let base = held.root().join("cut-base");
    assert!(
        copied(&store, &base),
        "{label}: the stopped root's record store is copied"
    );
    let only = std::env::var("TOD_CUTROWS_ONLY").unwrap_or_default();
    let mut starts = knob("TOD_CUTROWS_STARTS", 2);
    let mut tally: BTreeMap<String, u64> = BTreeMap::new();
    let (mut told_states, mut all, mut reads) = (0_u64, 0_u64, 0_u64);
    let from = Instant::now();
    for (nth, made) in states().iter().enumerate() {
        if !made.name.contains(&only) {
            continue;
        }
        all += 1;
        let dir = held.root().join(format!("made-{nth}"));
        let old = match laid(&base, &dir, made) {
            Ok(old) => old,
            Err(error) => {
                println!("{label}: state {nth} ({}): not made: {error}", made.name);
                continue;
            }
        };
        let newer = said(&dir.join("newer").join(NAMES[0]));
        let scan = scan(&dir, &old, made, &mut tally);
        reads += scan.reads;
        println!(
            "{label}: state {nth}: {}: the main file one update later beside this log: {newer}",
            made.name
        );
        for line in &scan.lines {
            println!("{label}: state {nth}: {line}");
        }
        if let Some((place, page)) = scan.spoke {
            told_states += 1;
            if starts > 0 {
                starts -= 1;
                let cut = dir.join("cut");
                let file = File::options().write(true).open(cut.join(NAMES[0]));
                let wrote = file.is_ok_and(|file| file.write_all_at(&page, place).is_ok());
                let laid = copied(&cut, &store);
                let up = up_over(root, &side);
                println!(
                    "{label}: state {nth}: the cut pair laid in the root (written={wrote} laid={laid}) and \
                     started: came={} {}",
                    up.came, up.told
                );
                up.tried.stop();
                assert!(
                    copied(&base, &store),
                    "{label}: the root's own store is laid back"
                );
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
    println!(
        "{label}: {all} made states, {told_states} with a cut that the built read tells in the order \
         new-then-old; {reads} reads in {} ms; answers by order: {tally:#?}",
        from.elapsed().as_millis()
    );
    case.finish();
    held.finish();
}
