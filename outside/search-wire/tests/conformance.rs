use std::sync::Arc;

use search_wire::WireSearch;
use search_wire::further::{CASES, Rig, further};
use search_wire::provider::Provider;
use tod_core::port_error::PortError;
use tod_core::ports::search::{InMemorySearch, Search, conformance};
use tod_core::records::{CompartmentId, Key};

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
