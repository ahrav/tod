//! The pause of one scope, which the kernel puts where a call was billed above its quote.

use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{Alert, Key, Note, Scope, ScopeId};

use super::projects::{Projects, scopes};
use super::route::Source;

const UNREAD: &str = "the rows of the triage root did not read";
/// The one line of `tod status` where `lines` answers `None`, so that no pause is hidden.
pub(crate) const UNLISTED: &str = "alert kind=pause subject=- reason=the_projects_did_not_read";
const UNNAMED: &str = "the root holds no project of that name";
const UNKNOWN: &str = "the commit's outcome is unknown; tod status shows what stands";
const REFUSED: &str = "the store refused the commit, and nothing was written";

/// Each stored project's scope, and the triage root's under its source's name.
fn named(records: &dyn RecordStore) -> Option<Projects> {
    let row = records.get(&Key::SourceCursor(Source::Triage.id())).ok()?;
    let Some(Record::SourceCursor(root)) = row.map(|row| row.into_record()) else {
        return Some(Projects::new());
    };
    let mut named = scopes(records, root.compartment).ok()?;
    named.push((root.scope, Source::Triage.name().to_owned()));
    Some(named)
}

fn read(records: &dyn RecordStore, scope: ScopeId) -> Option<(u64, Scope)> {
    let row = records.get(&Key::Scope(scope)).ok()??;
    match (row.version(), row.into_record()) {
        (version, Record::Scope(scope)) => Some((version, scope)),
        _ => None,
    }
}

/// One line for each paused scope, or `None` where a scope does not read. The note's id holds the version ahead of the
/// pause, and `tod spend cap` moves the row behind it, so the look goes back over eight moves.
pub(crate) fn lines(records: &dyn RecordStore, blobs: &dyn BlobStore) -> Option<Vec<String>> {
    let line = |(scope, name): (ScopeId, String)| {
        let (version, held) = read(records, scope)?;
        let Some(onset) = held.paused_at else {
            return Some(None);
        };
        let note = (0..version).rev().take(9).find_map(|expected| {
            let pause = Alert::Pause {
                scope,
                onset,
                expected,
            };
            match records.get(&Key::Note(pause.id()?)).ok()??.into_record() {
                Record::Note(note) => Some(note),
                _ => None,
            }
        });
        let text = |note: &Note| blobs.get(note.compartment, &note.body).ok()?;
        let text = note.as_ref().and_then(text).unwrap_or_default();
        let (at, text) = (onset.as_millis(), String::from_utf8_lossy(&text));
        let figures = text.split_once('\n').map_or("-", |(_, figures)| figures);
        let recorded = if note.is_some() { "yes" } else { "no" };
        Some(Some(format!(
            "alert kind=pause subject={name} onset_ms={at} recorded={recorded} reason=billed_above_its_quote {figures} resume=tod_resume_with_this_subject_behind_the_root"
        )))
    };
    let lines: Option<Vec<_>> = named(records)?.into_iter().map(line).collect();
    Some(lines?.into_iter().flatten().collect())
}

/// `resume` ends the pause of the scope that `name` names and no other.
pub(crate) fn resume(records: &dyn RecordStore, name: &str) -> Result<String, &'static str> {
    let mut named = named(records).ok_or(UNREAD)?.into_iter();
    let (scope, _) = named.find(|(_, own)| own == name).ok_or(UNNAMED)?;
    let (version, mut held) = read(records, scope).ok_or(UNREAD)?;
    let was = held.paused_at.take().map(|was| was.as_millis().to_string());
    if was.is_some() {
        let put = Transaction::new().put(Record::Scope(held), Expect::Version(version));
        records.commit(put).map_err(|error| match error {
            CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid => REFUSED,
            _ => UNKNOWN,
        })?;
    }
    let was = was.unwrap_or_else(|| "-".to_owned());
    Ok(format!(
        "resume project={name} paused=no was_paused_at_ms={was}"
    ))
}
