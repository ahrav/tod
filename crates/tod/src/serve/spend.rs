use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{CommitError, Record, RecordStore};
use tod_core::records::{Budget, Cost, Note, NoteId, Spend};

use super::projects::{Listed, MOST, admitted, spend_of};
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
/// `Scope` of the project, and the sum of the two caps stays. A raise also reads the `Spend` row of the triage root.
///
/// `write` returns the scope's `spend` line followed by `project=` for an act with a name, or by `whole_billionths=` for
/// `SpendAct::Cap` on a root with a stored project, then by `was_billionths` and `written`. For that `SpendAct::Cap`
/// `was_billionths` is the former sum of the caps. An accepted act whose figure equals the stored one commits nothing and
/// returns `written=no`.
///
/// `write` holds `opened.lease` until `write_locked` returns. `write_locked` reads each row of `Listed::read` once, and its
/// `Transaction` puts or checks each of them at the version read or as absent. The `spend` line is read behind the commit.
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
    let whole =
        |listed: &Listed| listed.sound && listed.stored.len() <= MOST && listed.named().is_some();
    let mut listed = admitted(records).filter(whole).ok_or(UNREAD)?;
    let mut root = listed.root.clone().ok_or(ROOTLESS)?;
    let (source, mut scope, project) = match act {
        SpendAct::Carry(_, Some(name)) | SpendAct::Share(_, name) => {
            let mut stored = listed.stored.iter();
            let own = stored.find(|(_, scope)| alias(scope) == Some(name));
            let own = own.filter(|(_, scope)| label(name) == scope.name.as_str());
            let (cursor, scope) = own.ok_or(UNNAMED)?;
            let project = format!(" project={name}");
            (cursor.source.clone(), scope.clone(), project)
        }
        SpendAct::Cap(whole) if !listed.stored.is_empty() => {
            let whole = format!(" whole_billionths={whole}");
            (Source::Triage.id(), root.clone(), whole)
        }
        SpendAct::Carry(_, None) | SpendAct::Cap(_) => {
            (Source::Triage.id(), root.clone(), String::new())
        }
    };
    let now = records.now().map_err(|_| UNREAD)?;
    let row = spend_of(records, &scope, &mut listed.read).map_err(|_| UNREAD)?;
    let mut spend = row.unwrap_or_else(|| Spend::new(scope.scope, scope.compartment, now));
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
    let mut puts = Vec::new();
    if matches!(act, SpendAct::Share(..)) && wanted != was {
        let cap = root.budget.cap().billionths();
        let both = u128::from(cap) + was;
        if wanted > was {
            let row = spend_of(records, &root, &mut listed.read).map_err(|_| UNREAD)?;
            let spent = row.map_or(Some(0), |row| row.sum().map(wide));
            if spent.is_none_or(|spent| wanted + spent > both) {
                let spent = spent.map_or("out of range".to_owned(), |spent| spent.to_string());
                return Err(format!(
                    "this raise and the triage root's spend, {spent}, sum to more than its cap, {cap}"
                ));
            }
        }
        root.budget = budget(both - wanted)?;
        puts.push(Record::Scope(root));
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
        let row = match act {
            SpendAct::Carry(..) => {
                spend.settled = figure;
                Record::Spend(spend)
            }
            SpendAct::Cap(_) | SpendAct::Share(..) => {
                scope.budget = budget(part + wanted - was)?;
                Record::Scope(scope.clone())
            }
        };
        note.sources = vec![row.key()];
        puts.extend([row, Record::Note(note)]);
        let put = listed.guarded(puts);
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
