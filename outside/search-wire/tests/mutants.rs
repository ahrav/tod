use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use search_wire::WireSearch;
use search_wire::flaw::{Breaks, FLAWS, Flaw};
use search_wire::further::{CASES, Rig};
use search_wire::provider::Provider;
use tod_core::ports::search::conformance;

fn message(payload: &(dyn std::any::Any + Send)) -> String {
    let text = payload.downcast_ref::<String>().cloned();
    let text = text.or_else(|| payload.downcast_ref::<&str>().map(ToString::to_string));
    text.unwrap_or_default().chars().take(90).collect()
}

fn suite(flaw: Flaw) -> Option<String> {
    let search = WireSearch::flawed(Arc::new(Provider::default()), flaw);
    let run = catch_unwind(AssertUnwindSafe(|| {
        conformance(&search, 1);
        conformance(&search, 2);
    }));
    run.err().map(|payload| message(&*payload))
}

fn reds(flaw: Flaw) -> Vec<&'static str> {
    let red = |case: &fn(&Rig, u64)| {
        let rig = Rig::flawed(flaw);
        catch_unwind(AssertUnwindSafe(|| case(&rig, 1))).is_err()
    };
    let reds = CASES.iter().filter(|(_, case)| red(case));
    reds.map(|(name, _)| &name[..1]).collect()
}

#[test]
fn the_suite_and_the_further_cases_over_each_variant() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let rows: Vec<_> = FLAWS
        .iter()
        .map(|&(flaw, breaks)| (flaw, breaks, suite(flaw), reds(flaw)))
        .collect();
    std::panic::set_hook(hook);
    let (mut merges, mut stated) = ((0, 0, 0), (0, 0, 0));
    for (flaw, breaks, suite, reds) in &rows {
        let (what, count) = match breaks {
            Breaks::Merge(from, into) => (format!("{from} as {into}"), &mut merges),
            Breaks::Stated(_) => ("stated".to_owned(), &mut stated),
        };
        let verdict = suite
            .as_ref()
            .map_or("pass".to_owned(), |text| format!("red: {text}"));
        println!(
            "{what}\t{flaw:?}\tsuite {verdict}\tfurther red {}",
            reds.join("")
        );
        count.0 += 1;
        count.1 += usize::from(suite.is_none());
        count.2 += usize::from(suite.is_none() && reds.is_empty());
    }
    println!(
        "merges: {merges:?} (variants, the suite passes, the suite and the further cases pass)"
    );
    println!(
        "stated: {stated:?} (variants, the suite passes, the suite and the further cases pass)"
    );
    assert_eq!((merges, stated), ((17, 17, 0), (12, 7, 0)));
}
