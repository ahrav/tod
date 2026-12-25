use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use super::{Case, Side, build, built_read, data, event, free_port, knob, post, shell, up_over};

const CHILD: &str = "TOD_CUTROWS_CHILD";
const NAME: &str =
    "cut_rows::the_built_read_is_tried_over_each_cut_of_a_leaf_between_two_images_of_a_made_row";

const PAGE: usize = 4_096;
fn kind_of(made: &Made) -> i64 {
    if made.own { 10 } else { kind() }
}

fn kind() -> i64 {
    i64::try_from(knob("TOD_CUTROWS_KIND", 10)).unwrap_or(10)
}
pub(super) const NAMES: [&str; 3] = ["store.db", "store.db-wal", "store.db-shm"];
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
    own: bool,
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
                    own: false,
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
    for (old, new) in [(255, 256), (65_535, 65_536), (127, 128), (32_767, 32_768)] {
        made.push(Made {
            name: format!("the root's own source row, its version alone, {old} to {new}"),
            key: b"intake".to_vec(),
            behind: 0,
            first: 0x01,
            old: (old, 0),
            new: (new, 0),
            own: true,
        });
    }
    made
}

pub(super) fn copied(from: &Path, to: &Path) -> bool {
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
fn laid(base: &Path, dir: &Path, made: &Made) -> rusqlite::Result<(Vec<u8>, usize)> {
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
    let fill = knob("TOD_CUTROWS_FILL", 0);
    let first = knob("TOD_CUTROWS_FILL_FIRST", fill).min(fill);
    let filled = |from: u64, to: u64| -> rusqlite::Result<()> {
        for nth in from..to {
            let key = format!("fill-{nth:05}").into_bytes();
            engine.execute(insert, (kind(), key, 3, body(0x01, 90)))?;
        }
        Ok(())
    };
    filled(0, first)?;
    let ahead = usize::try_from(knob("TOD_CUTROWS_AHEAD", 0)).unwrap_or(0);
    if ahead > 0 {
        engine.execute(insert, (kind(), b"aa-ahead".to_vec(), 3, body(0x01, ahead)))?;
    }
    let own_put = "UPDATE record SET version = ?3 WHERE kind = ?1 AND key = ?2";
    let put = |sql: &str, version: i64, length: usize| -> rusqlite::Result<usize> {
        if made.own {
            engine.execute(own_put, (10_i64, &made.key, version))
        } else {
            let row = (kind(), &made.key, version, body(made.first, length));
            engine.execute(sql, row)
        }
    };
    put(insert, made.old.0, made.old.1)?;
    for nth in 0..made.behind {
        let key = format!("zz-behind-{nth}").into_bytes();
        engine.execute(insert, (kind(), key, 3, body(0x01, 60 + nth)))?;
    }
    filled(first, fill)?;
    assert_eq!(pass()?, 0, "the checkpoint ahead of the update ran");
    let old = fs::read(live.join(NAMES[0])).expect("the main file ahead of the update");
    let changed = put(update, made.new.0, made.new.1)?;
    assert_eq!(changed, 1, "the update changed the made row");
    assert!(
        copied(&live, &cut),
        "the pair with the update in its log is copied"
    );
    let later = made.new.0 + 1;
    put(update, later, made.new.1)?;
    assert_eq!(pass()?, 0, "the checkpoint behind the second update ran");
    assert!(
        copied(&cut, &newer),
        "the log of the first update is copied"
    );
    fs::copy(live.join(NAMES[0]), newer.join(NAMES[0])).expect("the later main file is laid");
    put(update, later + 1, made.new.1)?;
    let older = dir.join("older");
    assert!(
        copied(&live, &older),
        "the pair of the third update is copied"
    );
    fs::write(older.join(NAMES[0]), &old).expect("the first main file is laid");
    let select = "SELECT rootpage FROM sqlite_schema WHERE name = 'record'";
    let root: i64 = engine.query_row(select, [], |row| row.get(0))?;
    Ok((old, usize::try_from(root).unwrap_or(0)))
}

fn engine_reads(cut: &Path, to: &Path, made: &Made) -> String {
    if !copied(cut, to) {
        return "the pair was not copied".to_owned();
    }
    let read = || -> rusqlite::Result<String> {
        let engine = rusqlite::Connection::open(to.join(NAMES[0]))?;
        let check: String = engine.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        let select = "SELECT version FROM record WHERE kind = ?1 AND key = ?2";
        let version: i64 =
            engine.query_row(select, (kind_of(made), &made.key), |row| row.get(0))?;
        Ok(format!("integrity_check={check} version={version}"))
    };
    read().unwrap_or_else(|error| format!("the engine's read ended: {error}"))
}

pub(super) fn said(main: &Path) -> String {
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

fn falling(dir: &Path, table: usize) -> String {
    let place = (table.max(1) - 1) * PAGE;
    let mut answers = Vec::new();
    for name in ["cut", "newer"] {
        let main = dir.join(name).join(NAMES[0]);
        let Ok(file) = File::options().read(true).write(true).open(&main) else {
            return "the main file did not open".to_owned();
        };
        let mut page = vec![0; PAGE];
        if file.read_exact_at(&mut page, place as u64).is_err() {
            return format!("page {table} lies beyond the main file");
        }
        if page[0] != 5 {
            return format!("the table's root, page {table}, is a leaf");
        }
        let two = |at: usize| usize::from(u16::from_be_bytes([page[at], page[at + 1]]));
        let (count, first, second) = (two(3), two(12) + 4, two(14) + 4);
        let (one, other) = (page[first], page[second]);
        if count < 2 || one >= 0x80 || other >= 0x80 {
            return format!("page {table} holds no two keys of one byte");
        }
        let mut made = page.clone();
        (made[first], made[second]) = (other, one);
        file.write_all_at(&made, place as u64)
            .expect("the made interior page is written");
        answers.push(format!(
            "{name}: keys {one} and {other} of {count} swapped: {}",
            said(&main)
        ));
        file.write_all_at(&page, place as u64)
            .expect("the interior page is written back");
        answers.push(format!("{name}: written back: {}", said(&main)));
    }
    format!("the table's root, page {table}, an interior page: {answers:?}")
}

pub(super) fn child(main: &Path) -> String {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command.args(["--exact", NAME, "--nocapture", "--test-threads=1"]);
    let ran = command.env(CHILD, main).output().expect("the child runs");
    let out = String::from_utf8_lossy(&ran.stdout);
    let lines: Vec<&str> = out
        .lines()
        .filter(|line| line.contains("the child"))
        .collect();
    format!("status={:?} {lines:?}", ran.status.code())
}

fn checkpointed(main: &Path) -> rusqlite::Result<String> {
    let engine = rusqlite::Connection::open(main)?;
    let pass = "PRAGMA wal_checkpoint(TRUNCATE)";
    let (busy, log, moved): (i64, i64, i64) =
        engine.query_row(pass, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    let check: String = engine.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    Ok(format!(
        "busy={busy} log_frames={log} moved={moved} integrity_check={check}"
    ))
}

fn version_of(main: &Path, made: &Made) -> rusqlite::Result<i64> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let engine = rusqlite::Connection::open_with_flags(main, flags)?;
    let select = "SELECT version FROM record WHERE kind = ?1 AND key = ?2";
    engine.query_row(select, (kind_of(made), &made.key), |row| row.get(0))
}

#[test]
fn the_built_read_is_tried_over_each_cut_of_a_leaf_between_two_images_of_a_made_row() {
    let label = "cut-rows";
    if let Some(main) = std::env::var_os(CHILD).map(PathBuf::from) {
        println!("{label}: the child: {:?}", checkpointed(&main));
        std::process::exit(0);
    }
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
    let (spool, spool_base) = (data(root).join("spool"), held.root().join("spool-base"));
    let kept = format!("cp -a {} {}", spool.display(), spool_base.display());
    let back = format!("cp -a -T {} {}", spool_base.display(), spool.display());
    assert!(shell(&kept), "{label}: the stopped root's spool is copied");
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
        let (old, table) = match laid(&base, &dir, made) {
            Ok(made) => made,
            Err(error) => {
                println!("{label}: state {nth} ({}): not made: {error}", made.name);
                continue;
            }
        };
        let newer = said(&dir.join("newer").join(NAMES[0]));
        let older = said(&dir.join("older").join(NAMES[0]));
        let scan = scan(&dir, &old, made, &mut tally);
        reads += scan.reads;
        if knob("TOD_CUTROWS_FILL", 0) > 0 {
            println!("{label}: state {nth}: {}", falling(&dir, table));
        }
        println!(
            "{label}: state {nth}: {}: the main file one update later beside this log: {newer}; the main \
             file ahead of the update beside the log of the third update alone: {older}",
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
                let refused = !up.came;
                up.tried.stop();
                if refused && std::env::var_os("TOD_CUTROWS_MEND").is_some() {
                    let main = store.join(NAMES[0]);
                    let mended = child(&main);
                    let log = fs::metadata(store.join(NAMES[1])).map_or(0, |found| found.len());
                    let behind = said(&main);
                    let again = up_over(root, &side);
                    let id = format!("cut-mend-{nth}");
                    let posted = side.call(&post("/v1/intake", &event(&id)));
                    let posted = posted.map(|(code, _)| code);
                    let (came, up_ms) = (again.came, again.tried.up);
                    let ended = again
                        .tried
                        .line()
                        .replace(&root.display().to_string(), "<root>");
                    let modes: Vec<String> = NAMES
                        .iter()
                        .map(|name| {
                            let found = fs::metadata(store.join(name));
                            found.map_or_else(
                                |_| format!("{name}: none"),
                                |found| {
                                    format!("{name}: {:o}", found.permissions().mode() & 0o7777)
                                },
                            )
                        })
                        .collect();
                    again.tried.stop();
                    let _ = fs::remove_dir_all(&spool);
                    assert!(shell(&back), "{label}: the spool is laid back");
                    println!(
                        "{label}: state {nth}: behind the refusal, the engine's checkpoint by a plain \
                         child: {mended}; the log then holds {log} bytes; the built read: {behind}; a start: \
                         came={came} up_ms={up_ms:?} ({ended}); the files' modes {modes:?}; a post answered \
                         {posted:?}; behind its stop the row reads version {:?} (the update wrote {})",
                        version_of(&main, made),
                        made.new.0
                    );
                }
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
