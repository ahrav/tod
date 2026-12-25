mod front;
mod line;

use std::io::{BufRead, Write};
use std::path::Path;

use super::TurnEnd;
use front::{Failed, Front};

pub fn turn(
    input: &mut impl BufRead,
    output: &mut impl Write,
    cwd: &Path,
    prompt: &str,
) -> TurnEnd {
    let mut ended = || -> Result<TurnEnd, Failed> {
        let mut front = Front::start(cwd.to_str().ok_or(Failed)?, prompt, output)?;
        loop {
            let line = line::read(input).ok_or(Failed)?;
            if let Some(end) = front.step(&line, output)? {
                return Ok(end);
            }
        }
    };
    ended().unwrap_or(TurnEnd::Failed)
}
