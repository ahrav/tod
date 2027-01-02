use std::fs::File;

use super::Value::{self, Integer, Text};
use super::{DEPTH, INDEX_INTERIOR, INDEX_LEAF, TABLE_INTERIOR, TABLE_LEAF};
use super::{Judged, Laid, NotJudged, PAIR_FRAMES, fields, four, lay, leading};
use super::{packed, pointers, varint};

const SCHEMA: u32 = 1;
const FIRST_VALUES: usize = 4;
// The spool source record has a five-byte header, a source ID and two integer positions.
const SOURCE_MOST: usize = 5 + tod_core::records::SourceId::MAX_LEN + 2 * 8;
const _: () = assert!(SOURCE_MOST <= 512 - 4);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TreeKind {
    /// A `Rowid` tree has a `table` row in the schema. `read_cells` appends the row ID as an `Integer` after the decoded
    /// record fields.
    Rowid,
    /// A `WithoutRowid` tree has a `table` row in the schema. The reader hands over the decoded record fields.
    WithoutRowid,
    /// An `Index` tree has an `index` row in the schema. The reader hands over the decoded record fields.
    Index,
}

pub fn read_cells(
    main: &File,
    log: Option<&File>,
    application_id_and_layout: (i64, i64),
    trees: &[(&str, TreeKind)],
    each_cell: &mut dyn FnMut(usize, &[Value<'_>]) -> bool,
) -> Result<(), NotJudged> {
    let files = (main, log);
    read_named(files, application_id_and_layout, trees, None, each_cell)
}

/// `each_row` receives exactly four record fields from a rowid table. `read_first_values` returns `Err` if a row's local
/// payload yields fewer than four fields.
pub fn read_first_values(
    main: &File,
    log: Option<&File>,
    application_id_and_layout: (i64, i64),
    table: &str,
    each_row: &mut dyn FnMut(&[Value<'_>]) -> bool,
) -> Result<(), NotJudged> {
    let (files, trees) = ((main, log), [(table, TreeKind::Rowid)]);
    let first_values = Some(FIRST_VALUES);
    let each = &mut |_: usize, row: &[Value<'_>]| each_row(row);
    read_named(files, application_id_and_layout, &trees, first_values, each)
}

fn read_named(
    (main, log): (&File, Option<&File>),
    application_id_and_layout: (i64, i64),
    trees: &[(&str, TreeKind)],
    first_values: Option<usize>,
    each_cell: &mut dyn FnMut(usize, &[Value<'_>]) -> bool,
) -> Judged<()> {
    let takes = |size: usize| size.is_power_of_two() && size >= 512;
    let (mut laid, first) = lay(main, log, application_id_and_layout, PAIR_FRAMES, takes)?;
    let (mut roots, mut other) = (Vec::from_iter(trees.iter().map(|tree| (0, tree.1))), 0);
    let mut each = |row: &[Value<'_>]| {
        let [Text(kind), Text(name), _, Integer(root), _, _] = row else {
            return false;
        };
        if let Some(tree) = trees.iter().position(|tree| tree.0.as_bytes() == *name) {
            let index = roots[tree].1 == TreeKind::Index;
            let own = *kind == if index { &b"index"[..] } else { b"table" };
            match u32::try_from(*root) {
                Ok(root @ 1..) if own && roots[tree].0 == 0 => roots[tree].0 = root,
                _ => other += 1,
            }
        }
        true
    };
    let schema = (SCHEMA, TreeKind::Rowid, None);
    read_tree(&mut laid, schema, Some(first), &mut each)?;
    let known = roots.iter().filter(|(root, _)| *root > 0).count();
    if (known, other) != (trees.len(), 0) {
        return Err(NotJudged::Schema { known, other });
    }
    for (tree, (root, kind)) in roots.into_iter().enumerate() {
        let named = (root, kind, first_values);
        read_tree(&mut laid, named, None, &mut |cell| each_cell(tree, cell))?;
    }
    Ok(())
}

type Tree = (u32, TreeKind, Option<usize>);

fn read_tree(
    laid: &mut Laid<'_>,
    tree: Tree,
    mut first: Option<Vec<u8>>,
    each: &mut dyn FnMut(&[Value<'_>]) -> bool,
) -> Judged<()> {
    let mut left = vec![(tree.0, 1)];
    while let Some((page, depth)) = left.pop() {
        let unread = NotJudged::Page(page);
        let image = match first.take() {
            _ if depth > DEPTH => return Err(unread),
            Some(first) => first,
            None => laid.image(page)?.map_err(|_| unread)?,
        };
        let children = read_page(laid, &image, page, tree, each)?;
        left.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    Ok(())
}

fn read_page(
    laid: &mut Laid<'_>,
    image: &[u8],
    page: u32,
    (root, kind, first_values): Tree,
    each: &mut dyn FnMut(&[Value<'_>]) -> bool,
) -> Judged<Vec<u32>> {
    let unread = NotJudged::Page(page);
    let rows = kind == TreeKind::Rowid;
    let at = if page == SCHEMA { 100 } else { 0 };
    let (interior, most) = match (image[at], rows) {
        (TABLE_LEAF, true) => (false, image.len() - 35),
        (TABLE_INTERIOR, true) => (true, 0),
        (INDEX_LEAF, false) => (false, (image.len() - 12) * 64 / 255 - 23),
        (INDEX_INTERIOR, false) => (true, (image.len() - 12) * 64 / 255 - 23),
        _ => return Err(unread),
    };
    let (array, ahead) = if interior { (12, 4) } else { (8, 0) };
    let cells = pointers(image, at, image[at], array).ok_or(unread)?;
    // Page 1 can be an interior page with zero cells.
    let may_be_empty = page == SCHEMA || (page == root && !interior);
    if (cells.is_empty() && !may_be_empty) || cells.len() > (image.len() - 8) / 6 {
        return Err(unread);
    }
    let mut children = Vec::from_iter(four(image, at + 8).filter(|_| interior));
    for cell in cells {
        if interior {
            children.push(four(image, cell).ok_or(unread)?);
        }
        if interior && rows {
            varint(image, cell + ahead).ok_or(unread)?;
            continue;
        }
        let (size, end) = packed(image, cell + ahead).ok_or(unread)?;
        let (id, from) = if rows {
            varint(image, end).ok_or(unread)?
        } else {
            (0, end)
        };
        let size = usize::try_from(size).map_err(|_| unread)?;
        let chain;
        let payload = if size <= most {
            image.get(from..from + size).ok_or(unread)?
        } else if first_values.is_some() {
            let least = least_kept(image.len());
            let surplus = least + (size - least) % (image.len() - 4);
            let kept = if surplus <= most { surplus } else { least };
            image.get(from..from + kept).ok_or(unread)?
        } else if kind == TreeKind::WithoutRowid && size <= SOURCE_MOST {
            chain = source_payload(laid, &image[from..], size, unread)?;
            &chain
        } else {
            return Err(unread);
        };
        let values = if let Some(count) = first_values {
            let front = leading(payload, count).map(|(values, _)| values);
            front.filter(|values| values.len() == count).ok_or(unread)?
        } else {
            let mut values = fields(payload).ok_or(unread)?;
            values.extend(rows.then_some(Integer(id.cast_signed())));
            values
        };
        each(&values).then_some(()).ok_or(unread)?;
    }
    Ok(children)
}

/// `least_kept` is SQLite's `minLocal` at `size` usable bytes.
fn least_kept(size: usize) -> usize {
    (size - 12) * 32 / 255 - 23
}

fn source_payload(
    laid: &mut Laid<'_>,
    cell: &[u8],
    size: usize,
    unread: NotJudged,
) -> Judged<Vec<u8>> {
    // A source record fits in one overflow page, so SQLite keeps minLocal bytes on the tree page.
    let kept = least_kept(laid.size);
    let next = four(cell, kept).ok_or(unread)?;
    let mut payload = laid.image(next)?.map_err(|_| unread)?;
    if four(&payload, 0) != Some(0) {
        return Err(unread);
    }
    payload.copy_within(4..4 + size - kept, kept);
    payload[..kept].copy_from_slice(&cell[..kept]);
    payload.truncate(size);
    Ok(payload)
}
