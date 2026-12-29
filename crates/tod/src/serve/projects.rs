use std::collections::BTreeSet;
use std::ffi::OsStr;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Alias, AliasSet, Budget, ContentHash, Cost, DeliveryKey, Key, Scope, ScopeId, ScopeName,
    SourceCursor, SourceId, Timestamp,
};

use super::setup::{STALE_AFTER_MS, root_of};
use crate::triage::inputs::{PROJECT_NAME_MAX, PROJECTS_MAX};
use crate::triage::route::Source;

pub(super) const MOST: usize = PROJECTS_MAX;
const CURSORS: PageLimit = PageLimit::new(MOST + 3).expect("11 lies inside the page bound");
const PART: usize = 100;
const WORD: usize = 64;
const _: () = assert!(2 * PART < Alias::MAX_LEN);
const _: () = assert!(2 * PART + 1 == PROJECT_NAME_MAX);

const UNREAD: &str =
    "the rows that TOD_PROJECTS is compared with did not read as a triage root and its projects";
const UNTIMED: &str = "the store gave no time for the projects of TOD_PROJECTS";
pub(super) const UNSOUND: &str =
    "a project of TOD_PROJECTS holds a scope or a cursor that no gain under the triage root writes";
pub(super) const CROWDED: &str =
    "the store holds more than 8 projects, the most that TOD_PROJECTS names";

/// `share` is the project's cap in billionths of a dollar.
///
/// ```
/// # use tod_core::records::Cost;
/// let cap = Cost::from_billionths(5);
/// let mut projects = tod::serve::projects::judged(Some("acme/alpha:5".as_ref()), cap).unwrap();
/// assert_eq!(projects[0].share(), cap);
/// ```
///
/// Rust reports E0616 when code outside the defining module writes to `Project::share`:
///
/// ```compile_fail,E0616
/// # use tod_core::records::Cost;
/// let cap = Cost::from_billionths(5);
/// let mut projects = tod::serve::projects::judged(Some("acme/alpha:5".as_ref()), cap).unwrap();
/// projects[0].share = Cost::from_billionths(0);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    name: String,
    share: Cost,
    word: Option<String>,
}

impl Project {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub const fn share(&self) -> Cost {
        self.share
    }

    #[must_use]
    pub fn word(&self) -> Option<&str> {
        self.word.as_deref()
    }

    #[must_use]
    pub fn source(&self) -> SourceId {
        source(&self.name)
    }

    #[must_use]
    pub fn held_key(&self, id: &DeliveryKey) -> DeliveryKey {
        let hash = ContentHash::of(id.as_str().as_bytes());
        let key = format!("{}/{}", label(&self.name), hex(hash.as_bytes()));
        DeliveryKey::new(&key).expect("91 bytes stand inside a key's bound")
    }
}

#[derive(Default)]
pub(super) struct Listed {
    root: Option<Scope>,
    pub sound: bool,
    pub stored: Vec<(SourceCursor, Scope)>,
    pub others: Vec<SourceId>,
}

pub fn judged(value: Option<&OsStr>, cap: Cost) -> Result<Vec<Project>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let refused = |found| Err(format!("agent: TOD_PROJECTS: {found}"));
    let parsed = |text: &str| text.split(' ').map(project).collect::<Option<Vec<_>>>();
    let Some(projects) = value.to_str().and_then(parsed) else {
        return refused("outside its form");
    };
    check_names(&projects).map_err(|found| format!("agent: {found}"))?;
    if summed(&projects, Cost::from_billionths(0)).is_none_or(|sum| sum > cap) {
        return refused("the shares sum to more than TOD_SPEND_CAP");
    }
    let words = projects.iter().filter_map(Project::word);
    let words: Vec<_> = words.collect();
    if projects.len() - words.len() > 1 {
        return refused("two entries with no path word");
    }
    if words.iter().collect::<BTreeSet<_>>().len() < words.len() {
        return refused("one path word twice");
    }
    Ok(projects)
}

fn check_names(projects: &[Project]) -> Result<(), &'static str> {
    if projects.len() > MOST {
        return Err("TOD_PROJECTS: more than 8 entries");
    }
    for (index, project) in projects.iter().enumerate() {
        if projects[..index]
            .iter()
            .any(|prior| prior.name == project.name)
        {
            return Err("TOD_PROJECTS: one name twice");
        }
    }
    Ok(())
}

fn project(entry: &str) -> Option<Project> {
    let (name, rest) = entry.split_once(':')?;
    let (digits, word) = match rest.split_once(':') {
        Some((digits, word)) => (digits, Some(word)),
        None => (rest, None),
    };
    let share: u64 = digits.parse().ok()?;
    let formed = named(name) && share > 0 && share.to_string() == digits;
    (formed && word.is_none_or(worded)).then(|| Project {
        name: name.to_owned(),
        share: Cost::from_billionths(share),
        word: word.map(str::to_owned),
    })
}

fn worded(text: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    matches!(text.len(), 1..=WORD) && text.bytes().all(allowed)
}

fn named(text: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    let part = |part: &str| matches!(part.len(), 1..=PART) && part.bytes().all(allowed);
    text.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

fn summed(projects: &[Project], first: Cost) -> Option<Cost> {
    let mut shares = projects.iter().map(|project| project.share);
    shares.try_fold(first, Cost::checked_add)
}

#[must_use]
pub fn label(name: &str) -> String {
    let hash = ContentHash::of(name.as_bytes());
    format!("p-{}", hex(&hash.as_bytes()[..12]))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn source(name: &str) -> SourceId {
    SourceId::new(&label(name)).expect("a label stands inside a source's bound")
}

pub(super) fn landed() -> [SourceId; 2] {
    [Source::Held, Source::Triage].map(Source::id)
}

pub(super) fn listed(records: &dyn RecordStore) -> Option<Listed> {
    let page = records.records_with(&IndexEntry::Source, None, CURSORS);
    let landed = landed();
    let triage = root_of(records, &landed[1]).map(|(_, root)| root);
    let child = |scope: &Scope| {
        triage
            .as_ref()
            .is_some_and(|root| scope.parent == Some(root.id))
    };
    let (mut stored, mut others) = (Vec::new(), Vec::new());
    for row in page.ok()? {
        let Record::SourceCursor(cursor) = row.into_record() else {
            return None;
        };
        if landed.contains(&cursor.source) {
            others.push(cursor.source);
            continue;
        }
        let scope = records.get(&Key::Scope(cursor.scope)).ok().flatten();
        match scope.map(Versioned::into_record) {
            Some(Record::Scope(scope)) if child(&scope) => stored.push((cursor, scope)),
            _ => others.push(cursor.source),
        }
    }
    let holds = |project| triage.as_ref().is_some_and(|root| sound(root, project));
    Some(Listed {
        sound: stored.iter().all(holds),
        root: triage,
        stored,
        others,
    })
}

fn alias(scope: &Scope) -> Option<&str> {
    let mut aliases = scope.aliases.iter().map(Alias::as_str);
    let first = aliases.next().filter(|name| named(name))?;
    aliases.next().is_none().then_some(first)
}

fn sound(root: &Scope, (cursor, scope): &(SourceCursor, Scope)) -> bool {
    scope.is_well_formed()
        && scope.budget.cap().billionths() > 0
        && scope.compartment == root.compartment
        && cursor.compartment == root.compartment
        && scope.authority == root.authority
        && scope.goal_version == root.goal_version
        && scope.name.as_str() == cursor.source.as_str()
        && alias(scope).is_some()
}

fn pair(root: &Scope, project: &Project, id: ScopeId, now: Timestamp) -> (SourceCursor, Scope) {
    let source = source(project.name());
    let budget = Budget::capped_at(project.share);
    let mut scope = Scope::new(id, root.authority.clone(), budget, root.compartment, now);
    scope.parent = Some(root.id);
    scope.goal_version = root.goal_version;
    scope.name = ScopeName::new(source.as_str()).expect("a label is a scope's name");
    let alias = Alias::new(&project.name).expect("a name stands inside an alias's bound");
    scope.aliases = AliasSet::new([alias]).expect("one alias stands inside the set's bound");
    let cursor = SourceCursor::new(source, STALE_AFTER_MS, id, root.compartment, now);
    (cursor, scope)
}

fn admitted(records: &dyn RecordStore) -> Option<Listed> {
    let (listed, landed) = (listed(records)?, landed());
    let known = listed.others.iter().all(|other| landed.contains(other));
    known.then_some(listed)
}

pub fn project_sources(records: &dyn RecordStore) -> Option<Vec<(String, SourceId)>> {
    let named =
        |(cursor, scope): (SourceCursor, Scope)| Some((alias(&scope)?.into(), cursor.source));
    let stored = admitted(records)?.stored.into_iter();
    stored.map(named).collect()
}

pub(crate) fn scopes(records: &dyn RecordStore) -> Result<Vec<(ScopeId, String)>, PortError> {
    let (landed, mut scopes) = (landed(), Vec::new());
    for row in records.records_with(&IndexEntry::Source, None, CURSORS)? {
        let Record::SourceCursor(cursor) = row.into_record() else {
            continue;
        };
        if landed.contains(&cursor.source) {
            continue;
        }
        let scope = records.get(&Key::Scope(cursor.scope))?;
        let name = match scope.as_ref().map(Versioned::record) {
            Some(Record::Scope(scope)) if scope.parent.is_none() => continue,
            Some(Record::Scope(scope)) => alias(scope),
            _ => None,
        };
        let name = name.ok_or_else(|| {
            let found = "a stored project's scope or its one name did not read";
            PortError::new(PortErrorKind::Unavailable, found)
        })?;
        scopes.push((cursor.scope, name.to_owned()));
    }
    Ok(scopes)
}

pub(super) fn compared<'a>(
    records: &dyn RecordStore,
    projects: &'a [Project],
) -> Result<(Scope, Vec<&'a Project>), String> {
    let mut passed_over = Vec::new();
    let listed = admitted(records).ok_or(UNREAD)?;
    let root = listed.root.ok_or(UNREAD)?;
    if !listed.sound {
        return Err(UNSOUND.to_owned());
    }
    let mut lacking: Vec<_> = projects.iter().collect();
    for (cursor, scope) in listed.stored {
        let name = alias(&scope).ok_or(UNSOUND)?;
        let cap = scope.budget.cap();
        let Some(project) = projects.iter().find(|project| project.name == name) else {
            passed_over.push(format!("{name}:{}", cap.billionths()));
            continue;
        };
        if project.share != cap {
            let cap = cap.billionths();
            return Err(format!(
                "the share of {name} in TOD_PROJECTS differs from the stored cap, {cap}"
            ));
        }
        if cursor.source != source(name) {
            return Err(format!(
                "the stored label of {name}, which TOD_PROJECTS names, is not this build's"
            ));
        }
        lacking.retain(|project| project.name != name);
    }
    if passed_over.is_empty() {
        return Ok((root, lacking));
    }
    let entries = passed_over.join(" ");
    Err(format!(
        "TOD_PROJECTS lacks {entries}, which the root holds"
    ))
}

#[cfg(feature = "host-os")]
/// Registers projects in a stopped data directory that holds a triage registration. The list must include every
/// stored project with its existing share. The directory lease covers comparison and commit.
///
/// `gain` requires a path to the data directory:
///
/// ```
/// # use tod_core::ports::{clock::Clock, entropy::Entropy, record_store::RecordStore};
/// # fn attempt(data: &std::path::Path, store: &dyn RecordStore, ids: (&dyn Clock, &dyn Entropy)) {
/// let _ = tod::serve::projects::gain(data, ids, &[]);
/// # }
/// ```
///
/// ```compile_fail,E0308
/// # use tod_core::ports::{clock::Clock, entropy::Entropy, record_store::RecordStore};
/// # fn attempt(data: &std::path::Path, store: &dyn RecordStore, ids: (&dyn Clock, &dyn Entropy)) {
/// let _ = tod::serve::projects::gain(store, ids, &[]);
/// # }
/// ```
pub fn gain(
    data: &std::path::Path,
    ids: (&dyn Clock, &dyn Entropy),
    projects: &[Project],
) -> Result<(), String> {
    const UNLOCKED: &str = "the project's data directory could not be locked";
    let ready = |data: &std::path::Path| {
        super::setup::restoring(data).map_or(Ok(()), |refusal| Err(refusal.to_string()))
    };
    ready(data)?;
    ready(&data.canonicalize().map_err(|_| UNLOCKED)?)?;
    let lease = crate::stores::lock(data).map_err(|_| UNLOCKED)?;
    ready(data)?;
    if !lease.stands(data) {
        return Err(UNLOCKED.to_owned());
    }
    let opened = super::wire::judged(data, lease).map_err(|refusal| refusal.to_string())?;
    gain_locked(&*opened.records, ids, projects)
}

pub(super) fn gain_locked(
    records: &dyn RecordStore,
    (clock, entropy): (&dyn Clock, &dyn Entropy),
    projects: &[Project],
) -> Result<(), String> {
    let read = |key: &Key| records.get(key).map_err(|_| UNREAD);
    check_names(projects)?;
    let (root, lacking) = compared(records, projects)?;
    if lacking.is_empty() {
        return Ok(());
    }
    let (root_key, spend_key) = (Key::Scope(root.id), Key::Spend(root.id));
    let judged = |row: &Versioned| *row.record() == Record::Scope(root.clone());
    let root_row = read(&root_key)?.filter(judged).ok_or(UNREAD)?;
    let spend_row = read(&spend_key)?;
    let at = |row: &Versioned| Expect::Version(row.version());
    let mut gained = Transaction::new()
        .check(root_key, at(&root_row))
        .check(spend_key, spend_row.as_ref().map_or(Expect::Absent, at));
    let spent = match spend_row.map(Versioned::into_record) {
        None => Some(Cost::from_billionths(0)),
        Some(Record::Spend(spend)) => spend.sum(),
        Some(_) => return Err(UNREAD.to_owned()),
    };
    let (sum, cap) = (
        spent.and_then(|spent| summed(projects, spent)),
        root.budget.cap(),
    );
    if sum.is_none_or(|sum| sum > cap) {
        let spent = spent.map(|spent| spent.billionths().to_string());
        let spent = spent.unwrap_or_else(|| "out of range".to_owned());
        return Err(format!(
            "the shares of TOD_PROJECTS and the triage root's spend, {spent}, sum to more than its cap, {}",
            cap.billionths()
        ));
    }
    let now = records.now().map_err(|_| UNTIMED)?;
    for project in lacking {
        let id = ScopeId::mint(clock.now(), entropy.next_u128())
            .filter(|id| *id != ScopeId::STORE)
            .ok_or("no scope id was minted for a project of TOD_PROJECTS")?;
        let (cursor, scope) = pair(&root, project, id, now);
        gained = gained
            .put(Record::Scope(scope), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
    }
    let answer = records.commit(gained).map_err(|error| match error {
        CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid => {
            "the store refused the commit of the projects of TOD_PROJECTS"
        }
        _ => {
            "the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them"
        }
    });
    Ok(answer?)
}

#[cfg(test)]
mod tests;
