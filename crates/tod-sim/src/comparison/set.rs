//! `docs/decisions/694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md` describes how `set` reads the
//! frozen set.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::io::{self, Read};
use std::ops::Deref;
use std::path::Path;
use std::{fs, iter};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tod_core::records::ContentHash;

use super::labels::{Defect, Labelled, Labels, Made};
use crate::bundle::Bundle;
use crate::eval::case::{Case, CaseId, CaseSet, Label, Limits, Split, hex, render};
use crate::eval::replay::check;
use crate::report::FailureId;

pub(super) const LABELS: &str = "labels.json";
pub(super) const MANIFEST: &str = "manifest.json";
const LIMITS: Limits = Limits {
    text: 65_536,
    inputs: 16,
    bytes: 32_768,
};

pub type Files = BTreeMap<String, Vec<u8>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub word: &'static str,
    pub place: String,
}

pub(super) fn refusal(word: &'static str, place: impl Display) -> Refusal {
    let place = place.to_string();
    Refusal { word, place }
}

pub(super) fn rule(holds: bool, word: &'static str, place: impl Display) -> Result<(), Refusal> {
    holds.then_some(()).ok_or_else(|| refusal(word, place))
}

pub(super) fn shape<T: DeserializeOwned>(word: &'static str, text: &[u8]) -> Result<T, Refusal> {
    let read = serde_json::from_slice(text);
    read.map_err(|error| refusal(word, format_args!("{}:{}", error.line(), error.column())))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    v: u64,
    pub part: PartWord,
    pub events: Vec<Event>,
    pub quiet: Vec<Window>,
    pub shift_ms: Option<u64>,
    #[serde(default)]
    cases: String,
    #[serde(default)]
    files: Vec<Listed>,
}

words!(PartWord: Dev, Holdout);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub case: String,
    pub at_ms: u64,
    pub build: String,
    pub seed: String,
    pub sim_case: Option<String>,
    pub failure: Option<String>,
    pub malformed: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub from_ms: u64,
    pub to_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    path: String,
    hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Freeze {
    v: u64,
    pub part: String,
    pub rubric: String,
    pub inputs: String,
}

/// `read` returns a `Part` whose private field holds a public `PartData`. `Deref` exposes that data by shared reference.
///
/// ```compile_fail,E0423
/// fn wrap(data: tod_sim::comparison::set::PartData) -> tod_sim::comparison::set::Part {
///     tod_sim::comparison::set::Part(data)
/// }
/// ```
///
/// ```compile_fail,E0596
/// fn edit(part: &tod_sim::comparison::set::Part) {
///     part.clone().labels.defects.clear();
/// }
/// ```
///
/// ```
/// fn defects(part: &tod_sim::comparison::set::Part) -> usize {
///     part.labels.defects.len()
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part(PartData);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartData {
    pub digest: String,
    pub manifest: Manifest,
    pub labels: Labels,
    pub evidence: BTreeMap<String, Vec<u8>>,
    pub freeze: Option<Freeze>,
}

impl Deref for Part {
    type Target = PartData;

    fn deref(&self) -> &PartData {
        &self.0
    }
}

fn text<'a>(files: &'a Files, path: &str) -> Result<&'a [u8], Refusal> {
    let stands = files.get(path).map(Vec::as_slice);
    stands.ok_or_else(|| refusal("moved", path))
}

pub(super) fn digest(bytes: &[u8]) -> String {
    hex(ContentHash::of(bytes).as_bytes())
}

pub(super) fn canonical(text: &str) -> Option<u64> {
    text.parse().ok().filter(|n: &u64| n.to_string() == text)
}

impl Window {
    pub fn holds(&self, at_ms: u64) -> bool {
        self.from_ms <= at_ms && at_ms < self.to_ms
    }
}

impl Event {
    pub fn envelope(&self) -> Option<String> {
        let (id, body) = (Value::from(self.case.as_str()), self.framed()?);
        Some(format!(r#"{{"v":1,"feed":"dst","id":{id},"body":{body}}}"#))
    }

    pub(super) fn failed(&self) -> Option<(&str, &str)> {
        self.sim_case.as_deref().zip(self.failure.as_deref())
    }

    pub(super) fn key(&self) -> (&str, &str, Option<(&str, &str)>) {
        (&self.build, &self.seed, self.failed())
    }

    fn framed(&self) -> Option<String> {
        let seed = canonical(&self.seed)?;
        Some(match (&self.sim_case, &self.failure, self.malformed) {
            (Some(case), Some(failure), None) => {
                let failure = FailureId::Clause(failure.clone());
                Bundle::new(&self.build, case, seed, &failure).ok()?.text
            }
            (None, None, Some(true)) => {
                let build = Value::from(self.build.as_str());
                format!(r#"{{"build":{build},"seed":{seed},"artifacts":[]}}"#)
            }
            _ => return None,
        })
    }
}

impl Manifest {
    fn read(files: &Files) -> Result<Self, Refusal> {
        let text = files.get(MANIFEST).map_or(&[][..], Vec::as_slice);
        let manifest: Self = shape("manifest", text)?;
        rule(manifest.v == 1, "version", MANIFEST)?;
        let holdout = manifest.part == PartWord::Holdout;
        rule(manifest.shift_ms.is_some() == holdout, "form", "shift_ms")?;
        let prefix = if holdout { "hold" } else { "dev" };
        for (event, number) in manifest.events.iter().zip(1..) {
            let id = format!("{prefix}-{number:04}");
            rule(event.case == id && event.framed().is_some(), "form", &id)?;
        }
        let ordered = manifest.events.is_sorted_by_key(|event| event.at_ms);
        rule(ordered, "order", MANIFEST)?;
        Ok(manifest)
    }

    fn listing(&self, files: &Files) -> Result<BTreeMap<String, String>, Refusal> {
        let mut paths = vec![LABELS.to_owned()];
        for event in &self.events {
            paths.push(format!("cases/{}.json", event.case));
            if event.failed().is_some() {
                paths.push(format!("evidence/{}.txt", event.case));
            }
        }
        let hashed = |path: String| Ok((path.clone(), digest(text(files, &path)?)));
        paths.into_iter().map(hashed).collect()
    }

    fn covers(&self, files: &Files) -> Result<(), Refusal> {
        let hashes = self.listing(files)?;
        let paths = self.files.iter().map(|file| &file.path);
        rule(paths.eq(hashes.keys()), "files", MANIFEST)?;
        for (listed, (path, hash)) in iter::zip(&self.files, &hashes) {
            rule(listed.hash == *hash, "moved", path)?;
        }
        for path in files.keys() {
            let own = [MANIFEST, "README.md"].contains(&path.as_str());
            rule(own || hashes.contains_key(path), "stray", path)?;
        }
        Ok(())
    }
}

/// `read` refuses a holdout manifest as `alone` where `beside` is `None`. `beside` holds the development `Part` and the
/// freeze file's bytes.
///
/// # Errors
///
/// `read` returns the `Refusal` of the first rule that fails.
pub fn read(files: &Files, beside: Option<(&Part, &[u8])>) -> Result<Part, Refusal> {
    let manifest = Manifest::read(files)?;
    manifest.covers(files)?;
    let labels = Labels::read(text(files, LABELS)?, &manifest.events)?;
    controls(&manifest, &labels)?;
    let ends = manifest.events.first().zip(manifest.events.last());
    let within = |at| ends.is_some_and(|(first, last)| first.at_ms <= at && at <= last.at_ms);
    rule(manifest.shift_ms.is_none_or(within), "form", "shift_ms")?;
    let mut evidence = BTreeMap::new();
    for event in &manifest.events {
        if let Some((sim_case, failure)) = event.failed() {
            let first = format!("tod-sim: case {sim_case} failed at seed {}", event.seed);
            let opening = format!("{first}\nfailure: {failure}: ");
            // After the `failure: ` prefix, the next `: ` marks the end of the bundle's `failure` value in the evidence
            // text.
            let one_line = opening.lines().count() == 2 && !failure.contains(": ");
            let held = text(files, &format!("evidence/{}.txt", event.case))?;
            let holds = held.starts_with(opening.as_bytes()) && held.len() <= LIMITS.text;
            rule(one_line && holds, "evidence", &event.case)?;
            evidence.insert(event.case.clone(), held.to_vec());
        }
    }
    let cases = derived(&manifest, &labels)?;
    for case in cases.cases() {
        let id = case.id().as_str();
        let held = text(files, &format!("cases/{id}.json"))?;
        rule(held == render(case).as_bytes(), "case", id)?;
    }
    let same = hex(cases.digest().as_bytes()) == manifest.cases;
    rule(same, "cases", MANIFEST)?;
    let mut part = PartData {
        digest: digest(text(files, MANIFEST)?),
        manifest,
        labels,
        evidence,
        freeze: None,
    };
    match beside {
        Some((development, freeze)) => part.freeze = Some(joined(&part, development, freeze)?),
        None => rule(part.manifest.part == PartWord::Dev, "alone", MANIFEST)?,
    }
    Ok(Part(part))
}

fn derived(manifest: &Manifest, labels: &Labels) -> Result<CaseSet, Refusal> {
    let dev = manifest.part == PartWord::Dev;
    let split = if dev { Split::Dev } else { Split::Holdout };
    let mut cases = Vec::new();
    for (index, (event, labelled)) in iter::zip(&manifest.events, &labels.events).enumerate() {
        let label = match (&labelled.defect, labelled.first) {
            (None, _) => Label::Quiet,
            (Some(_), true) => Label::Distinct,
            (Some(_), false) => Label::Duplicate,
        };
        let earlier = manifest.events[..index].iter();
        let alike = earlier.filter(|earlier| earlier.key() == event.key());
        let envelopes = iter::once(event).chain(alike).map(Event::envelope);
        let all: Option<Vec<_>> = envelopes.collect();
        let all = all.ok_or_else(|| refusal("case", &event.case))?.into_iter();
        let inputs = all.map(|text| (digest(text.as_bytes()), Some(text.into_bytes())));
        let case = CaseId::new(&event.case)
            .and_then(|id| Case::new(id, split, label, "tod", inputs.collect(), None));
        let bounded = case.ok().and_then(|case| LIMITS.read(&render(&case)).ok());
        cases.push(bounded.ok_or_else(|| refusal("case", &event.case))?);
    }
    let set = CaseSet::new(cases).map_err(|_| refusal("cases", MANIFEST))?;
    check(&set).map_err(|changed| refusal("case", changed.case.as_str()))?;
    Ok(set)
}

type Row<'a> = (&'a Event, &'a Labelled);

fn controls(manifest: &Manifest, labels: &Labels) -> Result<(), Refusal> {
    let rows: Vec<Row<'_>> = iter::zip(&manifest.events, &labels.events).collect();
    let count = |holds: &dyn Fn(Row<'_>) -> bool| rows.iter().filter(|row| holds(**row)).count();
    let pair = |holds: &dyn Fn(Row<'_>, Row<'_>) -> bool| {
        rows.iter().any(|a| rows.iter().any(|b| holds(*a, *b)))
    };
    let (quiet, defects) = (&manifest.quiet, &labels.defects);

    let seeds = pair(&|(a, of_a), (b, of_b)| {
        let same_defect = of_a.defect.is_some() && of_a.defect == of_b.defect;
        same_defect && a.build == b.build && a.seed != b.seed
    });
    rule(seeds, "no-seeds", MANIFEST)?;

    let causes = pair(&|(a, of_a), (b, of_b)| {
        let same_text = a.sim_case == b.sim_case && a.failure == b.failure;
        let families = || labels.family(of_a).zip(labels.family(of_b));
        same_text && families().is_some_and(|(family_a, family_b)| family_a != family_b)
    });
    rule(causes, "no-causes", MANIFEST)?;

    let share_build = |one: &Defect, other: &Defect| {
        pair(&|(a, of_a), (b, of_b)| a.build == b.build && of_a.names(one) && of_b.names(other))
    };
    let regression = defects.iter().enumerate().any(|(index, defect)| {
        let mut ahead = defects[..index].iter();
        ahead.any(|other| other.family == defect.family && !share_build(other, defect))
    });
    rule(regression, "no-regression", MANIFEST)?;

    let flakes = count(&|(_, label)| label.made == Some(Made::Flake));
    let shared = pair(&|(a, of_a), (b, of_b)| {
        let one_flake = of_a.made == Some(Made::Flake) && of_b.made != Some(Made::Flake);
        one_flake && (a.build == b.build || a.seed == b.seed)
    });
    rule(flakes == 1 && !shared, "no-flake", MANIFEST)?;
    let malformed = count(&|(event, _)| event.failed().is_none());
    rule(malformed == 1, "no-malformed", MANIFEST)?;

    let within = |event: &Event| quiet.iter().any(|window| window.holds(event.at_ms));
    let repeats = count(&|(event, label)| within(event) && label.made == Some(Made::Repeat));
    let firsts = count(&|(event, label)| within(event) && label.first);
    let is_empty = |window: &Window| count(&|(event, _)| window.holds(event.at_ms)) == 0;
    let windows = repeats > 0 && firsts == 0 && quiet.iter().any(is_empty);
    rule(windows, "no-windows", MANIFEST)?;

    for Defect { family, .. } in defects {
        let of_family = |label: &Labelled| labels.family(label) == Some(family.as_str());
        let unmade = count(&|(_, label)| label.made.is_none() && of_family(label));
        rule(unmade <= 8, "no-cap", family)?;
    }
    Ok(())
}

fn joined(part: &PartData, development: &Part, freeze: &[u8]) -> Result<Freeze, Refusal> {
    let freeze: Freeze = shape("freeze", freeze)?;
    let digit = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let hash = |text: &String| text.len() == 64 && text.bytes().all(digit);
    let hashes = hash(&freeze.rubric) && hash(&freeze.inputs);
    rule(freeze.v == 1, "version", "freeze")?;
    rule(hashes, "form", "freeze")?;
    rule(freeze.part == part.digest, "frozen", MANIFEST)?;
    let (ahead, own) = (&development.manifest, &part.manifest);
    let parts = (ahead.part, own.part) == (PartWord::Dev, PartWord::Holdout);
    rule(parts, "part", MANIFEST)?;
    let last = ahead.events.iter().map(|event| event.at_ms).max();
    let first = own.events.iter().map(|event| event.at_ms).min();
    rule(last < first, "time", MANIFEST)?;
    for Defect { family, .. } in &part.labels.defects {
        let mut known = development.labels.defects.iter();
        rule(known.all(|other| other.family != *family), "family", family)?;
    }
    Ok(freeze)
}

/// `complete` leaves `files` unchanged on error.
pub fn complete(files: &mut Files) -> Result<(), Refusal> {
    let manifest = Manifest::read(files)?;
    let labels = Labels::read(text(files, LABELS)?, &manifest.events)?;
    let cases = derived(&manifest, &labels)?;
    let mut members: Map<String, Value> = shape("manifest", text(files, MANIFEST)?)?;
    let mut whole = files.clone();
    for case in cases.cases() {
        let path = format!("cases/{}.json", case.id().as_str());
        whole.insert(path, render(case).into_bytes());
    }
    members.insert("cases".to_owned(), json!(hex(cases.digest().as_bytes())));
    let listed = manifest.listing(&whole)?.into_iter();
    let listed = listed.map(|(path, hash)| json!({"path": path, "hash": hash}));
    members.insert("files".to_owned(), listed.collect());
    let written = format!("{:#}\n", Value::Object(members));
    whole.insert(MANIFEST.to_owned(), written.into_bytes());
    *files = whole;
    Ok(())
}

fn named(path: &Path) -> impl Fn(io::Error) -> io::Error {
    move |error| io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn bounded(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path)?;
    let held = file.take(most.saturating_add(1)).read_to_end(&mut bytes)?;
    let fits = (held as u64 <= most).then_some(bytes);
    fits.ok_or(io::ErrorKind::FileTooLarge.into())
}

pub fn files(root: &Path) -> io::Result<Files> {
    let mut files = Files::new();
    for folder in ["", "cases/", "evidence/"] {
        let directory = root.join(folder);
        let entries: io::Result<Vec<_>> = fs::read_dir(&directory).and_then(Iterator::collect);
        for entry in entries.map_err(named(&directory))? {
            let path = format!("{folder}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type().map_err(named(&entry.path()))?;
            if kind.is_file() {
                let whole = [MANIFEST, LABELS, "README.md"].contains(&path.as_str());
                let most = if whole { u64::MAX } else { LIMITS.text as u64 };
                let bytes = bounded(&entry.path(), most).map_err(named(&entry.path()))?;
                files.insert(path, bytes);
            } else if !(kind.is_dir() && ["cases", "evidence"].contains(&path.as_str())) {
                files.insert(path + "/", Vec::new());
            }
        }
    }
    Ok(files)
}
