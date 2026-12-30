use serde_json::{Value, json};
use tod_core::records::ContentHash;
use tod_sim::comparison::set::{Files, Refusal, complete};
use tod_sim::eval::case::hex;

pub const MANIFEST: &str = "manifest.json";
pub const LABELS: &str = "labels.json";
const SIM_CASE: &str = "sim::i2::a";

pub struct Laid(pub Value);

impl Laid {
    pub fn sound(part: &str, start: u64, families: [&str; 3]) -> Self {
        let defect = |(number, family): (usize, usize)| {
            let (id, fix) = (format!("d{number}"), "end_work keeps the lease");
            json!({"id": id, "family": families[family], "kind": "own", "severity": "s1", "fix": fix})
        };
        let defects = [(1, 0), (2, 1), (3, 0), (4, 2)].map(defect);
        let counts = json!({"agreed": 8, "third": 1, "again": 0});
        let agreement = json!({"defect": counts, "family": counts, "first": counts,
            "repeat_ok": counts, "severity": counts, "left": 0});
        let quiet = [30, 80, 90].map(|from| window(start + from, start + from + 10));
        let shift = (part == "holdout").then_some(start + 45);
        let mut laid = Self(json!({
            "manifest": {"v": 1, "part": part, "events": [], "quiet": quiet, "shift_ms": shift},
            "labels": {"v": 1, "defects": defects, "events": [], "agreement": agreement},
        }));
        laid.push(start + 10, ["b1", "1", "I2.a"], "d1", None);
        laid.push(start + 20, ["b1", "2", "I2.a"], "d1", None);
        laid.push(start + 30, ["b1", "1", "I2.a"], "d1", Some("repeat"));
        laid.push(start + 40, ["b1", "3", "I2.a"], "d2", None);
        laid.push(start + 50, ["b2", "4", "I2.a"], "d3", None);
        laid.push(start + 60, ["b3", "9", "I2.a"], "", Some("flake"));
        laid.push(start + 70, ["b1", "1", ""], "", Some("malformed"));
        laid.push(start + 80, ["b1", "1", "I2.a"], "d1", Some("repeat"));
        let most = "18446744073709551615";
        laid.push(start + 100, ["b1", most, "I6.c, I6.d"], "d4", None);
        laid.with("/labels/events/1/repeat_ok", json!(true))
    }

    pub fn push(&mut self, at_ms: u64, bundle: [&str; 3], defect: &str, made: Option<&str>) {
        let [build, seed, failure] = bundle;
        let holdout = self.0["manifest"]["part"] == "holdout";
        let prefix = if holdout { "hold" } else { "dev" };
        let events = self.0["manifest"]["events"].as_array_mut();
        let events = events.expect("a list");
        let case = format!("{prefix}-{:04}", events.len() + 1);
        let event = json!({"case": case, "at_ms": at_ms, "build": build, "seed": seed});
        events.push(event);
        let event = events.last_mut().expect("the event");
        if made == Some("malformed") {
            event["malformed"] = json!(true);
        } else {
            event["sim_case"] = json!(SIM_CASE);
            event["failure"] = json!(failure);
        }
        let labels = self.0["labels"]["events"].as_array_mut().expect("a list");
        let first = !defect.is_empty() && labels.iter().all(|label| label["defect"] != defect);
        let defect = (!defect.is_empty()).then_some(defect);
        labels.push(json!({"case": case, "defect": defect, "first": first,
            "repeat_ok": false, "made": made}));
    }

    pub fn with(mut self, pointer: &str, to: Value) -> Self {
        set(&mut self.0, pointer, to);
        self
    }

    pub fn completed(&self) -> Result<Files, Refusal> {
        let mut files = Files::new();
        for (path, form) in [(MANIFEST, "manifest"), (LABELS, "labels")] {
            files.insert(path.to_owned(), self.0[form].to_string().into_bytes());
        }
        for event in self.0["manifest"]["events"].as_array().expect("a list") {
            let [case, seed, failure] = ["case", "seed", "failure"].map(|key| event[key].as_str());
            if let (Some(case), Some(seed), Some(failure)) = (case, seed, failure) {
                let first = format!("tod-sim: case {SIM_CASE} failed at seed {seed}");
                let text = format!("{first}\nfailure: {failure}: 1 row\n");
                files.insert(format!("evidence/{case}.txt"), text.into_bytes());
            }
        }
        complete(&mut files).map(|()| files)
    }

    pub fn files(&self) -> Files {
        self.completed().expect("the part completes")
    }
}

pub fn window(from: u64, to: u64) -> Value {
    json!({"from_ms": from, "to_ms": to})
}

pub fn set(value: &mut Value, pointer: &str, to: Value) {
    let (parent, key) = pointer.rsplit_once('/').expect("a pointer");
    match value.pointer_mut(pointer) {
        Some(held) => *held = to,
        None => value.pointer_mut(parent).expect("a member")[key] = to,
    }
}

pub fn development() -> Laid {
    Laid::sound("dev", 0, ["f1", "f2", "f3"])
}

pub fn holdout() -> Laid {
    Laid::sound("holdout", 1_000, ["f4", "f5", "f6"])
}

pub fn hash(bytes: &[u8]) -> String {
    hex(ContentHash::of(bytes).as_bytes())
}

pub fn freeze(files: &Files) -> Value {
    let [part, rubric, inputs] = [&*files[MANIFEST], b"rubric", b"inputs"].map(hash);
    json!({"v": 1, "part": part, "rubric": rubric, "inputs": inputs})
}
