use std::sync::Arc;

use search_wire::WireSearch;
use search_wire::provider::{Fault, Provider};
use tod_core::port_error::PortError;
use tod_core::ports::search::Search;
use tod_core::records::{CompartmentId, Key, ScopeId, SubjectId, Timestamp};

fn shown<T>(answer: Result<T, PortError>, ok: impl Fn(T) -> String) -> String {
    match answer {
        Ok(value) => ok(value),
        Err(error) => format!("Err({:?}) \"{}\"", error.kind(), error.detail()),
    }
}

fn keys(answer: Result<Vec<Key>, PortError>) -> String {
    shown(answer, |keys| format!("Ok({} keys)", keys.len()))
}

struct Table {
    provider: Arc<Provider>,
    search: WireSearch,
    other: WireSearch,
    home: CompartmentId,
    bare: CompartmentId,
    keys: Vec<Key>,
    rows: Vec<(String, String)>,
}

impl Table {
    fn new() -> Self {
        let at = Timestamp::from_millis(0);
        let mint = "time 0 lies inside the id range";
        let [home, bare] = [1, 2].map(|n| CompartmentId::of(ScopeId::mint(at, n).expect(mint)));
        let key = |n: u128| Key::Subject(SubjectId::mint(at, n).expect(mint));
        let provider = Arc::new(Provider::default());
        let table = Self {
            search: WireSearch::new(provider.clone()),
            other: WireSearch::new(provider.clone()),
            provider,
            home,
            bare,
            keys: (3..7).map(key).collect(),
            rows: Vec::new(),
        };
        for key in &table.keys {
            let indexed = table.search.index(home, key.clone(), "amber");
            assert_eq!(indexed, Ok(()));
        }
        table
    }

    fn query(&mut self, name: &str, text: &str, limit: usize) {
        let answer = keys(self.search.query(self.home, text, limit));
        self.provider.settle();
        self.rows.push((name.to_owned(), answer));
    }

    fn index(&mut self, name: &str, text: &str) {
        let answer = self.search.index(self.home, self.keys[0].clone(), text);
        let answer = shown(answer, |()| "Ok(())".to_owned());
        self.provider.settle();
        self.rows.push((name.to_owned(), answer));
    }
}

const NO_ANSWER: [(&str, Fault); 6] = [
    ("unavailable, not reached", Fault::NotReached),
    ("unavailable, declined with 429", Fault::Status(429)),
    ("unavailable, declined with 503", Fault::Status(503)),
    ("unavailable, answered 500", Fault::Status(500)),
    ("unavailable, no reply", Fault::Dropped),
    ("unavailable, a reply that is no answer", Fault::Garbled),
];

#[test]
fn the_value_handed_on_for_each_outcome_at_the_provider() {
    let mut table = Table::new();
    table.query("keys, complete", "amber", 8);
    table.query("empty, complete: no text matches", "zircon", 8);
    let bare = table.search.query(table.bare, "amber", 8);
    table.rows.push((
        "empty, complete: the compartment holds no text".to_owned(),
        keys(bare),
    ));
    table.query("more match than limit", "amber", 2);
    table.provider.down(0, true);
    table.query("partial, one shard of four down", "amber", 8);
    table.provider.down(0, true);
    table.query("partial, one shard down, limit 2", "amber", 2);
    table.provider.cut_after(Some(1));
    table.query("partial, the reply cut at one hit", "amber", 8);
    table.provider.rewind(1);
    table.query("stale, behind this handle's index call", "amber", 8);
    let first = table.keys[0].clone();
    assert_eq!(table.other.index(table.home, first, "emerald"), Ok(()));
    table.provider.rewind(1);
    table.query("stale, behind another handle's index call", "amber", 8);
    table.provider.deny(&table.home.scope().to_bytes(), true);
    table.query("denied", "amber", 8);
    table.query("rejected, an empty query text", "", 8);
    for (name, fault) in NO_ANSWER {
        table.provider.arm(fault);
        table.query(name, "amber", 8);
    }
    table.index("index: held", "amber");
    table.provider.stall(true);
    table.index("index: stale, held and not yet searchable", "amber");
    table.provider.deny(&table.home.scope().to_bytes(), true);
    table.index("index: denied", "amber");
    table.index("index: rejected, a text past the bound", &"a".repeat(5_000));
    for (name, fault) in NO_ANSWER {
        table.provider.arm(fault);
        table.index(&format!("index: {name}"), "amber");
    }
    table.provider.arm(Fault::Lost);
    table.index("index: held, the reply lost", "amber");
    for (name, value) in &table.rows {
        println!("{name}\t{value}");
    }
    let values: Vec<&str> = table
        .rows
        .iter()
        .map(|row| &row.1[..row.1.len().min(16)])
        .collect();
    let expected = [
        "Ok(4 keys)",
        "Ok(0 keys)",
        "Ok(0 keys)",
        "Ok(2 keys)",
        "Err(Unavailable)",
        "Ok(2 keys)",
        "Err(Unavailable)",
        "Err(Unavailable)",
        "Ok(4 keys)",
        "Err(Refused) \"de",
        "Err(Refused) \"re",
        "Err(Unavailable)",
        "Err(Unavailable)",
        "Err(Unavailable)",
        "Err(OutcomeUnkno",
        "Err(OutcomeUnkno",
        "Err(OutcomeUnkno",
        "Ok(())",
        "Err(OutcomeUnkno",
        "Err(Refused) \"de",
        "Err(Refused) \"re",
        "Err(Unavailable)",
        "Err(Unavailable)",
        "Err(Unavailable)",
        "Err(OutcomeUnkno",
        "Err(OutcomeUnkno",
        "Err(OutcomeUnkno",
        "Err(OutcomeUnkno",
    ];
    assert_eq!(values, expected);
}
