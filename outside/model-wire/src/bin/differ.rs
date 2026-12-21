use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use model_wire::WireModel;
use model_wire::broken::{BrokenModel, FLAWS, Flaw};
use model_wire::compare::{self, Behind, Compared, Totals};
use model_wire::rig::BOUND;
use model_wire::wire::{Prices, Provider};
use tod_core::ports::model_access::ModelAccess;

fn subject(flaw: Option<Flaw>, bridge: bool) -> Compared {
    let prices = Prices::default();
    let (behind, line) = if bridge {
        let (inner, line) = compare::bridge();
        (Behind::Bridge(inner), line)
    } else {
        let (provider, line) = Provider::start(prices.clone());
        (Behind::Scripted(provider), line)
    };
    let model: Arc<dyn ModelAccess> = match flaw {
        Some(flaw) => Arc::new(BrokenModel::new(flaw, line, prices, BOUND)),
        None => Arc::new(WireModel::new(line, prices, BOUND)),
    };
    Compared { model, behind }
}

fn summary(totals: &Totals) -> String {
    format!(
        "{} sequences, {} answers, {} differ in {} sequences, {} for a model with no price stand apart",
        totals.sequences,
        totals.answers,
        totals.differing,
        totals.differing_sequences,
        totals.declared
    )
}

fn kinds(totals: &Totals, most: usize) {
    let mut kinds: Vec<_> = totals.kinds.iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (kind, count) in kinds.into_iter().take(most) {
        println!("    {count}\t{kind}");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| {
        let at = args.iter().position(|arg| arg == name)?;
        args.get(at + 1).cloned()
    };
    let number = |name: &str, default: u64| {
        let text = value(name);
        text.map_or(default, |text| text.parse().expect("a number"))
    };
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let (seed, sequences) = (number("--seed", 1), number("--sequences", 10_000));
    let bridge = flag("--bridge");
    let form = if bridge {
        "the in-memory adapter as the provider"
    } else {
        "the scripted provider"
    };
    if flag("--each-mutant") {
        let next = AtomicUsize::new(0);
        let rows = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, Ordering::SeqCst);
                        let Some(&(flaw, sentence)) = FLAWS.get(at) else {
                            break;
                        };
                        let make = || subject(Some(flaw), bridge);
                        let totals = compare::run(seed, sequences, bridge, &make);
                        rows.lock().unwrap().push((at, flaw, sentence, totals));
                    }
                });
            }
        });
        let mut rows = rows.into_inner().unwrap();
        rows.sort_by_key(|row| row.0);
        let shown = rows.iter().filter(|row| row.3.differing > 0).count();
        for (_, flaw, sentence, totals) in &rows {
            println!(
                "{sentence:?}\t{flaw:?}\tseed {seed}, {form}: {}",
                summary(totals)
            );
            kinds(totals, 2);
        }
        println!("{shown} of {} variants differ in an answer", rows.len());
        return;
    }
    let flaw = value("--variant").map(|name| {
        let found = FLAWS.iter().find(|(flaw, _)| format!("{flaw:?}") == name);
        found.expect("a variant's name").0
    });
    let totals = compare::run(seed, sequences, bridge, &|| subject(flaw, bridge));
    println!(
        "seed {seed}, {form}, variant {flaw:?}: {}",
        summary(&totals)
    );
    kinds(&totals, 12);
}
