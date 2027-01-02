use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{Budget, Cost, Key, Note, NoteId, Scope, Spend};

use super::projects::{Listed, MOST, admitted};
use super::setup::Opened;
use super::status;
use crate::cli::SpendAct;
use crate::triage::projects::{alias, label};
use crate::triage::route::Source;

const ROOTLESS: &str = "the root holds no triage root, so no spend and no cap";
const UNREAD: &str = "the rows of the triage root did not read";
const UNNAMED: &str = "the root holds no project of that name";
const UNSTORED: &str = "the text of the act's note was not stored";
const PAST: &str = "the triage root's cap with what this share leaves passes the range of a cap";
const UNTIMED: &str = "the store's time is past the range of an id";
const UNKNOWN: &str = "the commit's outcome is unknown; tod status shows what stands";
const REFUSED: &str = "the store refused the commit, and nothing was written";

/// When the act's figure differs from the stored one, `write` commits the `Spend` for `SpendAct::Carry` or the `Scope`
/// for `SpendAct::Cap` together with its `Note` in one `Transaction`. See
/// `docs/decisions/666-tod-spend-carries-a-spend-onto-a-stopped-root-and-moves-its.md`.
///
/// For a `SpendAct::Share` whose figure differs, the `Transaction` puts the `Scope` of the triage root beside the
/// `Scope` of the project, and the sum of the two caps stays. A raise also checks the `Spend` row of the triage root.
///
/// `write` returns the scope's `spend` line followed by `project=` for an act with a name, or by `whole_billionths=` for
/// `SpendAct::Cap` on a root with a stored project, then by `was_billionths` and `written`. For that `SpendAct::Cap`
/// `was_billionths` is the former sum of the caps. An accepted act whose figure equals the stored one commits nothing and
/// returns `written=no`.
///
/// `write` holds `opened.lease` until `write_locked` returns. The lease keeps `projects::gain` out between the listing
/// of the stored projects and the commit, which checks the two rows of the act's scope.
///
/// # Errors
///
/// `write` returns the refusal's text. `UNKNOWN` can follow a commit that stands. After `UNSTORED`, `UNTIMED`,
/// `UNKNOWN` or `REFUSED` the blob store can hold the note's text.
pub fn write(opened: Opened, act: &SpendAct) -> Result<String, String> {
    write_locked(&*opened.records, &*opened.blobs, act)
}

pub(super) fn write_locked(
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    act: &SpendAct,
) -> Result<String, String> {
    let whole = |listed: &Listed| {
        let sound = listed.sound && listed.stored.len() <= MOST;
        !listed.root_unread && sound && listed.named().is_some()
    };
    let listed = admitted(records).filter(whole).ok_or(UNREAD)?;
    let root = listed.root.ok_or(ROOTLESS)?;
    let (source, id, project) = match act {
        SpendAct::Carry(_, Some(name)) | SpendAct::Share(_, name) => {
            let mut stored = listed.stored.iter();
            let own = stored.find(|(_, scope)| alias(scope) == Some(name));
            let own = own.filter(|(_, scope)| label(name) == scope.name.as_str());
            let (cursor, scope) = own.ok_or(UNNAMED)?;
            (cursor.source.clone(), scope.id, format!(" project={name}"))
        }
        SpendAct::Cap(whole) if !listed.stored.is_empty() => {
            let whole = format!(" whole_billionths={whole}");
            (Source::Triage.id(), root.id, whole)
        }
        SpendAct::Carry(_, None) | SpendAct::Cap(_) => {
            (Source::Triage.id(), root.id, String::new())
        }
    };
    let (scope_key, spend_key) = (Key::Scope(id), Key::Spend(id));
    let read = |key: &Key| {
        let row = records.get(key).map_err(|_| UNREAD)?;
        Ok::<_, &str>(row.map(|row| (Expect::Version(row.version()), row.into_record())))
    };
    let Some((scope_at, Record::Scope(mut scope))) = read(&scope_key)? else {
        return Err(UNREAD.to_owned());
    };
    let now = records.now().map_err(|_| UNREAD)?;
    let spend_of = |scope: &Scope| match read(&Key::Spend(scope.id))? {
        None => Ok((Expect::Absent, Spend::new(scope.id, scope.compartment, now))),
        Some((at, Record::Spend(row))) if row.compartment == scope.compartment => Ok((at, row)),
        Some(_) => Err(UNREAD),
    };
    let (spend_at, mut spend) = spend_of(&scope)?;
    let wide = |cost: Cost| u128::from(cost.billionths());
    let held = spend.holds.iter().map(|hold| wide(hold.amount)).sum();
    let shares = listed.stored.iter();
    let shares = shares.map(|(_, scope)| wide(scope.budget.cap())).sum();
    let part = wide(scope.budget.cap());
    let (word, was, figure) = match act {
        SpendAct::Carry(figure, _) => ("carry", wide(spend.settled), *figure),
        SpendAct::Cap(figure) => ("cap", part + shares, figure.get()),
        SpendAct::Share(figure, _) => ("cap", part, figure.get()),
    };
    refused(act, figure, [wide(spend.settled), held, shares])?;
    let wanted = u128::from(figure);
    let mut put = Transaction::new();
    if matches!(act, SpendAct::Share(..)) && wanted != was {
        let Some((root_at, Record::Scope(mut root))) = read(&Key::Scope(root.id))? else {
            return Err(UNREAD.to_owned());
        };
        let cap = root.budget.cap().billionths();
        let both = u128::from(cap) + was;
        if wanted > was {
            let (spent_at, row) = spend_of(&root)?;
            let spent = row.sum().map(wide);
            if spent.is_none_or(|spent| wanted + spent > both) {
                let spent = spent.map_or("out of range".to_owned(), |spent| spent.to_string());
                return Err(format!(
                    "this raise and the triage root's spend, {spent}, sum to more than its cap, {cap}"
                ));
            }
            put = put.check(Key::Spend(root.id), spent_at);
        }
        root.budget = budget(both - wanted)?;
        put = put.put(Record::Scope(root), root_at);
    }
    let (unread, written) = if wanted == was {
        (UNREAD, "no")
    } else {
        let text = format!("tod spend v1: {word} from {was} to {figure}");
        let body = blobs.put(scope.compartment, text.as_bytes());
        let body = body.map_err(|_| UNSTORED)?;
        let (head, _) = body.as_bytes().split_first_chunk().expect("32 bytes");
        let note = NoteId::mint(now, u128::from_be_bytes(*head)).ok_or(UNTIMED)?;
        let mut note = Note::new(note, body, scope.scope, scope.compartment, now);
        let figure = Cost::from_billionths(figure);
        let (other, other_at, row, row_at) = match act {
            SpendAct::Carry(..) => {
                spend.settled = figure;
                (scope_key, scope_at, Record::Spend(spend), spend_at)
            }
            SpendAct::Cap(_) | SpendAct::Share(..) => {
                scope.budget = budget(part + wanted - was)?;
                (spend_key, spend_at, Record::Scope(scope.clone()), scope_at)
            }
        };
        note.sources = vec![row.key()];
        let put = put.check(other, other_at).put(row, row_at);
        let put = put.put(Record::Note(note), Expect::Absent);
        records.commit(put).map_err(|error| match error {
            CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid => REFUSED,
            _ => UNKNOWN,
        })?;
        (UNKNOWN, "yes")
    };
    let line = status::spend(records, &source, &scope).ok_or(unread)?;
    Ok(format!(
        "{line}{project} was_billionths={was} written={written}"
    ))
}

fn budget(figure: u128) -> Result<Budget, &'static str> {
    let figure = u64::try_from(figure).map_err(|_| PAST)?;
    Ok(Budget::capped_at(Cost::from_billionths(figure)))
}

fn refused(act: &SpendAct, figure: u64, sums: [u128; 3]) -> Result<(), String> {
    let [settled, held, shares] = sums;
    let (wide, both) = (u128::from(figure), settled + held);
    match act {
        SpendAct::Carry(..) if wide < settled => Err(format!(
            "the carry {figure} is below the stored spend {settled}; a carry only raises"
        )),
        SpendAct::Carry(..) if wide + held > u128::from(u64::MAX) => Err(format!(
            "the carry {figure} with the reserved sum {held} passes the range of a spend"
        )),
        SpendAct::Cap(_) if shares > 0 && wide < shares + both => Err(format!(
            "the cap {figure} is below the stored projects' shares with the triage root's spend and its reserved sum, {}",
            shares + both
        )),
        SpendAct::Cap(_) | SpendAct::Share(..) if wide < both => Err(format!(
            "the cap {figure} is below the stored spend with its reserved sum, {both} (settled {settled}, \
             reserved {held})"
        )),
        SpendAct::Carry(..) | SpendAct::Cap(_) | SpendAct::Share(..) => Ok(()),
    }
}
