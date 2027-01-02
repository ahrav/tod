//! A recorded case holds one finding of a finished run, and a case file at `"v": 1` holds one case. The pin
//! check answers whether a version under test can run on the case's inputs.
//!
//! A case file is one JSON object whose keys are exactly `v`, `id`, `split`, `label`, `project`, `inputs` and
//! `did`; each object inside it takes only the keys of its own level. Each input's `address` is the core's
//! content hash of its bytes as 64 lowercase hex digits. `text` stores the input's bytes as a UTF-8 string, and
//! `hex` stores them as two lowercase hex digits per byte; an input holds at most one of the two keys, and an
//! input that holds its address alone is expired. `did` holds the run's stated verdict under the optional key
//! `verdict`.
//!
//! ```json
//! {"did":{},"id":"atlas-0002","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":""}],"label":"quiet","project":"atlas","split":"dev","v":1}
//! ```
//!
//! `docs/decisions/228-a-recorded-case-is-one-json-file-at-v-1.md` specifies the case-file format.
//! `docs/decisions/511-a-case-set-is-bounded-at-its-admission.md` specifies the bounds of a case set.

use serde_json::{Map, Value};
use tod_core::records::{ContentHash, ContentHasher};

use super::interval::MOST_RUNS;

const KEYS: [&str; 7] = ["v", "id", "split", "label", "project", "inputs", "did"];
const INPUT_KEYS: [&str; 3] = ["address", "text", "hex"];
const DID_KEYS: [&str; 1] = ["verdict"];

/// `Refusal` identifies the rule that a case file's text or a builder in code violated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Json,
    Library,
    /// `v` is absent, or its value differs from the integer 1.
    Version,
    /// `Object` names the part (`case`, `input` or `did`) that requires a JSON object.
    Object(&'static str),
    Unknown(String),
    Missing(&'static str),
    /// The value under the named key breaks that key's rule.
    Value(&'static str),
    /// An input holds both `text` and `hex`.
    Bytes,
}

/// Each literal defines the case-file spelling for reading and writing its variant.
macro_rules! words {
    ($name:ident { $($value:ident => $word:literal),+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($value),+
        }

        impl $name {
            /// `word` returns the variant's case-file spelling.
            #[must_use]
            pub const fn word(self) -> &'static str {
                match self {
                    $(Self::$value => $word),+
                }
            }

            pub(super) fn of(word: &str) -> Option<Self> {
                [$(Self::$value),+].into_iter().find(|value| value.word() == word)
            }
        }
    };
}

pub(super) use words;

words!(Split { Dev => "dev", Holdout => "holdout", Probe => "probe" });
words!(Label { Distinct => "distinct", Duplicate => "duplicate", Quiet => "quiet" });
words!(Verdict { New => "new", Repeat => "repeat", Quiet => "quiet" });

/// A case's id: 1 to 64 characters from `a` to `z`, `0` to `9` and `-`, the first of them a letter or a digit.
/// The grader reserves `memory` for its memory file.
///
/// Only this module and its descendants can construct `CaseId` directly:
///
/// ```compile_fail,E0603
/// let id = tod_sim::eval::case::CaseId(String::from("atlas-0001"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CaseId(String);

impl CaseId {
    /// # Errors
    ///
    /// An invalid id yields `Refusal::Value("id")`.
    pub fn new(text: &str) -> Result<Self, Refusal> {
        if name_holds(text) && text != "memory" {
            Ok(Self(text.to_owned()))
        } else {
            Err(Refusal::Value("id"))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Only this module and its descendants can write a field of a `Case`:
///
/// ```compile_fail,E0616
/// let text = r#"{"did":{},"id":"atlas-0002","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":""}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
/// let mut case = tod_sim::eval::case::read(text).expect("a case");
/// case.project = String::from("Atlas");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    id: CaseId,
    split: Split,
    label: Label,
    project: String,
    inputs: Vec<(String, Option<Vec<u8>>)>,
    verdict: Option<Verdict>,
}

impl Case {
    /// `new` checks the form of each address; [`pin`] checks the bytes against that address.
    ///
    /// # Errors
    ///
    /// `Refusal::Value("project")` where `name_holds(project)` is false, `Refusal::Value("inputs")` for an empty
    /// list, and `Refusal::Value("address")` where `address_holds` is false for an address.
    pub fn new(
        id: CaseId,
        split: Split,
        label: Label,
        project: &str,
        inputs: Vec<(String, Option<Vec<u8>>)>,
        verdict: Option<Verdict>,
    ) -> Result<Self, Refusal> {
        project_holds(project)?;
        if inputs.is_empty() {
            return Err(Refusal::Value("inputs"));
        }
        if !inputs.iter().all(|(address, _)| address_holds(address)) {
            return Err(Refusal::Value("address"));
        }
        Ok(Self {
            id,
            split,
            label,
            project: project.to_owned(),
            inputs,
            verdict,
        })
    }

    #[must_use]
    pub const fn id(&self) -> &CaseId {
        &self.id
    }

    #[must_use]
    pub const fn split(&self) -> Split {
        self.split
    }

    #[must_use]
    pub const fn label(&self) -> Label {
        self.label
    }

    #[must_use]
    pub fn project(&self) -> &str {
        &self.project
    }

    /// `addresses` yields the addresses in the order given to [`Case::new`], those whose bytes are `None`
    /// included.
    pub fn addresses(&self) -> impl Iterator<Item = &str> {
        self.inputs.iter().map(|(address, _)| address.as_str())
    }

    #[must_use]
    pub const fn verdict(&self) -> Option<Verdict> {
        self.verdict
    }
}

/// # Errors
///
/// [`Refusal::Library`] takes precedence when the linked JSON library reinterprets a private marker object.
/// Otherwise, `read` returns [`Refusal::Json`] when the library fails to represent the whole file as a `Value`.
/// Parsing includes values superseded by duplicate keys. For a parsed object, `read` checks `v` first.
pub fn read(file: &str) -> Result<Case, Refusal> {
    walk(file, |_| Ok(()), |_| Ok(()))
}

const MARKERS: [&str; 2] = [
    r#"{"$serde_json::private::Number":"1"}"#,
    r#"{"$serde_json::private::RawValue":"1"}"#,
];

fn plain() -> bool {
    let object = |marker: &&str| matches!(serde_json::from_str(marker), Ok(Value::Object(_)));
    MARKERS.iter().all(object)
}

fn walk<E: From<Refusal>>(
    file: &str,
    count: impl FnOnce(usize) -> Result<(), E>,
    mut charge: impl FnMut(usize) -> Result<(), E>,
) -> Result<Case, E> {
    if !plain() {
        return Err(Refusal::Library.into());
    }
    let value: Value = serde_json::from_str(file).map_err(|_| Refusal::Json)?;
    let Value::Object(mut top) = value else {
        return Err(Refusal::Object("case").into());
    };
    if top.get("v").and_then(Value::as_u64) != Some(1) {
        return Err(Refusal::Version.into());
    }
    closed(&top, &KEYS)?;
    let id = CaseId::new(&text(&mut top, "id")?)?;
    let split = word(&mut top, "split", Split::of)?;
    let label = word(&mut top, "label", Label::of)?;
    let project = text(&mut top, "project")?;
    project_holds(&project)?;
    let listed = list(&mut top, "inputs")?;
    count(listed.len())?;
    let mut inputs = Vec::with_capacity(listed.len());
    for value in listed {
        inputs.push(input(value, &mut charge)?);
    }
    let mut did = part(&mut top, "did", &DID_KEYS)?;
    let verdict = did
        .remove("verdict")
        .map(|value| word_of(value, "verdict", Verdict::of));
    let verdict = verdict.transpose()?;
    Ok(Case::new(id, split, label, &project, inputs, verdict)?)
}

fn object(value: Value, part: &'static str, keys: &[&str]) -> Result<Map<String, Value>, Refusal> {
    let Value::Object(map) = value else {
        return Err(Refusal::Object(part));
    };
    closed(&map, keys)?;
    Ok(map)
}

fn closed(map: &Map<String, Value>, keys: &[&str]) -> Result<(), Refusal> {
    match map.keys().find(|key| !keys.contains(&key.as_str())) {
        Some(key) => Err(Refusal::Unknown(key.clone())),
        None => Ok(()),
    }
}

fn take(map: &mut Map<String, Value>, key: &'static str) -> Result<Value, Refusal> {
    map.remove(key).ok_or(Refusal::Missing(key))
}

fn part(
    map: &mut Map<String, Value>,
    key: &'static str,
    keys: &[&str],
) -> Result<Map<String, Value>, Refusal> {
    object(take(map, key)?, key, keys)
}

fn list(map: &mut Map<String, Value>, key: &'static str) -> Result<Vec<Value>, Refusal> {
    match take(map, key)? {
        Value::Array(listed) => Ok(listed),
        _ => Err(Refusal::Value(key)),
    }
}

fn string(value: Value, key: &'static str) -> Result<String, Refusal> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(Refusal::Value(key)),
    }
}

fn text(map: &mut Map<String, Value>, key: &'static str) -> Result<String, Refusal> {
    string(take(map, key)?, key)
}

fn word_of<T>(value: Value, key: &'static str, of: fn(&str) -> Option<T>) -> Result<T, Refusal> {
    of(&string(value, key)?).ok_or(Refusal::Value(key))
}

fn word<T>(
    map: &mut Map<String, Value>,
    key: &'static str,
    of: fn(&str) -> Option<T>,
) -> Result<T, Refusal> {
    word_of(take(map, key)?, key, of)
}

fn input<E: From<Refusal>>(
    value: Value,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<(String, Option<Vec<u8>>), E> {
    let mut map = object(value, "input", &INPUT_KEYS)?;
    let address = text(&mut map, "address")?;
    if !address_holds(&address) {
        return Err(Refusal::Value("address").into());
    }
    let bytes = match (map.remove("text"), map.remove("hex")) {
        (Some(_), Some(_)) => return Err(Refusal::Bytes.into()),
        (Some(value), None) => {
            let text = string(value, "text")?;
            charge(text.len())?;
            Some(text.into_bytes())
        }
        (None, Some(value)) => {
            let digits = string(value, "hex")?;
            if !hex_holds(&digits) {
                return Err(Refusal::Value("hex").into());
            }
            charge(digits.len() / 2)?;
            Some(unhex(&digits))
        }
        (None, None) => None,
    };
    Ok((address, bytes))
}

const fn digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn hex_holds(digits: &str) -> bool {
    digits.len().is_multiple_of(2) && digits.bytes().all(|byte| digit(byte).is_some())
}

/// Callers must ensure `hex_holds(digits)` before calling `unhex`.
fn unhex(digits: &str) -> Vec<u8> {
    let nibble = |byte: u8| digit(byte).unwrap_or(0);
    let pairs = digits.as_bytes().as_chunks::<2>().0;
    pairs
        .iter()
        .map(|&[high, low]| nibble(high) << 4 | nibble(low))
        .collect()
}

fn name_holds(text: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    (1..=64).contains(&text.len()) && !text.starts_with('-') && text.bytes().all(allowed)
}

pub(crate) fn project_holds(project: &str) -> Result<(), Refusal> {
    if name_holds(project) {
        Ok(())
    } else {
        Err(Refusal::Value("project"))
    }
}

fn address_holds(address: &str) -> bool {
    address.len() == 64 && address.bytes().all(|byte| digit(byte).is_some())
}

#[must_use]
pub fn render(case: &Case) -> String {
    let inputs = case.inputs.iter().map(|(address, bytes)| {
        let mut object = Map::new();
        object.insert("address".to_owned(), Value::from(address.as_str()));
        if let Some(bytes) = bytes {
            let (key, value) = if bytes.is_ascii() {
                ("text", bytes.iter().map(|&byte| char::from(byte)).collect())
            } else {
                ("hex", hex(bytes))
            };
            object.insert(key.to_owned(), Value::from(value));
        }
        Value::Object(object)
    });
    let mut did = Map::new();
    if let Some(verdict) = case.verdict {
        did.insert("verdict".to_owned(), Value::from(verdict.word()));
    }
    let mut object = Map::new();
    object.insert("did".to_owned(), Value::Object(did));
    object.insert("id".to_owned(), Value::from(case.id.as_str()));
    object.insert("inputs".to_owned(), Value::Array(inputs.collect()));
    object.insert("label".to_owned(), Value::from(case.label.word()));
    object.insert("project".to_owned(), Value::from(case.project.as_str()));
    object.insert("split".to_owned(), Value::from(case.split.word()));
    object.insert("v".to_owned(), Value::from(1));
    Value::Object(object).to_string()
}

fn digits(bytes: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let nibbles = bytes.iter().flat_map(|&byte| [byte >> 4, byte & 0x0f]);
    nibbles.map(|nibble| b"0123456789abcdef"[usize::from(nibble)])
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    digits(bytes).map(char::from).collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Pin {
    Replayable(Pinned),
    Refused(String),
    Unreplayable(Vec<String>),
}

/// [`pin`] preserves `case.inputs` order in `Pinned`. The tuple constructor is private to this module:
///
/// ```compile_fail,E0603
/// let pinned = tod_sim::eval::case::Pinned(vec![b"build".to_vec()]);
/// ```
///
/// [`pin`] returns `Pin::Replayable(pinned)` for a replayable case:
///
/// ```
/// use tod_sim::eval::case::{Pin, Pinned, pin, read};
///
/// let text = r#"{"did":{},"id":"atlas-0002","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":""}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
/// let case = read(text).expect("a case");
/// let Pin::Replayable(pinned) = pin(&case) else { panic!("a replayable case") };
/// let inputs: &[Vec<u8>] = Pinned::inputs(&pinned);
/// assert_eq!(inputs, [Vec::<u8>::new()]);
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct Pinned(Vec<Vec<u8>>);

impl Pinned {
    #[must_use]
    pub fn inputs(&self) -> &[Vec<u8>] {
        &self.0
    }
}

#[must_use]
pub fn pin(case: &Case) -> Pin {
    let mut expired = Vec::new();
    for (address, bytes) in &case.inputs {
        match bytes {
            Some(bytes) if !digits(ContentHash::of(bytes).as_bytes()).eq(address.bytes()) => {
                return Pin::Refused(address.clone());
            }
            Some(_) => {}
            None => expired.push(address.clone()),
        }
    }
    if expired.is_empty() {
        let mut pinned = Vec::with_capacity(case.inputs.len());
        pinned.extend(case.inputs.iter().filter_map(|(_, bytes)| bytes.clone()));
        Pin::Replayable(Pinned(pinned))
    } else {
        Pin::Unreplayable(expired)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetRefusal {
    Empty,
    Twice(CaseId),
    /// The set holds `found` cases, more than `most`.
    Cases {
        found: u64,
        most: u64,
    },
    /// The set holds `found` inputs, more than `most`.
    Inputs {
        found: u64,
        most: u64,
    },
    /// The set's inputs hold `found` bytes, more than `most`.
    Bytes {
        found: u64,
        most: u64,
    },
}

/// A set admits at most [`MOST_CASES`] cases.
pub const MOST_CASES: u64 = MOST_RUNS;

/// A set admits at most [`MOST_INPUTS`] inputs over its cases, and an input with no bytes counts as one.
pub const MOST_INPUTS: u64 = 4_000_000;

/// A set admits at most [`MOST_BYTES`] bytes over its inputs.
pub const MOST_BYTES: u64 = 1 << 30;

const BOUNDS: [u64; 3] = [MOST_CASES, MOST_INPUTS, MOST_BYTES];

const _: () = assert!(
    MOST_CASES <= MOST_INPUTS,
    "the bound on inputs is below one input a case"
);

/// Only this module and its descendants can construct `CaseSet` directly:
///
/// ```compile_fail,E0603
/// let set = tod_sim::eval::case::CaseSet(Vec::new());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseSet(Vec<Case>);

impl CaseSet {
    /// # Errors
    ///
    /// `new` returns `SetRefusal::Cases` for more than [`MOST_CASES`] cases, then `SetRefusal::Inputs` for more
    /// than [`MOST_INPUTS`] inputs, then `SetRefusal::Bytes` for more than [`MOST_BYTES`] bytes. A set within the
    /// three bounds yields `SetRefusal::Twice` for a repeated id and `SetRefusal::Empty` for no cases.
    pub fn new(cases: Vec<Case>) -> Result<Self, SetRefusal> {
        admit(cases, BOUNDS)
    }

    #[must_use]
    pub fn cases(&self) -> &[Case] {
        &self.0
    }

    #[must_use]
    pub fn digest(&self) -> ContentHash {
        let mut hasher = ContentHasher::default();
        for case in &self.0 {
            hasher.update(render(case).as_bytes());
            hasher.update(b"\n");
        }
        hasher.finish()
    }
}

fn admit(mut cases: Vec<Case>, bounds: [u64; 3]) -> Result<CaseSet, SetRefusal> {
    let [most_cases, most_inputs, most_bytes] = bounds;
    let (found, most) = (cases.len() as u64, most_cases);
    if found > most {
        return Err(SetRefusal::Cases { found, most });
    }
    let inputs = || cases.iter().flat_map(|case| &case.inputs);
    let (found, most) = (inputs().count() as u64, most_inputs);
    if found > most {
        return Err(SetRefusal::Inputs { found, most });
    }
    let sizes = inputs().map(|(_, bytes)| bytes.as_ref().map_or(0, Vec::len) as u64);
    let (found, most) = (sizes.sum::<u64>(), most_bytes);
    if found > most {
        return Err(SetRefusal::Bytes { found, most });
    }
    cases.sort_unstable_by(|one, other| one.id.cmp(&other.id));
    if let Some(pair) = cases.windows(2).find(|pair| pair[0].id == pair[1].id) {
        return Err(SetRefusal::Twice(pair[0].id.clone()));
    }
    if cases.is_empty() {
        Err(SetRefusal::Empty)
    } else {
        Ok(CaseSet(cases))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub text: usize,
    pub inputs: usize,
    pub bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oversize {
    Text,
    Inputs,
    Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bounded {
    Oversize(Oversize),
    Refusal(Refusal),
}

impl From<Refusal> for Bounded {
    fn from(refusal: Refusal) -> Self {
        Self::Refusal(refusal)
    }
}

impl Limits {
    /// `count` returns `self.bytes`, the budget that [`Limits::charge`] then takes each input's bytes from.
    pub fn count(&self, inputs: usize) -> Result<usize, Oversize> {
        (inputs <= self.inputs)
            .then_some(self.bytes)
            .ok_or(Oversize::Inputs)
    }

    pub fn charge(left: usize, size: usize) -> Result<usize, Oversize> {
        left.checked_sub(size).ok_or(Oversize::Bytes)
    }

    /// `read` returns `Bounded::Oversize(Oversize::Text)` before parsing when `file.len() > self.text`.
    pub fn read(&self, file: &str) -> Result<Case, Bounded> {
        if file.len() > self.text {
            return Err(Bounded::Oversize(Oversize::Text));
        }
        let mut left = self.bytes;
        let count = |inputs| self.count(inputs).map(drop).map_err(Bounded::Oversize);
        let charge = |size| {
            left = Self::charge(left, size).map_err(Bounded::Oversize)?;
            Ok(())
        };
        walk(file, count, charge)
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::ContentHasher;

    use super::{
        BOUNDS, Bounded, Case, CaseId, CaseSet, Label, Limits, MOST_RUNS, Oversize, Pin, Pinned,
        Refusal, SetRefusal, Split, Verdict, admit, pin, read, render,
    };

    const H0: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
    const H1: &str = "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c";
    const H2: &str = "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383";
    const H3: &str = "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e";
    const H4: &str = "fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c";
    const P1: &[u8] = b"build 41 of atlas failed: test login_times_out";
    const P2: &[u8] = &[0xff, 0x00, 0x62, 0x75, 0x69, 0x6c, 0x64];
    const P3: &[u8] = b"nightly run of cedar: test export_csv fails";
    const P4: &[u8] = &[
        0x63, 0x61, 0x66, 0xc3, 0xa9, 0x20, 0x62, 0x75, 0x69, 0x6c, 0x64, 0x20, 0xf0, 0x9f, 0x98,
        0x80,
    ];
    const A: &str = r#"{"did":{"verdict":"new"},"id":"atlas-0001","inputs":[{"address":"16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c","text":"build 41 of atlas failed: test login_times_out"},{"address":"aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383","hex":"ff006275696c64"}],"label":"distinct","project":"atlas","split":"dev","v":1}"#;
    const B: &str = r#"{"did":{"verdict":"repeat"},"id":"cedar-0007","inputs":[{"address":"830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e","text":"nightly run of cedar: test export_csv fails"},{"address":"fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c"}],"label":"duplicate","project":"cedar","split":"holdout","v":1}"#;
    const C: &str = r#"{"did":{},"id":"atlas-0002","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":""}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
    const A_INPUTS: &str = r#"[{"address":"16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c","text":"build 41 of atlas failed: test login_times_out"},{"address":"aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383","hex":"ff006275696c64"}]"#;

    fn id(text: &str) -> CaseId {
        CaseId::new(text).expect("a valid id")
    }

    type About = (&'static str, Split, Label, &'static str);

    const ABOUT_A: About = ("atlas-0001", Split::Dev, Label::Distinct, "atlas");
    const ABOUT_B: About = ("cedar-0007", Split::Holdout, Label::Duplicate, "cedar");
    const ABOUT_C: About = ("atlas-0002", Split::Dev, Label::Quiet, "atlas");

    fn build(
        about: About,
        listed: &[(&str, Option<&[u8]>)],
        verdict: Option<Verdict>,
    ) -> Result<Case, Refusal> {
        let (name, split, label, project) = about;
        let listed = listed
            .iter()
            .map(|(address, bytes)| ((*address).to_owned(), bytes.map(<[u8]>::to_vec)));
        Case::new(id(name), split, label, project, listed.collect(), verdict)
    }

    fn example_a() -> Case {
        build(
            ABOUT_A,
            &[(H1, Some(P1)), (H2, Some(P2))],
            Some(Verdict::New),
        )
        .expect("A")
    }

    fn example_b() -> Case {
        build(
            ABOUT_B,
            &[(H3, Some(P3)), (H4, None)],
            Some(Verdict::Repeat),
        )
        .expect("B")
    }

    fn example_c() -> Case {
        build(ABOUT_C, &[(H0, Some(&[]))], None).expect("C")
    }

    #[track_caller]
    fn edit(from: &str, to: &str) -> String {
        assert_eq!(A.matches(from).count(), 1, "A holds {from:?} once");
        A.replacen(from, to, 1)
    }

    #[track_caller]
    fn with_input(input: &str) -> String {
        let written = format!(r#"{{"address":"{H0}","text":""}}"#);
        assert_eq!(C.matches(&written).count(), 1, "C holds its input once");
        C.replacen(&written, input, 1)
    }

    #[test]
    fn the_reader_refuses_each_one_edit_variant_of_a_by_its_rule() {
        let input_two = format!(r#"{{"address":"{H2}","hex":"ff006275696c64"}}"#);
        let long_id = "a".repeat(65);
        let rows: Vec<(String, Refusal)> = vec![
            ("{".to_owned(), Refusal::Json),
            (format!("[{A}]"), Refusal::Object("case")),
            (
                edit(&input_two, &format!(r#"["{H2}","ff006275696c64"]"#)),
                Refusal::Object("input"),
            ),
            (edit(r#","v":1}"#, "}"), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":1.0}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":2}"#), Refusal::Version),
            (
                edit(r#""v":1}"#, r#""state":"open","v":2}"#),
                Refusal::Version,
            ),
            (
                edit(r#""project":"atlas","#, ""),
                Refusal::Missing("project"),
            ),
            (
                edit(r#""did":{"verdict":"new"},"#, ""),
                Refusal::Missing("did"),
            ),
            (
                edit(r#""v":1}"#, r#""state":"open","v":1}"#),
                Refusal::Unknown("state".to_owned()),
            ),
            (
                edit(
                    r#""hex":"ff006275696c64""#,
                    r#""hex":"ff006275696c64","txt":"""#,
                ),
                Refusal::Unknown("txt".to_owned()),
            ),
            (
                edit(r#""did":{"verdict":"new"}"#, r#""did":{"effects":[]}"#),
                Refusal::Unknown("effects".to_owned()),
            ),
            (
                edit(
                    &format!(
                        "\"text\":\"{}\"",
                        "build 41 of atlas failed: test login_times_out"
                    ),
                    r#""text":null"#,
                ),
                Refusal::Value("text"),
            ),
            (
                edit(r#""split":"dev""#, r#""split":"test""#),
                Refusal::Value("split"),
            ),
            (
                edit(r#""label":"distinct""#, r#""label":"new""#),
                Refusal::Value("label"),
            ),
            (edit("atlas-0001", "memory"), Refusal::Value("id")),
            (edit("atlas-0001", "../x"), Refusal::Value("id")),
            (edit("atlas-0001", r#"a\"b"#), Refusal::Value("id")),
            (edit("atlas-0001", r"a\\b"), Refusal::Value("id")),
            (edit("atlas-0001", "-atlas-0001"), Refusal::Value("id")),
            (edit("atlas-0001", &long_id), Refusal::Value("id")),
            (
                edit(r#""project":"atlas""#, r#""project":"Atlas""#),
                Refusal::Value("project"),
            ),
            (edit(A_INPUTS, "[]"), Refusal::Value("inputs")),
            (
                edit(r#""verdict":"new""#, r#""verdict":"maybe""#),
                Refusal::Value("verdict"),
            ),
            (edit(H1, &H1.to_uppercase()), Refusal::Value("address")),
            (edit(H1, &H1[..63]), Refusal::Value("address")),
            (edit(H1, &H1[..62]), Refusal::Value("address")),
            (edit(H1, &format!("{H1}00")), Refusal::Value("address")),
            (edit(H1, ""), Refusal::Value("address")),
            (
                edit(H1, &H1.replacen('1', "g", 1)),
                Refusal::Value("address"),
            ),
            (
                edit(&format!(r#""address":"{H1}""#), r#""address":7"#),
                Refusal::Value("address"),
            ),
            (
                edit(r#""id":"atlas-0001""#, r#""id":7"#),
                Refusal::Value("id"),
            ),
            (
                edit(r#""id":"atlas-0001""#, r#""id":"""#),
                Refusal::Value("id"),
            ),
            (
                edit(r#""project":"atlas""#, r#""project":7"#),
                Refusal::Value("project"),
            ),
            (
                edit(r#""project":"atlas""#, r#""project":"""#),
                Refusal::Value("project"),
            ),
            (
                edit(r#""did":{"verdict":"new"}"#, r#""did":null"#),
                Refusal::Object("did"),
            ),
            (
                edit(r#""did":{"verdict":"new"}"#, r#""did":[]"#),
                Refusal::Object("did"),
            ),
            (
                edit(r#""verdict":"new""#, r#""verdict":null"#),
                Refusal::Value("verdict"),
            ),
            (
                edit(r#""v":1}"#, r#""v":{"$serde_json::private::Number":"1"}}"#),
                Refusal::Version,
            ),
            (
                edit(
                    r#""v":1}"#,
                    r#""v":{"$serde_json::private::RawValue":"1"}}"#,
                ),
                Refusal::Version,
            ),
            (
                edit(
                    r#""label":"distinct""#,
                    r#""label":1e400,"label":"distinct""#,
                ),
                Refusal::Json,
            ),
            (edit(r#""v":1}"#, r#""state":1e400,"v":2}"#), Refusal::Json),
            (
                edit(
                    r#""label":"distinct""#,
                    r#""label":"\ud800","label":"distinct""#,
                ),
                Refusal::Json,
            ),
            (
                edit(
                    r#""label":"distinct""#,
                    &format!(
                        r#""label":{}{},"label":"distinct""#,
                        "[".repeat(127),
                        "]".repeat(127)
                    ),
                ),
                Refusal::Json,
            ),
            (
                edit(r#""label":"distinct""#, r#""label":NaN,"label":"distinct""#),
                Refusal::Json,
            ),
            (
                edit(
                    r#""label":"distinct""#,
                    r#""label":-Infinity,"label":"distinct""#,
                ),
                Refusal::Json,
            ),
            (edit(A_INPUTS, "null"), Refusal::Value("inputs")),
            (edit(A_INPUTS, r#"{"inputs":[]}"#), Refusal::Value("inputs")),
            (
                edit(
                    A_INPUTS,
                    &format!(r#"{{"address":"{H2}","hex":"ff006275696c64"}}"#),
                ),
                Refusal::Value("inputs"),
            ),
            (
                edit(&format!(r#""inputs":{A_INPUTS},"#), ""),
                Refusal::Missing("inputs"),
            ),
            (
                edit(&format!(r#""address":"{H1}","#), ""),
                Refusal::Missing("address"),
            ),
            (edit(r#""v":1}"#, r#""v":"1"}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":1e0}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":-0}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":-1}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":4294967297}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":true}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":null}"#), Refusal::Version),
            (edit(r#""v":1}"#, r#""v":[1]}"#), Refusal::Version),
            (edit("atlas-0001", "atlas_0001"), Refusal::Value("id")),
            (edit("atlas-0001", "atlas 0001"), Refusal::Value("id")),
            (edit("atlas-0001", "Atlas-0001"), Refusal::Value("id")),
            (edit("atlas-0001", r"caf\u00e9"), Refusal::Value("id")),
            (edit(r#""id":"atlas-0001","#, ""), Refusal::Missing("id")),
            (edit(r#""split":"dev","#, ""), Refusal::Missing("split")),
            (
                edit(r#""label":"distinct","#, ""),
                Refusal::Missing("label"),
            ),
            (
                edit(r#""split":"dev""#, r#""split":"Dev""#),
                Refusal::Value("split"),
            ),
            (
                edit(r#""split":"dev""#, r#""split":"dev ""#),
                Refusal::Value("split"),
            ),
            (
                edit(r#""label":"distinct""#, r#""label":"Distinct""#),
                Refusal::Value("label"),
            ),
            (
                edit(r#""label":"distinct""#, r#""label":" distinct""#),
                Refusal::Value("label"),
            ),
            (
                edit(r#""verdict":"new""#, r#""verdict":"New""#),
                Refusal::Value("verdict"),
            ),
            (
                edit(r#""verdict":"new""#, r#""verdict":"new ""#),
                Refusal::Value("verdict"),
            ),
        ];
        for (text, refusal) in rows {
            assert_eq!(read(&text), Err(refusal), "{text}");
        }
    }

    #[test]
    fn the_reader_names_the_first_broken_rule_in_its_order() {
        let unknown = (r#""v":1}"#, r#""state":"open","v":1}"#);
        let id = ("atlas-0001", "Atlas-0001");
        let split = (r#""split":"dev""#, r#""split":"test""#);
        let label = (r#""label":"distinct""#, r#""label":"new""#);
        let project = (r#""project":"atlas""#, r#""project":"Atlas""#);
        let verdict = (r#""verdict":"new""#, r#""verdict":"maybe""#);
        let no_list = (A_INPUTS, "null");
        let no_input = (A_INPUTS, "[]");
        let first_address = (H1, &H1[..63]);
        let second_address = (H2, &H2[..63]);
        let hex = r#""hex":"ff006275696c64""#;
        let second_hex = (hex, r#""hex":"6G""#);
        let second_both = (hex, r#""hex":"ff006275696c64","text":"""#);
        let second_key = (hex, r#""hex":"ff006275696c64","txt":"""#);
        let rows = [
            ([unknown, id], Refusal::Unknown("state".to_owned())),
            ([id, split], Refusal::Value("id")),
            ([id, project], Refusal::Value("id")),
            ([split, label], Refusal::Value("split")),
            ([label, project], Refusal::Value("label")),
            ([project, no_list], Refusal::Value("project")),
            ([no_list, verdict], Refusal::Value("inputs")),
            ([first_address, second_hex], Refusal::Value("address")),
            (
                [second_address, second_key],
                Refusal::Unknown("txt".to_owned()),
            ),
            ([second_address, second_both], Refusal::Value("address")),
            ([second_hex, verdict], Refusal::Value("hex")),
            ([no_input, verdict], Refusal::Value("verdict")),
        ];
        for ([one, two], refusal) in rows {
            let text = edit(one.0, one.1);
            assert_eq!(text.matches(two.0).count(), 1, "{:?} once", two.0);
            let text = text.replacen(two.0, two.1, 1);
            assert_eq!(read(&text), Err(refusal), "{text}");
        }
    }

    #[test]
    fn the_reader_takes_an_empty_did_and_the_edge_names() {
        let quiet = read(&edit(r#""did":{"verdict":"new"}"#, r#""did":{}"#));
        assert_eq!(quiet.map(|case| case.verdict()), Ok(None));
        let long_id = "a".repeat(64);
        for name in ["0", "a--b", long_id.as_str()] {
            let case = read(&edit("atlas-0001", name)).expect("a valid id");
            assert_eq!(case.id().as_str(), name);
        }
        let project = read(&edit(r#""project":"atlas""#, r#""project":"memory""#));
        assert_eq!(
            project.map(|case| case.project().to_owned()),
            Ok("memory".to_owned())
        );
        assert_eq!(read(A), Ok(example_a()));
        let stated = |text| read(text).map(|case| case.verdict());
        assert_eq!(stated(A), Ok(Some(Verdict::New)));
        assert_eq!(stated(B), Ok(Some(Verdict::Repeat)));
        let quiet_written = edit(r#""verdict":"new""#, r#""verdict":"quiet""#);
        let quiet = read(&quiet_written).expect("A with the verdict quiet");
        assert_eq!(quiet.verdict(), Some(Verdict::Quiet));
        assert_eq!(quiet.label(), Label::Distinct);
        assert_eq!(render(&quiet), quiet_written);
        let deep = format!(
            r#""label":{}{},"label":"distinct""#,
            "[".repeat(126),
            "]".repeat(126)
        );
        let deep = read(&edit(r#""label":"distinct""#, &deep));
        assert_eq!(deep, Ok(example_a()), "127 levels with the case's object");
        let p1_hex = r#""hex":"6275696c64203431206f662061746c6173206661696c65643a2074657374206c6f67696e5f74696d65735f6f7574""#;
        let alias = edit(
            r#""text":"build 41 of atlas failed: test login_times_out""#,
            p1_hex,
        );
        let alias = read(&alias).expect("A with P1 under hex");
        assert_eq!(alias, example_a());
        assert_eq!(render(&alias), A);
        let probe_written = edit(r#""split":"dev""#, r#""split":"probe""#);
        let probe = read(&probe_written).expect("A in the split probe");
        assert_eq!(probe.split(), Split::Probe);
        assert_eq!(render(&probe), probe_written);
    }

    #[test]
    fn an_input_carries_its_bytes_under_at_most_one_key() {
        let replayable = |bytes: &[&[u8]]| {
            Ok(Pin::Replayable(Pinned(
                bytes.iter().map(|b| b.to_vec()).collect(),
            )))
        };
        let rows: Vec<(String, Result<Pin, Refusal>)> = vec![
            (
                format!(r#"{{"address":"{H0}","text":""}}"#),
                replayable(&[b""]),
            ),
            (
                format!(r#"{{"address":"{H0}","hex":""}}"#),
                replayable(&[b""]),
            ),
            (
                format!(r#"{{"address":"{H1}","text":""}}"#),
                Ok(Pin::Refused(H1.to_owned())),
            ),
            (
                format!(r#"{{"address":"{H1}","hex":""}}"#),
                Ok(Pin::Refused(H1.to_owned())),
            ),
            (
                format!(
                    r#"{{"address":"{H1}","text":"build 41 of atlas failed: test login_times_out"}}"#
                ),
                replayable(&[P1]),
            ),
            (
                format!(r#"{{"address":"{H2}","hex":"ff006275696c64"}}"#),
                replayable(&[P2]),
            ),
            (
                format!(r#"{{"address":"{H0}"}}"#),
                Ok(Pin::Unreplayable(vec![H0.to_owned()])),
            ),
            (
                format!(r#"{{"address":"{H1}","hex":"6162","text":"ab"}}"#),
                Err(Refusal::Bytes),
            ),
            (
                format!(r#"{{"address":"{H0}","hex":"","text":""}}"#),
                Err(Refusal::Bytes),
            ),
            (
                format!(r#"{{"address":"{H1}","hex":"6162","text":null}}"#),
                Err(Refusal::Bytes),
            ),
            (
                format!(r#"{{"address":"{H1}","text":null}}"#),
                Err(Refusal::Value("text")),
            ),
            (
                format!(r#"{{"address":"{H1}","hex":null}}"#),
                Err(Refusal::Value("hex")),
            ),
            (
                format!(r#"{{"address":"{H1}","hex":"FF"}}"#),
                Err(Refusal::Value("hex")),
            ),
            (
                format!(r#"{{"address":"{H1}","hex":"616"}}"#),
                Err(Refusal::Value("hex")),
            ),
            (
                format!(r#"{{"address":"{H1}","hex":"6G"}}"#),
                Err(Refusal::Value("hex")),
            ),
        ];
        for (input, answer) in rows {
            let text = with_input(&input);
            assert_eq!(read(&text).map(|case| pin(&case)), answer, "{text}");
        }
    }

    #[test]
    fn the_writer_gives_the_written_forms_and_each_case_reads_back() {
        let h4 = build(
            ABOUT_B,
            &[(H3, Some(P3)), (H4, Some(P4))],
            Some(Verdict::Repeat),
        );
        let h4 = h4.expect("B with its second input's bytes");
        let h4_written = r#"{"did":{"verdict":"repeat"},"id":"cedar-0007","inputs":[{"address":"830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e","text":"nightly run of cedar: test export_csv fails"},{"address":"fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c","hex":"636166c3a9206275696c6420f09f9880"}],"label":"duplicate","project":"cedar","split":"holdout","v":1}"#;
        let escaped = with_input(&format!(
            r#"{{"address":"{H4}","text":"caf\u00e9 build \ud83d\ude00"}}"#
        ));
        let escaped = read(&escaped).expect("the escaped text under H4");
        let controls: &[u8] = b"a\n\"\\\t\0\x08\x0c\r\x1f\x7f";
        let controls = build(ABOUT_C, &[(H0, Some(controls))], None).expect("the control bytes");
        let controls_written = format!(
            r#"{{"did":{{}},"id":"atlas-0002","inputs":[{{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":"a\n\"\\\t\u0000\b\f\r\u001f{}"}}],"label":"quiet","project":"atlas","split":"dev","v":1}}"#,
            '\x7f'
        );
        let spaced: &[u8] = b" \t build 41 \n";
        let spaced = build(ABOUT_C, &[(H0, Some(spaced))], None).expect("white space at both ends");
        let spaced_written = r#"{"did":{},"id":"atlas-0002","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":" \t build 41 \n"}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
        let edge =
            build(ABOUT_C, &[(H0, Some(&[0x80]))], None).expect("the first byte beyond ASCII");
        let edge_written = r#"{"did":{},"id":"atlas-0002","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","hex":"80"}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
        let rows = [
            (example_a(), A),
            (example_b(), B),
            (example_c(), C),
            (h4, h4_written),
            (controls, controls_written.as_str()),
            (spaced, spaced_written),
            (edge, edge_written),
        ];
        for (case, written) in rows {
            assert_eq!(render(&case), written);
            assert_eq!(read(&render(&case)), Ok(case));
        }
        assert_eq!(read(&render(&escaped)), Ok(escaped.clone()));
        let escaped_written = r#"{"did":{},"id":"atlas-0002","inputs":[{"address":"fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c","hex":"636166c3a9206275696c6420f09f9880"}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
        assert_eq!(render(&escaped), escaped_written);
        let empty_hex = with_input(&format!(r#"{{"address":"{H0}","hex":""}}"#));
        let empty_hex = read(&empty_hex).expect("C with its bytes under hex");
        assert_eq!(empty_hex, example_c());
        assert_eq!(render(&empty_hex), C);
    }

    #[test]
    fn a_key_written_twice_reads_by_its_last_value() {
        let twice = edit(
            r#""label":"distinct""#,
            r#""label":"quiet","label":"distinct""#,
        );
        assert_eq!(read(&twice), Ok(example_a()));
    }

    #[test]
    fn the_digest_hashes_the_written_forms_in_the_order_of_the_ids() {
        let digest = "bc0e372bdaf36217fe9220a88f8bf7f7a29d2e7a5b10642089abf696f6ae2d43";
        for cases in [
            vec![example_a(), example_b()],
            vec![example_b(), example_a()],
        ] {
            let set = CaseSet::new(cases).expect("two ids");
            assert_eq!(super::hex(set.digest().as_bytes()), digest);
        }
        let p1_hex = r#""hex":"6275696c64203431206f662061746c6173206661696c65643a2074657374206c6f67696e5f74696d65735f6f7574""#;
        let alias = edit(
            r#""text":"build 41 of atlas failed: test login_times_out""#,
            p1_hex,
        );
        let alias = read(&alias).expect("A with P1 under hex");
        let set = CaseSet::new(vec![alias, example_b()]).expect("two ids");
        assert_eq!(super::hex(set.digest().as_bytes()), digest);
        let empty = &[(H0, Some(&[][..]))];
        let a = build(("a", Split::Dev, Label::Quiet, "atlas"), empty, None).expect("a");
        let a_b = build(
            ("a-b", Split::Dev, Label::Quiet, "atlas"),
            empty,
            Some(Verdict::Quiet),
        )
        .expect("a-b");
        let a0 = build(("a0", Split::Dev, Label::Quiet, "atlas"), empty, None).expect("a0");
        let a_written = r#"{"did":{},"id":"a","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":""}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
        let a_b_written = r#"{"did":{"verdict":"quiet"},"id":"a-b","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":""}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
        let a0_written = r#"{"did":{},"id":"a0","inputs":[{"address":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","text":""}],"label":"quiet","project":"atlas","split":"dev","v":1}"#;
        let hashed = |pieces: &[&str]| {
            let mut hasher = ContentHasher::default();
            pieces
                .iter()
                .for_each(|piece| hasher.update(piece.as_bytes()));
            hasher.finish()
        };
        let set = CaseSet::new(vec![a_b.clone(), a]).map(|set| set.digest());
        assert_eq!(set, Ok(hashed(&[a_written, "\n", a_b_written, "\n"])));
        let set = CaseSet::new(vec![a0, a_b]).map(|set| set.digest());
        assert_eq!(set, Ok(hashed(&[a_b_written, "\n", a0_written, "\n"])));
    }

    #[test]
    fn a_set_gives_its_cases_in_the_order_of_the_ids_bytes() {
        let empty = &[(H0, Some(&[][..]))];
        let a_b = build(("a-b", Split::Dev, Label::Quiet, "atlas"), empty, None).expect("a-b");
        let a0 = build(("a0", Split::Dev, Label::Quiet, "atlas"), empty, None).expect("a0");
        let set = CaseSet::new(vec![a0, a_b]).expect("two ids");
        let ids: Vec<&str> = set.cases().iter().map(|case| case.id().as_str()).collect();
        assert_eq!(ids, ["a-b", "a0"]);
        let one = CaseSet::new(vec![example_c()]).expect("one case");
        assert_eq!(one.cases(), [example_c()]);
    }

    #[test]
    fn the_admission_takes_a_set_at_each_bound_and_names_the_first_bound_passed() {
        let held = |name, inputs: &[Option<&[u8]>]| {
            let inputs: Vec<_> = inputs.iter().map(|bytes| (H0, *bytes)).collect();
            build((name, Split::Dev, Label::Quiet, "atlas"), &inputs, None).expect("a case")
        };
        let admitted = |cases| admit(cases, [2, 3, 4]).map(|set| set.cases().len());
        let (two, three): (&[u8], &[u8]) = (b"ab", b"cde");
        let first = held("a", &[Some(two), None]);
        let at_each_bound = vec![first.clone(), held("b", &[Some(two)])];
        assert_eq!(admitted(at_each_bound), Ok(2));
        let cases = vec![first.clone(), held("a", &[Some(three)]), held("b", &[None])];
        let refusal = SetRefusal::Cases { found: 3, most: 2 };
        assert_eq!(admitted(cases), Err(refusal));
        let cases = vec![first, held("a", &[Some(three), None])];
        let refusal = SetRefusal::Inputs { found: 4, most: 3 };
        assert_eq!(admitted(cases), Err(refusal));
        let refusal = SetRefusal::Bytes { found: 5, most: 4 };
        let cases = vec![held("a", &[Some(two), Some(three)]), held("a", &[None])];
        assert_eq!(admitted(cases), Err(refusal.clone()));
        let cases = vec![held("a", &[None, Some(two)]), held("a", &[Some(three)])];
        assert_eq!(admitted(cases), Err(refusal));
    }

    #[test]
    fn the_bounds_of_a_set_are_the_most_runs_four_million_inputs_and_two_to_the_30_bytes() {
        assert_eq!(BOUNDS, [MOST_RUNS, 4_000_000, 1 << 30]);
    }

    #[test]
    fn new_names_cases_at_one_blank_case_past_the_most_and_inputs_at_one_blank_input_past_it() {
        let blank = |inputs: usize| Case {
            id: CaseId(String::new()),
            split: Split::Dev,
            label: Label::Quiet,
            project: String::new(),
            inputs: vec![(String::new(), None); inputs],
            verdict: None,
        };
        let most = |bound: u64| usize::try_from(bound).expect("a count");
        let (cases, inputs) = (most(super::MOST_CASES), most(super::MOST_INPUTS));
        let twice = Err(SetRefusal::Twice(CaseId(String::new())));
        let count = |set: Vec<Case>| CaseSet::new(set).map(|set| set.cases().len());
        assert_eq!(count(vec![blank(0); cases]), twice);
        let refusal = SetRefusal::Cases {
            found: 1_000_001,
            most: 1_000_000,
        };
        assert_eq!(count(vec![blank(0); cases + 1]), Err(refusal));
        assert_eq!(count(vec![blank(inputs)]), Ok(1));
        let refusal = SetRefusal::Inputs {
            found: 4_000_001,
            most: 4_000_000,
        };
        assert_eq!(count(vec![blank(inputs + 1)]), Err(refusal));
    }

    #[test]
    fn a_set_at_the_most_bytes_is_admitted_and_one_byte_more_is_refused() {
        let sized = |name, size| {
            let inputs = vec![(H0.to_owned(), Some(vec![0; size]))];
            let case = Case::new(id(name), Split::Dev, Label::Quiet, "atlas", inputs, None);
            case.expect("a case")
        };
        let count = |cases| CaseSet::new(cases).map(|set| set.cases().len());
        let most = 1 << 30;
        assert_eq!(count(vec![sized("a", most)]), Ok(1));
        let over = count(vec![sized("a", most), sized("b", 1)]);
        let (found, most) = (1_073_741_825, 1_073_741_824);
        assert_eq!(over, Err(SetRefusal::Bytes { found, most }));
    }

    #[test]
    fn the_admission_names_the_cases_bound_where_one_later_bound_is_passed_beside_it() {
        let held = |name, inputs: &[Option<&[u8]>]| {
            let inputs: Vec<_> = inputs.iter().map(|bytes| (H0, *bytes)).collect();
            build((name, Split::Dev, Label::Quiet, "atlas"), &inputs, None).expect("a case")
        };
        let admitted = |cases| admit(cases, [2, 3, 4]).map(|set| set.cases().len());
        let (two, three): (&[u8], &[u8]) = (b"ab", b"cde");
        let last = held("c", &[None]);
        let past_bytes = vec![
            held("a", &[Some(two)]),
            held("b", &[Some(three)]),
            last.clone(),
        ];
        let refusal = SetRefusal::Cases { found: 3, most: 2 };
        assert_eq!(admitted(past_bytes), Err(refusal.clone()));
        let past_inputs = vec![held("a", &[Some(two), None]), held("b", &[Some(two)]), last];
        assert_eq!(admitted(past_inputs), Err(refusal));
    }

    #[test]
    fn the_limits_count_each_input_and_charge_its_bytes_at_their_figures() {
        let limits = Limits {
            text: usize::MAX,
            inputs: 2,
            bytes: 2 * P1.len(),
        };
        assert_eq!(limits.count(2), Ok(2 * P1.len()));
        assert_eq!(limits.count(3), Err(Oversize::Inputs));
        assert_eq!(Limits::charge(P1.len(), P1.len()), Ok(0));
        assert_eq!(Limits::charge(P1.len() - 1, P1.len()), Err(Oversize::Bytes));
        let input = format!(
            r#"{{"address":"{H1}","text":"build 41 of atlas failed: test login_times_out"}}"#
        );
        let twice = edit(A_INPUTS, &format!("[{input},{input}]"));
        let read_twice = limits.read(&twice).map(|case| case.addresses().count());
        assert_eq!(read_twice, Ok(2));
        let single = Limits {
            inputs: 1,
            ..limits
        };
        let over = Err(Bounded::Oversize(Oversize::Inputs));
        assert_eq!(single.read(&twice), over);
        let neither = Limits { bytes: 0, ..single };
        assert_eq!(neither.read(&twice), over);
        let short = Limits {
            bytes: 2 * P1.len() - 1,
            ..limits
        };
        let over = Err(Bounded::Oversize(Oversize::Bytes));
        assert_eq!(short.read(&twice), over);
    }

    #[test]
    fn a_bounded_read_charges_each_input_before_it_holds_the_bytes() {
        let b_bytes = P3.len();
        let fits = Limits {
            text: B.len(),
            inputs: 2,
            bytes: b_bytes,
        };
        assert_eq!(fits.read(B), Ok(example_b()));
        let over = |limits: Limits| limits.read(B);
        let text = Limits {
            text: B.len() - 1,
            ..fits
        };
        assert_eq!(over(text), Err(Bounded::Oversize(Oversize::Text)));
        let inputs = Limits { inputs: 1, ..fits };
        assert_eq!(over(inputs), Err(Bounded::Oversize(Oversize::Inputs)));
        let bytes = Limits {
            bytes: b_bytes - 1,
            ..fits
        };
        assert_eq!(over(bytes), Err(Bounded::Oversize(Oversize::Bytes)));
        let hexed = Limits {
            text: A.len(),
            inputs: 2,
            bytes: P1.len() + P2.len(),
        };
        assert_eq!(hexed.read(A), Ok(example_a()));
        let short = Limits {
            bytes: hexed.bytes - 1,
            ..hexed
        };
        assert_eq!(short.read(A), Err(Bounded::Oversize(Oversize::Bytes)));
        let escaped = with_input(&format!(
            r#"{{"address":"{H4}","text":"caf\u00e9 build \ud83d\ude00"}}"#
        ));
        let wide = Limits {
            text: usize::MAX,
            inputs: 1,
            bytes: P4.len(),
        };
        let pinned = wide.read(&escaped).map(|case| pin(&case));
        assert_eq!(pinned, Ok(Pin::Replayable(Pinned(vec![P4.to_vec()]))));
        let narrow = Limits {
            bytes: P4.len() - 1,
            ..wide
        };
        let over = Err(Bounded::Oversize(Oversize::Bytes));
        assert_eq!(narrow.read(&escaped), over);
        let raw = with_input(&format!(
            r#"{{"address":"{H4}","text":"caf{} build {}"}}"#,
            '\u{e9}', '\u{1f600}'
        ));
        assert_eq!(
            raw.len(),
            raw.chars().count() + 4,
            "the text holds one character of two bytes and one of four"
        );
        let exact = Limits {
            text: raw.len(),
            inputs: 1,
            bytes: P4.len(),
        };
        let pinned = exact.read(&raw).map(|case| pin(&case));
        assert_eq!(pinned, Ok(Pin::Replayable(Pinned(vec![P4.to_vec()]))));
        let one_past = Limits {
            text: raw.len() - 1,
            ..exact
        };
        let over = Err(Bounded::Oversize(Oversize::Text));
        assert_eq!(one_past.read(&raw), over, "the text's bytes are counted");
        let malformed = "{".repeat(B.len() + 1);
        assert_eq!(
            fits.read(&malformed),
            Err(Bounded::Oversize(Oversize::Text))
        );
        let refused = Limits {
            text: usize::MAX,
            ..fits
        };
        assert_eq!(refused.read("{"), Err(Bounded::Refusal(Refusal::Json)));
    }

    #[test]
    fn every_case_value_keeps_the_rules_of_the_file() {
        assert_eq!(build(ABOUT_A, &[], None), Err(Refusal::Value("inputs")));
        assert_eq!(CaseId::new("memory"), Err(Refusal::Value("id")));
        let short = build(ABOUT_A, &[(&H1[..63], Some(P1))], None);
        assert_eq!(short, Err(Refusal::Value("address")));
        let second = build(ABOUT_A, &[(H1, Some(P1)), (&H2[..63], Some(P2))], None);
        assert_eq!(second, Err(Refusal::Value("address")));
        for project in ["Atlas", "at las", ""] {
            let about = ("atlas-0001", Split::Dev, Label::Distinct, project);
            let refused = build(about, &[(H1, Some(P1))], None);
            assert_eq!(refused, Err(Refusal::Value("project")), "{project:?}");
        }
        for address in [&H1[..62], &format!("{H1}00")] {
            let wrong = build(ABOUT_A, &[(address, None)], None);
            assert_eq!(wrong, Err(Refusal::Value("address")), "{address}");
        }
        let wide = format!("{}\u{e9}", &H1[..62]);
        let digits = [
            H1.to_uppercase(),
            H1.replacen('f', "F", 1),
            H1.replacen('f', "g", 1),
            wide,
        ];
        for address in &digits {
            assert_eq!(address.len(), 64, "{address} has the width of an address");
            let alone = build(ABOUT_A, &[(address, Some(P1))], None);
            assert_eq!(alone, Err(Refusal::Value("address")), "{address}");
            let second = build(ABOUT_A, &[(H1, Some(P1)), (address, None)], None);
            assert_eq!(second, Err(Refusal::Value("address")), "{address}");
        }
        let changed = build(
            ABOUT_A,
            &[(H1, Some(b"build 42 of atlas failed: test login_times_out"))],
            None,
        );
        assert_eq!(
            changed.map(|case| pin(&case)),
            Ok(Pin::Refused(H1.to_owned()))
        );
        assert_eq!(CaseSet::new(Vec::new()), Err(SetRefusal::Empty));
        let other = build(ABOUT_A, &[(H1, Some(P1))], None).expect("another case of id atlas-0001");
        for second in [example_a(), other] {
            let twice = CaseSet::new(vec![example_a(), second]);
            assert_eq!(twice, Err(SetRefusal::Twice(id("atlas-0001"))));
        }
        let apart = CaseSet::new(vec![example_a(), example_b(), example_a()]);
        assert_eq!(apart, Err(SetRefusal::Twice(id("atlas-0001"))));
        assert!(H3 > H1, "the first changed input has the higher address");
        let p1_changed: &[u8] = b"build 42 of atlas failed: test login_times_out";
        let p3_changed: &[u8] = b"nightly run of cedar: test export_csv failed";
        let changed = build(
            ABOUT_A,
            &[(H3, Some(p3_changed)), (H1, Some(p1_changed))],
            None,
        );
        let changed = changed.map(|case| pin(&case));
        assert_eq!(changed, Ok(Pin::Refused(H3.to_owned())));
        let expired = build(ABOUT_A, &[(H4, None), (H1, Some(P1)), (H2, None)], None);
        let expired = expired.map(|case| pin(&case));
        let both = vec![H4.to_owned(), H2.to_owned()];
        assert_eq!(expired, Ok(Pin::Unreplayable(both)));
    }

    #[test]
    fn the_pin_check_compares_every_digit_of_an_address() {
        for at in 0..H1.len() {
            let digit = if &H1[at..=at] == "0" { "1" } else { "0" };
            let address = format!("{}{digit}{}", &H1[..at], &H1[at + 1..]);
            let case = build(ABOUT_A, &[(address.as_str(), Some(P1))], None);
            let answer = case.map(|case| pin(&case));
            assert_eq!(answer, Ok(Pin::Refused(address)), "digit {at}");
        }
    }
}
