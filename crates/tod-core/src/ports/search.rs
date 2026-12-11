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
    /// another compartment never contributes to a match, even for a key that is indexed in both. A query made
    /// after `index` answers `Ok` sees the new text and no longer the text it replaced. A query gives every
    /// distinct matching key when they number at most `limit`, and `limit` of them when more match.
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
/// caller over a shared index passes a fresh `run` for each call. Each query is the whole text of every key it
/// must find and no substring of a text it must miss, and the suite compares result sets, so an adapter that
/// matches whole texts, words or substrings, in any order, passes. One key holds a different text in each of the
/// two compartments, and a key whose text only it holds stands between two keys of another text.
pub fn conformance(search: &dyn Search, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let [home, other] = [1, 2].map(|n| CompartmentId::of(ScopeId::mint(at, draw | n).expect(mint)));
    let [first, second, third, fourth] =
        [3, 4, 5, 6].map(|n| Key::Subject(SubjectId::mint(at, draw | n).expect(mint)));
    let found = |compartment, text: &str, limit| {
        let mut keys = search
            .query(compartment, text, limit)
            .expect("query answers");
        keys.sort_unstable();
        keys
    };
    let index = |compartment, key: &Key, text: &str| {
        let indexed = search.index(compartment, key.clone(), text);
        assert_eq!(indexed, Ok(()), "index answers");
    };
    index(home, &first, "amber");
    index(home, &second, "birch");
    index(home, &third, "amber");
    index(other, &first, "dahlia");
    index(other, &fourth, "amber");
    let both = vec![first.clone(), third.clone()];
    assert_eq!(
        found(home, "amber", 8),
        both,
        "the keys whose text matches are found in their compartment"
    );
    assert_eq!(
        found(other, "amber", 8),
        vec![fourth.clone()],
        "each compartment gives its own keys"
    );
    assert_eq!(
        found(other, "dahlia", 8),
        vec![first.clone()],
        "a key holds its own text in each compartment"
    );
    for (compartment, text) in [(home, "dahlia"), (other, "birch")] {
        let message = "a text indexed in one compartment is not found from another";
        assert_eq!(found(compartment, text, 8), Vec::new(), "{message}");
    }
    assert_eq!(
        found(home, "zircon", 8),
        Vec::new(),
        "a text no key holds matches none"
    );
    let one = found(home, "amber", 1);
    assert!(
        one == [first.clone()] || one == [third.clone()],
        "a query gives at most limit keys"
    );
    assert_eq!(
        found(home, "birch", 1),
        vec![second.clone()],
        "a limit counts matching keys"
    );
    assert_eq!(
        found(other, "amber", 1),
        vec![fourth.clone()],
        "a limit counts the compartment's keys"
    );
    assert_eq!(
        found(home, "amber", 0),
        Vec::new(),
        "a limit of 0 gives none"
    );
    index(home, &first, "emerald");
    assert_eq!(
        found(home, "amber", 8),
        vec![third],
        "indexing a key again replaces its text"
    );
    assert_eq!(
        found(home, "emerald", 8),
        vec![first.clone()],
        "the replacing text is found"
    );
    assert_eq!(
        found(home, "birch", 8),
        vec![second],
        "a replacement leaves other keys' texts"
    );
    assert_eq!(
        found(other, "dahlia", 8),
        vec![first],
        "a replacement leaves the key's text elsewhere"
    );
    assert_eq!(
        found(other, "amber", 8),
        vec![fourth],
        "a replacement leaves other compartments"
    );
}
