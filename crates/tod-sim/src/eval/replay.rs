//! A replay hands a version under test the pinned inputs of one replayable case, and a directory replay runs a
//! version only after every case of the directory is read and every pin is checked.

use std::fmt;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use super::case::{self, Case, CaseId, CaseSet, Pin, SetRefusal, Verdict, pin};
use super::version::{Condition, Version};

/// `Attempted` carries the verdict the version stated, or `None` where it stated none. `Refused` carries the
/// changed input's address, and `Unreplayable` the expired inputs' addresses.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Attempted(Option<Verdict>),
    Refused(String),
    Unreplayable(Vec<String>),
}

/// `replay` is the rig's only caller of `Version::attempt`. Refused and unreplayable cases stop before that
/// call.
#[must_use]
pub fn replay(case: &Case, version: &dyn Version, memory: &Condition) -> Outcome {
    match pin(case) {
        Pin::Replayable(pinned) => Outcome::Attempted(version.attempt(&pinned, memory)),
        Pin::Refused(address) => Outcome::Refused(address),
        Pin::Unreplayable(expired) => Outcome::Unreplayable(expired),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub case: CaseId,
    pub address: String,
}

/// # Errors
///
/// `check` stops at the first case in set order with a changed input and returns its case ID and the input's
/// address. For a case whose only fault is an expired input, `check` continues to the next case.
pub fn check(set: &CaseSet) -> Result<(), Changed> {
    set.cases().iter().try_for_each(|case| match pin(case) {
        Pin::Refused(address) => Err(Changed {
            case: case.id().clone(),
            address,
        }),
        Pin::Replayable(_) | Pin::Unreplayable(_) => Ok(()),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    Reset,
    Frozen,
    Updating,
}

impl Memory {
    #[must_use]
    const fn word(self) -> &'static str {
        match self {
            Self::Reset => "reset",
            Self::Frozen => "frozen",
            Self::Updating => "updating",
        }
    }

    /// # Errors
    ///
    /// For an unrecognized byte sequence, `of` returns `Refusal::Memory` with invalid UTF-8 replaced by U+FFFD.
    pub fn of(value: Option<&[u8]>) -> Result<Self, Refusal> {
        match value {
            None | Some(b"reset") => Ok(Self::Reset),
            Some(b"frozen") => Ok(Self::Frozen),
            Some(b"updating") => Ok(Self::Updating),
            Some(other) => Err(Refusal::Memory(String::from_utf8_lossy(other).into_owned())),
        }
    }

    fn condition(self, file: Option<&[u8]>) -> Condition {
        let bytes = || file.map(<[u8]>::to_vec);
        match self {
            Self::Reset => Condition::Reset,
            Self::Frozen => Condition::Frozen(bytes()),
            Self::Updating => Condition::Updating(bytes()),
        }
    }
}

const MEMORY_FILE: &str = "memory.json";

fn id(name: &str) -> Option<&str> {
    name.strip_suffix(".json").filter(|_| name != MEMORY_FILE)
}

/// `cases` reserves `memory.json` for memory data.
#[must_use]
fn cases<'a, T>(entries: impl IntoIterator<Item = (&'a str, T)>) -> Vec<(&'a str, T)> {
    let mut cases: Vec<_> = entries
        .into_iter()
        .filter(|(name, _)| id(name).is_some())
        .collect();
    cases.sort_by(|(one, _), (other, _)| id(one).cmp(&id(other)));
    cases
}

/// `directory` returns `judged` equal to the number of `lines`. A case whose version states `None` adds to
/// `cases` alone, and a case with an expired input adds to `cases` and `unreplayable`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replayed {
    pub lines: Vec<String>,
    pub cases: usize,
    pub judged: usize,
    pub unreplayable: usize,
}

/// `directory` calls [`replay`] only after `CaseSet::new` and `check` both succeed for the full set.
///
/// # Errors
///
/// `directory` returns `Refusal::Case` if `case::read` fails, `Refusal::Name` if the case ID differs from the
/// filename stem, and `Refusal::Set` if `CaseSet::new` fails. It returns `Refusal::Changed` if `check` reports a
/// change or `replay` returns `Outcome::Refused`.
pub fn directory(
    entries: &[(&str, &str)],
    file: Option<&[u8]>,
    memory: Memory,
    version: &dyn Version,
) -> Result<Replayed, Refusal> {
    let listed = cases(entries.iter().copied());
    if listed.is_empty() {
        return Ok(Replayed::default());
    }
    let mut read = Vec::with_capacity(listed.len());
    for (name, text) in listed {
        let case = case::read(text).map_err(|refusal| Refusal::Case(name.to_owned(), refusal))?;
        if id(name) != Some(case.id().as_str()) {
            return Err(Refusal::Name(name.to_owned(), case.id().clone()));
        }
        read.push(case);
    }
    let set = CaseSet::new(read).map_err(Refusal::Set)?;
    let changed = |case: &CaseId, address| Refusal::Changed {
        entry: format!("{}.json", case.as_str()),
        address,
    };
    check(&set).map_err(|Changed { case, address }| changed(&case, address))?;
    let condition = memory.condition(file);
    let mut replayed = Replayed {
        cases: set.cases().len(),
        ..Replayed::default()
    };
    for case in set.cases() {
        match replay(case, version, &condition) {
            Outcome::Attempted(Some(verdict)) => replayed.lines.push(line(case.id(), verdict)),
            Outcome::Attempted(None) => {}
            Outcome::Refused(address) => return Err(changed(case.id(), address)),
            Outcome::Unreplayable(_) => replayed.unreplayable += 1,
        }
    }
    replayed.judged = replayed.lines.len();
    Ok(replayed)
}

fn failed(path: &Path) -> impl FnOnce(io::Error) -> Refusal + '_ {
    move |error| Refusal::Path(path.to_path_buf(), error.kind())
}

/// # Errors
///
/// `Refusal::Path` names the path of a failed listing or read, and [`directory`] gives every other refusal.
pub fn read_directory(
    dir: &Path,
    memory: Memory,
    version: &dyn Version,
) -> Result<Replayed, Refusal> {
    let entries = fs::read_dir(dir).map_err(failed(dir))?;
    let paths = entries.map(|entry| entry.map(|entry| entry.path()));
    listed(dir, paths, memory, version, |path| fs::read(path))
}

/// `listed` completes all reads before `version` runs.
fn listed(
    dir: &Path,
    paths: impl Iterator<Item = io::Result<PathBuf>>,
    memory: Memory,
    version: &dyn Version,
    read: impl Fn(&Path) -> io::Result<Vec<u8>>,
) -> Result<Replayed, Refusal> {
    let paths: Vec<_> = paths.collect::<io::Result<_>>().map_err(failed(dir))?;
    let mut names = Vec::with_capacity(paths.len());
    for path in &paths {
        let Some(name) = path.file_name() else {
            continue;
        };
        if let Some(name) = name.to_str() {
            names.push((name, path));
        } else if name.as_encoded_bytes().ends_with(b".json") {
            return Err(Refusal::Path(path.clone(), ErrorKind::InvalidData));
        }
    }
    let read = |path: &Path| read(path).map_err(failed(path));
    let selected = cases(names.iter().copied());
    let mut texts = Vec::with_capacity(selected.len());
    for (name, path) in selected {
        let text = String::from_utf8(read(path)?)
            .map_err(|_| Refusal::Path(path.clone(), ErrorKind::InvalidData))?;
        texts.push((name, text));
    }
    let file = match memory {
        Memory::Reset => None,
        Memory::Frozen | Memory::Updating => names
            .iter()
            .find(|(name, _)| *name == MEMORY_FILE)
            .map(|(_, path)| read(path))
            .transpose()?,
    };
    let entries: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, text.as_str()))
        .collect();
    directory(&entries, file.as_deref(), memory, version)
}

#[must_use]
fn line(case: &CaseId, verdict: Verdict) -> String {
    let (case, verdict) = (case.as_str(), verdict.word());
    format!(r#"tod-verdict {{"case": "{case}", "verdict": "{verdict}"}}"#)
}

#[must_use]
pub fn summary(dir: &Path, memory: Memory, replayed: &Replayed) -> String {
    let Replayed {
        cases,
        judged,
        unreplayable,
        ..
    } = replayed;
    let memory = memory.word();
    format!(
        "eval::replay: dir={dir:?} memory={memory} cases={cases} judged={judged} unreplayable={unreplayable}"
    )
}

/// The text of a refusal quotes each path, value, entry and address in Rust's debug form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Memory(String),
    Path(PathBuf, ErrorKind),
    Case(String, case::Refusal),
    Name(String, CaseId),
    Set(SetRefusal),
    Changed { entry: String, address: String },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Memory(value) => write!(f, "TOD_MEMORY={value:?} is no memory word"),
            Self::Path(path, kind) => write!(f, "{path:?} does not read: {kind}"),
            Self::Case(entry, refusal) => write!(f, "{entry:?} is no case: {refusal:?}"),
            Self::Name(entry, id) => write!(f, "{entry:?} holds the case {:?}", id.as_str()),
            Self::Set(refusal) => write!(f, "the cases form no set: {refusal:?}"),
            Self::Changed { entry, address } => {
                write!(f, "{entry:?} holds a changed input at {address:?}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::io::{self, ErrorKind};
    use std::path::{Path, PathBuf};

    use super::{Memory, Outcome, Refusal, Replayed, case, cases, line, listed, replay, summary};
    use crate::eval::case::{Case, CaseId, Label, Pinned, Split, Verdict};
    use crate::eval::version::{Condition, Design, Version};

    const H0: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
    const H1: &str = "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c";
    const H3: &str = "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e";
    const P1: &[u8] = b"build 41 of atlas failed: test login_times_out";

    #[derive(Default)]
    struct Counting(Cell<u32>);

    impl Version for Counting {
        fn design(&self) -> Design {
            Design::default()
        }

        fn attempt(&self, _: &Pinned, _: &Condition) -> Option<Verdict> {
            self.0.set(self.0.get() + 1);
            Some(Verdict::New)
        }
    }

    #[derive(Default)]
    struct Conditions(RefCell<Vec<Condition>>);

    impl Version for Conditions {
        fn design(&self) -> Design {
            Design::default()
        }

        fn attempt(&self, _: &Pinned, memory: &Condition) -> Option<Verdict> {
            self.0.borrow_mut().push(memory.clone());
            None
        }
    }

    fn case(inputs: &[(&str, Option<&[u8]>)]) -> Case {
        let id = CaseId::new("atlas-0001").expect("a valid id");
        let inputs = inputs
            .iter()
            .map(|(address, bytes)| ((*address).to_owned(), bytes.map(<[u8]>::to_vec)));
        let case = Case::new(
            id,
            Split::Dev,
            Label::Distinct,
            "atlas",
            inputs.collect(),
            None,
        );
        case.expect("a case")
    }

    #[test]
    fn a_refused_and_an_unreplayable_case_reach_no_version() {
        let rows = [
            (
                case(&[(H1, Some(b"build 42"))]),
                Outcome::Refused(H1.to_owned()),
            ),
            (
                case(&[(H1, Some(P1)), (H3, None)]),
                Outcome::Unreplayable(vec![H3.to_owned()]),
            ),
            (
                case(&[(H3, None), (H1, Some(P1)), (H0, None)]),
                Outcome::Unreplayable(vec![H3.to_owned(), H0.to_owned()]),
            ),
            (
                case(&[(H0, None), (H1, Some(P1)), (H3, None)]),
                Outcome::Unreplayable(vec![H0.to_owned(), H3.to_owned()]),
            ),
        ];
        assert!(H0 > H3, "the last row's addresses descend");
        for (case, outcome) in rows {
            let counting = Counting::default();
            assert_eq!(replay(&case, &counting, &Condition::Reset), outcome);
            assert_eq!(counting.0.get(), 0, "{outcome:?}");
        }
        let counting = Counting::default();
        let judged = replay(&case(&[(H1, Some(P1))]), &counting, &Condition::Reset);
        assert_eq!(
            (judged, counting.0.get()),
            (Outcome::Attempted(Some(Verdict::New)), 1)
        );
    }

    type Read<'a> = (&'a str, Result<&'a [u8], ErrorKind>);

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_case_name_is_refused_with_its_native_path() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = Path::new("cases");
        let name = OsStr::from_bytes(b"a\xff.json");
        let path = dir.join(name);
        let names = [Ok(path.clone())];
        let version = Counting::default();
        let result = listed(dir, names.into_iter(), Memory::Reset, &version, |_| {
            Ok(vec![])
        });
        assert_eq!(result, Err(Refusal::Path(path, ErrorKind::InvalidData)));
        assert_eq!(version.0.get(), 0);
    }

    #[test]
    fn the_shell_reads_the_listed_memory_file_and_refuses_each_failed_read() {
        let text = format!(
            r#"{{"v": 1, "id": "a-0", "split": "dev", "label": "distinct", "project": "atlas", "inputs": [{{"address": "{H1}", "text": "build 41 of atlas failed: test login_times_out"}}], "did": {{}}}}"#
        );
        let sound: Read = ("a-0.json", Ok(text.as_bytes()));
        let path = |name: &str| Path::new("cases").join(name);
        let refused = |name: &str, kind| Err(Refusal::Path(path(name), kind));
        let both = ["a-0.json", "memory.json"];
        let late = ["b-1.json", "a-0.json"];
        let in_id_order = vec!["a-0.json", "b-1.json"];
        let raw: &[u8] = b" \xff\r\n";
        let denied = ErrorKind::PermissionDenied;
        type Seen = (Result<usize, Refusal>, Vec<Condition>, Vec<&'static str>);
        let rows: [(&[&str], Memory, &[Read], Seen); 17] = [
            (
                &both,
                Memory::Reset,
                &[sound, ("memory.json", Err(denied))],
                (Ok(1), vec![Condition::Reset], vec!["a-0.json"]),
            ),
            (
                &["a-0.json"],
                Memory::Frozen,
                &[sound],
                (Ok(1), vec![Condition::Frozen(None)], vec!["a-0.json"]),
            ),
            (
                &["a-0.json", "MEMORY.JSON"],
                Memory::Updating,
                &[sound],
                (Ok(1), vec![Condition::Updating(None)], vec!["a-0.json"]),
            ),
            (
                &both,
                Memory::Frozen,
                &[sound, ("memory.json", Ok(b""))],
                (
                    Ok(1),
                    vec![Condition::Frozen(Some(Vec::new()))],
                    both.to_vec(),
                ),
            ),
            (
                &both,
                Memory::Updating,
                &[sound, ("memory.json", Ok(raw))],
                (
                    Ok(1),
                    vec![Condition::Updating(Some(raw.to_vec()))],
                    both.to_vec(),
                ),
            ),
            (
                &both,
                Memory::Frozen,
                &[sound, ("memory.json", Err(ErrorKind::NotFound))],
                (
                    refused("memory.json", ErrorKind::NotFound),
                    Vec::new(),
                    both.to_vec(),
                ),
            ),
            (
                &both,
                Memory::Updating,
                &[sound, ("memory.json", Err(denied))],
                (refused("memory.json", denied), Vec::new(), both.to_vec()),
            ),
            (
                &late,
                Memory::Reset,
                &[sound, ("b-1.json", Err(denied))],
                (refused("b-1.json", denied), Vec::new(), in_id_order.clone()),
            ),
            (
                &late,
                Memory::Reset,
                &[sound, ("b-1.json", Ok(&[0xff]))],
                (
                    refused("b-1.json", ErrorKind::InvalidData),
                    Vec::new(),
                    in_id_order,
                ),
            ),
            (
                &both,
                Memory::Updating,
                &[sound, ("memory.json", Ok(b""))],
                (
                    Ok(1),
                    vec![Condition::Updating(Some(Vec::new()))],
                    both.to_vec(),
                ),
            ),
            (
                &both,
                Memory::Frozen,
                &[sound, ("memory.json", Ok(raw))],
                (
                    Ok(1),
                    vec![Condition::Frozen(Some(raw.to_vec()))],
                    both.to_vec(),
                ),
            ),
            (
                &both,
                Memory::Updating,
                &[sound, ("memory.json", Err(ErrorKind::NotFound))],
                (
                    refused("memory.json", ErrorKind::NotFound),
                    Vec::new(),
                    both.to_vec(),
                ),
            ),
            (
                &both,
                Memory::Frozen,
                &[sound, ("memory.json", Err(denied))],
                (refused("memory.json", denied), Vec::new(), both.to_vec()),
            ),
            (
                &["a-0.json", "MEMORY.JSON"],
                Memory::Frozen,
                &[sound, ("MEMORY.JSON", Ok(b"[]"))],
                (Ok(1), vec![Condition::Frozen(None)], vec!["a-0.json"]),
            ),
            (
                &["a-0.json"],
                Memory::Updating,
                &[sound],
                (Ok(1), vec![Condition::Updating(None)], vec!["a-0.json"]),
            ),
            (
                &["memory.json"],
                Memory::Frozen,
                &[("memory.json", Err(denied))],
                (
                    refused("memory.json", denied),
                    Vec::new(),
                    vec!["memory.json"],
                ),
            ),
            (
                &["memory.json"],
                Memory::Updating,
                &[("memory.json", Err(ErrorKind::NotFound))],
                (
                    refused("memory.json", ErrorKind::NotFound),
                    Vec::new(),
                    vec!["memory.json"],
                ),
            ),
        ];
        for (number, (listing, memory, files, seen)) in rows.into_iter().enumerate() {
            let names = listing.iter().map(|name| Ok(path(name)));
            let reads = RefCell::new(Vec::new());
            let read = |at: &Path| {
                let (name, bytes) = files
                    .iter()
                    .find(|(name, _)| path(name) == at)
                    .expect("a read of an entry the row holds");
                reads.borrow_mut().push(*name);
                bytes.map(<[u8]>::to_vec).map_err(io::Error::from)
            };
            let conditions = Conditions::default();
            let replayed = listed(Path::new("cases"), names, memory, &conditions, read);
            let cases = replayed.map(|replayed| replayed.cases);
            assert_eq!(
                (cases, conditions.0.take(), reads.take()),
                seen,
                "row {number}"
            );
        }
        let listing = [Ok(path("a-0.json")), Err(io::Error::from(denied))];
        let conditions = Conditions::default();
        let unread = |_: &Path| Err(io::Error::from(ErrorKind::Unsupported));
        let dir = Path::new("cases");
        let replayed = listed(dir, listing.into_iter(), Memory::Reset, &conditions, unread);
        assert_eq!(replayed, Err(Refusal::Path(dir.to_path_buf(), denied)));
        assert_eq!(conditions.0.take(), Vec::new());
        for memory in [Memory::Reset, Memory::Frozen, Memory::Updating] {
            let listing = [Ok(path("a-0.json")), Err(io::Error::from(denied))];
            let reads = Cell::new(0);
            let readable = |_: &Path| {
                reads.set(reads.get() + 1);
                Ok(text.as_bytes().to_vec())
            };
            let replayed = listed(dir, listing.into_iter(), memory, &conditions, readable);
            assert_eq!(replayed, Err(Refusal::Path(dir.to_path_buf(), denied)));
            assert_eq!(
                (conditions.0.take(), reads.get()),
                (Vec::new(), 0),
                "{memory:?}"
            );
        }
        let shown = Refusal::Path(PathBuf::from("memory.json"), ErrorKind::NotFound).to_string();
        assert_eq!(shown, r#""memory.json" does not read: entity not found"#);
    }

    #[test]
    fn the_names_of_a_directory_give_its_cases_in_id_order() {
        let names = [
            "b.json",
            "memory.json",
            "c.json.bak",
            "a.json",
            "djson",
            "a-b.json",
        ];
        let names = names.map(|name| (name, ()));
        let listed: Vec<_> = cases(names).into_iter().map(|(name, ())| name).collect();
        assert_eq!(listed, ["a.json", "a-b.json", "b.json"]);
    }

    #[test]
    fn the_memory_word_reads_three_words_and_refuses_every_other_value() {
        let rows: [(Option<&[u8]>, Memory); 4] = [
            (None, Memory::Reset),
            (Some(b"reset"), Memory::Reset),
            (Some(b"frozen"), Memory::Frozen),
            (Some(b"updating"), Memory::Updating),
        ];
        for (value, memory) in rows {
            assert_eq!(Memory::of(value), Ok(memory), "{value:?}");
        }
        let refused: [(&[u8], &str); 4] = [
            (b"", ""),
            (b"Frozen", "Frozen"),
            (b"reset ", "reset "),
            (&[0x66, 0xff, 0x72], "f\u{fffd}r"),
        ];
        for (value, text) in refused {
            let refusal = Memory::of(Some(value));
            assert_eq!(refusal, Err(Refusal::Memory(text.to_owned())), "{value:?}");
        }
        let shown = Memory::of(Some(b"reset ")).map_err(|refusal| refusal.to_string());
        assert_eq!(
            shown,
            Err(r#"TOD_MEMORY="reset " is no memory word"#.to_owned())
        );
        let forged = b"x\ntod-verdict {\"case\": \"a-0\", \"verdict\": \"new\"}";
        let shown = Memory::of(Some(forged)).map_err(|refusal| refusal.to_string());
        let text = r#"TOD_MEMORY="x\ntod-verdict {\"case\": \"a-0\", \"verdict\": \"new\"}" is no memory word"#;
        assert_eq!(shown, Err(text.to_owned()));
    }

    #[test]
    fn each_text_quotes_a_line_feed_and_a_quote_in_debug_form() {
        let forged = "a\n\"b";
        let id = CaseId::new("a-0").expect("a valid id");
        let unknown = case::Refusal::Unknown(forged.to_owned());
        let rows = [
            (
                Refusal::Path(PathBuf::from(forged), ErrorKind::NotFound).to_string(),
                r#""a\n\"b" does not read: entity not found"#,
            ),
            (
                Refusal::Case(forged.to_owned(), unknown).to_string(),
                r#""a\n\"b" is no case: Unknown("a\n\"b")"#,
            ),
            (
                Refusal::Name(forged.to_owned(), id).to_string(),
                r#""a\n\"b" holds the case "a-0""#,
            ),
            (
                summary(Path::new(forged), Memory::Reset, &Replayed::default()),
                r#"eval::replay: dir="a\n\"b" memory=reset cases=0 judged=0 unreplayable=0"#,
            ),
        ];
        for (text, expected) in rows {
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn a_verdict_line_has_one_form() {
        let id = CaseId::new("dev-d0").expect("a valid id");
        let rows = [
            (
                Verdict::New,
                r#"tod-verdict {"case": "dev-d0", "verdict": "new"}"#,
            ),
            (
                Verdict::Repeat,
                r#"tod-verdict {"case": "dev-d0", "verdict": "repeat"}"#,
            ),
            (
                Verdict::Quiet,
                r#"tod-verdict {"case": "dev-d0", "verdict": "quiet"}"#,
            ),
        ];
        for (verdict, text) in rows {
            assert_eq!(line(&id, verdict), text);
        }
    }
}
