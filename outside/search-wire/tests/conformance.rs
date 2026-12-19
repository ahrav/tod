use std::sync::Arc;

use search_wire::WireSearch;
use search_wire::compare::{faulty, plain};
use search_wire::flaw::Flaw;
use search_wire::further::{CASES, Rig, further};
use search_wire::provider::Provider;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::search::{InMemorySearch, Search, conformance};
use tod_core::records::{CompartmentId, Key, ScopeId, SubjectId, Timestamp};

#[test]
fn the_ports_suite_over_the_adapter() {
    let search = WireSearch::new(Arc::new(Provider::default()));
    conformance(&search, 1);
    conformance(&search, 2);
}

#[test]
fn the_further_cases_over_the_adapter() {
    let rig = Rig::sound();
    further(&rig, 1);
    further(&rig, 2);
}

fn strict(provider: Arc<Provider>) -> Box<dyn Search> {
    Box::new(WireSearch::strict(provider))
}

#[test]
fn the_strict_adapter_serves_the_port() {
    let provider = Arc::new(Provider::default());
    let rig = Rig {
        search: strict(provider.clone()),
        other: strict(provider.clone()),
        provider,
    };
    for run in [1, 2] {
        conformance(&*rig.search, run);
        further(&rig, run);
    }
    for seed in 1..=5 {
        assert_eq!(plain(seed, 300, &strict).differing, 0, "seed {seed}");
        let tally = faulty(seed, 300, &strict);
        let wrong = (
            tally.wrong_ok,
            tally.wrong_kind,
            tally.quiet_err,
            tally.odd_kind,
        );
        assert_eq!(wrong, (0, 0, 0, 0), "seed {seed}");
    }
}

#[test]
fn a_strict_adapter_tells_a_view_behind_another_handles_write_and_refuses_more() {
    let at = Timestamp::from_millis(0);
    let mint = "time 0 lies inside the id range";
    let home = CompartmentId::of(ScopeId::mint(at, 1).expect(mint));
    let [first, second] = [3, 4].map(|n| Key::Subject(SubjectId::mint(at, n).expect(mint)));
    let provider = Arc::new(Provider::default());
    let writer = WireSearch::new(provider.clone());
    let (plain, strict) = (WireSearch::new(provider.clone()), strict(provider.clone()));
    assert_eq!(writer.index(home, first.clone(), "amber"), Ok(()));
    assert_eq!(writer.index(home, first.clone(), "emerald"), Ok(()));
    provider.rewind(1);
    let kind = |answer: Result<Vec<Key>, PortError>| answer.map_err(|error| error.kind());
    let stale = Err(PortErrorKind::Unavailable);
    assert_eq!(kind(plain.query(home, "amber", 8)), Ok(vec![first.clone()]));
    assert_eq!(kind(strict.query(home, "amber", 8)), stale);
    provider.settle();
    provider.lag(true);
    let hasty = WireSearch::flawed(provider.clone(), Flaw::IndexWithoutWait);
    assert_eq!(hasty.index(home, second, "birch"), Ok(()));
    assert_eq!(kind(plain.query(home, "emerald", 8)), Ok(vec![first]));
    assert_eq!(kind(strict.query(home, "emerald", 8)), stale);
}

struct Shared(Arc<InMemorySearch>);

impl Search for Shared {
    fn index(&self, compartment: CompartmentId, key: Key, text: &str) -> Result<(), PortError> {
        self.0.index(compartment, key, text)
    }

    fn query(
        &self,
        compartment: CompartmentId,
        text: &str,
        limit: usize,
    ) -> Result<Vec<Key>, PortError> {
        self.0.query(compartment, text, limit)
    }
}

#[test]
fn the_further_cases_over_the_in_memory_adapter() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut rows = Vec::new();
    for (name, case) in CASES {
        let memory = Arc::new(InMemorySearch::default());
        let rig = Rig {
            provider: Arc::default(),
            search: Box::new(Shared(memory.clone())),
            other: Box::new(Shared(memory)),
        };
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| case(&rig, 1)));
        rows.push((name, run.is_ok()));
    }
    std::panic::set_hook(hook);
    for (name, passed) in &rows {
        println!(
            "in-memory\t{name}\t{}",
            if *passed { "pass" } else { "red" }
        );
    }
    let passed: Vec<&str> = rows.iter().filter(|row| row.1).map(|row| row.0).collect();
    let expected = [
        "A part down",
        "B cut reply",
        "C past one page",
        "D view behind",
        "E index then seen",
        "J second handle",
        "K key kinds",
        "L wide limit",
        "M no text",
        "O empty text",
    ];
    assert_eq!(passed, expected);
}
