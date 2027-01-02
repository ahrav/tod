use std::ffi::OsString;
use std::num::{NonZeroU16, NonZeroU32, NonZeroU64};
use std::path::{Path, PathBuf};

use tod_core::ports::record_store::RecordKind;
use tod_core::records::{DeliveryId, DeliveryKey, Key, SourceId, TaskId, Timestamp};

use crate::drill::{DESTINATION, Drill};
use crate::load::Load;
use crate::triage::projects::{named, worded};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Operator(Command),
    Load(Load),
    Drill(Drill),
    Hold(Hold),
    Version,
    ReplaceSpool(PathBuf),
    Spend(PathBuf, SpendAct),
    Check(PathBuf, Option<PathBuf>),
    Carry(PathBuf, Option<String>),
    /// The root, and the request that the word sends to the root's front.
    Show(PathBuf, String),
    Link(Link),
    Peer(Vec<OsString>),
    PeerWithUnit(Vec<OsString>, UnitSettings),
    /// The parser stores `None` when the line holds none of `--wrap`, `--hide`, `--cover` and `--show`.
    PeerForTriage(Vec<OsString>, Option<UnitSettings>, Inputs),
    /// The words behind `serve`, which `serve::start` parses.
    Serve(Vec<OsString>),
}

/// Each figure of `SpendAct` is in billionths of a dollar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpendAct {
    /// The spend to carry, and the `<owner>/<name>` of the stored project whose row takes it. `None` names the triage
    /// root.
    Carry(u64, Option<String>),
    /// The cap to set for the triage root.
    Cap(NonZeroU64),
    /// The cap to set, and the `<owner>/<name>` of the stored project whose `Scope` row takes it.
    Share(NonZeroU64, String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub dir: PathBuf,
    pub at: Timestamp,
    pub seed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub session: PathBuf,
    pub place: PathBuf,
    pub port: Option<NonZeroU16>,
    pub limit: Option<NonZeroU32>,
    pub pairs: Vec<(String, String)>,
    pub program: String,
    pub words: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitSettings {
    pub wrap: Vec<OsString>,
    pub hide: PathBuf,
    pub cover: PathBuf,
    pub show: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inputs {
    pub file: PathBuf,
    pub task: TaskId,
}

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

    #[must_use]
    pub fn request(&self) -> String {
        match self {
            Self::Cancel { task, .. } => format!(r#"{{"v":1,"command":"cancel","task":"{task}"}}"#),
            _ => format!(r#"{{"v":1,"command":"{}"}}"#, self.word()),
        }
    }
}

pub enum Show {
    Unit,
    Row(Key),
    Post(DeliveryId),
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

pub const LOAD_USAGE: &str = "usage: tod load burst|concurrent|growth|recovery --json";

pub const VERSION_USAGE: &str = "usage: tod version";

pub const REPLACE_SPOOL_USAGE: &str = "usage: tod replace-spool <root>";

pub const SPEND_USAGE: &str = "usage: tod spend <root> carry <billionths as decimal digits> [<owner>/<name>] | tod spend <root> cap <billionths as decimal digits> [<owner>/<name>]";

pub const CHECK_USAGE: &str = "usage: tod check <root> [<record>]";

pub const CARRY_USAGE: &str = "usage: tod carry <directory> [<path word>]";

pub const SHOW_USAGE: &str = "usage: tod show <root> | tod show <root> operation <64 hex> | tod show <root> wait <32 hex> | tod show <root> post <source> <key>";

pub const LINK_USAGE: &str = "usage: tod link <session directory> <working place> [--port <port>] [<name>=<value>]... -- <absolute program path> [<word>]...";

pub const PEER_USAGE: &str = "usage: tod peer <session directory> <working place> [(--wrap <word>)... --hide <directory> --cover <directory> [--show <path>]...] [--inputs <file named by a task id>] [<name>=<value>]... -- <absolute program path> [<word>]...";

pub const DRILL_USAGE: &str =
    "usage: tod drill stop-intake|cancel-wait|kill-after-accept --destination test --json";

pub const HOLDER: &str = "drill-holder";

const LIMIT: &str = "--output-limit";

fn hold(words: &[OsString]) -> Option<Hold> {
    let [dir, at, seed] = words else {
        return None;
    };
    let number = |word: &OsString| {
        let text = word.to_str()?;
        text.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then_some(())?;
        text.parse::<u64>().ok()
    };
    Some(Hold {
        dir: PathBuf::from(dir),
        at: Timestamp::from_millis(number(at)?),
        seed: number(seed)?,
    })
}

fn limit(text: &str) -> Option<NonZeroU32> {
    let limit: NonZeroU32 = text.parse().ok()?;
    (limit.to_string() == text).then_some(limit)
}

pub(crate) fn link(args: &[OsString]) -> Option<Link> {
    let [session, place, rest @ ..] = args else {
        return None;
    };
    let (port, rest) = match rest {
        [name, port, rest @ ..] if name == "--port" => (Some(port.to_str()?.parse().ok()?), rest),
        _ => (None, rest),
    };
    let rest: Vec<String> = rest
        .iter()
        .map(|word| word.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    let at = rest.iter().position(|word| word == "--")?;
    let (limit, pairs) = match &rest[..at] {
        [name, text, pairs @ ..] if name == LIMIT => (Some(limit(text)?), pairs),
        pairs => (None, pairs),
    };
    let pair = |word: &String| {
        let (name, value) = word.split_once('=')?;
        (!name.is_empty()).then(|| (name.to_owned(), value.to_owned()))
    };
    let pairs = pairs.iter().map(pair).collect::<Option<_>>()?;
    let (program, words) = rest[at + 1..].split_first()?;
    Path::new(program).is_absolute().then(|| Link {
        session: session.into(),
        place: place.into(),
        port,
        limit,
        pairs,
        program: program.clone(),
        words: words.to_vec(),
    })
}

fn inputs_of(file: &OsString) -> Option<Inputs> {
    let task = Path::new(file).file_name()?.to_str()?.parse().ok()?;
    let file = file.into();
    Some(Inputs { file, task })
}

fn peer(args: &[OsString]) -> Option<Line> {
    let (places, mut rest) = args.split_at_checked(2)?;
    let (mut wrap, mut show) = (Vec::new(), Vec::new());
    let (mut hide, mut cover, mut inputs) = (None, None, None);
    while let [name, value, behind @ ..] = rest {
        match name.to_str() {
            Some("--wrap") => wrap.push(value.clone()),
            Some("--hide") if hide.is_none() => hide = Some(value.into()),
            Some("--cover") if cover.is_none() => cover = Some(value.into()),
            Some("--show") => show.push(value.into()),
            Some("--inputs") if inputs.is_none() => inputs = Some(inputs_of(value)?),
            _ => break,
        }
        rest = behind;
    }
    let words = [places, rest].concat();
    link(&words).filter(|link| link.port.is_none())?;
    if wrap.is_empty() && hide.is_none() && cover.is_none() && show.is_empty() {
        return Some(match inputs {
            None => Line::Peer(words),
            Some(inputs) => Line::PeerForTriage(words, None, inputs),
        });
    }
    let (hide, cover) = (hide?, cover?);
    let switched = |word: &OsString| {
        let word = word.to_string_lossy();
        word.contains("TOD_SESSION_TEST_NO_UNIT")
    };
    if wrap.is_empty() || wrap.iter().any(switched) {
        return None;
    }
    let unit = UnitSettings {
        wrap,
        hide,
        cover,
        show,
    };
    Some(match inputs {
        None => Line::PeerWithUnit(words, unit),
        Some(inputs) => Line::PeerForTriage(words, Some(unit), inputs),
    })
}

fn spend(args: &[OsString]) -> Option<Line> {
    let [root, act, figure, name @ ..] = args else {
        return None;
    };
    let text = figure.to_str()?;
    let figure: u64 = text.parse().ok()?;
    let project = |name: &OsString| name.to_str().filter(|name| named(name)).map(str::to_owned);
    let act = match (act.to_str()?, name) {
        ("carry", []) => SpendAct::Carry(figure, None),
        ("carry", [name]) => SpendAct::Carry(figure, Some(project(name)?)),
        ("cap", []) => SpendAct::Cap(NonZeroU64::new(figure)?),
        ("cap", [name]) => SpendAct::Share(NonZeroU64::new(figure)?, project(name)?),
        _ => return None,
    };
    (figure.to_string() == text).then(|| Line::Spend(root.into(), act))
}

pub(crate) fn operation(text: &str) -> Option<Key> {
    let (high, low) = text.split_at_checked(32)?;
    let half = |text: &str| Some(text.parse::<TaskId>().ok()?.to_bytes());
    Key::from_bytes(RecordKind::Operation, &[half(high)?, half(low)?].concat()).ok()
}

pub(crate) fn show(words: &[&str]) -> Option<Show> {
    Some(match *words {
        [] => Show::Unit,
        ["operation", id] => Show::Row(operation(id)?),
        ["wait", id] => Show::Row(Key::Wait(id.parse().ok()?)),
        ["post", source, key] => {
            let source = SourceId::new(source).ok()?;
            Show::Post(DeliveryId::new(source, DeliveryKey::new(key).ok()?))
        }
        _ => return None,
    })
}

fn show_line(args: &[OsString]) -> Option<Line> {
    let (root, words) = args.split_first()?;
    let words: Option<Vec<&str>> = words.iter().map(|word| word.to_str()).collect();
    let words = words?;
    show(&words)?;
    let names = ["kind", "source", "id"].into_iter();
    let names = names.filter(|name| *name != "source" || words.len() == 3);
    let member = |(name, word)| format!(r#","{name}":{}"#, serde_json::Value::from(word));
    let members: String = names.zip(words.iter().copied()).map(member).collect();
    let request = format!(r#"{{"v":1,"command":"show"{members}}}"#);
    Some(Line::Show(root.into(), request))
}

/// `line` expects the arguments after the program name.
///
/// # Errors
///
/// `line` returns `DRILL_USAGE` for malformed `drill` commands, `LOAD_USAGE` for malformed `load` commands,
/// `VERSION_USAGE` for `version` with trailing arguments, and `USAGE` when `parse` returns `Usage`.
/// Malformed `replace-spool` commands select `REPLACE_SPOOL_USAGE`.
/// Malformed `spend` commands select `SPEND_USAGE`.
/// Malformed `check` commands select `CHECK_USAGE`.
/// Malformed `show` commands select `SHOW_USAGE`.
/// `carry` requires a directory and accepts one optional path word matching `[a-z0-9-]{1,64}`. An invalid argument count
/// or path word selects `CARRY_USAGE`.
/// Malformed `link` commands select `LINK_USAGE`, and malformed `peer` commands select `PEER_USAGE`.
pub fn line(args: impl IntoIterator<Item = OsString>) -> Result<Line, &'static str> {
    let mut args: Vec<OsString> = args.into_iter().collect();
    if args.first().is_some_and(|word| word == "serve") {
        return Ok(Line::Serve(args.split_off(1)));
    }
    if args.first().is_some_and(|word| word == HOLDER) {
        return hold(&args[1..]).map(Line::Hold).ok_or(USAGE);
    }
    if args.first().is_some_and(|word| word == "version") {
        return args[1..]
            .is_empty()
            .then_some(Line::Version)
            .ok_or(VERSION_USAGE);
    }
    if args.first().is_some_and(|word| word == "replace-spool") {
        return match &args[1..] {
            [root] => Ok(Line::ReplaceSpool(root.into())),
            _ => Err(REPLACE_SPOOL_USAGE),
        };
    }
    if args.first().is_some_and(|word| word == "spend") {
        return spend(&args[1..]).ok_or(SPEND_USAGE);
    }
    if args.first().is_some_and(|word| word == "check") {
        return match &args[1..] {
            [root] => Ok(Line::Check(root.into(), None)),
            [root, record] => Ok(Line::Check(root.into(), Some(record.into()))),
            _ => Err(CHECK_USAGE),
        };
    }
    if args.first().is_some_and(|word| word == "carry") {
        return match &args[1..] {
            [directory] => Ok(Line::Carry(directory.into(), None)),
            [directory, word] => {
                let text = word.to_str().filter(|text| worded(text));
                let text = text.ok_or(CARRY_USAGE)?;
                Ok(Line::Carry(directory.into(), Some(text.to_owned())))
            }
            _ => Err(CARRY_USAGE),
        };
    }
    if args.first().is_some_and(|word| word == "show") {
        return show_line(&args[1..]).ok_or(SHOW_USAGE);
    }
    if args.first().is_some_and(|word| word == "link") {
        return link(&args[1..]).map(Line::Link).ok_or(LINK_USAGE);
    }
    if args.first().is_some_and(|word| word == "peer") {
        return peer(&args[1..]).ok_or(PEER_USAGE);
    }
    if args.first().is_some_and(|word| word == "drill") {
        return match &args[1..] {
            [name, flag, test, json]
                if [flag, test, json] == ["--destination", DESTINATION, "--json"] =>
            {
                let drill = name.to_str().and_then(Drill::named);
                drill.map(Line::Drill).ok_or(DRILL_USAGE)
            }
            _ => Err(DRILL_USAGE),
        };
    }
    if args.first().is_none_or(|word| word != "load") {
        return parse(args).map(Line::Operator).map_err(|Usage| USAGE);
    }
    match &args[1..] {
        [name, json] if json == "--json" => {
            let load = name.to_str().and_then(Load::named);
            load.map(Line::Load).ok_or(LOAD_USAGE)
        }
        _ => Err(LOAD_USAGE),
    }
}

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
    use std::num::NonZeroU16;
    use std::path::PathBuf;

    use tod_core::records::{TaskId, Timestamp};

    use super::{Command, Usage, parse};

    #[test]
    fn line_routes_load_to_its_own_words_and_every_other_line_to_parse() {
        use super::{LOAD_USAGE, Line, USAGE, line};
        use crate::load::Load;

        for (word, load) in [
            ("burst", Load::Burst),
            ("concurrent", Load::Concurrent),
            ("growth", Load::Growth),
            ("recovery", Load::Recovery),
        ] {
            let words = args(&["load", word, "--json"]);
            assert_eq!(line(words), Ok(Line::Load(load)), "{word}");
        }
        let root = PathBuf::from("load");
        assert_eq!(
            line(args(&["status", "load"])),
            Ok(Line::Operator(Command::Status { root }))
        );
        for words in [
            args(&["load"]),
            args(&["load", "growth"]),
            args(&["load", "--json", "growth"]),
            args(&["load", "growth", "--json", "--json"]),
            args(&["load", "Growth", "--json"]),
            args(&["load", "drill", "--json"]),
        ] {
            assert_eq!(line(words.clone()), Err(LOAD_USAGE), "{words:?}");
        }
        for words in [args(&[]), args(&["Load", "burst", "--json"])] {
            assert_eq!(line(words.clone()), Err(USAGE), "{words:?}");
        }
    }

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn line_hands_every_word_behind_serve_on() {
        use super::{Line, USAGE, line};

        for words in [&[][..], &["--mode", "shadow"], &["serve", "status", "r"]] {
            let whole = [&["serve"], words].concat();
            assert_eq!(
                line(args(&whole)),
                Ok(Line::Serve(args(words))),
                "{whole:?}"
            );
        }
        for words in [args(&["Serve"]), args(&["--mode", "serve"])] {
            assert_eq!(line(words.clone()), Err(USAGE), "{words:?}");
        }
    }

    #[test]
    fn the_word_version_takes_no_further_word() {
        use super::{Line, USAGE, VERSION_USAGE, line};

        assert_eq!(line(args(&["version"])), Ok(Line::Version));
        for words in [args(&["version", "x"]), args(&["version", "--json", "x"])] {
            assert_eq!(line(words.clone()), Err(VERSION_USAGE), "{words:?}");
        }
        assert_eq!(VERSION_USAGE, "usage: tod version");
        assert_eq!(line(args(&["Version"])), Err(USAGE));
    }

    #[test]
    fn the_word_replace_spool_takes_one_root() {
        use super::{Line, REPLACE_SPOOL_USAGE, line};

        let root = PathBuf::from("r");
        assert_eq!(
            line(args(&["replace-spool", "r"])),
            Ok(Line::ReplaceSpool(root))
        );
        for words in [args(&["replace-spool"]), args(&["replace-spool", "r", "x"])] {
            assert_eq!(line(words.clone()), Err(REPLACE_SPOOL_USAGE), "{words:?}");
        }
        assert_eq!(REPLACE_SPOOL_USAGE, "usage: tod replace-spool <root>");
        assert_eq!(parse(args(&["replace-spool", "r"])), Err(Usage));
    }

    #[test]
    fn the_word_show_takes_a_root_and_one_of_its_four_forms() {
        use super::{Line, SHOW_USAGE, line};

        let (op, due) = ("0a".repeat(32), "0b".repeat(16));
        let whole = |members: &str| format!(r#"{{"v":1,"command":"show"{members}}}"#);
        let long = "k".repeat(257);
        for (words, members) in [
            (&[][..], String::new()),
            (
                &["operation", &op],
                format!(r#","kind":"operation","id":"{op}""#),
            ),
            (&["wait", &due], format!(r#","kind":"wait","id":"{due}""#)),
            (
                &["post", "s \"", "a\\b\n"],
                r#","kind":"post","source":"s \"","id":"a\\b\n""#.to_owned(),
            ),
        ] {
            let parsed = line(args(&[&["show", "r"], words].concat()));
            let shown = Line::Show(PathBuf::from("r"), whole(&members));
            assert_eq!(parsed, Ok(shown), "{words:?}");
        }
        for words in [
            &["show"][..],
            &["show", "r", "operation", &op[1..]],
            &["show", "r", "operation", &op.to_uppercase()],
            &["show", "r", "operation", &op, "x"],
            &["show", "r", "wait", &op],
            &["show", "r", "wait", "s", &due],
            &["show", "r", "task", &due],
            &["show", "r", "post", "", "k"],
            &["show", "r", "post", "s", &long],
            &["show", "r", "post", "s", "k", "x"],
        ] {
            assert_eq!(line(args(words)), Err(SHOW_USAGE), "{words:?}");
        }
        let mut other = args(&["show", "r", "post", "s", "k"]);
        other[4] = std::os::unix::ffi::OsStringExt::from_vec(vec![0xff]);
        assert_eq!(line(other), Err(SHOW_USAGE), "a key outside UTF-8");
        assert_eq!(parse(args(&["show", "r"])), Err(Usage));
    }

    #[test]
    fn the_word_check_takes_one_root_and_is_no_command() {
        use super::{CHECK_USAGE, Line, line};

        let root = PathBuf::from("r");
        assert_eq!(line(args(&["check", "r"])), Ok(Line::Check(root, None)));
        let (root, record) = (PathBuf::from("r"), Some(PathBuf::from("x")));
        let two = line(args(&["check", "r", "x"]));
        assert_eq!(two, Ok(Line::Check(root, record)));
        for words in [args(&["check"]), args(&["check", "r", "x", "y"])] {
            assert_eq!(line(words.clone()), Err(CHECK_USAGE), "{words:?}");
        }
        assert_eq!(CHECK_USAGE, "usage: tod check <root> [<record>]");
        assert_eq!(parse(args(&["check", "r"])), Err(Usage));
    }

    #[test]
    fn the_word_spend_takes_a_root_an_act_and_a_figure_as_it_prints() {
        use super::{Line, NonZeroU64, SPEND_USAGE, SpendAct, line};
        use std::os::unix::ffi::OsStringExt;

        const MAX: &str = "18446744073709551615";
        let cap = |figure| SpendAct::Cap(NonZeroU64::new(figure).expect("a cap"));
        let spend = |words: &[&str]| line(args(&[&["spend"], words].concat()));
        let named = SpendAct::Carry(7, Some("acme/alpha".to_owned()));
        let share = SpendAct::Share(NonZeroU64::MAX, "acme/alpha".to_owned());
        for (words, act) in [
            (&["r", "carry", "0"][..], SpendAct::Carry(0, None)),
            (&["r", "carry", MAX], SpendAct::Carry(u64::MAX, None)),
            (&["r", "carry", "7", "acme/alpha"], named),
            (&["r", "cap", "1"], cap(1)),
            (&["r", "cap", MAX], cap(u64::MAX)),
            (&["r", "cap", MAX, "acme/alpha"], share),
        ] {
            let parsed = Line::Spend(PathBuf::from("r"), act);
            assert_eq!(spend(words), Ok(parsed), "{words:?}");
        }
        let refused = |words: &[&str]| assert_eq!(spend(words), Err(SPEND_USAGE), "{words:?}");
        refused(&[]);
        for words in [
            "r",
            "r 5",
            "r raise 5",
            "r Carry 5",
            "r carry",
            "r cap",
            "r cap 0",
            "r cap 0 acme/alpha",
            "r cap 5 acme/alpha 5",
            "r cap 5 5",
            "r carry 5 acme/alpha 5",
        ] {
            refused(&words.split(' ').collect::<Vec<_>>());
        }
        for figure in ",+5,-5, 5,5 ,5.0,05,00,5a,0x5,5_0,18446744073709551616".split(',') {
            refused(&["r", "carry", figure]);
            refused(&["r", "cap", figure]);
            refused(&["r", "cap", figure, "acme/alpha"]);
        }
        for name in ",acme,acme/,/alpha,acme/alpha:5,acme/al pha,acme/alpha/x".split(',') {
            refused(&["r", "carry", "5", name]);
            refused(&["r", "cap", "5", name]);
        }
        for (at, act) in (2..5).flat_map(|at| ["carry", "cap"].map(|act| (at, act))) {
            let mut words = args(&["spend", "r", act, "5", "acme/alpha"]);
            words[at] = OsString::from_vec(vec![0xff]);
            assert_eq!(line(words), Err(SPEND_USAGE), "word {at} outside UTF-8");
        }
        assert_eq!(parse(args(&["spend", "r", "carry", "5"])), Err(Usage));
    }

    #[test]
    fn the_word_carry_takes_one_directory() {
        use super::{CARRY_USAGE, Line, line};
        use std::os::unix::ffi::OsStringExt;

        let carried = |word: Option<&str>| Ok(Line::Carry("d".into(), word.map(str::to_owned)));
        assert_eq!(line(args(&["carry", "d"])), carried(None));
        let (longest, longer) = ("b".repeat(64), "b".repeat(65));
        for word in ["x", "beta", "b-2", "-", "--help", &longest] {
            assert_eq!(line(args(&["carry", "d", word])), carried(Some(word)));
        }
        for words in [
            &["carry"][..],
            &["carry", "d", &longer],
            &["carry", "d", "Beta"],
            &["carry", "d", "a/b"],
            &["carry", "d", ""],
            &["carry", "d", "beta", "beta"],
        ] {
            assert_eq!(line(args(words)), Err(CARRY_USAGE), "{words:?}");
        }
        let raw = OsString::from_vec(vec![b'b', 0xff]);
        let words = args(&["carry", "d"]).into_iter().chain([raw]);
        assert_eq!(line(words), Err(CARRY_USAGE), "a path word outside UTF-8");
        assert_eq!(CARRY_USAGE, "usage: tod carry <directory> [<path word>]");
        assert_eq!(parse(args(&["carry", "d"])), Err(Usage));
    }

    #[test]
    fn the_word_link_takes_two_directories_the_pairs_and_the_programs_words() {
        use super::{LINK_USAGE, Line, Link, line};

        let good = [
            "link",
            "s",
            "w",
            "--port",
            "8470",
            "A=1",
            "B=x={port}",
            "--",
            "/bin/p",
            "C=2",
            "--",
            "{port}",
        ];
        let pairs = [("A", "1"), ("B", "x={port}")];
        let link = Link {
            session: PathBuf::from("s"),
            place: PathBuf::from("w"),
            port: NonZeroU16::new(8470),
            limit: None,
            pairs: pairs
                .map(|(name, value)| (name.into(), value.into()))
                .into(),
            program: "/bin/p".into(),
            words: ["C=2", "--", "{port}"].map(String::from).into(),
        };
        assert_eq!(line(args(&good)), Ok(Line::Link(link)));
        for words in [
            args(&["link", "s", "w", "A=1", "/bin/p"]),
            args(&["link", "s", "w", "A=1", "--"]),
            args(&["link", "s", "w", "--", "p"]),
            args(&["link", "s", "w", "A", "--", "/bin/p"]),
            args(&["link", "s", "w", "=1", "--", "/bin/p"]),
            args(&["link", "s", "w", "--", "bin/p"]),
            args(&["link", "s", "--", "/bin/p"]),
            args(&["link", "s", "w", "--port", "0", "--", "/bin/p"]),
            args(&["link", "s", "w", "--port", "65536", "--", "/bin/p"]),
            args(&["link", "s", "w", "--port", "--", "/bin/p"]),
            args(&["link", "s", "w", "A=1", "--port", "1", "--", "/bin/p"]),
            args(&["link", "s"]),
            args(&["link"]),
        ] {
            assert_eq!(line(words.clone()), Err(LINK_USAGE), "{words:?}");
        }
        assert_eq!(
            LINK_USAGE,
            "usage: tod link <session directory> <working place> [--port <port>] [<name>=<value>]... -- <absolute program path> [<word>]..."
        );
    }

    #[test]
    fn the_word_link_takes_the_limit_word_behind_the_port_word_and_keeps_both_values() {
        use super::{LINK_USAGE, Line, line};

        let both = ["--port", "8470", "--output-limit", "2000"];
        let rest = ["A=1", "--", "/bin/p"];
        let Ok(Line::Link(link)) = line(args(&[&["link", "s", "w"], &both[..], &rest].concat()))
        else {
            panic!("the two words in their order are refused");
        };
        assert_eq!(link.port, NonZeroU16::new(8470));
        assert_eq!(link.limit.map(u32::from), Some(2000));
        assert_eq!(link.pairs, [("A".to_owned(), "1".to_owned())]);
        let swapped = [&both[2..], &both[..2]].concat();
        let swapped = args(&[&["link", "s", "w"], &swapped[..], &rest].concat());
        assert_eq!(line(swapped), Err(LINK_USAGE));
    }

    #[test]
    fn the_word_peer_takes_the_words_of_link_and_keeps_them_as_given() {
        use super::{Line, PEER_USAGE, line};

        let good = ["s", "w", "A=1", "--", "/bin/p", "C=2", "--", "x"];
        let words = |words: &[&str]| args(&[&["peer"], words].concat());
        let Ok(Line::Peer(forwarded)) = line(words(&good)) else {
            panic!("expected the peer's words");
        };
        assert_eq!(forwarded, args(&good));
        let parsed = super::link(&forwarded).expect("the link accepts the forwarded words");
        assert_eq!(parsed.pairs, [("A".into(), "1".into())]);
        assert_eq!(parsed.words, ["C=2", "--", "x"]);
        for refused in [
            &["s", "w", "A=1", "/bin/p"][..],
            &["s", "w", "A=1", "--"],
            &["s", "w", "--", "p"],
            &["s", "w", "A", "--", "/bin/p"],
        ] {
            assert_eq!(line(words(refused)), Err(PEER_USAGE), "{refused:?}");
        }
        assert!(PEER_USAGE.starts_with("usage: tod peer <session directory> "));
    }

    #[test]
    fn the_word_peer_takes_a_units_settings_whole_and_hands_the_link_none_of_them() {
        use super::{Line, PEER_USAGE, UnitSettings, line};

        let behind = ["A=1", "--", "/bin/p", "--wrap", "x"];
        let words = |settings: &[&str]| args(&[&["peer", "s", "w"], settings, &behind].concat());
        let whole = [
            "--cover", "c", "--wrap", "/w", "--show", "p", "--wrap", "--", "--hide", "h", "--show",
            "q",
        ];
        let unit = UnitSettings {
            wrap: args(&["/w", "--"]),
            hide: PathBuf::from("h"),
            cover: PathBuf::from("c"),
            show: ["p", "q"].map(PathBuf::from).into(),
        };
        let link = args(&[&["s", "w"], &behind[..]].concat());
        assert_eq!(line(words(&whole)), Ok(Line::PeerWithUnit(link, unit)));
        for refused in [
            &["--hide", "h", "--cover", "c"][..],
            &["--wrap", "/w", "--cover", "c"],
            &["--wrap", "/w", "--hide", "h"],
            &["--show", "p"],
            &["--wrap", "/w"],
            &[
                "--wrap",
                "/w",
                "--wrap",
                "TOD_SESSION_TEST_NO_UNIT=1",
                "--hide",
                "h",
                "--cover",
                "c",
            ],
            &["--wrap", "/w", "--hide", "h", "--cover", "c", "--hide", "x"],
            &[
                "--wrap", "/w", "--hide", "h", "--cover", "c", "--cover", "x",
            ],
            &["--port", "7"],
        ] {
            assert_eq!(line(words(refused)), Err(PEER_USAGE), "{refused:?}");
        }
        assert_eq!(line(args(&["peer", "s"])), Err(PEER_USAGE));
    }

    #[test]
    fn the_word_peer_takes_one_inputs_file_that_a_task_id_names_beside_a_whole_unit_or_none_of_it()
    {
        use super::{Inputs, Line, PEER_USAGE, UnitSettings, line};

        let task = TaskId::mint(Timestamp::from_millis(1), 0xabc).unwrap();
        let file = format!("/i/{task}");
        let unit = ["--wrap", "/w", "--hide", "h", "--cover", "c"];
        let words = |own: &[&str]| args(&[&["peer", "s", "w"], own, &["--", "/bin/p"]].concat());
        let good = [&["--inputs", &*file], &unit[..]].concat();
        let settings = UnitSettings {
            wrap: args(&["/w"]),
            hide: "h".into(),
            cover: "c".into(),
            show: vec![],
        };
        for (own, unit) in [(&good[..], Some(settings)), (&good[..2], None)] {
            let link = args(&["s", "w", "--", "/bin/p"]);
            let file = PathBuf::from(&file);
            let read = Line::PeerForTriage(link, unit, Inputs { file, task });
            assert_eq!(line(words(own)), Ok(read), "{own:?}");
        }
        let mut refused = vec![
            [&unit[..], &["--inputs", "/i/none"]].concat(),
            [&good[..], &good[..2]].concat(),
            vec!["--inputs", "/i/none"],
            [&good[..2], &good[..2]].concat(),
            [&good[..2], &["--port", "7"]].concat(),
        ];
        let options = [&unit[..2], &unit[2..4], &unit[4..], &["--show", "p"]];
        for set in (1..16).filter(|set| set & 7 != 7) {
            let held = (0..4).filter(|at| (set >> at) & 1 == 1);
            let part: Vec<_> = held.flat_map(|at| options[at]).copied().collect();
            refused.extend([part.clone(), [&good[..2], &part].concat()]);
        }
        for own in refused {
            assert_eq!(line(words(&own)), Err(PEER_USAGE), "{own:?}");
        }
        assert_eq!(
            PEER_USAGE,
            "usage: tod peer <session directory> <working place> [(--wrap <word>)... --hide <directory> --cover <directory> [--show <path>]...] [--inputs <file named by a task id>] [<name>=<value>]... -- <absolute program path> [<word>]..."
        );
    }

    #[test]
    fn a_wrapper_word_outside_utf_8_is_refused_where_it_holds_the_variables_name() {
        use std::os::unix::ffi::OsStringExt;

        use super::{Line, PEER_USAGE, line};

        let words = |word: &[u8]| {
            let mut words = args(&[
                "peer", "s", "w", "--wrap", "/w", "--wrap", "", "--hide", "h", "--cover", "c",
                "--", "/bin/p",
            ]);
            words[6] = OsString::from_vec(word.to_vec());
            words
        };
        let named = words(b"\xffTOD_SESSION_TEST_NO_UNIT=1");
        assert_eq!(line(named), Err(PEER_USAGE));
        let Ok(Line::PeerWithUnit(_, unit)) = line(words(b"\xffA=1")) else {
            panic!("a raw word with no such name is kept");
        };
        assert_eq!(unit.wrap[1].as_encoded_bytes(), b"\xffA=1");
    }

    #[test]
    fn line_routes_drill_to_its_own_words() {
        use super::{DRILL_USAGE, LOAD_USAGE, Line, USAGE, line};
        use crate::drill::Drill;

        for (name, drill) in [
            ("stop-intake", Drill::StopIntake),
            ("cancel-wait", Drill::CancelWait),
            ("kill-after-accept", Drill::KillAfterAccept),
        ] {
            let words = args(&["drill", name, "--destination", "test", "--json"]);
            assert_eq!(line(words), Ok(Line::Drill(drill)), "{drill:?}");
        }
        for words in [
            args(&["drill"]),
            args(&["drill", "stop-intake", "--json"]),
            args(&["drill", "cancel-wait", "--destination", "private", "--json"]),
            args(&["drill", "kill-after-accept", "--json"]),
            args(&["drill", "burst", "--destination", "test", "--json"]),
        ] {
            assert_eq!(line(words.clone()), Err(DRILL_USAGE), "{words:?}");
        }
        let load = args(&["load", "stop-intake", "--destination", "test", "--json"]);
        assert_eq!(line(load), Err(LOAD_USAGE));
        let root = PathBuf::from("drill");
        assert_eq!(
            line(args(&["status", "drill"])),
            Ok(Line::Operator(Command::Status { root }))
        );
        assert_eq!(line(args(&["Drill", "stop-intake"])), Err(USAGE));
        let named = format!("--destination {} --json", crate::drill::DESTINATION);
        assert!(DRILL_USAGE.ends_with(&named), "{DRILL_USAGE}");
        assert_eq!(crate::drill::DESTINATION, "test");
    }

    #[test]
    fn line_routes_the_hidden_word_to_its_three_arguments_and_every_other_form_to_usage() {
        use super::{HOLDER, Hold, Line, USAGE, line};

        let max = u64::MAX.to_string();
        let hold = Hold {
            dir: PathBuf::from("d"),
            at: Timestamp::from_millis(7),
            seed: u64::MAX,
        };
        assert_eq!(line(args(&[HOLDER, "d", "7", &max])), Ok(Line::Hold(hold)));
        let over = "18446744073709551616";
        for words in [
            args(&[HOLDER]),
            args(&[HOLDER, "d", "7"]),
            args(&[HOLDER, "d", "7", "1", "1"]),
            args(&[HOLDER, "d", "x", "1"]),
            args(&[HOLDER, "d", "7", "-1"]),
            args(&[HOLDER, "d", "7", over]),
            args(&[HOLDER, "d", "+7", "1"]),
            args(&["Drill-Holder", "d", "7", "1"]),
        ] {
            assert_eq!(line(words.clone()), Err(USAGE), "{words:?}");
        }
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
        let drill = ["drill", "", "--destination", "test", "--json"].map(OsString::from);
        let mut drill = drill.to_vec();
        drill[1] = OsString::from_vec(vec![0xff]);
        assert_eq!(super::line(drill), Err(super::DRILL_USAGE));
    }

    #[cfg(unix)]
    #[test]
    fn the_word_link_keeps_the_bytes_of_its_directories_and_takes_text_behind_them() {
        use super::{LINK_USAGE, Line, line};
        use std::os::unix::ffi::OsStringExt;

        let raw = |text: &[u8]| OsString::from_vec([text, &[0xff]].concat());
        let link = |pair, word| {
            let [dash, program] = ["--", "/bin/p"].map(OsString::from);
            let places = ["link".into(), raw(b"s"), raw(b"w")];
            line(places.into_iter().chain([pair, dash, program, word]))
        };
        let Ok(Line::Link(good)) = link("A=1".into(), "C".into()) else {
            panic!("two directories outside UTF-8 are refused");
        };
        assert_eq!(good.session, PathBuf::from(raw(b"s")));
        assert_eq!(good.place, PathBuf::from(raw(b"w")));
        assert_eq!(link(raw(b"A="), "C".into()), Err(LINK_USAGE), "a pair");
        assert_eq!(link("A=1".into(), raw(b"C")), Err(LINK_USAGE), "a word");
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
        ];
        for line in lines {
            assert_eq!(parse(line.clone()), Err(Usage), "{line:?}");
        }
    }
}
