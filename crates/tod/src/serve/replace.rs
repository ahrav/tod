use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::Arc;

use tod_core::ports::record_store::{IndexEntry, Record, RecordStore};
use tod_core::records::{SourceId, Timestamp};
use tod_intake_spool::{FILE_NAME, LOCK_FILE};

use super::layout::SPOOL;
use super::run::POSITIONS;
use super::setup::{Handles, Opened, SOURCE};
use super::status::{range, read};
use crate::render::escape;
use crate::stores::{Lock, Unlocked, lock, stands};

const MOVED: &str = "the root does not read as the directory under the lease";

/// `replace` puts a new spool in place of the drained, partly used one under `root` and returns the report line.
///
/// `root` must remain the directory that `opened` was opened on and `opened.lease` locks. `opened` must exclusively own
/// all four handles. Close every other handle on `<root>/spool` in every process before calling `replace` and keep
/// those handles closed until `replace` returns. `opened.lease` binds the programs that take it.
/// After `replace` closes its own handles, it tries to lock `<root>/spool`. It immediately releases the lock on success
/// and refuses the exchange if another open handle holds that lock.
///
/// `replace` calls `exchange` at most once, on `spool` and `spool-next-<ms>` under the canonical path to `root`.
/// `<ms>` is `now` in milliseconds. `exchange` must swap the two names, or return an error with both names unchanged.
/// `replace` holds `opened.lease` until the retiring rename and the root's sync end.
///
/// # Errors
///
/// `replace` returns the refusal's text. An error before the exchange can leave an unused `spool-next-<ms>`. An error
/// of the retiring rename or the root's sync follows a completed exchange: the new spool stands at `<root>/spool`, and
/// the old one at `spool-next-<ms>` or `spool-retired-<ms>`.
pub fn replace(
    root: &Path,
    opened: Opened,
    now: Timestamp,
    exchange: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<String, String> {
    if !opened.lease.stands(root) {
        return Err(format!("{MOVED}; nothing was made"));
    }
    let found = names(root, &format!("{SPOOL}-"))
        .map_err(|error| format!("the root did not list: {error}"))?;
    let found = joined(&found);
    let ended = |text: String| format!("{text} found={found}");
    replaced(root, opened, now, exchange)
        .map(ended)
        .map_err(ended)
}

pub fn replaceable(root: &Path, opened: Handles<'_>, now: Timestamp) -> bool {
    let Some(listed) = super::projects::listed(opened.records) else {
        return false;
    };
    let spool = opened.spool;
    let projects = listed.stored.into_iter().map(|(cursor, _)| cursor.source);
    let sources: Vec<_> = super::projects::landed()
        .into_iter()
        .chain(projects)
        .collect();
    let drained = |source| {
        spool
            .last(source)
            .is_ok_and(|last| spool.acked(source) == Ok(last))
    };
    let left: Result<Vec<_>, _> = sources.iter().map(|source| spool.left(source)).collect();
    let retired = root.join(format!("{SPOOL}-retired-{}", now.as_millis()));
    sources.iter().all(drained)
        && left.is_ok_and(|left| left.iter().any(|left| *left != POSITIONS))
        && stands(&retired).is_ok_and(|taken| !taken)
}

fn replaced(
    root: &Path,
    opened: Opened,
    now: Timestamp,
    exchange: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<String, String> {
    // Locals drop in reverse order of declaration, so `lease` outlives each handle that `Arc::into_inner` returns.
    // If `Arc::into_inner` returns `None`, the remaining owners control the handle's lifetime.
    let lease = opened.lease;
    let (Some(records), Some(blobs), Some(spool), Some(sink)) = (
        Arc::into_inner(opened.records),
        Arc::into_inner(opened.blobs),
        Arc::into_inner(opened.spool),
        Arc::into_inner(opened.sink),
    ) else {
        return Err("another owner shares a handle of the root; nothing was made".to_owned());
    };
    let ahead = read(&spool, None, None);
    let (Some(left), Some(last), Some(acked)) = (ahead.left, ahead.last, ahead.acked) else {
        return Err("the source's positions did not read".to_owned());
    };
    if acked != last {
        let unread = last.saturating_sub(acked);
        return Err(format!(
            "{unread} deliveries of the spool are not acknowledged (acknowledged={acked} last={last}); start \
             the service, stop it once it has taken the spool in and tod status reads unread=0, and say the \
             word again"
        ));
    }
    let landed = super::projects::landed();
    let [_, triage] = &landed;
    let check = |source: &SourceId| {
        let name = source.as_str();
        let unread = |error| format!("the positions of {name} did not read: {error}");
        let end = spool.last(source).map_err(unread)?.get();
        let taken = spool.acked(source).map_err(unread)?.get();
        if taken != end {
            let remedy = if source == triage {
                "run the configured service to acknowledge the deliveries, stop it, and retry replace-spool"
            } else {
                "keep this spool until the project's deliveries are acknowledged"
            };
            return Err(format!(
                "deliveries of the spool's source {name} are not acknowledged (acknowledged={taken} \
                 last={end}); {remedy}"
            ));
        }
        Ok(spool.left(source).map_err(unread)? == POSITIONS)
    };
    let mut whole = check(triage)? && left == POSITIONS;
    let limit = super::projects::CURSORS;
    let cursors = records
        .records_with(&IndexEntry::Source, None, limit)
        .map_err(|error| format!("the source cursors did not read: {error}"))?;
    if cursors.len() == limit.get() {
        return Err(super::projects::CROWDED.to_owned());
    }
    for row in cursors {
        let Record::SourceCursor(cursor) = row.into_record() else {
            return Err("the source index held another kind of record".to_owned());
        };
        if !landed.contains(&cursor.source) {
            whole &= check(&cursor.source)?;
        }
    }
    if whole {
        return Err(format!(
            "the spool's whole range is left (left={left}); nothing is to replace"
        ));
    }
    let ms = now.as_millis();
    let [next, retired] = ["next", "retired"].map(|role| format!("{SPOOL}-{role}-{ms}"));
    let taken = stands(&root.join(&retired))
        .map_err(|error| format!("the name {retired} did not read: {error}; nothing was made"))?;
    if taken {
        return Err(format!("an entry stands at {retired}; nothing was made"));
    }
    let made = spool
        .replacement(&root.join(&next), now)
        .map_err(|error| format!("the library made no replacement at {next}: {error}"))?;
    let behind = read(&made, None, None);
    let (Some(left_behind), Some(last_behind)) = (behind.left, behind.last) else {
        return Err(format!(
            "the replacement stands unused at {next}: its positions did not read"
        ));
    };
    // `exchanged` moves the paths of `spool` and `made`, so the five handles that `replaced` owns drop first, and
    // `spool` drops last of them; `lease` stays held.
    drop((made, records, blobs, sink, spool));
    exchanged(root, &lease, [&next, &retired], exchange)?;
    Ok(format!(
        "spool source={SOURCE} left_ahead={left} left_behind={left_behind} range_ahead={} range_behind={} \
         last_ahead={last} last_behind={last_behind} retired={retired}",
        range(left),
        range(left_behind),
    ))
}

fn exchanged(
    root: &Path,
    lease: &Lock,
    [next, retired]: [&str; 2],
    exchange: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    let files = names(&root.join(next), "");
    // If a writer bypasses `lease` and appends a delivery to `spool` between the spool lock's release and a
    // successful exchange, `replace` retires that delivery unread.
    let free = lock(&root.join(SPOOL)).map(drop);
    // Resolve `root` before the exchange because its path may traverse the spool being renamed.
    let Some(root) = fs::canonicalize(root).ok().filter(|dir| lease.stands(dir)) else {
        return Err(format!(
            "no exchange; {MOVED}, and the replacement was made as {next}"
        ));
    };
    let files = files
        .map_err(|error| format!("no exchange; the entries of {next} did not list: {error}"))?;
    let mut whole = [FILE_NAME, LOCK_FILE];
    whole.sort_unstable();
    let unused = format!("no exchange; the replacement stands unused at {next}");
    if files != whole {
        return Err(format!("{unused} with the entries {}", joined(&files)));
    }
    free.map_err(|unlocked| match unlocked {
        Unlocked::Held => format!("{unused}: another open handle holds the spool"),
        Unlocked::Failed(kind) => format!("{unused}: the spool did not lock: {kind}"),
    })?;
    let beside = root.join(next);
    exchange(&root.join(SPOOL), &beside).map_err(|error| format!("{unused}: {error}"))?;
    fs::rename(&beside, root.join(retired))
        .and_then(|()| File::open(root)?.sync_all())
        .map_err(|error| {
            format!(
                "the new spool stands under its name, and the old one's retiring to {retired} did not end: \
                 {error}"
            )
        })
}

fn joined(names: &[String]) -> String {
    if names.is_empty() {
        return "-".to_owned();
    }
    names.join(",")
}

fn names(dir: &Path, opening: &str) -> io::Result<Vec<String>> {
    let entries = fs::read_dir(dir)?.map(|entry| entry.map(|entry| entry.file_name()));
    sorted_names(entries, opening)
}

fn sorted_names(
    entries: impl Iterator<Item = io::Result<std::ffi::OsString>>,
    opening: &str,
) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in entries {
        let name = entry?;
        let name = name.to_string_lossy();
        if name.starts_with(opening) {
            names.push(escape(&name));
        }
    }
    names.sort_unstable();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use super::{FILE_NAME, LOCK_FILE, exchanged};
    use crate::stores::{Scratch, lock};

    #[test]
    fn leftover_names_sort_by_escaped_bytes_in_either_listing_order() {
        let mut entries = ["spool-a b", "records", "spool-aZ"];
        let expected = ["spool-aZ", r"spool-a\x20b"];
        for _ in 0..2 {
            let names = entries.map(|name| Ok(name.into()));
            assert_eq!(
                super::sorted_names(names.into_iter(), "spool-").unwrap(),
                expected
            );
            entries.reverse();
        }
    }

    fn refused(root: &Path, leased: &Path) -> String {
        let lease = lock(leased).expect("the lease");
        let inode = || fs::metadata(root.join("spool")).expect("the spool").ino();
        let before = inode();
        let names = ["spool-next-1", "spool-retired-1"];
        let answer = exchanged(root, &lease, names, |_, _| panic!("an exchange"));
        assert_eq!(inode(), before, "the spool under its name");
        assert!(!root.join("spool-retired-1").exists(), "no retired name");
        answer.expect_err("a refusal")
    }

    #[test]
    fn a_replacement_with_another_entry_and_a_root_that_moved_are_refused_ahead_of_the_exchange() {
        let binary = std::env::current_exe().expect("the test binary");
        let place = binary.parent().expect("the test binary's directory");
        let case = Scratch::new(place, "replace-exchanged").expect("a new scratch directory");
        let (root, other) = (case.path().join("data"), case.path().join("other"));
        let next = root.join("spool-next-1");
        for dir in [&root, &other, &root.join("spool"), &next] {
            fs::create_dir(dir).expect("a directory");
        }
        let files = [FILE_NAME, LOCK_FILE, "spool.db-wal"].map(|name| next.join(name));
        for file in &files {
            fs::write(file, "x").expect("a file");
        }
        let text = "no exchange; the replacement stands unused at spool-next-1 with the entries \
                    spool.db,spool.db-wal,spool.lock";
        assert_eq!(refused(&root, &root), text, "a log beside a closed spool");
        fs::remove_file(&files[2]).expect("the log is removed");
        let text = "no exchange; the root does not read as the directory under the lease, and the replacement \
                    was made as spool-next-1";
        assert_eq!(refused(&root, &other), text, "a lease of another directory");
        let held = lock(&root.join("spool")).expect("another open of the spool");
        let text = "no exchange; the replacement stands unused at spool-next-1: another open handle holds \
                    the spool";
        assert_eq!(refused(&root, &root), text, "a spool that another holds");
        drop(held);
        let (spool, kept) = (root.join("spool"), next.join("kept"));
        fs::write(&kept, "x").expect("a file of another opening");
        let text = "no exchange; the replacement stands unused at spool-next-1 with the entries \
                    kept,spool.db,spool.lock";
        assert_eq!(refused(&root, &root), text, "an entry of another opening");
        fs::remove_file(&kept).expect("the file is removed");
        fs::remove_dir(&spool).expect("the spool is removed");
        fs::write(&spool, "x").expect("a file under the spool's name");
        let text = "no exchange; the replacement stands unused at spool-next-1: the spool did not lock: not a \
                    directory";
        assert_eq!(refused(&root, &root), text, "a spool that does not lock");
        fs::remove_file(&spool).expect("the file is removed");
        fs::create_dir(&spool).expect("the spool's directory again");
        fs::rename(&files[1], &files[2]).expect("a log in the lock file's place");
        let text = "no exchange; the replacement stands unused at spool-next-1 with the entries \
                    spool.db,spool.db-wal";
        assert_eq!(refused(&root, &root), text, "two entries, one a log");
        fs::remove_file(&files[2]).expect("the log is removed");
        let text =
            "no exchange; the replacement stands unused at spool-next-1 with the entries spool.db";
        assert_eq!(refused(&root, &root), text, "a spool with no lock file");
        fs::remove_file(&files[0]).expect("the main file is removed");
        let text = "no exchange; the replacement stands unused at spool-next-1 with the entries -";
        assert_eq!(refused(&root, &root), text, "a directory with no entry");
        fs::remove_dir(&next).expect("the replacement is removed");
        let text = "no exchange; the root does not read as the directory under the lease, and the replacement \
                    was made as spool-next-1";
        assert_eq!(
            refused(&root, &other),
            text,
            "no replacement at a moved root"
        );
        let text = "no exchange; the entries of spool-next-1 did not list: ";
        let answer = refused(&root, &root);
        assert!(answer.starts_with(text), "{answer}");
        let dirs = [root.join("spool"), root, other, case.path().to_path_buf()];
        case.remove(&[], &dirs)
            .expect("the case's names are removed");
    }
}
