use std::collections::BTreeMap;

use retrieval_socket::desk::words;
use tod_core::identity::WorkspaceId;
use tod_core::ports::retrieval::{MemoryKey, Revision, SourceName};
use tod_kernel::{Gathered, Item, KernelError};

pub type Labels = BTreeMap<(WorkspaceId, SourceName, MemoryKey), Vec<Revision>>;

#[derive(Debug, PartialEq, Eq)]
pub struct Heard {
    pub kind: String,
    pub ranked: Vec<String>,
    pub more: bool,
    pub gaps: String,
}

/// `heard` labels each known revision by its one-based position in `labels` for `(workspace, source, key)`.
pub fn heard(
    result: &Result<Gathered, KernelError>,
    labels: &Labels,
    workspace: WorkspaceId,
) -> Heard {
    let (kind, items, more, gaps) = match result {
        Ok(Gathered::Whole { items, more }) => ("whole", items, *more, String::new()),
        Ok(Gathered::Partial { items, more, gaps }) => ("partial", items, *more, words(gaps)),
        Err(error) => {
            return Heard {
                kind: format!("error {error:?}"),
                ranked: Vec::new(),
                more: false,
                gaps: String::new(),
            };
        }
    };
    let named = |item: &Item| {
        let Item::Memory {
            source,
            key,
            revision,
            content,
            ..
        } = item
        else {
            return format!("{item:?}");
        };
        let made = labels.get(&(workspace, source.clone(), key.clone()));
        let place = made.and_then(|made| made.iter().position(|known| known == revision));
        let label = place.map_or_else(|| "unknown".to_owned(), |place| (place + 1).to_string());
        let text = String::from_utf8_lossy(content.as_bytes());
        format!("{}:{}@{label}={text}", source.as_str(), key.as_str())
    };
    Heard {
        kind: kind.to_owned(),
        ranked: items.iter().map(named).collect(),
        more,
        gaps,
    }
}

pub fn class(mine: &Heard, theirs: &Heard) -> Option<String> {
    let cut = if mine.more && theirs.more {
        ", more on both sides"
    } else if mine.gaps.contains(" part") && theirs.gaps.contains(" part") {
        ", a part on both sides"
    } else {
        ""
    };
    if mine.kind != theirs.kind {
        return Some(format!("kind: {} | {}{cut}", mine.kind, theirs.kind));
    }
    if mine.gaps != theirs.gaps {
        return Some(format!("gaps{cut}"));
    }
    let sorted = |heard: &Heard| {
        let mut items = heard.ranked.clone();
        items.sort();
        items
    };
    let (own, other) = (sorted(mine), sorted(theirs));
    let named = if own.len() != other.len() {
        "count of items"
    } else if own != other {
        "set of items"
    } else if mine.ranked != theirs.ranked {
        "order of the same items"
    } else if mine.more != theirs.more {
        "more"
    } else {
        return None;
    };
    Some(format!("{named}{cut}"))
}
