use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::PathBuf;

use rusqlite::config::DbConfig;
use rusqlite::types::Value as Cell;
use rusqlite::{Connection, ErrorCode};

use super::{fresh, remove};
use crate::read_first_values;
use crate::trees::seam::{READS, Read};
use crate::{NotJudged, TreeKind, Value, checksum, frame_sum, read_cells};

const NUMBERS: (i64, i64) = (0x546F_6454, 7);
const TREES: [(&str, TreeKind); 4] = [
    ("plain", TreeKind::Rowid),
    ("keyed", TreeKind::WithoutRowid),
    ("sqlite_autoindex_hashed_1", TreeKind::Index),
    ("bare", TreeKind::Rowid),
];
const ENGINE: [&str; 4] = [
    "SELECT n, name, rowid FROM plain",
    "SELECT name, last, acked FROM keyed",
    "SELECT hash, id FROM hashed",
    "SELECT n, rowid FROM bare",
];
const TABLES: &str = "CREATE TABLE plain (n INTEGER, name TEXT) STRICT;
    CREATE TABLE keyed (name BLOB NOT NULL PRIMARY KEY, last INTEGER, acked INTEGER) without  rowid, STRICT;
    CREATE TABLE hashed (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE) STRICT;
    CREATE TABLE bare (n INTEGER) STRICT;";

fn filled(from: usize, to: usize) -> String {
    format!(
        "WITH RECURSIVE n (id) AS (SELECT {from} UNION ALL SELECT id + 1 FROM n WHERE id < {to})
         INSERT INTO plain SELECT id, printf('%030d', id) FROM n;
         WITH RECURSIVE n (id) AS (SELECT {from} UNION ALL SELECT id + 1 FROM n WHERE id < {to})
         INSERT INTO keyed SELECT CAST(printf('%030d', id) AS BLOB), id * 70000, NULL FROM n;
         WITH RECURSIVE n (id) AS (SELECT {from} UNION ALL SELECT id + 1 FROM n WHERE id < {to})
         INSERT INTO hashed SELECT id, CAST(printf('%016d%016d', id * 2654435761 % 4294967296, id) AS BLOB) FROM n;"
    )
}

struct Made {
    dir: PathBuf,
    main: PathBuf,
    size: usize,
}

impl Made {
    fn new(size: usize, rows: usize) -> Self {
        let dir = fresh(&format!("cells-{size}"));
        fs::create_dir(&dir).expect("the case's directory");
        let main = dir.join("made.db");
        let made = Self { dir, main, size };
        let engine = made.engine();
        let (id, layout) = NUMBERS;
        let head = format!(
            "PRAGMA page_size = {size}; PRAGMA journal_mode = WAL; PRAGMA application_id = {id};
             PRAGMA user_version = {layout};"
        );
        let whole = [head, TABLES.to_owned(), filled(1, rows)].concat();
        engine.execute_batch(&whole).expect("the made file");
        engine.close().expect("a clean close");
        assert!(!made.log().exists(), "the close folds the log");
        made
    }

    fn finish(self) {
        for name in ["made.db", "made.db-wal", "made.db-shm", "copy.db"] {
            let _ = fs::remove_file(self.dir.join(name));
        }
        remove(&self.dir);
    }

    fn engine(&self) -> Connection {
        Connection::open(&self.main).expect("a connection of the case")
    }

    fn log(&self) -> PathBuf {
        self.dir.join("made.db-wal")
    }

    fn write_and_keep_the_log(&self, sql: &str) {
        let engine = self.engine();
        let held = engine.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
        held.expect("a held close");
        engine.execute_batch(sql).expect("the later rows");
        engine.close().expect("the held close");
    }

    fn pages(&self, tree: &str, kind: &str) -> Vec<u32> {
        let engine = self.engine();
        let sql = "SELECT pageno FROM dbstat WHERE name = ?1 AND pagetype = ?2 ORDER BY pageno";
        let mut read = engine.prepare(sql).expect("the engine's pages");
        let pages = read.query_map([tree, kind], |row| row.get(0));
        let pages: Result<_, _> = pages.expect("the tree's pages").collect();
        pages.expect("a page")
    }

    fn rows(&self, sql: &str) -> Vec<Vec<Cell>> {
        let copy = self.dir.join("copy.db");
        fs::copy(&self.main, &copy).expect("a copy of the main file");
        if self.log().exists() {
            fs::copy(self.log(), self.dir.join("copy.db-wal")).expect("a copy of the log");
        }
        let engine = Connection::open(copy).expect("a connection to the copy");
        let mut read = engine.prepare(sql).expect("the engine's rows");
        let count = read.column_count();
        let rows = read.query_map([], |row| (0..count).map(|at| row.get(at)).collect());
        let rows: Result<_, _> = rows.expect("the engine's rows").collect();
        rows.expect("a row")
    }

    fn counted(&self, tree: &str) -> Option<usize> {
        let copy = self.dir.join("copy.db");
        fs::copy(&self.main, &copy).expect("a copy of the main file");
        let engine = Connection::open(copy).expect("a connection to the copy");
        let sql = format!("SELECT count(*) FROM {tree}");
        match engine.query_row(&sql, [], |row| row.get::<_, i64>(0)) {
            Ok(count) => Some(usize::try_from(count).expect("a count")),
            Err(error) => {
                let code = error.sqlite_error_code();
                assert_eq!(code, Some(ErrorCode::DatabaseCorrupt), "{tree}: {error}");
                None
            }
        }
    }

    fn schema(&self, sql: &str) {
        let engine = self.engine();
        let sql = format!("PRAGMA writable_schema = ON; {sql}");
        engine.execute_batch(&sql).expect("a schema row");
        engine.close().expect("a clean close");
    }

    fn read(&self, trees: &[(&str, TreeKind)]) -> Result<Vec<Vec<Vec<Cell>>>, NotJudged> {
        let main = File::open(&self.main).expect("the main file");
        let log = File::open(self.log()).ok();
        let mut cells = vec![Vec::new(); trees.len()];
        READS.take();
        let read = read_cells(&main, log.as_ref(), NUMBERS, trees, &mut |tree, values| {
            cells[tree].push(values.iter().map(owned).collect());
            true
        });
        let logged = log.is_some_and(|log| log.metadata().expect("the log").len() > 32);
        self.bounded(logged, &READS.take());
        read.map(|()| cells)
    }

    fn bounded(&self, logged: bool, reads: &[Read]) {
        let walks = reads.iter().filter(|read| **read == Read::Walk).count();
        assert_eq!(walks, usize::from(logged), "one walk of each log");
        let fetched = reads.iter().filter_map(|read| match read {
            Read::Walk | Read::Header => None,
            Read::Main(page) | Read::Frame(page) => Some(*page),
        });
        let mut seen = BTreeSet::new();
        let twice = fetched.filter(|page| !seen.insert(*page)).count();
        assert_eq!(twice, 0, "a page fetched twice at {} bytes", self.size);
    }

    fn page(&self, page: u32, edit: impl FnOnce(&mut [u8])) {
        let mut main = fs::read(&self.main).expect("the main file");
        let end = page as usize * self.size;
        edit(&mut main[end - self.size..end]);
        fs::write(&self.main, main).expect("the edited page");
    }
}

fn owned(value: &Value<'_>) -> Cell {
    match value {
        Value::Null => Cell::Null,
        Value::Integer(value) => Cell::Integer(*value),
        Value::Text(text) => Cell::Text(String::from_utf8_lossy(text).into_owned()),
        Value::Blob(bytes) => Cell::Blob(bytes.to_vec()),
    }
}

fn sorted(rows: Vec<Vec<Cell>>) -> Vec<String> {
    let mut rows: Vec<_> = rows.iter().map(|row| format!("{row:?}")).collect();
    rows.sort_unstable();
    rows
}

#[test]
fn the_cells_of_each_tree_are_the_engine_s_rows_at_each_page_size_at_rest_and_beside_a_log() {
    for (size, rows) in [(512, 90), (1_024, 200), (4_096, 700), (65_536, 9_000)] {
        let made = Made::new(size, rows);
        let agree = |what: &str| {
            let read = made.read(&TREES).expect("a known file");
            for (((tree, _), sql), cells) in TREES.iter().zip(ENGINE).zip(read) {
                assert_eq!(cells.is_empty(), *tree == "bare", "{tree} holds rows");
                let engine = sorted(made.rows(sql));
                assert_eq!(sorted(cells), engine, "{tree} of {size} bytes {what}");
            }
        };
        for (tree, _) in &TREES[..3] {
            let roots = made.pages(tree, "internal");
            assert_eq!(roots.len(), 1, "{tree} of {size} bytes has two levels");
        }
        agree("at rest");
        assert_eq!(made.read(&TREES[3..]), Ok(vec![Vec::new()]), "no row");
        let later = [
            filled(rows + 1, rows + 60),
            "UPDATE plain SET name = 'later' WHERE n % 9 = 0; DELETE FROM keyed WHERE last / 70000 % 7 = 0;"
                .to_owned(),
        ];
        made.write_and_keep_the_log(&later.concat());
        let copy = fs::read(made.log()).expect("the log");
        agree("beside a log");
        assert_eq!(
            fs::read(made.log()).expect("the log"),
            copy,
            "the log stands"
        );
        made.finish();
    }
}

fn two(image: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([image[at], image[at + 1]]))
}

type Edit<'a> = &'a dyn Fn(&mut [u8]);

#[test]
fn a_page_that_does_not_read_as_its_tree_s_ends_as_not_judged_with_its_number() {
    let made = Made::new(1_024, 200);
    let sound = fs::read(&made.main).expect("the main file");
    let one = |tree, kind| made.pages(tree, kind)[0];
    let (keyed, leaf) = (one("keyed", "internal"), one("keyed", "leaf"));
    let (plain, row) = (one("plain", "internal"), one("plain", "leaf"));
    let (bare, hashes) = (one("bare", "leaf"), one(TREES[2].0, "leaf"));
    let past = u32::try_from(sound.len() / made.size).expect("a count") + 1;
    let lead = |to: u32| move |image: &mut [u8]| image[8..12].copy_from_slice(&to.to_be_bytes());
    let cell = |image: &[u8]| two(image, 8);
    let grow = |by: u8| {
        move |image: &mut [u8]| {
            let at = cell(image);
            (image[at], image[at + 1]) = (0x80 | by, 0);
        }
    };
    let rows: [(&str, u32, Edit<'_>, u32); 17] = [
        (
            "an incomplete interior rowid",
            plain,
            &|image| {
                let slot = (0..two(image, 3))
                    .map(|i| 12 + 2 * i)
                    .max_by_key(|slot| two(image, *slot))
                    .expect("an interior cell");
                let at = two(image, slot);
                let last = image.len() - 5;
                image.copy_within(at..at + 4, last);
                image[last + 4] = 0x80;
                image[slot..slot + 2].copy_from_slice(&(last as u16).to_be_bytes());
            },
            plain,
        ),
        (
            "a table's interior page as an index's",
            plain,
            &|image| image[0] = 2,
            plain,
        ),
        (
            "an index's interior page as a table's",
            keyed,
            &|image| image[0] = 5,
            keyed,
        ),
        ("a type byte of no tree", leaf, &|image| image[0] = 0, leaf),
        (
            "a table's leaf in an index",
            leaf,
            &|image| image[0] = 13,
            leaf,
        ),
        (
            "an index's leaf in a table",
            row,
            &|image| image[0] = 10,
            row,
        ),
        ("a root of another kind", bare, &|image| image[0] = 10, bare),
        ("a page past the file's end", keyed, &lead(past), past),
        ("page 0", keyed, &lead(0), 0),
        ("the root again", keyed, &lead(keyed), keyed),
        ("the schema page again", keyed, &lead(1), 1),
        ("another tree's leaf", keyed, &lead(row), row),
        (
            "a leaf with no cell",
            leaf,
            &|image| image[3..5].fill(0),
            leaf,
        ),
        (
            "an interior root with no cell",
            plain,
            &|image| image[3..5].fill(0),
            plain,
        ),
        (
            "a cell that passes into another page",
            hashes,
            &grow(2),
            hashes,
        ),
        ("a row that passes into another page", row, &grow(8), row),
        (
            "a cell past the page's end",
            leaf,
            &|image| image[8..10].copy_from_slice(&[3, 252]),
            leaf,
        ),
    ];
    for (what, page, edit, told) in rows {
        fs::write(&made.main, &sound).expect("the sound file");
        assert!(made.read(&TREES).is_ok(), "{what}: the control");
        made.page(page, edit);
        let read = made.read(&TREES).map(|_| ());
        assert_eq!(read, Err(NotJudged::Page(told)), "{what}");
    }
    fs::write(&made.main, &sound).expect("the sound file");
    let main = File::open(&made.main).expect("the main file");
    let read = read_cells(&main, None, NUMBERS, &TREES[1..2], &mut |_, _| false);
    let refused = Err(NotJudged::Page(keyed));
    assert_eq!(read, refused, "a cell that its caller refuses");
    made.finish();
}

#[test]
fn a_file_of_other_numbers_and_one_that_does_not_read_end_as_not_judged_with_the_reason() {
    let made = Made::new(512, 60);
    let sound = fs::read(&made.main).expect("the main file");
    let head = |at: usize, bytes: &[u8]| {
        let mut main = sound.clone();
        main[at..at + bytes.len()].copy_from_slice(bytes);
        main
    };
    let other = NotJudged::Header { at: 68, found: 9 };
    let rows = [
        (
            "another layout",
            head(60, &[0, 0, 0, 8]),
            NotJudged::Layout(8),
        ),
        ("another application id", head(68, &[0, 0, 0, 9]), other),
        (
            "a page size of 256",
            head(16, &[1, 0]),
            NotJudged::PageSize(256),
        ),
        (
            "a page size of 768",
            head(16, &[3, 0]),
            NotJudged::PageSize(768),
        ),
        (
            "a page size of 0",
            head(16, &[0, 0]),
            NotJudged::PageSize(0),
        ),
        (
            "ten bytes",
            sound[..10].to_vec(),
            NotJudged::Read(ErrorKind::UnexpectedEof),
        ),
        (
            "less than a page",
            sound[..200].to_vec(),
            NotJudged::Read(ErrorKind::UnexpectedEof),
        ),
    ];
    for (what, main, reason) in rows {
        fs::write(&made.main, main).expect("the main file");
        assert_eq!(made.read(&TREES), Err(reason), "{what}");
    }
    fs::write(&made.main, &sound).expect("the sound file");
    let absent = NotJudged::Schema { known: 1, other: 0 };
    assert_eq!(
        made.read(&[TREES[0], ("absent", TreeKind::Rowid)]),
        Err(absent),
        "an absent tree"
    );
    fs::write(made.log(), [0; 600]).expect("a log of zeros");
    assert_eq!(
        made.read(&TREES),
        Err(NotJudged::Log(600)),
        "an unknown log"
    );
    fs::write(made.log(), [0; 32]).expect("a log of a header alone");
    assert!(
        made.read(&TREES).is_ok(),
        "a log of at most 32 bytes is no log"
    );
    fs::remove_file(made.log()).expect("the log goes");
    let dir = File::open(&made.dir).expect("the directory");
    let read = read_cells(&dir, None, NUMBERS, &TREES, &mut |_, _| true);
    assert_eq!(
        read,
        Err(NotJudged::Read(ErrorKind::IsADirectory)),
        "a failed read"
    );
    made.finish();
}

#[test]
fn a_cell_reads_up_to_the_most_bytes_that_the_engine_keeps_on_its_page() {
    let text = "INSERT INTO plain VALUES (1, printf('%.*c', LENGTH, 'n'))";
    let blob = "INSERT INTO keyed VALUES (CAST(printf('%.*c', LENGTH, 'n') AS BLOB), 1, NULL)";
    for (tree, insert, longest) in [("plain", text, 985), ("keyed", blob, 225)] {
        for (length, whole) in [(longest, true), (longest + 1, false)] {
            let made = Made::new(1_024, 8);
            let engine = made.engine();
            let sql = insert.replace("LENGTH", &length.to_string());
            engine.execute_batch(&sql).expect("the long row");
            engine.close().expect("a clean close");
            let chained = !made.pages(tree, "overflow").is_empty();
            assert_eq!(
                chained, !whole,
                "{tree}: {length} bytes on an overflow page"
            );
            let leaves = made.pages(tree, "leaf");
            let at = TREES.iter().position(|(name, _)| *name == tree);
            let at = at.expect("a tree");
            let read = made.read(&TREES[at..=at]);
            if whole || tree == "keyed" {
                let rows = made.rows(ENGINE[at]);
                let read = read.expect("a known file").remove(0);
                assert_eq!(sorted(read), sorted(rows), "{tree}: {length} bytes");
            } else {
                assert_eq!(
                    leaves.len(),
                    1,
                    "the long row stands beside eight short ones"
                );
                let chain = Err(NotJudged::Page(leaves[0]));
                assert_eq!(read, chain, "{tree}: {length} bytes");
            }
            made.finish();
        }
    }
}

#[test]
fn long_source_keys_read_from_index_pages_and_their_log_frames() {
    let made = Made::new(512, 90);
    made.write_and_keep_the_log(
        "UPDATE keyed SET name = CAST(printf('%0256d', last) AS BLOB), last = 1 << 60, acked = 1 << 59",
    );
    let read = made
        .read(&TREES[1..2])
        .expect("overflow in the laid-over tree")
        .remove(0);
    assert_eq!(sorted(read), sorted(made.rows(ENGINE[1])));
    made.finish();
}

#[test]
fn a_chain_must_supply_exactly_the_declared_payload() {
    let made = Made::new(512, 1);
    made.engine()
        .execute_batch("UPDATE keyed SET name = zeroblob(256)")
        .expect("a long record");
    let pages = made.pages("keyed", "overflow");
    assert_eq!(pages.len(), 1);
    let leaf = made.pages("keyed", "leaf")[0];
    let read = || made.read(&TREES[1..2]);
    assert_eq!(read().expect("one overflow page")[0], made.rows(ENGINE[1]));
    made.page(pages[0], |image| {
        image[..4].copy_from_slice(&pages[0].to_be_bytes())
    });
    assert_eq!(read(), Err(NotJudged::Page(leaf)));
    made.finish();
}

#[test]
fn overflow_beyond_a_source_record_or_in_a_separate_index_is_refused() {
    for (tree, sql) in [
        (
            1,
            "UPDATE keyed SET name = zeroblob(257), last = 1 << 60, acked = 1 << 59",
        ),
        (1, "UPDATE keyed SET name = zeroblob(1090)"),
        (2, "UPDATE hashed SET hash = zeroblob(256)"),
    ] {
        let made = Made::new(512, 1);
        made.engine()
            .execute_batch(sql)
            .expect("an oversized record");
        let leaf = made.pages(TREES[tree].0, "leaf")[0];
        assert_eq!(
            made.read(&TREES[tree..=tree]).map(|_| ()),
            Err(NotJudged::Page(leaf))
        );
        made.finish();
    }
}

#[test]
fn a_size_one_past_the_most_over_a_record_of_the_most_bytes_does_not_read() {
    let made = Made::new(1_024, 8);
    let engine = made.engine();
    let long = "INSERT INTO keyed VALUES (CAST(printf('%.*c', 225, 'n') AS BLOB), 1, NULL)";
    engine.execute_batch(long).expect("the long row");
    engine.close().expect("a clean close");
    let leaf = made.pages("keyed", "leaf")[0];
    let whole = made.read(&TREES[1..2]).map(|read| read[0].len());
    assert_eq!(whole, Ok(9), "a record of the most bytes reads");
    made.page(leaf, |image| {
        let places = (0..two(image, 3)).map(|cell| two(image, 8 + 2 * cell));
        let most = places.filter(|at| image[*at..*at + 2] == [0x81, 0x66]);
        let most: Vec<_> = most.collect();
        assert_eq!(most.len(), 1, "one cell states 230 bytes");
        image[most[0] + 1] = 0x67;
    });
    let read = made.read(&TREES[1..2]).map(|read| read[0].len());
    assert_eq!(read, Err(NotJudged::Page(leaf)), "231 bytes stated");
    made.finish();
}

#[test]
fn a_table_s_leaf_keeps_a_record_of_the_most_bytes_and_none_longer() {
    for (length, stated, whole) in [(984, 0x5c, true), (985, 0x5d, false)] {
        let made = Made::new(1_024, 8);
        let engine = made.engine();
        let long = format!("INSERT INTO plain VALUES (1, printf('%.*c', {length}, 'n'))");
        engine.execute_batch(&long).expect("the long row");
        engine.close().expect("a clean close");
        let rows = made.read(&TREES[..1]).map(|read| read[0].len());
        assert_eq!(rows, Ok(9), "{length}: the engine's record reads");
        let mut longer = Vec::new();
        for leaf in made.pages("plain", "leaf") {
            made.page(leaf, |image| {
                let at = two(image, 8);
                if two(image, 3) != 1 || image[at..at + 2] != [0x87, stated] {
                    return;
                }
                assert!(at > 10 && two(image, 5) == at, "{length}: room ahead");
                image.copy_within(at..at + 7, at - 1);
                image[at] += 1;
                image[at + 5] += 2;
                image[at + 6] = b'n';
                let head = u16::try_from(at - 1).expect("a place on the page");
                image[5..7].copy_from_slice(&head.to_be_bytes());
                image[8..10].copy_from_slice(&head.to_be_bytes());
                longer.push(leaf);
            });
        }
        assert_eq!(longer.len(), 1, "{length}: the long row stands alone");
        let read = made.read(&TREES[..1]);
        if whole {
            let rows = read.expect("a record of the most bytes").remove(0);
            let long =
                |row: &&Vec<Cell>| matches!(&row[1], Cell::Text(text) if text.len() == length + 1);
            assert_eq!((rows.len(), rows.iter().filter(long).count()), (9, 1));
        } else {
            let read = read.map(|read| read[0].len());
            assert_eq!(read, Err(NotJudged::Page(longer[0])), "990 bytes");
        }
        made.finish();
    }
}

#[test]
fn an_index_s_interior_page_keeps_a_cell_of_the_most_bytes_and_none_longer() {
    let made = Made::new(1_024, 200);
    let sound = fs::read(&made.main).expect("the main file");
    let root = made.pages("keyed", "internal")[0];
    let read = || made.read(&TREES[1..2]).map(|read| read[0].len());
    let count = read().expect("a known file");
    for (length, answer) in [(225_u8, Ok(count)), (226, Err(NotJudged::Page(root)))] {
        fs::write(&made.main, &sound).expect("the sound file");
        made.page(root, |image| {
            let at = two(image, 12);
            let kind = 2 * u16::from(length) + 12;
            let kind = [0x80 | (kind >> 7) as u8, (kind & 0x7f) as u8];
            let head = [0x81, (length + 5) & 0x7f, 5, kind[0], kind[1], 8, 0];
            let cell = [&image[at..at + 4], &head, &vec![b'n'; length.into()]].concat();
            assert!(100 + cell.len() <= two(image, 5), "{length}: room");
            image[100..100 + cell.len()].copy_from_slice(&cell);
            image[12..14].copy_from_slice(&100_u16.to_be_bytes());
        });
        assert_eq!(read(), answer, "a key of {length} bytes");
    }
    made.finish();
}

#[test]
fn a_schema_page_that_is_interior_with_no_cell_reads_as_the_engine_reads_it() {
    let mut met = 0;
    for length in 300..420 {
        let dir = fresh("cells-schema");
        fs::create_dir(&dir).expect("the case's directory");
        let main = dir.join("made.db");
        let made = Made {
            dir,
            main,
            size: 512,
        };
        let engine = made.engine();
        let (id, layout) = NUMBERS;
        let sql = format!(
            "PRAGMA page_size = 512; PRAGMA journal_mode = WAL; PRAGMA application_id = {id}; PRAGMA user_version = {layout};
             CREATE TABLE bare (n INTEGER {}) STRICT; INSERT INTO bare VALUES (7);",
            " ".repeat(length)
        );
        engine.execute_batch(&sql).expect("the made file");
        engine.close().expect("a clean close");
        let file = fs::read(&made.main).expect("the main file");
        let (kind, cells) = (file[100], two(&file, 103));
        met += usize::from((kind, cells) == (5, 0));
        let row = vec![vec![Cell::Integer(7), Cell::Integer(1)]];
        assert_eq!(made.read(&TREES[3..]), Ok(vec![row]), "{length} spaces");
        made.finish();
    }
    assert!(met > 0, "no length left page 1 with no cell");
}

#[test]
fn a_file_with_a_map_of_pointers_reads_as_the_engine_reads_it() {
    let made = Made::new(1_024, 200);
    let engine = made.engine();
    let sql = "PRAGMA journal_mode = DELETE; PRAGMA auto_vacuum = FULL; VACUUM; PRAGMA journal_mode = WAL";
    engine
        .execute_batch(sql)
        .expect("a file with the engine's map");
    engine.close().expect("a clean close");
    let file = fs::read(&made.main).expect("the main file");
    assert_ne!(file[52..56], [0; 4], "the auto-vacuum word");
    let read = made.read(&TREES).expect("a known file");
    for (((tree, _), sql), cells) in TREES.iter().zip(ENGINE).zip(read) {
        assert_eq!(sorted(cells), sorted(made.rows(sql)), "{tree}");
    }
    made.finish();
}

#[test]
fn the_engine_s_lock_page_is_unread_by_the_file_s_own_page_size() {
    let made = Made::new(1_024, 200);
    let main = fs::read(&made.main).expect("the main file");
    let image = |page: u32| main[(page as usize - 1) * 1_024..page as usize * 1_024].to_vec();
    let sound = made.read(&TREES[1..2]);
    let root = made.pages("keyed", "internal")[0];
    let count = 1_048_578_u32;
    for page in [262_145, 1_048_576, 1_048_577, count] {
        let (mut head, mut parent) = (image(1), image(root));
        head[28..32].copy_from_slice(&count.to_be_bytes());
        let leaf = parent[8..12].try_into().expect("the right child");
        let leaf = image(u32::from_be_bytes(leaf));
        parent[8..12].copy_from_slice(&page.to_be_bytes());
        let words = [0x377f_0682_u32, 3_007_000, 1_024, 0, 7, 9].map(u32::to_be_bytes);
        let mut log = words.concat();
        let mut sum = checksum([0, 0], &log, false);
        log.extend(sum.map(u32::to_be_bytes).concat());
        for (page, image) in [(1, head), (root, parent), (page, leaf)] {
            let words = [page, count, 7, 9, 0, 0].map(u32::to_be_bytes);
            let mut frame = [words.concat(), image].concat();
            sum = frame_sum(sum, &frame, false);
            frame[16..24].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
            log.extend(frame);
        }
        fs::write(made.log(), log).expect("a log of three pages");
        let answer = match page {
            1_048_577 => Err(NotJudged::Page(page)),
            _ => sound.clone(),
        };
        assert_eq!(made.read(&TREES[1..2]), answer, "a leaf at page {page}");
    }
    made.finish();
}

#[test]
fn a_laid_page_1_of_another_page_size_ends_as_not_judged_with_its_size() {
    let made = Made::new(1_024, 1);
    let main = fs::read(&made.main).expect("the main file");
    for stated in [1_024_u16, 2_048] {
        let words = [0x377f_0682_u32, 3_007_000, 1_024, 0, 7, 9].map(u32::to_be_bytes);
        let mut log = words.concat();
        let sum = checksum([0, 0], &log, false);
        log.extend(sum.map(u32::to_be_bytes).concat());
        let pages = u32::try_from(main.len() / made.size).expect("a count of pages");
        let head = [1, pages, 7, 9, 0, 0].map(u32::to_be_bytes).concat();
        let mut frame = [&head[..], &main[..made.size]].concat();
        frame[24 + 16..24 + 18].copy_from_slice(&stated.to_be_bytes());
        let sum = frame_sum(sum, &frame, false);
        frame[16..24].copy_from_slice(&sum.map(u32::to_be_bytes).concat());
        log.extend(frame);
        fs::write(made.log(), log).expect("a log of page 1");
        let read = made.read(&TREES).map(|_| ());
        let answer = match stated {
            1_024 => Ok(()),
            _ => Err(NotJudged::PageSize(stated.into())),
        };
        assert_eq!(read, answer, "page 1 states {stated}");
    }
    made.finish();
}

#[test]
fn a_size_in_a_needless_byte_does_not_read() {
    let made = Made::new(1_024, 1);
    let sound = fs::read(&made.main).expect("the main file");
    let root = made.pages("keyed", "leaf")[0];
    let moved = |ahead: &'static [u8]| {
        move |image: &mut [u8]| {
            let at = two(image, 8);
            let cell = [ahead, &image[at..]].concat();
            image[500..500 + cell.len()].copy_from_slice(&cell);
            image[8..10].copy_from_slice(&500_u16.to_be_bytes());
        }
    };
    let rows: [(&str, Edit<'_>, Option<usize>); 2] = [
        ("a cell in another place", &moved(&[]), Some(1)),
        ("its size in a needless byte", &moved(&[0x80]), None),
    ];
    for (what, edit, cells) in rows {
        fs::write(&made.main, &sound).expect("the sound file");
        made.page(root, edit);
        let read = made.read(&TREES[1..2]).map(|read| read[0].len());
        assert_eq!(read, cells.ok_or(NotJudged::Page(root)), "{what}");
    }
    made.finish();
}

#[test]
fn a_page_holds_as_many_cells_as_the_engine_admits_and_no_more() {
    for (size, most) in [(512, 84), (1_024, 169), (4_096, 681)] {
        let made = Made::new(size, 1);
        let sound = fs::read(&made.main).expect("the main file");
        let root = made.pages("keyed", "leaf")[0];
        for count in [most, most + 1] {
            fs::write(&made.main, &sound).expect("the sound file");
            made.page(root, |image| {
                let pointer = [image[8], image[9]].repeat(count);
                let room = 8 + pointer.len() <= two(image, 8);
                assert!(room, "room for {count} pointers in {size} bytes");
                let stated = u16::try_from(count).expect("a small count");
                image[3..5].copy_from_slice(&stated.to_be_bytes());
                image[8..8 + pointer.len()].copy_from_slice(&pointer);
            });
            let read = made.read(&TREES[1..2]).map(|read| read[0].len());
            let (told, engine) = match count > most {
                true => (Err(NotJudged::Page(root)), None),
                false => (Ok(count), Some(count)),
            };
            assert_eq!(read, told, "{count} cells of {size} bytes");
            assert_eq!(made.counted("keyed"), engine, "the engine's {count} cells");
        }
        made.finish();
    }
}

#[test]
fn a_tree_of_twenty_levels_reads_and_a_page_below_them_is_refused() {
    let made = Made::new(512, 4);
    let sound = fs::read(&made.main).expect("the main file");
    let root = made.pages("plain", "leaf")[0];
    let leaf = sound[(root as usize - 1) * 512..root as usize * 512].to_vec();
    let first = u32::try_from(sound.len() / 512).expect("a count") + 1;
    for levels in [20, 21] {
        let mut main = sound.clone();
        let mut lay = |page: u32, image: &[u8]| {
            let end = page as usize * 512;
            main.resize(main.len().max(end), 0);
            main[end - 512..end].copy_from_slice(image);
        };
        let (mut page, mut left) = (root, root);
        for level in 0..levels - 1 {
            left = first + 2 * level;
            let mut image = vec![0; 512];
            image[..8].copy_from_slice(&[5, 0, 0, 0, 1, 1, 0, 0]);
            image[8..12].copy_from_slice(&(left + 1).to_be_bytes());
            image[12..14].copy_from_slice(&[1, 0]);
            image[256..260].copy_from_slice(&left.to_be_bytes());
            image[260] = 1;
            lay(page, &image);
            lay(left, &leaf);
            page = left + 1;
        }
        lay(page, &leaf);
        let pages = u32::try_from(main.len() / 512).expect("a count");
        main[28..32].copy_from_slice(&pages.to_be_bytes());
        fs::write(&made.main, &main).expect("a deep tree");
        let read = made.read(&TREES[..1]).map(|read| read[0].len());
        let (told, engine) = match levels {
            20 => (Ok(80), Some(80)),
            _ => (Err(NotJudged::Page(left)), None),
        };
        assert_eq!(read, told, "four rows on each leaf of {levels} levels");
        assert_eq!(
            made.counted("plain"),
            engine,
            "the engine's {levels} levels"
        );
    }
    made.finish();
}

#[test]
fn a_named_tree_has_one_schema_row_of_its_kind_and_a_row_of_another_name_is_passed_over() {
    let made = Made::new(1_024, 4);
    let sound = fs::read(&made.main).expect("the main file");
    let root = made.pages("bare", "leaf")[0];
    let twice = Err(NotJudged::Schema { known: 1, other: 1 });
    let unread = Err(NotJudged::Page(1));
    let rows = [
        (format!("'table', 'plain', {root}"), twice),
        ("'table', 'plain', 0".to_owned(), twice),
        (format!("'index', 'plain', {root}"), twice),
        ("'trigger', 'plain', 0".to_owned(), twice),
        (format!("'table', 'other', {root}"), Ok(())),
        ("'view', 'other', 0".to_owned(), Ok(())),
        ("'table', 'other', NULL".to_owned(), unread),
        (
            "'table', 'plain', 0), (200, 'table', 'other', NULL".to_owned(),
            unread,
        ),
    ];
    let read = |what: &str, tree: usize, answer: Result<(), NotJudged>| {
        let main = File::open(&made.main).expect("the main file");
        let mut handed = 0;
        let read = read_cells(&main, None, NUMBERS, &TREES[tree..=tree], &mut |_, _| {
            handed += 1;
            true
        });
        assert_eq!(read, answer, "{what}");
        assert_eq!(handed, if read.is_ok() { 4 } else { 0 }, "{what}: rows");
    };
    for (row, answer) in rows {
        for rowid in [-1, 100] {
            fs::write(&made.main, &sound).expect("the sound file");
            read(&format!("{row} at {rowid}: the control"), 0, Ok(()));
            made.schema(&format!(
                "INSERT INTO sqlite_schema (rowid, type, name, rootpage) VALUES ({rowid}, {row})"
            ));
            read(&format!("{row} at {rowid}"), 0, answer);
        }
    }
    for (tree, kind) in [(0, "index"), (1, "index"), (2, "table")] {
        let name = TREES[tree].0;
        fs::write(&made.main, &sound).expect("the sound file");
        read(&format!("{name}: the control"), tree, Ok(()));
        made.schema(&format!(
            "UPDATE sqlite_schema SET type = '{kind}' WHERE name = '{name}'"
        ));
        let other = NotJudged::Schema { known: 0, other: 1 };
        read(&format!("{name} stated as {kind}"), tree, Err(other));
    }
    made.finish();
}

const FRONT: &str = "SELECT source, position, key, kind FROM posted";

fn posted(key: usize, payload: usize) -> String {
    format!(
        "INSERT INTO posted SELECT CAST('intake' AS BLOB), count(*) + 70000, CAST(printf('%0{key}d', count(*)) AS BLOB),
           CAST('feed.mail' AS BLOB), CAST(printf('%.*c', {payload}, 'p') AS BLOB), NULL FROM posted;"
    )
}

impl Made {
    fn posted(size: usize, rows: &str) -> Self {
        let made = Self::new(size, 1);
        let table = "CREATE TABLE posted (source BLOB, position INTEGER, key BLOB, kind BLOB, payload BLOB, task BLOB) STRICT;";
        let engine = made.engine();
        let whole = [table, rows].concat();
        engine.execute_batch(&whole).expect("the posted rows");
        engine.close().expect("a clean close");
        made
    }

    fn chained(&self) -> Vec<u32> {
        let pages = "SELECT pageno FROM dbstat WHERE name = 'posted' AND pagetype = 'overflow'";
        let page = |row: &Vec<Cell>| match row[..] {
            [Cell::Integer(page)] => u32::try_from(page).expect("a page"),
            _ => panic!("a page's number: {row:?}"),
        };
        self.rows(pages).iter().map(page).collect()
    }

    fn fronts(&self, chained: &[u32]) -> Result<Vec<Vec<Cell>>, NotJudged> {
        let main = File::open(&self.main).expect("the main file");
        let log = File::open(self.log()).ok();
        let mut rows = Vec::new();
        READS.take();
        let read = read_first_values(&main, log.as_ref(), NUMBERS, "posted", &mut |values| {
            rows.push(values.iter().map(owned).collect());
            true
        });
        let reads = READS.take();
        self.bounded(log.is_some(), &reads);
        let followed = reads.iter().filter(|read| match read {
            Read::Walk | Read::Header => false,
            Read::Main(page) | Read::Frame(page) => chained.contains(page),
        });
        assert_eq!(followed.count(), 0, "a page of a chain is fetched");
        read.map(|()| rows)
    }
}

#[test]
fn the_first_four_values_of_each_row_are_the_engine_s_with_no_page_of_a_chain_fetched() {
    for (size, step) in [(512, 13), (4_096, 97)] {
        let lengths = (0..3 * size).step_by(step);
        let rows: String = lengths.map(|length| posted(4, length)).collect();
        let made = Made::posted(size, &rows);
        let agree = |what: &str| {
            let chained = made.chained();
            let read = made.fronts(&chained).expect("a known file");
            assert_eq!(sorted(read), sorted(made.rows(FRONT)), "{size} {what}");
            chained.len()
        };
        for kind in ["internal", "overflow"] {
            assert!(!made.pages("posted", kind).is_empty(), "{size}: {kind}");
        }
        let chained = agree("at rest");
        let main = fs::read(&made.main).expect("the main file at rest");
        let later = [
            posted(4, 0),
            posted(4, 5 * size),
            "UPDATE posted SET kind = CAST('feed.dst' AS BLOB) WHERE position % 9 = 0;".to_owned(),
        ];
        made.write_and_keep_the_log(&later.concat());
        let log = fs::read(made.log()).expect("the kept log");
        assert!(log.len() > 32, "{size}: a log with frames");
        let logged = agree("beside a log");
        assert!(logged > chained, "{size}: the log alone holds a chain");
        let behind = [&made.main, &made.log()].map(|file| fs::read(file).expect("a kept file"));
        assert!(behind == [main, log], "{size}: the reads leave both files");
        made.finish();
    }
}

#[test]
fn a_row_whose_chain_names_no_page_hands_over_its_first_four_values() {
    for size in [512, 4_096] {
        let rows = [posted(4, 2 * size), posted(4, 0), posted(4, 5 * size)];
        let made = Made::posted(size, &rows.concat());
        let engine = sorted(made.rows(FRONT));
        let chained = made.pages("posted", "overflow");
        let mut led = 0;
        for leaf in made.pages("posted", "leaf") {
            made.page(leaf, |image| {
                for page in &chained {
                    let pointer = page.to_be_bytes();
                    let at = image.windows(4).position(|bytes| bytes == pointer);
                    if let Some(at) = at {
                        image[at..at + 4].fill(0xff);
                        led += 1;
                    }
                }
            });
        }
        assert_eq!(led, 2, "{size}: the pointer of each chain");
        let read = made.fronts(&chained).expect("a chain that names no page");
        assert_eq!(sorted(read), engine, "{size}");
        made.finish();
    }
}

#[test]
fn a_row_whose_first_four_values_pass_the_bytes_kept_on_its_page_does_not_read() {
    let rows = [
        (512, 13, 960, true),
        (512, 14, 960, false),
        (512, 100, 508, true),
        (512, 100, 507, false),
        (512, 100, 858, true),
        (512, 100, 859, false),
        (512, 4, 956, true),
        (4_096, 462, 7_700, true),
        (4_096, 463, 7_700, false),
        (4_096, 1_000, 4_092, true),
        (4_096, 1_000, 4_091, false),
        (4_096, 1_000, 7_126, true),
        (4_096, 1_000, 7_127, false),
        (4_096, 4, 8_124, true),
    ];
    for (size, key, payload, whole) in rows {
        let made = Made::posted(size, &posted(key, payload));
        let chained = made.pages("posted", "overflow");
        assert!(!chained.is_empty(), "{size}: a chain");
        let leaf = made.pages("posted", "leaf")[0];
        let told = match whole {
            true => Ok(made.rows(FRONT)),
            false => Err(NotJudged::Page(leaf)),
        };
        assert_eq!(
            made.fronts(&chained),
            told,
            "{size}: a key of {key} bytes and a payload of {payload}"
        );
        made.finish();
    }
}

#[test]
fn a_table_that_gives_no_four_values_or_that_its_caller_refuses_is_not_judged() {
    let made = Made::posted(512, &posted(4, 2_000));
    let leaf = |tree| made.pages(tree, "leaf")[0];
    let main = File::open(&made.main).expect("the main file");
    let read = |table: &str, answer: bool| {
        let mut handed = 0;
        let read = read_first_values(&main, None, NUMBERS, table, &mut |values| {
            handed += values.len();
            answer
        });
        (read, handed)
    };
    assert_eq!(read("posted", true), (Ok(()), 4), "the control");
    let refused = |tree| Err(NotJudged::Page(leaf(tree)));
    assert_eq!(read("posted", false), (refused("posted"), 4));
    assert_eq!(read("plain", true), (refused("plain"), 0), "two values");
    assert_eq!(read("keyed", true), (refused("keyed"), 0), "no rowid");
    let absent = NotJudged::Schema { known: 0, other: 0 };
    assert_eq!(read("absent", true), (Err(absent), 0));
    let numbers = (NUMBERS.0, NUMBERS.1 + 1);
    let other = read_first_values(&main, None, numbers, "posted", &mut |_| true);
    assert_eq!(other, Err(NotJudged::Layout(7)), "another layout");
    made.finish();
}

#[test]
fn a_record_of_nineteen_nulls_reads_and_one_of_twenty_is_refused() {
    let made = Made::new(1_024, 1);
    for (table, count, whole) in [("wide", 19, true), ("wider", 20, false)] {
        let columns: Vec<_> = (0..count).map(|column| format!("c{column}")).collect();
        let columns = columns.join(", ");
        let engine = made.engine();
        let sql = format!("CREATE TABLE {table} ({columns}); INSERT INTO {table} DEFAULT VALUES;");
        engine.execute_batch(&sql).expect("a row of nulls");
        engine.close().expect("a clean close");
        let leaf = made.pages(table, "leaf")[0];
        let row = [vec![Cell::Null; count], vec![Cell::Integer(1)]].concat();
        let told = match whole {
            true => Ok(vec![vec![row]]),
            false => Err(NotJudged::Page(leaf)),
        };
        assert_eq!(made.read(&[(table, TreeKind::Rowid)]), told, "{table}");
    }
    made.finish();
}

#[test]
fn a_surplus_of_the_most_bytes_of_a_leaf_is_kept_and_one_byte_more_is_not() {
    let rows = [
        (512, 100, 858, true),
        (512, 100, 859, false),
        (4_096, 1_000, 7_126, true),
        (4_096, 1_000, 7_127, false),
    ];
    for (size, key, payload, whole) in rows {
        let made = Made::posted(size, &posted(key, payload));
        let chained = made.pages("posted", "overflow");
        assert!(!chained.is_empty(), "{size}: a chain");
        let leaf = made.pages("posted", "leaf")[0];
        let told = match whole {
            true => Ok(made.rows(FRONT)),
            false => Err(NotJudged::Page(leaf)),
        };
        assert_eq!(
            made.fronts(&chained),
            told,
            "{size}: a key of {key} bytes and a payload of {payload}"
        );
        made.finish();
    }
}

#[test]
fn the_first_four_values_are_the_engine_s_where_a_log_stands_at_the_read() {
    for (size, step) in [(512, 13), (4_096, 97)] {
        let lengths = (0..3 * size).step_by(step);
        let rows: String = lengths.map(|length| posted(4, length)).collect();
        let made = Made::posted(size, &rows);
        let later = [
            posted(4, 5 * size),
            "UPDATE posted SET kind = CAST('feed.dst' AS BLOB) WHERE position % 9 = 0;".to_owned(),
            "DELETE FROM posted WHERE position % 7 = 0;".to_owned(),
        ];
        made.write_and_keep_the_log(&later.concat());
        let engine = sorted(made.rows(FRONT));
        let frames = fs::metadata(made.log()).expect("the log").len();
        assert!(frames > 32, "{size}: a log with frames stands at the read");
        let read = made.fronts(&[]).expect("a known file");
        assert_eq!(sorted(read), engine, "{size}: beside a log");
        let main = File::open(&made.main).expect("the main file");
        let mut alone = Vec::new();
        let read = read_first_values(&main, None, NUMBERS, "posted", &mut |values| {
            alone.push(values.iter().map(owned).collect());
            true
        });
        assert_ne!(
            read.map(|()| sorted(alone)),
            Ok(engine),
            "{size}: the main file alone"
        );
        made.finish();
    }
}
