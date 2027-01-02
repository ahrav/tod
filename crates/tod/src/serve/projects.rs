use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Alias, AliasSet, Budget, ContentHash, Cost, DeliveryKey, Key, Scope, ScopeId, ScopeName,
    SourceCursor, SourceId, Timestamp,
};

use super::setup::{STALE_AFTER_MS, read_root_of};
pub use crate::triage::projects::label;
use crate::triage::projects::{CURSORS, alias, named, push_hex, worded};
pub(super) use crate::triage::projects::{MOST, landed};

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
        Self::held_key_of(&self.name, id)
    }

    pub(super) fn held_key_of(name: &str, id: &DeliveryKey) -> DeliveryKey {
        let hash = ContentHash::of(id.as_str().as_bytes());
        let mut key = label(name);
        key.push('/');
        push_hex(&mut key, hash.as_bytes());
        DeliveryKey::new(&key).expect("91 bytes stand inside a key's bound")
    }
}

pub(super) type Roster = Vec<(String, SourceId)>;
type Compared<'a> = (Scope, Vec<&'a Project>, Roster, Vec<Scope>);

#[derive(Default)]
pub(super) struct Listed {
    pub root: Option<Scope>,
    /// `true` where the read of the root failed. `root` is then `None`.
    pub root_unread: bool,
    /// `false` also where a scope below the triage root stands behind no cursor in `stored`.
    pub sound: bool,
    /// `false` where the scan of the scopes failed.
    pub scanned: bool,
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

fn summed(projects: &[Project], first: Cost) -> Option<Cost> {
    let mut shares = projects.iter().map(|project| project.share);
    shares.try_fold(first, Cost::checked_add)
}

pub(super) fn source(name: &str) -> SourceId {
    SourceId::new(&label(name)).expect("a label stands inside a source's bound")
}

pub(super) fn listed(records: &dyn RecordStore) -> Option<Listed> {
    let page = records.records_with(&IndexEntry::Source, None, CURSORS);
    let landed = landed();
    let triage = read_root_of(records, &landed[1]);
    let root_unread = triage.is_err();
    let triage = triage.ok().flatten().map(|(_, root)| root);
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
    let scopes = records.scan(RecordKind::Scope);
    let stray = |row: &Versioned| match row.record() {
        Record::Scope(scope) => child(scope) && stored.iter().all(|(_, own)| own.id != scope.id),
        _ => false,
    };
    let strays = scopes.as_ref().is_ok_and(|rows| rows.iter().any(stray));
    Some(Listed {
        sound: stored.iter().all(holds) && !strays,
        scanned: scopes.is_ok(),
        root: triage,
        root_unread,
        stored,
        others,
    })
}

fn sound(root: &Scope, (cursor, scope): &(SourceCursor, Scope)) -> bool {
    scope.id != ScopeId::STORE
        && scope.is_well_formed()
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

pub(super) fn admitted(records: &dyn RecordStore) -> Option<Listed> {
    let (listed, landed) = (listed(records)?, landed());
    let known = listed.others.iter().all(|other| landed.contains(other));
    (known && listed.scanned).then_some(listed)
}

impl Listed {
    pub(super) fn named(&self) -> Option<Vec<(String, SourceId)>> {
        let mut scopes = BTreeMap::new();
        let named = |(cursor, scope): &(SourceCursor, Scope)| {
            let name = alias(scope)?.to_owned();
            let own = *scopes.entry(name.clone()).or_insert(scope.id) == scope.id;
            own.then(|| (name, cursor.source.clone()))
        };
        self.stored.iter().map(named).collect()
    }
}

fn part(scope: &Scope) -> u128 {
    u128::from(scope.budget.cap().billionths())
}

fn used(records: &dyn RecordStore, scope: &Scope) -> Result<u128, &'static str> {
    let row = records.get(&Key::Spend(scope.id)).map_err(|_| UNREAD)?;
    match row.map(Versioned::into_record) {
        None => Ok(0),
        Some(Record::Spend(row)) if row.compartment == scope.compartment => {
            Ok(row.sum().map_or(1 << 64, |sum| sum.billionths().into()))
        }
        Some(_) => Err(UNREAD),
    }
}

/// `summed_to` returns `Ok(())` where the caps of `root` and of `projects` sum to `whole`.
fn summed_to(
    records: &dyn RecordStore,
    (root, projects): (&Scope, &[Scope]),
    whole: Option<Cost>,
) -> Result<(), String> {
    let shares: u128 = projects.iter().map(part).sum();
    if whole.map(|cap| cap.billionths().into()) == Some(part(root) + shares) {
        return Ok(());
    }
    let set = whole.map_or("unset".to_owned(), |cap| cap.billionths().to_string());
    let least = (used(records, root)? + shares).max(1);
    let (sum, least) = (shown(part(root) + shares), shown(least));
    Err(format!(
        "TOD_SPEND_CAP is unset or differs from the stored triage cap with the projects' shares, {sum}; it is {set}, and the least that fits is {least}"
    ))
}

/// `divided` returns `Ok(())` where the caps of the triage root and of its stored projects sum to `whole` and, on a root
/// with a stored project, the `Spend` of each scope stands inside its cap.
///
/// # Errors
///
/// The refusal's text. The sum of the caps is compared ahead of each `Spend`, and the first failure is returned.
pub(super) fn divided(records: &dyn RecordStore, whole: Option<Cost>) -> Result<(), String> {
    let listed = admitted(records).ok_or(UNREAD)?;
    let root = listed.root.ok_or(UNREAD)?;
    if !listed.sound {
        return Err(UNSOUND.to_owned());
    }
    let projects: Vec<_> = listed.stored.into_iter().map(|(_, own)| own).collect();
    summed_to(records, (&root, &projects), whole)?;
    let own = (!projects.is_empty()).then_some(&root);
    for scope in own.into_iter().chain(&projects) {
        let (used, part) = (used(records, scope)?, part(scope));
        if used > part {
            let own = (scope.id == root.id).then_some("the triage root");
            let named = alias(scope).filter(|name| label(name) == scope.name.as_str());
            let name = own.or(named).ok_or(UNSOUND)?;
            let used = shown(used);
            return Err(format!(
                "a root with projects serves no scope above its cap: {name} holds a spend with its reserved sum of {used} over a cap of {part}"
            ));
        }
    }
    Ok(())
}

fn shown(figure: u128) -> String {
    u64::try_from(figure).map_or("out of range".to_owned(), |figure| figure.to_string())
}

pub fn project_sources(records: &dyn RecordStore) -> Option<Vec<(String, SourceId)>> {
    admitted(records)?.named()
}

pub(super) fn roster(records: &dyn RecordStore) -> Result<Vec<(String, SourceId)>, &'static str> {
    let listed = admitted(records).ok_or(UNREAD)?;
    if listed.stored.len() > MOST {
        return Err(CROWDED);
    }
    if !listed.sound {
        return Err(UNSOUND);
    }
    let mut stored = listed.named().ok_or(UNSOUND)?;
    stored.sort_unstable();
    Ok(stored)
}

pub(super) fn compared<'a>(
    records: &dyn RecordStore,
    projects: &'a [Project],
) -> Result<Compared<'a>, String> {
    let (mut passed_over, mut stored, mut shared) = (Vec::new(), Roster::new(), Vec::new());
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
        stored.push((name.to_owned(), cursor.source));
        shared.push(scope);
    }
    if passed_over.is_empty() {
        return Ok((root, lacking, stored, shared));
    }
    let entries = passed_over.join(" ");
    Err(format!(
        "TOD_PROJECTS lacks {entries}, which the root holds"
    ))
}

#[cfg(feature = "host-os")]
/// Registers projects in a stopped data directory that holds a triage registration. The list must include every
/// stored project with its existing share. The directory lease covers comparison and commit. The commit lowers the cap of
/// the triage root by the shares of the projects that it registers. Ahead of each write `divided` compares the stored caps
/// with `whole`, the figure of `TOD_SPEND_CAP`, and a root that it refuses is left as it stood.
///
/// `gain` requires a path to the data directory:
///
/// ```
/// # use tod_core::ports::{clock::Clock, entropy::Entropy, record_store::RecordStore};
/// # use tod_core::records::Cost;
/// # fn attempt(data: &std::path::Path, whole: Cost, store: &dyn RecordStore, ids: (&dyn Clock, &dyn Entropy)) {
/// let _ = tod::serve::projects::gain(data, whole, ids, &[]);
/// # }
/// ```
///
/// ```compile_fail,E0308
/// # use tod_core::ports::{clock::Clock, entropy::Entropy, record_store::RecordStore};
/// # use tod_core::records::Cost;
/// # fn attempt(data: &std::path::Path, whole: Cost, store: &dyn RecordStore, ids: (&dyn Clock, &dyn Entropy)) {
/// let _ = tod::serve::projects::gain(store, whole, ids, &[]);
/// # }
/// ```
pub fn gain(
    data: &std::path::Path,
    whole: Cost,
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
    let mut checked = Ok(());
    let opened = super::wire::judged_where(data, lease, |stores| {
        checked = divided(stores.records, Some(whole));
        checked.is_ok()
    });
    let opened = opened.map_err(|refusal| refusal.to_string())?;
    checked?;
    gain_locked(&*opened.records, ids, projects, Some(whole))
}

pub(super) fn gain_locked(
    records: &dyn RecordStore,
    ids: (&dyn Clock, &dyn Entropy),
    projects: &[Project],
    whole: Option<Cost>,
) -> Result<(), String> {
    gain_roster_locked(records, ids, projects, whole).map(drop)
}

pub(super) fn gain_roster_locked(
    records: &dyn RecordStore,
    (clock, entropy): (&dyn Clock, &dyn Entropy),
    projects: &[Project],
    whole: Option<Cost>,
) -> Result<Roster, String> {
    let read = |key: &Key| records.get(key).map_err(|_| UNREAD);
    check_names(projects)?;
    let (mut root, lacking, mut roster, shared) = compared(records, projects)?;
    summed_to(records, (&root, &shared), whole)?;
    let gained = lacking.iter().map(|own| (own.name.clone(), own.source()));
    roster.extend(gained);
    roster.sort_unstable();
    if lacking.is_empty() {
        return Ok(roster);
    }
    let (root_key, spend_key) = (Key::Scope(root.id), Key::Spend(root.id));
    let judged = |row: &Versioned| *row.record() == Record::Scope(root.clone());
    let root_row = read(&root_key)?.filter(judged).ok_or(UNREAD)?;
    let spend_row = read(&spend_key)?;
    let at = |row: &Versioned| Expect::Version(row.version());
    let mut gained =
        Transaction::new().check(spend_key, spend_row.as_ref().map_or(Expect::Absent, at));
    for scope in shared {
        let (key, judged) = (Key::Scope(scope.id), Record::Scope(scope));
        let row = read(&key)?.filter(|row| *row.record() == judged);
        gained = gained.check(key, at(&row.ok_or(UNREAD)?));
    }
    let spent = match spend_row.map(Versioned::into_record) {
        None => Some(Cost::from_billionths(0)),
        Some(Record::Spend(spend)) if spend.compartment == root.compartment => spend.sum(),
        Some(_) => return Err(UNREAD.to_owned()),
    };
    let add = |sum: Cost, own: &&Project| sum.checked_add(own.share);
    let (sum, cap) = (
        spent.and_then(|spent| lacking.iter().try_fold(spent, add)),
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
        let part = root.budget.cap().billionths() - project.share.billionths();
        root.budget = Budget::capped_at(Cost::from_billionths(part));
        gained = gained
            .check(Key::Spend(id), Expect::Absent)
            .put(Record::Scope(scope), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
    }
    gained = gained.put(Record::Scope(root), at(&root_row));
    let answer = records.commit(gained).map_err(|error| match error {
        CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid => {
            "the store refused the commit of the projects of TOD_PROJECTS"
        }
        _ => {
            "the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them"
        }
    });
    answer?;
    Ok(roster)
}

#[cfg(test)]
mod tests;
