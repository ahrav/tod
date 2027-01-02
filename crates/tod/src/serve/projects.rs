use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Alias, AliasSet, Budget, ContentHash, Cost, DeliveryKey, Key, Scope, ScopeId, ScopeName,
    SourceCursor, SourceId, Spend, Timestamp,
};

use super::setup::{STALE_AFTER_MS, is_root};
pub use crate::triage::projects::label;
use crate::triage::projects::{CURSORS, alias, named, push_hex, worded};
pub(super) use crate::triage::projects::{MOST, landed};

pub(super) const UNREAD: &str =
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
type Judged<'a> = (Listed, Scope, Vec<&'a Project>, Roster);

#[derive(Default)]
pub(super) struct Listed {
    pub root: Option<Scope>,
    /// `false` also where `stray` is `true`.
    pub sound: bool,
    /// `true` where a scope below the triage root stands behind no cursor in `stored`.
    pub stray: bool,
    /// `false` where the scan of the scopes failed.
    pub scanned: bool,
    pub stored: Vec<(SourceCursor, Scope)>,
    pub others: Vec<SourceId>,
    /// Each row of the triage root and of its projects that was read, at the version read or as absent.
    pub read: Vec<(Key, Expect)>,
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

/// `listed` reads each source cursor by one page and, on a root with a cursor of `triage`, each scope by one scan. Where the
/// scan fails, it gets the scope of each cursor by its key.
pub(super) fn listed(records: &dyn RecordStore) -> Option<Listed> {
    let page = records.records_with(&IndexEntry::Source, None, CURSORS);
    let landed = landed();
    let (mut page, key) = (page.ok()?, Key::SourceCursor(landed[1].clone()));
    let own = |row: &Versioned| row.record().key() == key;
    if page.len() == CURSORS.get() && !page.iter().any(own) {
        page.extend(records.get(&key).ok()?);
    }
    let triaged = page.iter().any(own);
    let scan = triaged.then(|| records.scan(RecordKind::Scope));
    let scanned = !matches!(scan, Some(Err(_)));
    let mut rows = scan.and_then(Result::ok).unwrap_or_default();
    let (mut cursors, mut read) = (Vec::new(), Vec::new());
    for row in page {
        read.push((row.record().key(), at(&row)));
        let Record::SourceCursor(cursor) = row.into_record() else {
            return None;
        };
        if !scanned {
            rows.extend(records.get(&Key::Scope(cursor.scope)).ok().flatten());
        }
        cursors.push(cursor);
    }
    let scopes = rows.iter().filter_map(|row| match row.record() {
        Record::Scope(scope) => Some((scope, at(row))),
        _ => None,
    });
    let scopes: Vec<_> = scopes.collect();
    let scope = |cursor: &SourceCursor| {
        let own = scopes.iter().find(|(scope, _)| scope.id == cursor.scope);
        own.map(|(scope, _)| Scope::clone(scope))
    };
    let triage = cursors.iter().find(|cursor| cursor.source == landed[1]);
    let triage = triage.and_then(scope).filter(is_root);
    let child = |scope: &Scope| {
        triage
            .as_ref()
            .is_some_and(|root| scope.parent == Some(root.id))
    };
    let (mut stored, mut others) = (Vec::new(), Vec::new());
    for cursor in cursors {
        if landed.contains(&cursor.source) {
            others.push(cursor.source);
            continue;
        }
        match scope(&cursor) {
            Some(scope) if child(&scope) => stored.push((cursor, scope)),
            _ => others.push(cursor.source),
        }
    }
    let mut stray = false;
    for (scope, at) in scopes {
        if child(scope) || triage.as_ref() == Some(scope) {
            read.push((Key::Scope(scope.id), at));
            stray |= child(scope) && stored.iter().all(|(_, own)| own.id != scope.id);
        }
    }
    let holds = |project| triage.as_ref().is_some_and(|root| sound(root, project));
    Some(Listed {
        sound: stored.iter().all(holds) && !stray,
        stray,
        scanned,
        root: triage,
        stored,
        others,
        read,
    })
}

fn at(row: &Versioned) -> Expect {
    Expect::Version(row.version())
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

/// `spend_of` reads the `Spend` of `scope` and puts its version or its absence into `read`.
pub(super) fn spend_of(
    records: &dyn RecordStore,
    scope: &Scope,
    read: &mut Vec<(Key, Expect)>,
) -> Result<Option<Spend>, &'static str> {
    let key = Key::Spend(scope.id);
    let row = records.get(&key).map_err(|_| UNREAD)?;
    read.push((key, row.as_ref().map_or(Expect::Absent, at)));
    match row.map(Versioned::into_record) {
        None => Ok(None),
        Some(Record::Spend(row)) if row.compartment == scope.compartment => Ok(Some(row)),
        Some(_) => Err(UNREAD),
    }
}

fn used(row: Option<Spend>) -> u128 {
    let sum = |row: Spend| row.sum().map_or(1 << 64, |sum| sum.billionths().into());
    row.map_or(0, sum)
}

impl Listed {
    /// The transaction puts each of `records` and checks every other row in `read`, each at the version read or as absent.
    pub(super) fn guarded(&self, records: impl IntoIterator<Item = Record>) -> Transaction {
        let mut judged = Transaction::new();
        for record in records {
            let key = record.key();
            let row = self.read.iter().find(|(read, _)| *read == key);
            judged = judged.put(record, row.map_or(Expect::Absent, |(_, at)| *at));
        }
        for (key, at) in &self.read {
            if judged.puts().iter().all(|put| put.key() != *key) {
                judged = judged.check(key.clone(), *at);
            }
        }
        judged
    }

    /// `summed_to` returns `Ok(())` where the caps of `root` and of the stored projects sum to `whole`.
    fn summed_to(
        &mut self,
        records: &dyn RecordStore,
        root: &Scope,
        whole: Option<Cost>,
    ) -> Result<(), String> {
        let shares: u128 = self.stored.iter().map(|(_, own)| part(own)).sum();
        if whole.map(|cap| cap.billionths().into()) == Some(part(root) + shares) {
            return Ok(());
        }
        let set = whole.map_or("unset".to_owned(), |cap| cap.billionths().to_string());
        let least = (used(spend_of(records, root, &mut self.read)?) + shares).max(1);
        let (sum, least) = (shown(part(root) + shares), shown(least));
        Err(format!(
            "TOD_SPEND_CAP is unset or differs from the stored triage cap with the projects' shares, {sum}; it is {set}, and the least that fits is {least}"
        ))
    }

    /// `fits` reads the `Spend` of each scope once, the root's first, and holds it to the scope's cap, and the root's to what
    /// `gains`, the sum of the shares to gain, leaves of its cap. It returns the first failure. With no stored project and
    /// nothing to gain it reads none.
    fn fits(&mut self, records: &dyn RecordStore, root: &Scope, gains: u128) -> Result<(), String> {
        let any = !self.stored.is_empty() || gains > 0;
        let projects = self.stored.iter().map(|(_, own)| own);
        for scope in any.then_some(root).into_iter().chain(projects) {
            let used = used(spend_of(records, scope, &mut self.read)?);
            let (own, part, spent) = (scope.id == root.id, part(scope), shown(used));
            if own && gains > 0 && used + gains > part {
                return Err(format!(
                    "the shares of TOD_PROJECTS and the triage root's spend, {spent}, sum to more than its cap, {part}"
                ));
            }
            if used > part {
                let named = alias(scope).filter(|name| label(name) == scope.name.as_str());
                let name = own.then_some("the triage root").or(named).ok_or(UNSOUND)?;
                return Err(format!(
                    "a root with projects serves no scope above its cap: {name} holds a spend with its reserved sum of {spent} over a cap of {part}"
                ));
            }
        }
        Ok(())
    }
}

fn rooted(records: &dyn RecordStore) -> Result<(Listed, Scope), &'static str> {
    let listed = admitted(records).ok_or(UNREAD)?;
    let root = listed.root.clone().ok_or(UNREAD)?;
    listed.sound.then_some((listed, root)).ok_or(UNSOUND)
}

/// `divided` returns `Ok(())` where the caps of the triage root and of its stored projects sum to `whole` and, on a root
/// with a stored project, the `Spend` of each scope stands inside its cap.
///
/// # Errors
///
/// The refusal's text. The sum of the caps is compared ahead of each `Spend`, and the first failure is returned.
pub(super) fn divided(records: &dyn RecordStore, whole: Option<Cost>) -> Result<(), String> {
    let (mut listed, root) = rooted(records)?;
    listed.summed_to(records, &root, whole)?;
    listed.fits(records, &root, 0)
}

fn shown(figure: u128) -> String {
    u64::try_from(figure).map_or("out of range".to_owned(), |figure| figure.to_string())
}

pub fn project_sources(records: &dyn RecordStore) -> Option<Vec<(String, SourceId)>> {
    admitted(records).filter(|listed| !listed.stray)?.named()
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

pub(super) fn compared(records: &dyn RecordStore, projects: &[Project]) -> Result<(), String> {
    matched(&rooted(records)?.0, projects).map(drop)
}

fn matched<'a>(
    listed: &Listed,
    projects: &'a [Project],
) -> Result<(Vec<&'a Project>, Roster), String> {
    let (mut passed_over, mut stored) = (Vec::new(), Roster::new());
    let mut lacking: Vec<_> = projects.iter().collect();
    for (cursor, scope) in &listed.stored {
        let name = alias(scope).ok_or(UNSOUND)?;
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
        stored.push((name.to_owned(), cursor.source.clone()));
    }
    if passed_over.is_empty() {
        return Ok((lacking, stored));
    }
    let entries = passed_over.join(" ");
    Err(format!(
        "TOD_PROJECTS lacks {entries}, which the root holds"
    ))
}

/// `gaining` judges a gain of `projects` over one read: the whole, the list and then the `Spend` of each scope.
fn gaining<'a>(
    records: &dyn RecordStore,
    projects: &'a [Project],
    whole: Option<Cost>,
) -> Result<Judged<'a>, String> {
    check_names(projects)?;
    let (mut listed, root) = rooted(records)?;
    listed.summed_to(records, &root, whole)?;
    let (lacking, roster) = matched(&listed, projects)?;
    let gained = lacking.iter().map(|own| u128::from(own.share.billionths()));
    listed.fits(records, &root, gained.sum())?;
    Ok((listed, root, lacking, roster))
}

#[cfg(feature = "host-os")]
/// Registers projects in a stopped data directory that holds a triage registration. The list must include every
/// stored project with its existing share. The directory lease covers comparison and commit. The commit lowers the cap of
/// the triage root by the shares of the projects that it registers. Ahead of each write `gaining` judges the gain, with
/// `whole` as the figure of `TOD_SPEND_CAP`, and a root that it refuses is left as it stood.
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
        checked = gaining(stores.records, projects, Some(whole)).map(drop);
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
    let (mut listed, mut root, lacking, mut roster) = gaining(records, projects, whole)?;
    let gained = lacking.iter().map(|own| (own.name.clone(), own.source()));
    roster.extend(gained);
    roster.sort_unstable();
    if lacking.is_empty() {
        return Ok(roster);
    }
    let now = records.now().map_err(|_| UNTIMED)?;
    let mut gained = Vec::new();
    for project in lacking {
        let id = ScopeId::mint(clock.now(), entropy.next_u128())
            .filter(|id| *id != ScopeId::STORE)
            .ok_or("no scope id was minted for a project of TOD_PROJECTS")?;
        let (cursor, scope) = pair(&root, project, id, now);
        let part = root.budget.cap().billionths() - project.share.billionths();
        root.budget = Budget::capped_at(Cost::from_billionths(part));
        listed.read.push((Key::Spend(id), Expect::Absent));
        gained.extend([Record::Scope(scope), Record::SourceCursor(cursor)]);
    }
    gained.push(Record::Scope(root));
    let gained = listed.guarded(gained);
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
