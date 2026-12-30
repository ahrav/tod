use serde_json::{Value, json};
use tod_sim::comparison::reports::Root;
use tod_sim::comparison::set::{Event, Part, complete, read};
use tod_sim::eval::case::hex;
use tod_sim::report::Word::{self, Crash, Delay, Duplicate, Reorder, Skew};
use tod_sim::report::{Decision, Failure, FailureId, Report};

use crate::comparison_part::{Laid, hash};

pub const CASE: &str = "sim::i2::a";
pub const EVERY: [Word; 5] = [Crash, Duplicate, Reorder, Delay, Skew];
pub const PAIR: [&str; 2] = ["  i2_a I2.a", "  i2_b I2.a"];

pub fn failed(case: &str, seed: u64, failure: &str, detail: &str, words: &[Word]) -> Vec<u8> {
    let mut report = Report::new(case.to_owned().leak(), seed);
    report.trace.push(Decision {
        kind: 3,
        slot: 1,
        call: 40,
        value: seed,
    });
    report.words = words.iter().copied().collect();
    let (id, detail) = (FailureId::Clause(failure.to_owned()), detail.to_owned());
    report.failure = Some(Failure { id, detail });
    report.failure_text().expect("a failed report").into_bytes()
}

pub fn longest() -> Vec<u8> {
    let row = |nth| format!("\n  f{nth} {}: s", "y".repeat(60));
    let rows: String = (1..=8).map(row).collect();
    failed(&"c".repeat(55), 7, &"f".repeat(200), &rows, &EVERY)
}

pub fn with_texts(laid: &Laid, texts: impl IntoIterator<Item = (String, Vec<u8>)>) -> Part {
    let mut files = laid.files();
    for (case, text) in texts {
        let held = files.get_mut(&format!("evidence/{case}.txt"));
        let (held, end) = (held.expect("a text"), |byte: &u8| *byte == b'\n');
        let first = held.split_inclusive(end).next().expect("a first line");
        let rest = text.split_inclusive(end).skip(1);
        *held = [first].into_iter().chain(rest).collect::<Vec<_>>().concat();
    }
    complete(&mut files).expect("the part completes");
    read(&files, None).expect("a sound part")
}

pub fn with_rows(laid: &Laid, pair: impl Fn(&Event) -> String) -> Part {
    let mut texts = Vec::new();
    for event in &with_texts(laid, []).manifest.events {
        if let (Some(case), Some(failure)) = (&event.sim_case, &event.failure) {
            let seed: u64 = event.seed.parse().expect("a seed");
            let words = &EVERY[..usize::try_from(seed % 8).expect("a cohort").min(5)];
            let detail = format!("1 violation(s) at snapshot {seed}\n{}: {seed}", pair(event));
            let text = failed(case, seed, failure, &detail, words);
            texts.push((event.case.clone(), text));
        }
    }
    with_texts(laid, texts)
}

pub fn apart(laid: &Laid, seed: &str) -> Part {
    with_rows(laid, |event| {
        PAIR[usize::from(event.seed == seed)].to_owned()
    })
}

pub fn event<'a>(part: &'a Part, case: &str) -> &'a Event {
    let mut events = part.manifest.events.iter();
    events.find(|event| event.case == case).expect("an event")
}

fn arrival(case: &str) -> String {
    hash(case.as_bytes())[..32].to_owned()
}

pub fn enveloped(event: &Event) -> String {
    event.envelope().expect("an event of a part")
}

pub fn delivery(part: &Part, case: &str) -> Value {
    let payload = hash(enveloped(event(part, case)).as_bytes());
    json!({"key": case, "event": arrival(case), "payload": payload})
}

pub fn framed(lines: impl IntoIterator<Item = (String, Value, String, u64, u64)>) -> Value {
    let (mut reports, mut facts) = (Vec::new(), Vec::new());
    for (key, payload, told, at_ms, cost) in lines {
        reports.push(json!({"key": key, "destination": "00", "payload": payload,
            "payload_hash": told, "receipt": format!("line-{}", reports.len() + 1)}));
        facts.push(json!({"key": key, "at_ms": at_ms, "cost_billionths": cost}));
    }
    let cutoff = json!({"lines": reports.len(), "bytes": 900});
    json!({"v": 1, "reports": reports, "facts": facts, "cutoff": cutoff, "next": null})
}

pub type Row<'a> = (&'a str, &'a str, Option<&'a str>, u64, u64);

pub fn document(part: &Part, rows: &[Row<'_>]) -> Value {
    framed(rows.iter().map(|(case, verdict, told, at_ms, cost)| {
        let mut judgment = json!({"verdict": verdict, "v": 1, "delivery": delivery(part, case)});
        let operation = told.map(|case| hash(case.as_bytes()));
        match *verdict {
            "new" => judgment["suspected_cause"] = json!(told),
            "repeat" => judgment["repeats"] = json!({"finding": "00", "operation": operation}),
            _ => judgment["ground"] = json!("judged"),
        }
        let payload_hash = hash(judgment.to_string().as_bytes());
        (hash(case.as_bytes()), judgment, payload_hash, *at_ms, *cost)
    }))
}

fn written(held: &Value) -> String {
    let order = "v reports facts cutoff next key destination payload payload_hash receipt at_ms cost_billionths lines bytes".split(' ');
    let member = |name| Some(format!("{name:?}:{}", written(held.get(name)?)));
    let joined = |texts: Vec<String>| texts.join(",");
    match held {
        Value::Array(list) => format!("[{}]", joined(list.iter().map(written).collect())),
        Value::Object(_) => format!("{{{}}}", joined(order.filter_map(member).collect())),
        _ => held.to_string(),
    }
}

pub fn sealed(mut document: Value) -> Vec<u8> {
    for line in document["reports"].as_array_mut().expect("a list") {
        if line["payload"].is_object() {
            let bytes = line["payload"].to_string().into_bytes();
            line["payload_hash"] = json!(hash(&bytes));
            line["payload"] = json!(hex(&bytes));
        }
    }
    written(&document).into_bytes()
}

pub fn root(part: &Part) -> Root {
    let mut root = Root::default();
    for event in &part.manifest.events {
        let row = (event.at_ms, hash(enveloped(event).as_bytes()));
        root.arrivals.insert(arrival(&event.case), row);
    }
    root
}
