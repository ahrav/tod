use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::Arc;

use tod_core::records::Timestamp;
use tod_intake_spool::{FILE_NAME, LOCK_FILE};

use super::layout::SPOOL;
use super::run::POSITIONS;
use super::setup::{Opened, SOURCE};
use super::status::{range, read};
use crate::render::escape;
use crate::stores::{Lock, stands};

const MOVED: &str = "the root does not read as the directory under the lease";

/// `replace` puts a new spool in place of the drained, partly used one under `root` and returns the report line.
///
/// `root` must remain the directory that `opened` was opened on and `opened.lease` locks. `opened` must own all four
/// handles exclusively. `replace` calls `exchange` at most once, on `<root>/spool` and `<root>/spool-next-<ms>`, where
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
    let found = if found.is_empty() {
        "-".to_owned()
    } else {
        found.join(",")
    };
    let ended = |text: String| format!("{text} found={found}");
    replaced(root, opened, now, exchange)
        .map(ended)
        .map_err(ended)
}

fn replaced(
    root: &Path,
    opened: Opened,
    now: Timestamp,
    exchange: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<String, String> {
    // Locals drop in reverse order of declaration, so `lease` outlives the four handles on every return.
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
    if left == POSITIONS {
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
    // `exchanged` moves the paths of `spool` and `made`, so all five handles drop first; `lease` stays held.
    drop((made, spool, records, blobs, sink));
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
    let beside = root.join(next);
    let files = names(&beside, "")
        .map_err(|error| format!("no exchange; the entries of {next} did not list: {error}"))?;
    if files != [FILE_NAME, LOCK_FILE] {
        let files = files.join(",");
        return Err(format!(
            "no exchange; the replacement stands unused at {next} with the entries {files}"
        ));
    }
    if !lease.stands(root) {
        return Err(format!(
            "no exchange; {MOVED}, and the replacement was made as {next}"
        ));
    }
    exchange(&root.join(SPOOL), &beside).map_err(|error| {
        format!("no exchange; the replacement stands unused at {next}: {error}")
    })?;
    fs::rename(&beside, root.join(retired))
        .and_then(|()| File::open(root)?.sync_all())
        .map_err(|error| {
            format!(
                "the new spool stands under its name, and the old one's retiring to {retired} did not end: \
                 {error}"
            )
        })
}

fn names(dir: &Path, opening: &str) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(opening) {
            names.push(escape(&name));
        }
    }
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use super::{FILE_NAME, LOCK_FILE, exchanged};
    use crate::stores::{Scratch, lock};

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
        fs::remove_file(&files[1]).expect("the lock file is removed");
        let text =
            "no exchange; the replacement stands unused at spool-next-1 with the entries spool.db";
        assert_eq!(refused(&root, &root), text, "a spool with no lock file");
        fs::remove_file(&files[0]).expect("the main file is removed");
        fs::remove_dir(&next).expect("the replacement is removed");
        let text = "no exchange; the entries of spool-next-1 did not list: ";
        let answer = refused(&root, &root);
        assert!(answer.starts_with(text), "{answer}");
        let dirs = [root.join("spool"), root, other, case.path().to_path_buf()];
        case.remove(&[], &dirs)
            .expect("the case's names are removed");
    }
}
