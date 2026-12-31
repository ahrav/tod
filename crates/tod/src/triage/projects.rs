use std::collections::BTreeSet;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, RecordStore, Versioned};
use tod_core::records::{Alias, CompartmentId, ContentHash, Key, Scope, ScopeId, SourceId};

use super::route::Source;

pub(crate) const MOST: usize = 8;
pub(crate) const CURSORS: PageLimit =
    PageLimit::new(MOST + 3).expect("11 lies inside the page bound");
const PART: usize = 100;
pub(crate) const NAME_MAX: usize = 2 * PART + 1;
const _: () = assert!(NAME_MAX <= Alias::MAX_LEN);
const LABEL: &str = "p-";
const WORD: usize = 64;

pub(crate) type Projects = Vec<(ScopeId, String)>;

pub(crate) fn named(text: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    let part = |part: &str| matches!(part.len(), 1..=PART) && part.bytes().all(allowed);
    text.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

pub(crate) fn worded(text: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    matches!(text.len(), 1..=WORD) && text.bytes().all(allowed)
}

pub(super) fn tabled(pairs: &[(ScopeId, String)]) -> bool {
    let (mut ids, mut names) = (BTreeSet::new(), BTreeSet::new());
    let mut own = pairs.iter();
    pairs.len() <= MOST && own.all(|(id, name)| named(name) && ids.insert(id) && names.insert(name))
}

pub(crate) fn landed() -> [SourceId; 2] {
    [Source::Held, Source::Triage].map(Source::id)
}

pub(crate) fn alias(scope: &Scope) -> Option<&str> {
    let mut aliases = scope.aliases.iter().map(Alias::as_str);
    let first = aliases.next().filter(|name| named(name))?;
    aliases.next().is_none().then_some(first)
}

#[must_use]
pub fn label(name: &str) -> String {
    let hash = ContentHash::of(name.as_bytes());
    let prefix = &hash.as_bytes()[..12];
    let mut label = String::with_capacity(LABEL.len() + 2 * prefix.len());
    label.push_str(LABEL);
    push_hex(&mut label, prefix);
    label
}

pub(crate) fn push_hex(text: &mut String, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    text.reserve(2 * bytes.len());
    for &byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
}

pub(crate) fn scopes(
    records: &dyn RecordStore,
    home: CompartmentId,
) -> Result<Projects, PortError> {
    let unread = |found: &str| PortError::new(PortErrorKind::Unavailable, found);
    let crowded = || unread("the store holds more source cursors than a start admits");
    let (landed, mut scopes) = (landed(), Projects::new());
    let page = records.records_with(&IndexEntry::Source, None, CURSORS)?;
    if page.len() == CURSORS.get() {
        return Err(crowded());
    }
    let cursors = page.into_iter().map(|row| match row.into_record() {
        Record::SourceCursor(cursor) => Ok(cursor),
        _ => Err(unread("a row of the source index is no source cursor")),
    });
    let cursors = cursors.collect::<Result<Vec<_>, _>>()?.into_iter();
    let (own, further): (Vec<_>, Vec<_>) =
        cursors.partition(|cursor| landed.contains(&cursor.source));
    let triage = own.iter().find(|cursor| cursor.source == landed[1]);
    let triage = triage.map(|cursor| cursor.scope);
    for cursor in further {
        let scope = records.get(&Key::Scope(cursor.scope))?;
        let name = match scope.as_ref().map(Versioned::record) {
            Some(Record::Scope(scope)) if scope.parent.is_some() && scope.parent == triage => {
                if scope.compartment != home || cursor.compartment != home {
                    return Err(unread(&format!(
                        "a stored project's scope {} or cursor is outside the task's compartment",
                        cursor.scope
                    )));
                }
                alias(scope).filter(|name| label(name) == cursor.source.as_str())
            }
            _ => None,
        };
        let name = name.ok_or_else(|| {
            let scope = cursor.scope;
            unread(&format!(
                "a stored project's scope {scope}, its parent or its one name bound to the cursor did not read"
            ))
        })?;
        let scope = cursor.scope;
        if scopes.iter().any(|(id, own)| *id == scope || own == name) {
            return Err(unread(&format!(
                "a stored project's scope id or name stands twice, at scope {scope}"
            )));
        }
        scopes.push((scope, name.to_owned()));
    }
    if scopes.len() > MOST {
        return Err(crowded());
    }
    Ok(scopes)
}
