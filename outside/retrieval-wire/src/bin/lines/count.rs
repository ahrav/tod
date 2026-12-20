pub struct Item {
    pub name: String,
    pub lines: usize,
}

pub struct Counted {
    pub items: Vec<Item>,
    pub imports: usize,
    pub types: usize,
    pub frames: usize,
    pub blank: usize,
    pub total: usize,
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn fn_name(line: &str) -> Option<String> {
    let rest = line.trim_start();
    let rest = ["pub(super) ", "pub(crate) ", "pub "]
        .iter()
        .find_map(|head| rest.strip_prefix(head))
        .unwrap_or(rest);
    let rest = rest.strip_prefix("fn ")?;
    let end = rest.find(['(', '<'])?;
    Some(rest[..end].to_owned())
}

fn opens_type(line: &str) -> bool {
    let heads = [
        "pub struct ",
        "struct ",
        "pub enum ",
        "enum ",
        "type ",
        "pub type ",
    ];
    heads.iter().any(|head| line.starts_with(head))
}

fn block_end(lines: &[&str], from: usize) -> usize {
    let closer = format!("{}}}", " ".repeat(indent(lines[from])));
    let ends = |at: &usize| lines[*at] == closer || lines[*at].ends_with(';') && *at == from;
    (from..lines.len()).find(ends).unwrap_or(from)
}

pub fn count(text: &str) -> Counted {
    let lines: Vec<&str> = text.lines().collect();
    let mut counted = Counted {
        items: Vec::new(),
        imports: 0,
        types: 0,
        frames: 0,
        blank: 0,
        total: lines.len(),
    };
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        if line.trim().is_empty() {
            counted.blank += 1;
            at += 1;
        } else if let Some(name) = fn_name(line) {
            let end = block_end(&lines, at);
            counted.items.push(Item {
                name,
                lines: end + 1 - at,
            });
            at = end + 1;
        } else if opens_type(line) {
            let end = block_end(&lines, at);
            counted.types += end + 1 - at;
            at = end + 1;
        } else if line.starts_with("use ") || line.starts_with("mod ") {
            let end = (at..lines.len()).find(|end| lines[*end].ends_with(';'));
            let end = end.unwrap_or(at);
            counted.imports += end + 1 - at;
            at = end + 1;
        } else {
            counted.frames += 1;
            at += 1;
        }
    }
    counted
}

pub fn block(text: &str, name: &str) -> usize {
    let lines: Vec<&str> = text.lines().collect();
    let heads = [format!("pub struct {name} "), format!("pub enum {name} ")];
    let opens = |line: &&str| heads.iter().any(|head| line.starts_with(head.as_str()));
    let Some(from) = lines.iter().position(opens) else {
        return 0;
    };
    let above = lines[..from].iter().rev();
    let attributes = above.take_while(|line| line.starts_with("#[")).count();
    block_end(&lines, from) + 1 - from + attributes
}
