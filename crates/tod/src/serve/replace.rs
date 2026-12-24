use std::fs::{self, File};
use std::io;
use std::path::Path;

use tod_core::records::Timestamp;

use super::layout::SPOOL;
use super::run::POSITIONS;
use super::setup::{Opened, SOURCE};
use super::status::{range, read};
use crate::render::escape;

pub fn replace(
    root: &Path,
    opened: Opened,
    now: Timestamp,
    exchange: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<String, String> {
    let found = leftovers(root).map_err(|error| format!("the root did not list: {error}"))?;
    let refused = |text: String| format!("{text} found={found}");
    let ahead = read(&opened.spool, None, None);
    let (Some(left), Some(last), Some(acked)) = (ahead.left, ahead.last, ahead.acked) else {
        return Err(refused("the source's positions did not read".to_owned()));
    };
    if acked != last {
        let unread = last.saturating_sub(acked);
        return Err(refused(format!(
            "{unread} deliveries of the spool are not acknowledged (acknowledged={acked} last={last}); start \
             the service, stop it once it has taken the spool in and tod status reads unread=0, and say the \
             word again"
        )));
    }
    if left == POSITIONS {
        return Err(refused(format!(
            "the spool's whole range is left (left={left}); nothing is to replace"
        )));
    }
    let ms = now.as_millis();
    let (next, retired) = (format!("spool-next-{ms}"), format!("spool-retired-{ms}"));
    let (spool, beside) = (root.join(SPOOL), root.join(&next));
    let made = opened.spool.replacement(&beside, now).map_err(|error| {
        refused(format!(
            "the library made no replacement at {next}: {error}"
        ))
    })?;
    let behind = read(&made, None, None);
    let (Some(left_behind), Some(last_behind)) = (behind.left, behind.last) else {
        return Err(refused(format!(
            "the replacement stands unused at {next}: its positions did not read"
        )));
    };
    // The exchange moves the paths of both spool handles, so every handle closes first; `opened.lease` stays held.
    drop((made, opened.records, opened.blobs));
    drop((opened.spool, opened.sink));
    exchange(&spool, &beside).map_err(|error| {
        refused(format!(
            "no exchange; the replacement stands unused at {next}: {error}"
        ))
    })?;
    fs::rename(&beside, root.join(&retired))
        .and_then(|()| File::open(root)?.sync_all())
        .map_err(|error| {
            refused(format!(
                "the new spool stands under its name, and the old one's retiring to {retired} did not end: \
                 {error}"
            ))
        })?;
    Ok(format!(
        "spool source={SOURCE} left_ahead={left} left_behind={left_behind} range_ahead={} range_behind={} \
         last_ahead={last} last_behind={last_behind} retired={retired} found={found}",
        range(left),
        range(left_behind),
    ))
}

fn leftovers(root: &Path) -> io::Result<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("spool-") {
            names.push(escape(&name));
        }
    }
    names.sort();
    Ok(if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    })
}
