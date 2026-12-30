//! `key` returns the prefix before the final `faults ` line in `extract`'s output.

use super::set::{Event, Part};

const ROWS: usize = 8;

fn printable(bytes: &[u8]) -> String {
    let printed = |byte: &u8| match byte {
        b'\n' | b' '..=b'~' => char::from(*byte),
        _ => '?',
    };
    bytes.iter().map(printed).collect()
}

fn cut(text: &str, most: usize) -> &str {
    &text[..text.len().min(most)]
}

fn row(line: &str) -> Option<&str> {
    let (pair, _) = line.strip_prefix("  ")?.split_once(": ")?;
    let (function, _) = pair.split_once(' ')?;
    let named = |byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_');
    (!function.is_empty() && function.bytes().all(named)).then(|| cut(pair, 48))
}

fn masked(detail: &str) -> String {
    let bytes = detail.as_bytes();
    let runs = bytes.chunk_by(|one, next| one.is_ascii_digit() && next.is_ascii_digit());
    let masked = runs.map(|run| match run[0] {
        b'0'..=b'9' => '#',
        byte => char::from(byte),
    });
    masked.collect()
}

#[must_use]
pub fn extract(build: &str, evidence: &[u8]) -> String {
    let build = printable(build.as_bytes()).replace([' ', '\n'], "?");
    let text = printable(evidence);
    let lines: Vec<&str> = text.lines().collect();
    let behind = |line: usize, opens| lines.get(line).and_then(|line| line.strip_prefix(opens));
    let case = behind(0, "tod-sim: case ").and_then(|rest| rest.split_once(" failed at seed "));
    let failure = behind(1, "failure: ").and_then(|rest| rest.split_once(": "));
    let ((case, _), (failure, detail)) = (case.unwrap_or_default(), failure.unwrap_or_default());

    let mut rows: Vec<&str> = Vec::new();
    for row in lines.iter().filter_map(|line| row(line)) {
        if rows.len() < ROWS && !rows.contains(&row) {
            rows.push(row);
        }
    }
    let mut shown: String = rows.iter().map(|row| format!("at {row}\n")).collect();
    if rows.is_empty() {
        shown = format!("detail {}\n", cut(&masked(detail), 160));
    }

    let mut pairs = lines.windows(2).rev();
    let words = pairs.find_map(|pair| {
        let words = pair[0].strip_prefix("words: ");
        words.filter(|_| pair[1].starts_with("digest: "))
    });
    let faults = cut(words.unwrap_or("none"), 34);
    format!("build {build}\ncase {case}\nfailure {failure}\n{shown}faults {faults}\n")
}

#[must_use]
pub fn key(extract: &str) -> &str {
    let last = extract.rfind("\nfaults ").map_or(0, |end| end + 1);
    &extract[..last]
}

impl Part {
    #[must_use]
    pub fn extract(&self, event: &Event) -> Option<String> {
        let evidence = self.evidence.get(&event.case)?;
        Some(extract(&event.build, evidence))
    }
}
