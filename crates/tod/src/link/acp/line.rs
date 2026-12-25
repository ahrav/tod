use std::io::{self, BufRead, Read, Write};

/// The greatest length of a protocol line in bytes, its line feed excluded.
const LINE_MAX: usize = 1_048_576;

/// `read` returns the line with its terminating line feed. It returns `None` on a read error, EOF before the
/// line feed, or a line longer than `LINE_MAX` bytes before the line feed.
pub(super) fn read(input: &mut impl BufRead) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let mut bounded = input.take(LINE_MAX as u64 + 1);
    bounded.read_until(b'\n', &mut line).ok()?;
    (line.last() == Some(&b'\n')).then_some(line)
}

pub(super) fn write(output: &mut impl Write, line: &str) -> io::Result<()> {
    output.write_all(format!("{line}\n").as_bytes())?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::{LINE_MAX, read};

    #[test]
    fn a_line_is_taken_up_to_its_bound_and_only_behind_its_line_feed() {
        assert_eq!(LINE_MAX, 1_048_576, "the stated bound of a line");
        let line = |length: usize| [vec![b'x'; length], vec![b'\n']].concat();
        let bounded = LINE_MAX as u64 + 1;
        for (name, source, expected, taken) in [
            ("the bound", line(LINE_MAX), Some(line(LINE_MAX)), bounded),
            ("one byte over", line(LINE_MAX + 1), None, bounded),
            ("no line feed", vec![b'x'; 2 * LINE_MAX], None, bounded),
            ("a cut last line", b"{}".to_vec(), None, 2),
        ] {
            let mut source = Cursor::new(source);
            assert!(read(&mut source) == expected, "{name}: the line");
            assert_eq!(source.position(), taken, "{name}: the bytes taken");
        }
    }
}
