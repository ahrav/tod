//! The host's side of the Agent Client Protocol for one prompt with a wrapped agent program.

mod front;
mod line;

use std::io::{BufRead, Write};
use std::path::Path;

use super::TurnEnd;
use front::{Failed, Front};

/// `turn` runs one prompt: it reads the program's lines from `input` and writes and flushes its own to `output`.
///
/// `input` and `output` determine how long reads and writes can block. `turn` returns `TurnEnd::Failed` ahead of
/// its first line when `cwd` is relative or holds bytes outside UTF-8.
///
/// It also returns `TurnEnd::Failed` when a read or a write fails, when `input` ends ahead of the prompt's response,
/// when a line exceeds `LINE_MAX` bytes before its terminating LF, or when `Front::step` returns `Err(Failed)` for a
/// line.
pub fn turn(
    input: &mut impl BufRead,
    output: &mut impl Write,
    cwd: &Path,
    prompt: &str,
) -> TurnEnd {
    let mut ended = || -> Result<TurnEnd, Failed> {
        let cwd = cwd.to_str().filter(|_| cwd.is_absolute()).ok_or(Failed)?;
        let mut front = Front::start(cwd, prompt, output)?;
        loop {
            let line = line::read(input).ok_or(Failed)?;
            if let Some(end) = front.step(line, output)? {
                return Ok(end);
            }
        }
    };
    ended().unwrap_or(TurnEnd::Failed)
}
