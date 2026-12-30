use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{Budget, Cost, Key, Note, NoteId, Spend};

use super::projects::{Listed, admitted};
use super::status;
use crate::cli::SpendAct;
use crate::triage::projects::alias;
use crate::triage::route::Source;

const ROOTLESS: &str = "the root holds no triage root, so no spend and no cap";
const UNREAD: &str = "the rows of the triage root did not read";
const UNNAMED: &str = "the root holds no project of that name";
const UNSTORED: &str = "the text of the act's note was not stored";
const UNTIMED: &str = "the store's time is past the range of an id";
const UNKNOWN: &str = "the commit's outcome is unknown; tod status shows what stands";
const REFUSED: &str = "the store refused the commit, and nothing was written";

/// When `figure` changes, `write` commits the `Spend` for `SpendAct::Carry` or the `Scope` for `SpendAct::Cap` together
/// with its `Note` in one `Transaction`. See
/// `docs/decisions/666-tod-spend-carries-a-spend-onto-a-stopped-root-and-moves-its.md`.
pub fn write(
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    act: &SpendAct,
) -> Result<String, String> {
    let named = |listed: &Listed| !listed.root_unread && listed.named().is_some();
    let listed = admitted(records).filter(named).ok_or(UNREAD)?;
    let root = listed.root.ok_or(ROOTLESS)?;
    let mut stored = listed.stored.iter();
    let (source, id, project) = match act {
        SpendAct::Carry(_, Some(name)) => {
            let own = stored.find(|(_, scope)| alias(scope) == Some(name));
            let (cursor, scope) = own.ok_or(UNNAMED)?;
            (cursor.source.clone(), scope.id, format!(" project={name}"))
        }
        _ => (Source::Triage.id(), root.id, String::new()),
    };
    let (scope_key, spend_key) = (Key::Scope(id), Key::Spend(id));
    let read = |key| {
        let row = records.get(key).map_err(|_| UNREAD)?;
        Ok::<_, &str>(row.map(|row| (Expect::Version(row.version()), row.into_record())))
    };
    let Some((scope_at, Record::Scope(mut scope))) = read(&scope_key)? else {
        return Err(UNREAD.to_owned());
    };
    let spend_row = read(&spend_key)?;
    let now = records.now().map_err(|_| UNREAD)?;
    let (spend_at, mut spend) = match spend_row {
        None => (Expect::Absent, Spend::new(id, scope.compartment, now)),
        Some((at, Record::Spend(spend))) => (at, spend),
        Some(_) => return Err(UNREAD.to_owned()),
    };
    let wide = |cost: Cost| u128::from(cost.billionths());
    let held = spend.holds.iter().map(|hold| wide(hold.amount)).sum();
    let shares = listed.stored.iter();
    let shares = shares.map(|(_, scope)| wide(scope.budget.cap())).sum();
    refused(act, wide(spend.settled), held, shares)?;
    let (word, was, figure) = match *act {
        SpendAct::Carry(figure, _) => ("carry", spend.settled, figure),
        SpendAct::Cap(figure) => ("cap", scope.budget.cap(), figure),
    };
    let was = was.billionths();
    let (mut unread, mut written) = (UNREAD, "no");
    if figure != was {
        let text = format!("tod spend v1: {word} from {was} to {figure}");
        let body = blobs.put(scope.compartment, text.as_bytes());
        let body = body.map_err(|_| UNSTORED)?;
        let (head, _) = body.as_bytes().split_first_chunk().expect("32 bytes");
        let note = NoteId::mint(now, u128::from_be_bytes(*head)).ok_or(UNTIMED)?;
        let mut note = Note::new(note, body, scope.scope, scope.compartment, now);
        let (figure, put) = (Cost::from_billionths(figure), Transaction::new());
        let put = match act {
            SpendAct::Carry(..) => {
                note.sources = vec![spend_key];
                spend.settled = figure;
                put.check(scope_key, scope_at)
                    .put(Record::Spend(spend), spend_at)
            }
            SpendAct::Cap(_) => {
                note.sources = vec![scope_key];
                scope.budget = Budget::capped_at(figure);
                put.check(spend_key, spend_at)
                    .put(Record::Scope(scope.clone()), scope_at)
            }
        };
        let put = put.put(Record::Note(note), Expect::Absent);
        records.commit(put).map_err(|error| match error {
            CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid => REFUSED,
            _ => UNKNOWN,
        })?;
        (unread, written) = (UNKNOWN, "yes");
    }
    let line = status::spend(records, &source, &scope).ok_or(unread)?;
    Ok(format!(
        "{line}{project} was_billionths={was} written={written}"
    ))
}

fn refused(act: &SpendAct, settled: u128, held: u128, shares: u128) -> Result<(), String> {
    let both = settled + held;
    let (SpendAct::Carry(figure, _) | SpendAct::Cap(figure)) = *act;
    let wide = u128::from(figure);
    Err(match act {
        SpendAct::Carry(..) if wide < settled => {
            format!("the carry {figure} is below the stored spend {settled}; a carry only raises")
        }
        SpendAct::Carry(..) if wide + held > u128::from(u64::MAX) => {
            format!("the carry {figure} with the reserved sum {held} passes the range of a spend")
        }
        SpendAct::Cap(_) if wide < both => format!(
            "the cap {figure} is below the stored spend with its reserved sum, {both} (settled {settled}, \
             reserved {held})"
        ),
        SpendAct::Cap(_) if wide < shares => {
            format!("the cap {figure} is below the sum of the stored projects' shares, {shares}")
        }
        _ => return Ok(()),
    })
}
