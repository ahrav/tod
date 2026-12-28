use std::collections::BTreeSet;
use std::ffi::OsStr;

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Alias, AliasSet, Budget, ContentHash, Cost, Key, Scope, ScopeId, ScopeName, SourceCursor,
    SourceId, Timestamp,
};

use super::setup::{STALE_AFTER_MS, root_of};
use crate::triage::route::Source;

pub(super) const MOST: usize = 8;
const CURSORS: PageLimit = PageLimit::new(MOST + 3).expect("11 lies inside the page bound");

const UNREAD: &str = "the rows that TOD_PROJECTS is compared with did not read";
pub(super) const UNSOUND: &str =
    "a project of TOD_PROJECTS holds a scope or a cursor that differs from the triage root's";
pub(super) const CROWDED: &str =
    "the store holds more than 8 projects, the most that TOD_PROJECTS names";

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Project {
    pub name: String,
    pub share: Cost,
}

#[derive(Default)]
pub(super) struct Listed {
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
    let names: BTreeSet<_> = projects.iter().map(|project| &project.name).collect();
    if projects.len() > MOST {
        return refused("more than 8 entries");
    }
    if names.len() < projects.len() {
        return refused("one name twice");
    }
    if summed(&projects, Cost::from_billionths(0)).is_none_or(|sum| sum > cap) {
        return refused("the shares sum to more than TOD_SPEND_CAP");
    }
    Ok(projects)
}

fn project(entry: &str) -> Option<Project> {
    let (name, digits) = entry.split_once(':')?;
    let share: u64 = digits.parse().ok()?;
    let formed = named(name) && share > 0 && share.to_string() == digits;
    formed.then(|| Project {
        name: name.to_owned(),
        share: Cost::from_billionths(share),
    })
}

fn named(text: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    let part = |part: &str| matches!(part.len(), 1..=100) && part.bytes().all(allowed);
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
    let digits = hash.as_bytes()[..12].iter().map(|b| format!("{b:02x}"));
    format!("p-{}", digits.collect::<String>())
}

fn source(name: &str) -> SourceId {
    SourceId::new(&label(name)).expect("a label stands inside a source's bound")
}

pub(super) fn listed(records: &dyn RecordStore) -> Option<Listed> {
    let page = records.records_with(&IndexEntry::Source, None, CURSORS);
    let landed = [Source::Held, Source::Triage].map(Source::id);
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
        let scope = records.get(&Key::Scope(cursor.scope)).ok().flatten();
        match scope.map(Versioned::into_record) {
            Some(Record::Scope(scope)) if child(&scope) && !landed.contains(&cursor.source) => {
                stored.push((cursor, scope));
            }
            _ => others.push(cursor.source),
        }
    }
    let holds = |project| triage.as_ref().is_some_and(|root| sound(root, project));
    Some(Listed {
        sound: stored.iter().all(holds),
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
        && scope.compartment == root.compartment
        && cursor.compartment == root.compartment
        && scope.authority == root.authority
        && scope.goal_version == root.goal_version
        && scope.name.as_str() == cursor.source.as_str()
        && alias(scope).is_some()
}

fn pair(
    root: &Scope,
    (project, source): (&Project, SourceId),
    id: ScopeId,
    now: Timestamp,
) -> (SourceCursor, Scope) {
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

pub(super) fn compared(records: &dyn RecordStore, projects: &[Project]) -> Result<(), String> {
    let listed = listed(records).filter(|listed| listed.others.len() < 3);
    for (cursor, scope) in &listed.ok_or(UNREAD)?.stored {
        let name = alias(scope).ok_or(UNSOUND)?;
        let Some(project) = projects.iter().find(|project| project.name == name) else {
            return Err(format!("TOD_PROJECTS lacks {name}, which the root holds"));
        };
        let cap = scope.budget.cap();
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
    }
    Ok(())
}

pub fn gain(
    records: &dyn RecordStore,
    (clock, entropy): (&dyn Clock, &dyn Entropy),
    projects: &[Project],
) -> Result<(), &'static str> {
    let read = |key: &Key| records.get(key).map_err(|_| UNREAD);
    let mut lacking = Vec::new();
    for project in projects {
        let source = source(&project.name);
        if read(&Key::SourceCursor(source.clone()))?.is_none() {
            lacking.push((project, source));
        }
    }
    if lacking.is_empty() {
        return Ok(());
    }
    let (_, triage) = root_of(records, &Source::Triage.id()).ok_or(UNREAD)?;
    let (root_key, spend_key) = (Key::Scope(triage.id), Key::Spend(triage.id));
    let (root_row, spend_row) = (read(&root_key)?.ok_or(UNREAD)?, read(&spend_key)?);
    let at = |row: &Versioned| Expect::Version(row.version());
    let mut gained = Transaction::new()
        .check(root_key, at(&root_row))
        .check(spend_key, spend_row.as_ref().map_or(Expect::Absent, at));
    let Record::Scope(root) = root_row.into_record() else {
        return Err(UNREAD);
    };
    let spent = match spend_row.map(Versioned::into_record) {
        None => Some(Cost::from_billionths(0)),
        Some(Record::Spend(spend)) => spend.sum(),
        Some(_) => return Err(UNREAD),
    };
    let sum = spent.and_then(|spent| summed(projects, spent));
    if sum.is_none_or(|sum| sum > root.budget.cap()) {
        return Err(
            "the shares of TOD_PROJECTS and the triage root's spend sum to more than its cap",
        );
    }
    let now = records.now().map_err(|_| UNREAD)?;
    for (project, source) in lacking {
        let id = ScopeId::mint(clock.now(), entropy.next_u128())
            .filter(|id| *id != ScopeId::STORE)
            .ok_or("no scope id was minted for a project of TOD_PROJECTS")?;
        let (cursor, scope) = pair(&root, (project, source), id, now);
        gained = gained
            .put(Record::Scope(scope), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
    }
    records.commit(gained).map_err(|error| match error {
        CommitError::Unavailable => {
            "the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them"
        }
        _ => "the store refused the commit of the projects of TOD_PROJECTS",
    })
}
