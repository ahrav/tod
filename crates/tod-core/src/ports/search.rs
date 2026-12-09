//! `Search` indexes text under a record's key in a compartment and finds keys by text in one compartment.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{CompartmentId, Key, ScopeId, SubjectId, Timestamp};

pub trait Search: Send + Sync {
    /// `index` holds `text` for `key` in `compartment`, replacing the text indexed there for `key` before.
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<(), PortError>;

    /// `query` gives at most `limit` keys indexed in `compartment` whose text matches `text`; a key indexed in
    /// another compartment never matches.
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
/// caller over a shared index passes a fresh `run` for each call.
pub fn conformance(search: &dyn Search, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let [home, other] = [1, 2].map(|n| CompartmentId::of(ScopeId::mint(at, draw | n).expect(mint)));
    let key = Key::Subject(SubjectId::mint(at, draw).expect(mint));
    let text = format!("conformance text {run:x}");
    assert_eq!(
        search.index(home, key.clone(), &text),
        Ok(()),
        "index answers"
    );
    assert_eq!(
        search.query(home, &text, 8),
        Ok(vec![key]),
        "an indexed text is found in its compartment"
    );
    assert_eq!(
        search.query(other, &text, 8),
        Ok(Vec::new()),
        "a text indexed in one compartment is not found from another"
    );
    assert_eq!(
        search.query(home, &text, 0),
        Ok(Vec::new()),
        "a query gives at most limit keys"
    );
}
