//! `vary` turns a directory of recorded cases into another one with the same failures, along four axes.
//!
//! `docs/decisions/848-a-set-of-cases-is-varied-on-four-axes-for-its-keeper-alone.md` gives the form of a directory,
//! the bytes that each axis leaves as they stand, and the limits.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read as _};
use std::iter::zip;
use std::ops::Range;
use std::os::unix::fs::DirBuilderExt as _;
use std::panic::catch_unwind;
use std::path::Path;

use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::{Deserializer, Map, Value, json};
use tod_core::ports::entropy::{Entropy as _, InMemoryEntropy};
use tod_core::ports::failure_bundles::{MAX_ARTIFACTS, MAX_BUILD_LEN, MAX_INVARIANT_LEN};
use tod_core::records::{ContentHash, Locator};

use super::case::{Case, CaseId, CaseSet, Label, Limits, Pin, Pinned, hex, pin, render, words};
use crate::cli::{PASSED, REFUSED};
use crate::seed::{Stream, below, index, parse_seed, stream};

/// Sixteen events of 256 KiB each, in a text that can spell each of their bytes by six.
const LIMITS: Limits = Limits {
    text: (6 << 22) + (1 << 16),
    inputs: 16,
    bytes: 1 << 22,
};
const MOST_EVIDENCE: usize = 65_536;
const MOST_LINES: usize = 40;
const PAUSES_MS: [u64; 4] = [0, 1_000, 30_000, 300_000];
const KEPT: &str = "finding part project split seed invariant binary members evidence label inputs";

words!(Axis { Names => "names", Order => "order", Pauses => "pauses", Detail => "detail" });

pub type Files = BTreeMap<String, Vec<u8>>;
type Renamed = BTreeMap<String, String>;
/// The new text of each build, then of each directory.
type Names = [Renamed; 2];

fn json<T: DeserializeOwned>(text: &[u8]) -> Option<T> {
    serde_json::from_slice(text).ok()
}

fn value<T: DeserializeOwned>(text: &str, at: usize) -> Option<(T, usize)> {
    let mut read = Deserializer::from_str(&text[at..]).into_iter();
    let value = read.next()?.ok()?;
    Some((value, at + read.byte_offset()))
}

/// The members of the object that `text` holds from `from` on, each name behind `ahead`, with their values' places.
fn members(text: &str, from: usize, ahead: &str) -> Option<Vec<(String, Range<usize>)>> {
    json::<BTreeMap<String, IgnoredAny>>(&text.as_bytes()[from..])?;
    let past = |at: usize, mark: char| {
        let rest = text[at..].trim_start_matches([' ', '\t', '\n', '\r', mark]);
        text.len() - rest.len()
    };
    let (mut found, mut at) = (Vec::new(), past(from, '{'));
    while let Some((name, end)) = value::<String>(text, at) {
        let start = past(end, ':');
        let (_, end) = value::<IgnoredAny>(text, start)?;
        found.push((format!("{ahead}{name}"), start..end));
        at = past(end, ',');
    }
    Some(found)
}

fn once(members: &[(String, Range<usize>)]) -> bool {
    let names: BTreeSet<_> = members.iter().map(|(name, _)| name).collect();
    names.len() == members.len()
}

struct Event {
    bytes: Vec<u8>,
    /// The members of the envelope, each behind `/`, and of its body, each behind `body/`, in the order of their places.
    members: Vec<(String, Range<usize>)>,
    /// The build, the seed and the invariant where `tod`'s `triage::envelope::decode` types `bytes` as a bundle.
    bundle: Option<(String, u64, String)>,
}

impl Event {
    fn read(bytes: &[u8]) -> Self {
        let text = str::from_utf8(bytes).unwrap_or_default();
        let mut event = Self {
            bytes: bytes.to_vec(),
            members: members(text, 0, "/").unwrap_or_default(),
            bundle: None,
        };
        if let Some(at) = event.place("/body") {
            let body = members(&text[..at.end], at.start, "body/");
            event.members.extend(body.unwrap_or_default());
            event.members.sort_by_key(|(_, at)| at.start);
        }
        event.bundle = event.typed();
        event
    }

    /// The place of the value at `path`, where one member stands there.
    fn place(&self, path: &str) -> Option<Range<usize>> {
        let mut named = self.members.iter().filter(|(held, _)| held == path);
        let (_, at) = named.next()?;
        named.next().is_none().then(|| at.clone())
    }

    fn held<T: DeserializeOwned>(&self, path: &str) -> Option<T> {
        json(&self.bytes[self.place(path)?])
    }

    fn typed(&self) -> Option<(String, u64, String)> {
        let envelope: (u64, String) = (self.held("/v")?, self.held("/feed")?);
        let build: String = self.held("body/build")?;
        let invariant: String = self.held("body/invariant")?;
        let artifacts: Vec<Locator> = self.held("body/artifacts")?;
        let seed: Value = self.held("body/seed")?;
        let digits = |text: &&str| text.bytes().all(|byte| byte.is_ascii_digit());
        let text = seed.as_str().filter(digits);
        let seed = seed.as_u64().or_else(|| text?.parse().ok())?;
        let holds = envelope == (1, "dst".to_owned())
            && (1..=MAX_BUILD_LEN).contains(&build.len())
            && (1..=MAX_INVARIANT_LEN).contains(&invariant.len())
            && artifacts.len() <= MAX_ARTIFACTS;
        holds.then_some((build, seed, invariant))
    }

    /// Each text under `evidence` in the body of a bundle.
    fn prints(&self) -> Vec<String> {
        let named = |(path, _): &&(String, _)| self.bundle.is_some() && path == "body/evidence";
        let evidence = self.members.iter().filter(named);
        let texts = evidence.filter_map(|(_, at)| json(&self.bytes[at.clone()]));
        texts.collect()
    }

    fn varied(&self, names: &Names, [named, detail]: [Option<&InMemoryEntropy>; 2]) -> Vec<u8> {
        let (mut bytes, bundle) = (self.bytes.clone(), self.bundle.is_some());
        let id = named.map(|stream| format!("{:032x}", stream.next_u128()));
        for (path, at) in self.members.iter().rev() {
            let held: Option<String> = json(&self.bytes[at.clone()]);
            let new = match (&**path, &held) {
                ("/id", _) if bundle || once(&self.members) => id.clone(),
                ("body/build", Some(build)) if bundle => names[0].get(build).cloned(),
                ("body/evidence", Some(print)) if bundle => {
                    let print = given(print, names);
                    Some(detail.map_or_else(|| print.clone(), |stream| detailed(&print, stream)))
                }
                _ => None,
            };
            if let Some(new) = new.filter(|new| held.as_ref() != Some(new)) {
                bytes.splice(at.clone(), Value::from(new).to_string().into_bytes());
            }
        }
        bytes
    }

    /// Whether `old` comes out where each value that `axes` may change is put back into `self`.
    fn kept(&self, old: &Self, back: &Names, axes: &[Axis]) -> bool {
        let most = MOST_LINES * usize::from(axes.contains(&Axis::Detail));
        let mut bytes = self.bytes.clone();
        for ((path, at), (_, from)) in zip(&self.members, &old.members).rev() {
            let held = &old.bytes[from.clone()];
            let (new, text) = (json(&self.bytes[at.clone()]), json(held));
            let free = match &**path {
                "/id" => axes.contains(&Axis::Names),
                "body/build" => new.is_some_and(|new| back[0].get(&new) == text.as_ref()),
                "body/evidence" => stands(new, text, back, most).is_some(),
                _ => false,
            };
            if free {
                bytes.splice(at.clone(), held.iter().copied());
            }
        }
        bytes == old.bytes && self.bundle.is_some() == old.bundle.is_some()
    }
}

/// The new names that `stream` gives the builds and the directories of the bundles of `cases`.
fn names(cases: &[Held], stream: &InMemoryEntropy) -> Result<Names, String> {
    let bundles = cases.iter().filter_map(|held| held.event.bundle.clone());
    let builds: BTreeSet<String> = bundles.map(|(build, ..)| build).collect();
    let mut directories = BTreeSet::new();
    for print in cases.iter().flat_map(|held| held.event.prints()) {
        directories.extend(pieces(&print).map(|(ahead, _)| ahead.to_owned()));
    }
    directories.remove("");
    let kinds = [char::is_numeric, char::is_alphabetic];
    let clear = |build: &String| build.len() > 6 && kinds.iter().all(|kind| build.contains(kind));
    if !builds.iter().all(clear) || !directories.iter().all(|ahead| ahead.starts_with('/')) {
        return Err("a build can be a number or a name, or a directory has no start".to_owned());
    }
    Ok([others(builds, stream)?, others(directories, stream)?])
}

/// Another text for each of `olds`, each ASCII letter and digit drawn anew from its own class.
fn others(olds: BTreeSet<String>, stream: &InMemoryEntropy) -> Result<Renamed, String> {
    let (mut taken, mut map) = (olds.clone(), Renamed::new());
    for old in olds {
        let hex = old.bytes().all(|byte| byte.is_ascii_hexdigit());
        let drawn = |c: char| {
            let (first, count) = match c {
                '0'..='9' => (b'0', 10),
                'a'..='z' => (b'a', if hex { 6 } else { 26 }),
                'A'..='Z' => (b'A', if hex { 6 } else { 26 }),
                _ => return c,
            };
            char::from(first + below(stream, count) as u8)
        };
        let mut texts = (0..64).map(|_| old.chars().map(drawn).collect::<String>());
        let new = texts.find(|new| taken.insert(new.clone()));
        let new = new.ok_or_else(|| format!("no other name is free for {old}"))?;
        map.insert(old, new);
    }
    Ok(map)
}

/// The pieces of `print`, each split behind the directory ahead of its first component `crates`.
fn pieces(print: &str) -> impl Iterator<Item = (&str, &str)> {
    let edge = |c: char| c.is_whitespace() || "\"'`<>()[]{}|,;:=".contains(c);
    print.split_inclusive(edge).map(|piece| {
        let at = format!("/{piece}").find("/crates/");
        piece.split_at(at.unwrap_or(0))
    })
}

/// `print` with the new name of each directory, then of each build where it stands as a whole word.
fn given(print: &str, [builds, directories]: &Names) -> String {
    let moved = |(ahead, rest)| [directories.get(ahead).map_or(ahead, String::as_str), rest];
    let mut print: String = pieces(print).flat_map(moved).collect();
    let joins = |c: char| c.is_alphanumeric() || c == '_';
    let mut builds = Vec::from_iter(builds);
    builds.sort_by_key(|(old, _)| Reverse(old.len()));
    for (old, new) in builds {
        let places = print.match_indices(old).map(|(at, _)| at..at + old.len());
        for at in Vec::from_iter(places).into_iter().rev() {
            if !print[..at.start].ends_with(joins) && !print[at.end..].starts_with(joins) {
                print.replace_range(at, new);
            }
        }
    }
    print
}

/// `print` split ahead of its last line that opens with `words:`, the text behind it by lines.
fn halves(print: &str) -> Option<(&str, Vec<&str>)> {
    let mut lines = print.rmatch_indices("words:");
    let opens = |(at, _): &(usize, &str)| *at == 0 || print[..*at].ends_with('\n');
    let (ahead, behind) = print.split_at(lines.find(opens)?.0);
    Some((ahead, behind.split_terminator('\n').collect()))
}

fn detailed(print: &str, stream: &InMemoryEntropy) -> String {
    let Some((ahead, own)) = halves(print) else {
        return print.to_owned();
    };
    let (mut first, mut room) = (Vec::new(), MOST_EVIDENCE.saturating_sub(print.len()));
    for _ in 0..=below(stream, MOST_LINES as u64 - 1) {
        let mut fit = own.clone();
        fit.retain(|line| line.len() < room);
        if !fit.is_empty() {
            first.push(fit[index(below(stream, fit.len() as u64))]);
            room -= first[first.len() - 1].len() + 1;
        }
    }
    let last = first.split_off(index(below(stream, first.len() as u64 + 1)));
    let end = if print.ends_with('\n') { "\n" } else { "" };
    format!("{ahead}{}{end}", [first, own, last].concat().join("\n"))
}

/// `Some` where `new`, its names put back, is `old` with at most `most` more of its lines at the two places.
fn stands(new: Option<String>, old: Option<String>, back: &Names, most: usize) -> Option<()> {
    let (new, old) = (given(&new?, back), old?);
    let Some((ahead, own)) = halves(&old) else {
        return (new == old).then_some(());
    };
    let lines: Vec<&str> = new.strip_prefix(ahead)?.split_terminator('\n').collect();
    let holds = lines.len() <= own.len() + most
        && lines.windows(own.len()).any(|window| window == own)
        && lines.iter().all(|line| own.contains(line))
        && new.ends_with('\n') == old.ends_with('\n')
        && new.len() <= old.len().max(MOST_EVIDENCE);
    holds.then_some(())
}

struct Held {
    case: Case,
    /// The members `part` and `finding` of the case's file.
    keeper: [Option<Value>; 2],
    inputs: Pinned,
    event: Event,
}

impl Held {
    fn id(&self) -> &str {
        self.case.id().as_str()
    }

    fn scope(&self) -> String {
        json!([self.keeper[0], self.case.project()]).to_string()
    }
}

/// The label and the inputs that the form gives each case of `arrived`, with at most one input past `LIMITS.inputs`.
fn rule<'a>(arrived: &[(&Held, &'a Vec<u8>)]) -> Vec<(Label, Vec<&'a Vec<u8>>)> {
    let (mut seen, mut earlier) = (BTreeSet::new(), BTreeMap::<_, Vec<_>>::new());
    let ruled = arrived.iter().map(|&(held, event)| {
        let mut inputs = vec![event];
        if let Some(bundle) = &held.event.bundle {
            let earlier = earlier.entry((held.scope(), bundle)).or_default();
            inputs.extend(earlier.iter().take(LIMITS.inputs));
            earlier.push(event);
        }
        let finding = (held.scope(), held.keeper[1].as_ref().map(Value::to_string));
        let label = match held.case.label() {
            Label::Quiet => Label::Quiet,
            _ if seen.insert(finding) => Label::Distinct,
            _ => Label::Duplicate,
        };
        (label, inputs)
    });
    ruled.collect()
}

/// The cases of `files` in the order of arrival, each with the label that the form gives it.
fn read(files: &Files) -> Result<Vec<(Held, Label)>, String> {
    let (mut keepers, mut cases) = (BTreeMap::new(), Vec::new());
    for (name, text) in files {
        let named = members(str::from_utf8(text).unwrap_or_default(), 0, "");
        let holds = text.len() <= LIMITS.text && named.is_some_and(|named| once(&named));
        let file: Option<Map<_, _>> = json(text).filter(|_| holds);
        let mut file = file.ok_or_else(|| format!("{name}: no one object within the limit"))?;
        let keeper = ["part", "finding"].map(|key| file.remove(key));
        let case = LIMITS.read(&Value::Object(file).to_string());
        let case = case.map_err(|refusal| format!("{name}: {refusal:?}"))?;
        let named = keeper[1].is_some() || case.label() == Label::Quiet;
        let texts = keeper.iter().flatten().all(Value::is_string);
        if !named || !texts || *name != format!("{}.json", case.id().as_str()) {
            return Err(format!("{name}: its id, its part or its finding"));
        }
        keepers.insert(case.id().clone(), keeper);
        cases.push(case);
    }
    let set = CaseSet::new(cases).map_err(|refusal| format!("{refusal:?}"))?;
    let mut read = Vec::new();
    for (case, keeper) in zip(set.cases().to_vec(), keepers.into_values()) {
        let inputs = match pin(&case) {
            Pin::Replayable(inputs) => inputs,
            other => return Err(format!("{}: {other:?}", case.id().as_str())),
        };
        let event = Event::read(&inputs.inputs()[0]);
        read.push(Held {
            case,
            keeper,
            inputs,
            event,
        });
    }
    let arrived: Vec<_> = read.iter().map(|held| (held, &held.event.bytes)).collect();
    let (labels, inputs): (Vec<_>, Vec<_>) = rule(&arrived).into_iter().unzip();
    let other = zip(&read, inputs)
        .find(|(held, inputs)| !held.inputs.inputs().iter().eq(inputs.iter().copied()));
    if let Some((held, _)) = other {
        return Err(format!("{}.json: its later inputs", held.id()));
    }
    Ok(zip(read, labels).collect())
}

/// `files` along `axes` at `seed`: `cases/<id>.json` for each case, `order.json`, `map.json` and `kept.json`.
///
/// # Errors
///
/// The cause, where `files` or the result is out of the form or past a limit, or `order` or `pauses` changes no case.
pub fn vary(files: &Files, axes: &[Axis], seed: u64) -> Result<Files, String> {
    let old: Vec<Held> = read(files)?.into_iter().map(|(held, _)| held).collect();
    let all = [Axis::Names, Axis::Order, Axis::Pauses, Axis::Detail];
    let [named, shuffled, paused, detail] = all.map(|axis| {
        let drawn = stream(&format!("eval/vary/{}", axis.word()), seed, Stream::Params);
        axes.contains(&axis).then_some(drawn)
    });
    let names = named.as_ref().map(|stream| names(&old, stream));
    let names = names.transpose()?.unwrap_or_default();
    let mut events = BTreeMap::new();
    for Held { event, .. } in &old {
        let new = || event.varied(&names, [named.as_ref(), detail.as_ref()]);
        events.entry(&event.bytes).or_insert_with(new);
    }
    let mut order = Vec::from_iter(&old);
    let mut ids: BTreeSet<String> = old.iter().map(|held| held.id().to_owned()).collect();
    if let Some(stream) = shuffled {
        for at in (1..order.len()).rev() {
            order.swap(at, index(below(&stream, at as u64 + 1)));
        }
        ids.clear();
        while ids.len() < order.len() {
            ids.insert(format!("{:032x}", stream.next_u128()));
        }
    }
    let mut new = Files::new();
    let arrived = order.iter().map(|held| (*held, &events[&held.event.bytes]));
    let ruled = rule(&Vec::from_iter(arrived));
    for ((id, held), (label, inputs)) in zip(zip(&ids, &order), ruled) {
        let hash = |bytes: &Vec<u8>| hex(ContentHash::of(bytes).as_bytes());
        let inputs = inputs
            .into_iter()
            .map(|bytes| (hash(bytes), Some(bytes.clone())));
        let (split, project, inputs) = (held.case.split(), held.case.project(), inputs.collect());
        let case = CaseId::new(id);
        let case = case.and_then(|id| Case::new(id, split, label, project, inputs, None));
        let case = case.map_err(|refusal| format!("{id}: {refusal:?}"))?;
        let mut file: Map<String, Value> = json(render(&case).as_bytes()).unwrap_or_default();
        for (key, text) in zip(["part", "finding"], held.keeper.clone()) {
            file.extend(text.map(|text| (key.to_owned(), text)));
        }
        let text = Value::Object(file).to_string();
        new.insert(format!("{id}.json"), text.into_bytes());
    }

    let back = names.map(|map| map.into_iter().map(|(old, new)| (new, old)).collect());
    let (mut map, mut waits) = (Map::new(), Vec::new());
    let changed = axes.iter().map(|axis| (axis.word(), Vec::new()));
    let mut changed: BTreeMap<_, Vec<_>> = changed.collect();
    for (at, ((new, label), held)) in zip(read(&new)?, &order).enumerate() {
        let about = |held: &Held| (held.scope(), held.keeper.clone(), held.case.split());
        let kept = about(&new) == about(held) && new.case.label() == label;
        let once = map.insert(held.id().to_owned(), new.id().into()).is_none();
        if !(kept && once && new.event.kept(&held.event, &back, axes)) {
            return Err(format!("{}: not kept", held.id()));
        }
        let wait = |stream| PAUSES_MS[index(below(stream, 4))];
        let wait = paused.as_ref().filter(|_| at > 0).map_or(0, wait);
        waits.push(json!({"id": new.id(), "pause_ms": wait}));
        let (event, was) = (&new.event, &held.event);
        let size = |event: &Event| event.prints().concat().len();
        for (axis, cases) in &mut changed {
            let moved = match *axis {
                "names" if was.bundle.is_none() => event.bytes != was.bytes,
                "names" => event.bundle != was.bundle,
                "order" => old[at].id() != held.id(),
                "pauses" => wait > 0,
                _ => size(event) != size(was),
            };
            cases.extend(moved.then(|| held.id()));
        }
    }
    let counts = changed.iter().map(|(axis, cases)| (*axis, cases.len()));
    let counts: BTreeMap<_, _> = counts.collect();
    let still = counts.get("order") == Some(&0) || counts.get("pauses") == Some(&0);
    if still || map.len() != old.len() {
        return Err("`order` or `pauses` changed no case, or a case is lost".to_owned());
    }
    let kept = json!({"pairs": map.len(), "kept": KEPT, "counts": counts, "changed": changed});
    let mut laid = Files::new();
    for (name, text) in new {
        laid.insert(format!("cases/{name}"), text);
    }
    for (name, value) in zip(["order", "map", "kept"], [waits.into(), map.into(), kept]) {
        laid.insert(format!("{name}.json"), value.to_string().into_bytes());
    }
    Ok(laid)
}

fn choice(flags: &[String]) -> Option<(Vec<Axis>, u64)> {
    let (list, n) = match flags {
        [a, list, s, n] | [s, n, a, list] if a == "--axes" && s == "--seed" => (list, n),
        _ => return None,
    };
    let mut axes = Vec::new();
    for word in list.split(',') {
        axes.push(Axis::of(word).filter(|axis| !axes.contains(axis))?);
    }
    Some((axes, parse_seed(Some(n)).ok()?))
}

fn files(directory: &Path) -> io::Result<Files> {
    let mut files = Files::new();
    for entry in fs::read_dir(directory)? {
        let (entry, mut text) = (entry?, Vec::new());
        if !entry.file_type()?.is_file() {
            return Err(io::Error::other("an entry of the directory is no file"));
        }
        let file = File::open(entry.path())?;
        file.take(LIMITS.text as u64 + 1).read_to_end(&mut text)?;
        files.insert(entry.file_name().to_string_lossy().into_owned(), text);
    }
    Ok(files)
}

/// The word `tod-sim vary <directory> <new root> --axes <list> --seed <n>`, `args` behind `vary`. It prints nothing
/// and returns `PASSED` or `REFUSED`, and `kept.json` in the new root holds the cause of a refusal.
pub fn command(args: &[String]) -> u8 {
    let [directory, root, flags @ ..] = args else {
        return REFUSED;
    };
    let flag = directory.starts_with('-') || root.starts_with('-');
    if flag || DirBuilder::new().mode(0o700).create(root).is_err() {
        return REFUSED;
    }
    let root = Path::new(root);
    let ran = catch_unwind(|| {
        let (axes, seed) = choice(flags).ok_or("the axes or the seed do not parse")?;
        let files = files(Path::new(directory)).map_err(|error| format!("{directory}: {error}"))?;
        let varied = vary(&files, &axes, seed)?;
        let mut laid = fs::create_dir(root.join("cases"));
        for (name, text) in varied {
            laid = laid.and_then(|()| fs::write(root.join(name), text));
        }
        laid.map_err(|error| error.to_string())
    });
    let Err(cause) = ran.unwrap_or_else(|_| Err("a panic".to_owned())) else {
        return PASSED;
    };
    let kept = json!({"refused": cause}).to_string();
    let _ = fs::write(root.join("kept.json"), kept);
    REFUSED
}
