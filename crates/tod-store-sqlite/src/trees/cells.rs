use std::fs::File;

use super::{INDEX_INTERIOR, INDEX_LEAF, Judged, Laid, NotJudged, TABLE_INTERIOR, TABLE_LEAF};
use super::{Value, fields, four, lay, packed, pointers, varint};

const SCHEMA: u32 = 1;

pub fn read_cells(
    main: &File,
    log: Option<&File>,
    application_id_and_layout: (i64, i64),
    trees: &[&str],
    each_cell: &mut dyn FnMut(usize, &[Value<'_>]) -> bool,
) -> Result<(), NotJudged> {
    let takes = |size: usize| size.is_power_of_two() && size >= 512;
    let (mut laid, first) = lay(main, log, application_id_and_layout, takes)?;
    let mut roots = vec![(0, false); trees.len()];
    let mut schema_row = |row: &[Value<'_>]| {
        let [
            Value::Text(kind),
            Value::Text(name),
            _,
            Value::Integer(root),
            sql,
        ] = row
        else {
            return false;
        };
        let keyed = matches!(sql, Value::Text(sql) if sql.ends_with(b"WITHOUT ROWID"));
        if let Some(tree) = trees.iter().position(|tree| tree.as_bytes() == *name) {
            let root = u32::try_from(*root).unwrap_or(0);
            roots[tree] = (root, *kind == b"table" && !keyed);
        }
        true
    };
    read_tree(&mut laid, (SCHEMA, true), Some(first), &mut schema_row)?;
    let known = roots.iter().filter(|(root, _)| *root > 0).count();
    if known < trees.len() {
        return Err(NotJudged::Schema { known, other: 0 });
    }
    for (tree, root) in roots.into_iter().enumerate() {
        read_tree(&mut laid, root, None, &mut |cell| each_cell(tree, cell))?;
    }
    Ok(())
}

fn read_tree(
    laid: &mut Laid<'_>,
    (root, rows): (u32, bool),
    mut first: Option<Vec<u8>>,
    each: &mut dyn FnMut(&[Value<'_>]) -> bool,
) -> Judged<()> {
    let mut left = vec![root];
    while let Some(page) = left.pop() {
        let unread = NotJudged::Page(page);
        let image = match first.take() {
            Some(first) => first,
            None => laid.image(page)?.map_err(|_| unread)?,
        };
        left.extend(read_page(&image, page, (root, rows), each).ok_or(unread)?);
    }
    Ok(())
}

fn read_page(
    image: &[u8],
    page: u32,
    (root, rows): (u32, bool),
    each: &mut dyn FnMut(&[Value<'_>]) -> bool,
) -> Option<Vec<u32>> {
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
        let (size, mut from) = packed(image, cell + ahead)?;
        if rows {
            from = varint(image, from)?.1;
        }
        let size = usize::try_from(size).ok().filter(|size| *size <= most)?;
        let values = fields(image.get(from..from + size)?)?;
        each(&values).then_some(())?;
    }
    Some(children)
}
