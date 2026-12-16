use std::ffi::OsString;
use std::path::{Path, PathBuf};

use tod_core::records::TaskId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Status { root: PathBuf },
    Pause { root: PathBuf },
    Resume { root: PathBuf },
    Cancel { root: PathBuf, task: TaskId },
}

impl Command {
    #[must_use]
    pub fn root(&self) -> &Path {
        match self {
            Self::Status { root }
            | Self::Pause { root }
            | Self::Resume { root }
            | Self::Cancel { root, .. } => root,
        }
    }

    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Self::Status { .. } => "status",
            Self::Pause { .. } => "pause",
            Self::Resume { .. } => "resume",
            Self::Cancel { .. } => "cancel",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage;

pub const USAGE: &str = "usage: tod status|pause|resume <root> | tod cancel <root> <task id of 32 lowercase hexadecimal digits>";

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(USAGE)
    }
}

impl std::error::Error for Usage {}

/// `parse` takes the arguments after the program's name.
///
/// # Errors
///
/// `parse` returns `Usage` for a missing or extra argument, an unknown command word, or an invalid `TaskId`.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, Usage> {
    let mut args = args.into_iter();
    let word = args.next().ok_or(Usage)?;
    let root = PathBuf::from(args.next().ok_or(Usage)?);
    let command = match word.to_str().ok_or(Usage)? {
        "status" => Command::Status { root },
        "pause" => Command::Pause { root },
        "resume" => Command::Resume { root },
        "cancel" => {
            let id = args.next().ok_or(Usage)?;
            let task = id.to_str().ok_or(Usage)?.parse().map_err(|_| Usage)?;
            Command::Cancel { root, task }
        }
        _ => return Err(Usage),
    };
    match args.next() {
        Some(_) => Err(Usage),
        None => Ok(command),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use tod_core::records::{TaskId, Timestamp};

    use super::{Command, Usage, parse};

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn each_command_parses_with_its_root() {
        let task = TaskId::mint(Timestamp::from_millis(1), 2).unwrap();
        let root = PathBuf::from("r");
        let id = task.to_string();
        let cases = [
            (
                args(&["status", "r"]),
                Command::Status { root: root.clone() },
            ),
            (args(&["pause", "r"]), Command::Pause { root: root.clone() }),
            (
                args(&["resume", "r"]),
                Command::Resume { root: root.clone() },
            ),
            (args(&["cancel", "r", &id]), Command::Cancel { root, task }),
        ];
        for (line, command) in cases {
            assert_eq!(parse(line), Ok(command));
        }
    }

    /// A root outside UTF-8 parses as it stands; a command word or an id outside UTF-8 is usage.
    #[cfg(unix)]
    #[test]
    fn raw_arguments_keep_their_bytes() {
        use std::os::unix::ffi::OsStringExt;

        let raw = PathBuf::from(OsString::from_vec(vec![b'r', 0xff]));
        let line = vec![OsString::from("status"), raw.clone().into_os_string()];
        assert_eq!(parse(line), Ok(Command::Status { root: raw }));
        let lines = [
            vec![OsString::from_vec(vec![0xff]), OsString::from("r")],
            vec![
                OsString::from("cancel"),
                OsString::from("r"),
                OsString::from_vec(vec![0xff; 32]),
            ],
        ];
        for line in lines {
            assert_eq!(parse(line.clone()), Err(Usage), "{line:?}");
        }
    }

    #[test]
    fn every_other_line_is_usage() {
        let id = TaskId::mint(Timestamp::from_millis(1), 0xabc)
            .unwrap()
            .to_string();
        let lines = [
            args(&[]),
            args(&["status"]),
            args(&["stat", "r"]),
            args(&["Status", "r"]),
            args(&["status", "r", "x"]),
            args(&["pause", "r", &id]),
            args(&["cancel", "r"]),
            args(&["cancel", "r", &id[1..]]),
            args(&["cancel", "r", &id.to_uppercase()]),
            args(&["cancel", "r", &id, "x"]),
            args(&[
                "serve",
                "--mode",
                "shadow",
                "--bind",
                "127.0.0.1",
                "--port",
                "8443",
                "--destination",
                "private",
                "--region",
                "r1",
                "--secret",
                "name",
            ]),
        ];
        for line in lines {
            assert_eq!(parse(line.clone()), Err(Usage), "{line:?}");
        }
    }
}
