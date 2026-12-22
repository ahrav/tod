use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{CompartmentId, ContentHash, Note, NoteId, ScopeId, SubjectId, Timestamp};
use tod_store_sqlite::{FILE_NAME, SqliteStore};

/// `Step::changed` counts `record` rows present after the first WAL commit whose `version` differs from the
/// main-file value for the same `(kind, key)`. `Step::odd` counts the changed rows whose `version` is above
/// the main-file value plus one, or above 1 for a row that only the copy with the log holds. `Step::behind`
/// counts the changed rows whose `version` is below the main-file value.
#[derive(Debug, Default, Clone)]
pub(super) struct Step {
    pub(super) changed: u64,
    pub(super) odd: u64,
    pub(super) behind: u64,
    pub(super) ms: u128,
    pub(super) ended: Option<String>,
    pub(super) rows: u64,
    pub(super) lacking: u64,
    pub(super) us: u128,
    pub(super) twice: u64,
}

/// `first_commit_end` returns the exclusive end offset of the first commit frame after validating the WAL
/// magic, page size, header checksum, frame salts, and rolling frame checksums.
fn first_commit_end(log: &[u8], page: u64) -> Option<usize> {
    let magic = big_word(log, 0);
    if log.len() < 32 || magic & !1 != 0x377f_0682 || u64::from(big_word(log, 8)) != page {
        return None;
    }
    let big = magic & 1 == 1;
    let mut sum = sum_over(big, (0, 0), &log[..24]);
    if (big_word(log, 24), big_word(log, 28)) != sum {
        return None;
    }
    let frame = 24 + usize::try_from(page).ok()?;
    let mut at = 32;
    while at + frame <= log.len() {
        let head = &log[at..at + 24];
        if head[8..16] != log[16..24] {
            break;
        }
        sum = sum_over(big, sum, &head[..8]);
        sum = sum_over(big, sum, &log[at + 24..at + frame]);
        if (big_word(head, 16), big_word(head, 20)) != sum {
            break;
        }
        at += frame;
        if big_word(head, 4) != 0 {
            return Some(at);
        }
    }
    None
}

pub(super) fn stepped(main: &Path, page: u64, scratch: &Path) -> Option<Step> {
    stepped_by(main, page, scratch, false)
}

/// `leaf_rowids` collects rowids from a table leaf page image (type `0x0d`) until it meets an unreadable
/// cell pointer or varint, or a rowid above `i64::MAX`. `first` marks the image of page 1, whose b-tree
/// header follows the 100-byte file header.
fn leaf_rowids(image: &[u8], first: bool) -> Vec<i64> {
    let base = if first { 100 } else { 0 };
    if image.get(base) != Some(&0x0d) {
        return Vec::new();
    }
    let word = |at: usize| {
        let two = image.get(at..at + 2).and_then(|two| two.try_into().ok());
        two.map(u16::from_be_bytes).map(usize::from)
    };
    let varint = |at: &mut usize| -> Option<u64> {
        let mut value = 0_u64;
        for nth in 0..9 {
            let byte = u64::from(*image.get(*at)?);
            *at += 1;
            if nth == 8 {
                return Some((value << 8) | byte);
            }
            value = (value << 7) | (byte & 0x7f);
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    };
    let mut ids = Vec::new();
    for nth in 0..word(base + 3).unwrap_or(0) {
        let Some(mut at) = word(base + 8 + 2 * nth) else {
            break;
        };
        let id = varint(&mut at).and_then(|_| varint(&mut at));
        let Some(id) = id.and_then(|id| i64::try_from(id).ok()) else {
            break;
        };
        ids.push(id);
    }
    ids
}

fn copied(from: &Path, to: &Path) -> bool {
    let mut copy = Command::new("cp");
    copy.arg("--reflink=auto").arg(from).arg(to);
    let ended = copy.stdin(Stdio::null()).status();
    ended.is_ok_and(|status| status.success())
}

/// `stepped_by` compares the `record` rows of the main file with the rows behind the first WAL commit. With
/// `pages_only` it compares only the rows whose rowid stands in a table leaf page image of that commit's
/// frames.
pub(super) fn stepped_by(main: &Path, page: u64, scratch: &Path, pages_only: bool) -> Option<Step> {
    let log = fs::read(format!("{}-wal", main.display())).ok()?;
    let end = first_commit_end(&log, page)?;
    let from = Instant::now();
    let size = usize::try_from(page).ok()?;
    let mut ids: Vec<i64> = Vec::new();
    let mut at = 32;
    while pages_only && at + 24 + size <= end {
        let image = &log[at + 24..at + 24 + size];
        ids.extend(leaf_rowids(image, big_word(&log, at) == 1));
        at += 24 + size;
    }
    ids.sort_unstable();
    ids.dedup();
    let list: Vec<String> = ids.iter().map(i64::to_string).collect();
    let only = if pages_only {
        format!("b.rowid IN ({}) AND ", list.join(","))
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT count(*), coalesce(sum(CASE WHEN a.version IS NULL THEN b.version > 1 \
         ELSE b.version > a.version + 1 END), 0), \
         coalesce(sum(a.version IS NOT NULL AND b.version < a.version), 0) \
         FROM main.record AS b LEFT JOIN alone.record AS a ON a.kind = b.kind AND a.key = b.key \
         WHERE {only}a.version IS NOT b.version"
    );
    fs::create_dir_all(scratch).ok()?;
    let (alone, with) = (scratch.join("alone.db"), scratch.join("with.db"));
    let copy = |to: &Path| copied(main, to);
    let laid = copy(&alone) && copy(&with);
    let laid = laid && fs::write(scratch.join("with.db-wal"), &log[..end]).is_ok();
    let read = || -> rusqlite::Result<(i64, i64, i64)> {
        let db = rusqlite::Connection::open(&with)?;
        db.execute("ATTACH DATABASE ?1 AS alone", [alone.display().to_string()])?;
        db.query_row(&sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
    };
    let mut step = Step::default();
    if laid {
        match read() {
            Ok((changed, odd, behind)) => {
                (step.changed, step.odd) = (changed.unsigned_abs(), odd.unsigned_abs());
                step.behind = behind.unsigned_abs();
            }
            Err(error) => step.ended = Some(error.to_string()),
        }
    } else {
        step.ended = Some("the scratch copies were not laid".to_owned());
    }
    step.ms = from.elapsed().as_millis();
    let _ = fs::remove_dir_all(scratch);
    Some(step)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Column {
    Null,
    Whole(i64),
    Bytes(Vec<u8>),
}

type LeafCell = (Vec<Column>, usize);

fn varint_at(bytes: &[u8], mut at: usize) -> Option<(u64, usize)> {
    let mut value = 0_u64;
    for nth in 0..9 {
        let byte = u64::from(*bytes.get(at)?);
        at += 1;
        if nth == 8 {
            return Some(((value << 8) | byte, at));
        }
        value = (value << 7) | (byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some((value, at));
        }
    }
    None
}

fn short_at(image: &[u8], at: usize) -> Option<usize> {
    let two = image.get(at..at + 2)?;
    Some(usize::from(u16::from_be_bytes([two[0], two[1]])))
}

/// `cell_columns` reads the record header at `at` and the first `want` columns behind it. It returns `None`
/// if a requested column's byte range extends past `image`. For later columns it checks offset arithmetic
/// only.
fn cell_columns(image: &[u8], at: usize, want: usize) -> Option<LeafCell> {
    let (head, mut types_at) = varint_at(image, at)?;
    let head_end = at.checked_add(usize::try_from(head).ok()?)?;
    let (mut value_at, mut columns, mut count) = (head_end, Vec::new(), 0_usize);
    while types_at < head_end {
        let (kind, next) = varint_at(image, types_at)?;
        types_at = next;
        count += 1;
        let length = match kind {
            0 | 8 | 9 => 0,
            1..=4 => kind,
            5 => 6,
            6 | 7 => 8,
            10 | 11 => return None,
            _ => (kind - 12) / 2,
        };
        let length = usize::try_from(length).ok()?;
        if columns.len() < want {
            let bytes = image.get(value_at..value_at.checked_add(length)?)?;
            let whole = || {
                let filled = bytes.first().is_some_and(|byte| byte & 0x80 != 0);
                let start = if filled { -1_i64 } else { 0 };
                bytes
                    .iter()
                    .fold(start, |value, byte| (value << 8) | i64::from(*byte))
            };
            columns.push(match kind {
                0 => Column::Null,
                8 => Column::Whole(0),
                9 => Column::Whole(1),
                1..=6 => Column::Whole(whole()),
                _ => Column::Bytes(bytes.to_vec()),
            });
        }
        value_at = value_at.checked_add(length)?;
    }
    Some((columns, count))
}

/// `leaf_cells` scans a type `0x0d` page image in cell-pointer order and stops at the first unreadable
/// pointer, payload length, or rowid. `first` marks the image of page 1.
fn leaf_cells(image: &[u8], first: bool, want: usize) -> Vec<(i64, Option<LeafCell>)> {
    let base = if first { 100 } else { 0 };
    let mut cells = Vec::new();
    if image.get(base) != Some(&0x0d) {
        return cells;
    }
    for nth in 0..short_at(image, base + 3).unwrap_or(0) {
        let Some(at) = short_at(image, base + 8 + 2 * nth) else {
            break;
        };
        let id = varint_at(image, at).and_then(|(_, at)| varint_at(image, at));
        let Some((id, at)) = id else {
            break;
        };
        cells.push((id.cast_signed(), cell_columns(image, at, want)));
    }
    cells
}

fn page_of(file: &File, number: u32, size: usize) -> Option<Vec<u8>> {
    use std::os::unix::fs::FileExt;

    let mut image = vec![0_u8; size];
    let at = u64::from(number.checked_sub(1)?) * u64::try_from(size).ok()?;
    file.read_exact_at(&mut image, at).ok()?;
    Some(image)
}

fn record_root(file: &File, size: usize) -> Option<u32> {
    let mut open = vec![1_u32];
    for _ in 0..64 {
        let number = open.pop()?;
        let image = page_of(file, number, size)?;
        let base = if number == 1 { 100 } else { 0 };
        match image[base] {
            0x0d => {
                for (_, cell) in leaf_cells(&image, number == 1, 4) {
                    let Some((columns, _)) = cell else { continue };
                    if let [
                        Column::Bytes(kind),
                        Column::Bytes(name),
                        _,
                        Column::Whole(root),
                    ] = &columns[..]
                        && kind == b"table"
                        && name == b"record"
                    {
                        return u32::try_from(*root).ok();
                    }
                }
            }
            0x05 => {
                open.push(big_word(&image, base + 8));
                for nth in 0..short_at(&image, base + 3).unwrap_or(0) {
                    let at = short_at(&image, base + 12 + 2 * nth)?;
                    open.push(big_word(&image, at));
                }
            }
            _ => return None,
        }
    }
    None
}

enum Found {
    Row(Vec<Column>),
    Absent,
    Unread,
}

fn row_of(file: &File, root: u32, id: i64, size: usize) -> Found {
    let mut number = root;
    for _ in 0..16 {
        let Some(image) = page_of(file, number, size) else {
            return Found::Unread;
        };
        let base = if number == 1 { 100 } else { 0 };
        match image[base] {
            0x0d => {
                let cells = leaf_cells(&image, number == 1, 3);
                let held = cells.into_iter().find(|(held, _)| *held == id);
                return match held {
                    None => Found::Absent,
                    Some((_, None)) => Found::Unread,
                    Some((_, Some((columns, _)))) => Found::Row(columns),
                };
            }
            0x05 => {
                let mut next = big_word(&image, base + 8);
                for nth in 0..short_at(&image, base + 3).unwrap_or(0) {
                    let key = short_at(&image, base + 12 + 2 * nth)
                        .and_then(|at| Some((at, varint_at(&image, at + 4)?.0)));
                    let Some((at, key)) = key else {
                        return Found::Unread;
                    };
                    if id <= key.cast_signed() {
                        next = big_word(&image, at);
                        break;
                    }
                }
                number = next;
            }
            _ => return Found::Unread,
        }
    }
    Found::Unread
}

type Newest = BTreeMap<i64, (i64, Vec<u8>, i64)>;

/// `newest_rows` scans the WAL page images at `last` and retains `(kind, key, version)` from the first matching
/// cell with the highest version for each rowid. `twice` counts every matching cell after the first for each
/// rowid.
fn newest_rows(log: &[u8], last: &BTreeMap<u32, usize>, size: usize) -> Option<(Newest, u64)> {
    let mut newest = Newest::new();
    let mut twice = 0;
    for (number, at) in last {
        let image = log.get(*at..*at + size)?;
        for (id, cell) in leaf_cells(image, *number == 1, 3) {
            let Some((columns, 18..)) = cell else {
                continue;
            };
            let [
                Column::Whole(kind),
                Column::Bytes(key),
                Column::Whole(version),
            ] = &columns[..]
            else {
                continue;
            };
            match newest.get_mut(&id) {
                None => {
                    newest.insert(id, (*kind, key.clone(), *version));
                }
                Some(held) => {
                    twice += 1;
                    if *version > held.2 {
                        *held = (*kind, key.clone(), *version);
                    }
                }
            }
        }
    }
    Some((newest, twice))
}

pub(super) fn ahead_of_the_log(main: &Path, page: u64) -> Option<(u64, u64)> {
    let log = fs::read(format!("{}-wal", main.display())).ok()?;
    let size = usize::try_from(page).ok()?;
    let (order, _, _) = committed(&log, page);
    let last: BTreeMap<u32, usize> = order.into_iter().collect();
    let file = File::open(main).ok()?;
    let root = record_root(&file, size)?;
    let (newest, _) = newest_rows(&log, &last, size)?;
    let (mut read, mut ahead) = (0, 0);
    for (id, (kind, key, version)) in &newest {
        if let Found::Row(held) = row_of(&file, root, *id, size)
            && let [Column::Whole(k), Column::Bytes(named), Column::Whole(v)] = &held[..]
            && k == kind
            && named == key
        {
            read += 1;
            ahead += u64::from(v > version);
            if v > version && std::env::var_os("TOD_AHEAD_NAMED").is_some() {
                println!(
                    "ahead: the row id={id} kind={kind} key={:?} stands at version {version} in the \
                     log's last image and at {v} in the main file {}",
                    String::from_utf8_lossy(key),
                    main.display()
                );
            }
        }
    }
    Some((read, ahead))
}

#[derive(Debug, Clone, Default)]
pub(super) struct Views {
    pub(super) read: u64,
    pub(super) ahead: u64,
    pub(super) ended: Option<String>,
    pub(super) us: u128,
    pub(super) changed: Vec<String>,
}

type Stamp = Option<(u64, std::time::SystemTime, u64)>;

fn stamps(main: &Path) -> Vec<(String, Stamp)> {
    use std::hash::Hasher;

    let stamp = |suffix: &str| {
        let path = format!("{}{suffix}", main.display());
        let found = fs::metadata(&path).ok()?;
        let mut sum = std::collections::hash_map::DefaultHasher::new();
        if !suffix.is_empty() {
            sum.write(&fs::read(&path).ok()?);
        }
        Some((found.len(), found.modified().ok()?, sum.finish()))
    };
    let named = |suffix: &str| (format!("store.db{suffix}"), stamp(suffix));
    ["", "-wal", "-shm"].map(named).to_vec()
}

pub(super) fn ahead_by_two_views(main: &Path, scratch: &Path) -> Option<Views> {
    use rusqlite::types::Value;
    use rusqlite::{Connection, OpenFlags};

    fs::create_dir_all(scratch).ok()?;
    let copy = scratch.join("store.db");
    let mut laid = copied(main, &copy);
    for suffix in ["-wal", "-shm"] {
        let from = format!("{}{suffix}", main.display());
        if Path::new(&from).exists() {
            let to = format!("{}{suffix}", copy.display());
            laid &= fs::copy(&from, &to).is_ok();
        }
    }
    let before = stamps(&copy);
    let from = Instant::now();
    let kind = i64::from(RecordKind::SourceCursor.code());
    let rows = |db: &Connection| -> rusqlite::Result<Vec<(Value, i64)>> {
        let mut query = db.prepare("SELECT key, version FROM record WHERE kind = ?1")?;
        let rows = query.query_map([kind], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    };
    let read = || -> rusqlite::Result<(u64, u64)> {
        let alone = format!("file:{}?immutable=1", copy.display());
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
        let alone = rows(&Connection::open_with_flags(alone, flags)?)?;
        let pair = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        pair.execute_batch("PRAGMA query_only = 1")?;
        let pair = rows(&pair)?;
        let (mut read, mut ahead) = (0, 0);
        for (key, version) in &alone {
            if let Some((_, held)) = pair.iter().find(|(named, _)| named == key) {
                read += 1;
                ahead += u64::from(version > held);
            }
        }
        Ok((read, ahead))
    };
    let told = if laid {
        read().map_err(|error| error.to_string())
    } else {
        Err("the scratch copies were not laid".to_owned())
    };
    let us = from.elapsed().as_micros();
    let after = stamps(&copy);
    let moved = before
        .iter()
        .zip(&after)
        .filter(|(before, after)| before != after);
    let changed = moved.map(|(before, _)| before.0.clone()).collect();
    let _ = fs::remove_dir_all(scratch);
    let (read, ahead, ended) = match told {
        Ok((read, ahead)) => (read, ahead, None),
        Err(error) => (0, 0, Some(error)),
    };
    Some(Views {
        read,
        ahead,
        ended,
        us,
        changed,
    })
}

pub(super) fn leafed(main: &Path, page: u64) -> Option<Step> {
    let log = fs::read(format!("{}-wal", main.display())).ok()?;
    let end = first_commit_end(&log, page)?;
    let from = Instant::now();
    let size = usize::try_from(page).ok()?;
    let file = File::open(main).ok()?;
    let mut step = Step::default();
    let mut last: BTreeMap<u32, usize> = BTreeMap::new();
    let mut at = 32;
    while at + 24 + size <= end {
        last.insert(big_word(&log, at), at + 24);
        at += 24 + size;
    }
    let mut unread = 0_u64;
    if let Some(root) = record_root(&file, size) {
        let (newest, twice) = newest_rows(&log, &last, size)?;
        step.twice = twice;
        for (id, (kind, key, version)) in &newest {
            step.rows += 1;
            match row_of(&file, root, *id, size) {
                Found::Row(held) => match &held[..] {
                    [Column::Whole(k), Column::Bytes(named), Column::Whole(v)]
                        if k == kind && named == key =>
                    {
                        step.changed += u64::from(v != version);
                        step.odd += u64::from(*version > v.saturating_add(1));
                        step.behind += u64::from(version < v);
                    }
                    _ => {
                        step.changed += 1;
                        step.odd += 1;
                    }
                },
                Found::Absent => {
                    step.changed += 1;
                    step.lacking += 1;
                    step.odd += u64::from(*version > 1);
                }
                Found::Unread => unread += 1,
            }
        }
    } else {
        step.ended = Some("the schema table names no root page of the record table".to_owned());
    }
    if unread > 0 {
        step.ended = Some(format!(
            "the walk of the main file's table ended unread for {unread} rows"
        ));
    }
    step.us = from.elapsed().as_micros();
    step.ms = step.us / 1_000;
    Some(step)
}

pub(super) fn big_word(bytes: &[u8], at: usize) -> u32 {
    let four = bytes.get(at..at + 4).and_then(|four| four.try_into().ok());
    u32::from_be_bytes(four.unwrap_or([0; 4]))
}

fn sum_over(big: bool, (mut first, mut second): (u32, u32), bytes: &[u8]) -> (u32, u32) {
    for pair in bytes.as_chunks::<8>().0 {
        let read = |at: usize| {
            let four: [u8; 4] = pair[at..at + 4].try_into().expect("four bytes");
            if big {
                u32::from_be_bytes(four)
            } else {
                u32::from_le_bytes(four)
            }
        };
        first = first.wrapping_add(read(0)).wrapping_add(second);
        second = second.wrapping_add(read(4)).wrapping_add(first);
    }
    (first, second)
}

/// `committed` lists the page number and the data offset of each frame of `log` up to its last commit
/// frame, the count of commit frames and the database size of the last one. A frame counts while its
/// salts equal the header's and its running checksum holds.
pub(super) fn committed(log: &[u8], page: u64) -> (Vec<(u32, usize)>, u64, u64) {
    let mut order = Vec::new();
    let (mut commits, mut last_pages) = (0_u64, 0_u64);
    let magic = big_word(log, 0);
    if log.len() < 32 || magic & !1 != 0x377f_0682 || u64::from(big_word(log, 8)) != page {
        return (order, commits, last_pages);
    }
    let big = magic & 1 == 1;
    let mut sum = sum_over(big, (0, 0), &log[..24]);
    if (big_word(log, 24), big_word(log, 28)) != sum {
        return (order, commits, last_pages);
    }
    let frame = 24 + usize::try_from(page).expect("a page size");
    let (mut at, mut open) = (32, Vec::new());
    while at + frame <= log.len() {
        let head = &log[at..at + 24];
        if head[8..16] != log[16..24] {
            break;
        }
        sum = sum_over(big, sum, &head[..8]);
        sum = sum_over(big, sum, &log[at + 24..at + frame]);
        if (big_word(head, 16), big_word(head, 20)) != sum {
            break;
        }
        open.push((big_word(head, 0), at + 24));
        let size = big_word(head, 4);
        if size != 0 {
            commits += 1;
            last_pages = u64::from(size);
            order.append(&mut open);
        }
        at += frame;
    }
    (order, commits, last_pages)
}

/// `own` supplies the base database for the WAL at `main`. `by_engine` answers `[read, ahead, changed, odd,
/// behind]` for the rows in the leaf images of that WAL, or of its first commit, compared with `main` alone.
fn by_engine(
    main: &Path,
    own: &Path,
    page: u64,
    scratch: &Path,
    first_commit: bool,
) -> Option<Result<[u64; 5], String>> {
    let log = fs::read(format!("{}-wal", main.display())).ok()?;
    let size = usize::try_from(page).ok()?;
    let log = match first_commit {
        true => log.get(..first_commit_end(&log, page)?)?,
        false => &log[..],
    };
    let (order, _, _) = committed(log, page);
    let last: BTreeMap<u32, usize> = order.into_iter().collect();
    fs::create_dir_all(scratch).ok()?;
    let (alone, with) = (scratch.join("alone.db"), scratch.join("with.db"));
    let laid = copied(main, &alone) && copied(own, &with);
    let laid = laid && fs::write(scratch.join("with.db-wal"), log).is_ok();
    let read = || -> rusqlite::Result<[i64; 5]> {
        let db = rusqlite::Connection::open(&with)?;
        let leaves = "SELECT pageno FROM dbstat WHERE name = 'record' AND pagetype = 'leaf'";
        let mut leaves = db.prepare(leaves)?;
        let leaves = leaves.query_map([], |row| row.get::<_, u32>(0))?;
        let leaves: BTreeSet<u32> = leaves.collect::<rusqlite::Result<_>>()?;
        let mut ids: Vec<i64> = Vec::new();
        for (number, at) in &last {
            if leaves.contains(number)
                && let Some(image) = log.get(*at..*at + size)
            {
                ids.extend(leaf_rowids(image, *number == 1));
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let list: Vec<String> = ids.iter().map(i64::to_string).collect();
        db.execute("ATTACH DATABASE ?1 AS alone", [alone.display().to_string()])?;
        let sql = format!(
            "SELECT coalesce(sum(a.version IS NOT NULL), 0), coalesce(sum(a.version > b.version), 0), \
             coalesce(sum(a.version IS NOT b.version), 0), \
             coalesce(sum(CASE WHEN a.version IS NULL THEN b.version > 1 \
             ELSE b.version > a.version + 1 END), 0), \
             coalesce(sum(a.version IS NOT NULL AND b.version < a.version), 0) \
             FROM main.record AS b LEFT JOIN alone.record AS a ON a.kind = b.kind AND a.key = b.key \
             WHERE b.rowid IN ({})",
            list.join(",")
        );
        db.query_row(&sql, [], |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ])
        })
    };
    let told = if laid {
        read()
            .map(|counts| counts.map(i64::unsigned_abs))
            .map_err(|error| error.to_string())
    } else {
        Err("the scratch copies were not laid".to_owned())
    };
    let _ = fs::remove_dir_all(scratch);
    Some(told)
}

struct Draw(u64);

impl Draw {
    fn below(&mut self, bound: u64) -> u64 {
        let step = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = step.wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound.max(1)
    }
}

struct Seeded {
    dir: PathBuf,
    store: Option<SqliteStore>,
    versions: Vec<u64>,
}

impl Seeded {
    fn clock() -> tod_store_sqlite::HostClock {
        std::sync::Arc::new(tod_store_sqlite::system_clock)
    }

    // The leaf-page reader needs the root page of `record` in each copied main file.
    fn create(dir: &Path) -> Self {
        let store = SqliteStore::create(dir, Self::clock()).expect("the seeded store is made");
        let mut seeded = Self {
            dir: dir.to_path_buf(),
            store: Some(store),
            versions: Vec::new(),
        };
        seeded.reopened();
        seeded
    }

    fn reopened(&mut self) {
        drop(self.store.take());
        let store = SqliteStore::open(&self.dir, Self::clock()).expect("the seeded store opens");
        self.store = Some(store);
    }

    fn written(&mut self, draw: &mut Draw, commits: u64) {
        let at = Timestamp::from_millis(1_700_000_000_000);
        let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
        let subject = SubjectId::mint(at, 7).expect("an id time inside the id range");
        for _ in 0..commits {
            let mut transaction = Transaction::new();
            let mut touched = BTreeSet::new();
            for _ in 0..=draw.below(3) {
                let held = self.versions.len();
                let fresh = held == 0 || draw.below(3) == 0;
                let nth = if fresh {
                    held
                } else {
                    usize::try_from(draw.below(held as u64)).expect("a count of notes")
                };
                if !touched.insert(nth) {
                    continue;
                }
                if fresh {
                    self.versions.push(0);
                }
                let id = NoteId::mint(at, nth as u128 + 1).expect("an id time inside the id range");
                let body = ContentHash::of(b"seeded");
                let mut note = Note::new(id, body, scope, CompartmentId::of(scope), at);
                let lengths = [0, 1, 4, 30, 120, 400];
                let length = lengths[usize::try_from(draw.below(6)).expect("a draw below six")];
                note.subjects = vec![subject; length];
                let expect = match self.versions[nth] {
                    0 => Expect::Absent,
                    version => Expect::Version(version),
                };
                transaction = transaction.put(Record::Note(note), expect);
                self.versions[nth] += 1;
            }
            let store = self.store.as_ref().expect("an open store");
            store.commit(transaction).expect("the seeded commit");
        }
    }

    fn kept(&self, under: &Path, name: &str) -> PathBuf {
        let to = under.join(name);
        fs::create_dir_all(&to).expect("the snapshot's directory");
        for file in [FILE_NAME.to_owned(), format!("{FILE_NAME}-wal")] {
            let from = self.dir.join(&file);
            if from.exists() {
                fs::copy(&from, to.join(&file)).expect("the snapshot's file");
            }
        }
        to
    }
}

fn page_size(main: &Path) -> u64 {
    let mut header = [0_u8; 18];
    let file = File::open(main).expect("the main file opens");
    std::os::unix::fs::FileExt::read_exact_at(&file, &mut header, 0).expect("the file header");
    match u16::from_be_bytes([header[16], header[17]]) {
        1 => 65_536,
        size => u64::from(size),
    }
}

/// The engine judges the reader of leaf pages. Each seed makes one record store through the store's adapter in
/// three lives and keeps six copies of its main file and log: `a` and `b` inside the first life, `c` behind the
/// open that folds the first life's log, `d` and `e` inside the second life, `f` behind the next such open. Each
/// pair lays one copy's main file beside one copy's log. For each pair the case compares the reader's counts
/// with the engine's: the rows read and the rows ahead of the log's last image, and the changed, odd and behind
/// rows of the first commit. The engine reads each log over the main file of the log's own copy. When the
/// engine and the reader both return first-commit counts, the case tallies two outcomes of the engine's read of
/// the pair as laid: the engine returns first-commit counts that differ from its baseline for the log's own
/// copy, or it returns no first-commit counts.
#[test]
fn the_engine_counts_what_the_reader_of_leaf_pages_counts_over_seeded_stores() {
    let seeds = super::knob("TOD_JUDGE_SEEDS", 12);
    let under =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("row-read-{}", std::process::id()));
    fs::create_dir_all(&under).expect("the case's directory");
    let pairs = [
        ("a", "a"),
        ("b", "b"),
        ("d", "d"),
        ("e", "e"),
        ("c", "b"),
        ("f", "e"),
        ("c", "a"),
        ("f", "a"),
        ("f", "b"),
        ("f", "d"),
        ("a", "d"),
        ("a", "e"),
    ];
    let (mut compared, mut unjudged, mut ahead_pairs, mut differing) =
        (0_u64, 0_u64, 0_u64, Vec::new());
    let (mut laid_differs, mut laid_ended, mut twice_pairs) = (0_u64, 0_u64, 0_u64);
    for seed in 1..=seeds {
        let mut draw = Draw(seed);
        let case = under.join(format!("seed-{seed}"));
        fs::create_dir_all(&case).expect("the seed's directory");
        let mut seeded = Seeded::create(&case.join("store"));
        let mut kept = BTreeMap::new();
        for name in ["a", "b", "c", "d", "e", "f"] {
            match name {
                "c" | "f" => seeded.reopened(),
                "a" | "d" => {
                    let commits = 4 + draw.below(24);
                    seeded.written(&mut draw, commits);
                }
                _ => {
                    let commits = 1 + draw.below(12);
                    seeded.written(&mut draw, commits);
                }
            }
            kept.insert(name, seeded.kept(&case, name));
        }
        drop(seeded);
        for (main_of, log_of) in pairs {
            let pair = case.join(format!("pair-{main_of}-{log_of}"));
            fs::create_dir_all(&pair).expect("the pair's directory");
            let main = pair.join(FILE_NAME);
            let log = kept[log_of].join(format!("{FILE_NAME}-wal"));
            fs::copy(kept[main_of].join(FILE_NAME), &main).expect("the pair's main file");
            fs::copy(&log, pair.join(format!("{FILE_NAME}-wal"))).expect("the pair's log");
            let page = page_size(&main);
            let scratch = case.join("engine");
            let own = kept[log_of].join(FILE_NAME);
            let whole = by_engine(&main, &own, page, &scratch, false);
            let first = by_engine(&main, &own, page, &scratch, true);
            let by_reader = ahead_of_the_log(&main, page);
            let step_laid = stepped_by(&main, page, &scratch, true);
            let step_reader = leafed(&main, page);
            let counts = |step: &Option<Step>| {
                let step = step.as_ref()?;
                step.ended
                    .is_none()
                    .then_some((step.changed, step.odd, step.behind))
            };
            let told = |counts: &Option<Result<[u64; 5], String>>| counts.clone()?.ok();
            let ahead_engine = told(&whole).map(|counts| (counts[0], counts[1]));
            let step_engine = told(&first).map(|counts| (counts[2], counts[3], counts[4]));
            println!(
                "judge: seed={seed} main={main_of} log={log_of} (read, ahead): engine={ahead_engine:?} \
                 reader={by_reader:?}; first commit (changed, odd, behind): engine={step_engine:?} \
                 reader={:?} the engine over the pair as laid={:?}; ended: engine={:?} reader={:?} \
                 as laid={:?}; cells of a rowid behind its first: {:?}",
                counts(&step_reader),
                counts(&step_laid),
                whole
                    .iter()
                    .chain(&first)
                    .find_map(|told| told.clone().err()),
                step_reader.as_ref().and_then(|step| step.ended.clone()),
                step_laid.as_ref().and_then(|step| step.ended.clone()),
                step_reader.as_ref().map(|step| step.twice),
            );
            twice_pairs += u64::from(step_reader.as_ref().is_some_and(|step| step.twice > 0));
            match ahead_engine {
                Some(engine) => {
                    compared += 1;
                    ahead_pairs += u64::from(engine.1 > 0);
                    if by_reader != Some(engine) {
                        differing.push(format!("seed {seed} {main_of}/{log_of}: rows ahead"));
                    }
                }
                None => unjudged += 1,
            }
            match (step_engine, counts(&step_reader)) {
                (Some(engine), Some(reader)) => {
                    compared += 1;
                    if engine != reader {
                        differing.push(format!("seed {seed} {main_of}/{log_of}: first commit"));
                    }
                    match counts(&step_laid) {
                        Some(laid) => laid_differs += u64::from(laid != engine),
                        None => laid_ended += 1,
                    }
                }
                _ => unjudged += 1,
            }
            if main_of == log_of {
                let sound = by_reader.is_some_and(|(_, ahead)| ahead == 0);
                assert!(
                    sound,
                    "seed {seed}: a sound pair {main_of} holds no row ahead"
                );
            }
        }
    }
    println!(
        "judge: seeds={seeds} compared={compared} unjudged={unjudged} pairs_with_a_row_ahead={ahead_pairs} \
         the engine over the pair as laid: differs={laid_differs} ended={laid_ended}; \
         pairs whose first commit holds a rowid in two cells={twice_pairs}; differing={differing:?}"
    );
    fs::remove_dir_all(&under).expect("the case's directory is removed");
    assert!(
        differing.is_empty(),
        "the reader and the engine differ: {differing:?}"
    );
    assert!(ahead_pairs > 0, "no seeded pair holds a row ahead");
}
