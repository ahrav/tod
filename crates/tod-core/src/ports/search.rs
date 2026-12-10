//! `Search` indexes text under a record's key in a compartment and finds keys by text in one compartment.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{CompartmentId, Key, ScopeId, SubjectId, Timestamp};

pub trait Search: Send + Sync {
    /// `index` holds `text` for `key` in `compartment`, replacing the text indexed there for `key` before.
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<(), PortError>;

    /// `query` gives at most `limit` keys whose text indexed in `compartment` matches `text`. Text indexed in
    /// another compartment never contributes to a match, even for a key that is indexed in both.
    fn query(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
    ) -> Result<Vec<Key>, PortError>;
}

/// Matches a key whose indexed text contains the query text, and gives keys in key order.
#[derive(Debug, Default)]
pub struct InMemorySearch {
    texts: Mutex<BTreeMap<(CompartmentId, Key), String>>,
}

impl Search for InMemorySearch {
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<(), PortError> {
        let mut texts = self.texts.lock().unwrap_or_else(PoisonError::into_inner);
        texts.insert((compartment, key), text.to_owned());
        Ok(())
    }

    fn query(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
    ) -> Result<Vec<Key>, PortError> {
        let texts = self.texts.lock().unwrap_or_else(PoisonError::into_inner);
        let hits = texts
            .iter()
            .filter(|((held, _), indexed)| *held == compartment && indexed.contains(text));
        Ok(hits.map(|((_, key), _)| key.clone()).take(limit).collect())
    }
}

/// The suite panics at the first broken rule. It indexes only into compartments it mints from `run`, so a
/// caller over a shared index passes a fresh `run` for each call. Its texts are words that share no substring,
/// and it compares result sets, so an adapter that matches words or substrings, in any order, passes.
pub fn conformance(search: &dyn Search, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let [home, other] = [1, 2].map(|n| CompartmentId::of(ScopeId::mint(at, draw | n).expect(mint)));
    let [first, second, third] =
        [3, 4, 5].map(|n| Key::Subject(SubjectId::mint(at, draw | n).expect(mint)));
    let found = |compartment, text: &str, limit| {
        let mut keys = search
            .query(compartment, text, limit)
            .expect("query answers");
        keys.sort_unstable();
        keys
    };
    for (compartment, key, text) in [
        (home, &first, "amber"),
        (home, &second, "amber birch"),
        (home, &third, "cobalt"),
        (other, &first, "amber"),
    ] {
        let text = format!("{text} {run:x}");
        assert_eq!(
            search.index(compartment, key.clone(), &text),
            Ok(()),
            "index answers"
        );
    }
    assert_eq!(
        found(home, "amber", 8),
        vec![first.clone(), second.clone()],
        "the keys whose text matches are found in their compartment"
    );
    assert_eq!(
        found(other, "amber", 8),
        vec![first.clone()],
        "each compartment gives its own keys"
    );
    assert_eq!(
        found(other, "cobalt", 8),
        Vec::new(),
        "a text indexed in one compartment is not found from another"
    );
    assert_eq!(
        found(home, "zircon", 8),
        Vec::new(),
        "a text no key holds matches none"
    );
    let one = found(home, "amber", 1);
    assert!(
        one == [first.clone()] || one == [second.clone()],
        "a query gives at most limit keys"
    );
    assert_eq!(
        found(home, "amber", 0),
        Vec::new(),
        "a limit of 0 gives none"
    );
    let replaced = format!("dahlia {run:x}");
    assert_eq!(
        search.index(home, third.clone(), &replaced),
        Ok(()),
        "index answers"
    );
    assert_eq!(
        found(home, "cobalt", 8),
        Vec::new(),
        "indexing a key again replaces its text"
    );
    assert_eq!(
        found(home, "dahlia", 8),
        vec![third],
        "the replacing text is found"
    );
}
