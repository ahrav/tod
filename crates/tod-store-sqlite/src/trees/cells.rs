use std::fs::File;

use super::Value::{self, Integer, Text};
use super::{DEPTH, INDEX_INTERIOR, INDEX_LEAF, TABLE_INTERIOR, TABLE_LEAF};
use super::{Judged, Laid, NotJudged, fields, four, lay, packed, pointers, varint};

const SCHEMA: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TreeKind {
    /// A `Rowid` tree has a `table` row in the schema. The reader appends the row ID as an `Integer` after the decoded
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
    let takes = |size: usize| size.is_power_of_two() && size >= 512;
    let (mut laid, first) = lay(main, log, application_id_and_layout, takes)?;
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
    read_tree(&mut laid, (SCHEMA, TreeKind::Rowid), Some(first), &mut each)?;
    let known = roots.iter().filter(|(root, _)| *root > 0).count();
    if (known, other) != (trees.len(), 0) {
        return Err(NotJudged::Schema { known, other });
    }
    for (tree, root) in roots.into_iter().enumerate() {
        read_tree(&mut laid, root, None, &mut |cell| each_cell(tree, cell))?;
    }
    Ok(())
}

fn read_tree(
    laid: &mut Laid<'_>,
    (root, kind): (u32, TreeKind),
    mut first: Option<Vec<u8>>,
    each: &mut dyn FnMut(&[Value<'_>]) -> bool,
) -> Judged<()> {
    let mut left = vec![(root, 1)];
    while let Some((page, depth)) = left.pop() {
        let unread = NotJudged::Page(page);
        let image = match first.take() {
            _ if depth > DEPTH => return Err(unread),
            Some(first) => first,
            None => laid.image(page)?.map_err(|_| unread)?,
        };
        let children = read_page(&image, page, (root, kind), each).ok_or(unread)?;
        left.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    Ok(())
}

fn read_page(
    image: &[u8],
    page: u32,
    (root, kind): (u32, TreeKind),
    each: &mut dyn FnMut(&[Value<'_>]) -> bool,
) -> Option<Vec<u32>> {
    let rows = kind == TreeKind::Rowid;
    let at = if page == SCHEMA { 100 } else { 0 };
    let (interior, most) = match (image[at], rows) {
        (TABLE_LEAF, true) => (false, image.len() - 35),
        (TABLE_INTERIOR, true) => (true, 0),
        (INDEX_LEAF, false) => (false, (image.len() - 12) * 64 / 255 - 23),
        (INDEX_INTERIOR, false) => (true, (image.len() - 12) * 64 / 255 - 23),
        _ => return None,
    };
    let (array, ahead) = if interior { (12, 4) } else { (8, 0) };
    let cells = pointers(image, at, image[at], array)?;
    // Page 1 can be an interior page with zero cells.
    let may_be_empty = page == SCHEMA || (page == root && !interior);
    if (cells.is_empty() && !may_be_empty) || cells.len() > (image.len() - 8) / 6 {
        return None;
    }
    let mut children = Vec::from_iter(four(image, at + 8).filter(|_| interior));
    for cell in cells {
        if interior {
            children.push(four(image, cell)?);
        }
        if interior && rows {
            continue;
        }
        let (size, end) = packed(image, cell + ahead)?;
        let (id, from) = if rows { varint(image, end)? } else { (0, end) };
        let size = usize::try_from(size).ok().filter(|size| *size <= most)?;
        let mut values = fields(image.get(from..from + size)?)?;
        values.extend(rows.then_some(Integer(id.cast_signed())));
        each(&values).then_some(())?;
    }
    Some(children)
}
