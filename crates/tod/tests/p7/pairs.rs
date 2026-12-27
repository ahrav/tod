use tod_core::records::ContentHash;
use tod_sim::eval::case::{Case, CaseId, Label, Split, Verdict, hex};

pub const B: &str = r#"{"v":1,"feed":"dst","id":"night-41","body":{"build":"atlas-41","seed":7,"invariant":"login_times_out","artifacts":["runs/41/trace"]}}"#;
const A: &str = r#"{"v":1,"feed":"dst","id":"night-42","body":{"build":"cedar-9","seed":3,"invariant":"export_loses_rows","artifacts":[]}}"#;
const B_AT_ANOTHER_BUILD: &str = r#"{"v":1,"feed":"dst","id":"night-43","body":{"build":"atlas-42","seed":7,"invariant":"login_times_out","artifacts":["runs/41/trace"]}}"#;
const B_WITH_ANOTHER_ARTIFACT: &str = r#"{"v":1,"feed":"dst","id":"night-44","body":{"build":"atlas-41","seed":7,"invariant":"login_times_out","artifacts":["runs/44/trace"]}}"#;
pub const N: &str = r#"{"v":1,"feed":"dst","id":"night-45","body":null}"#;

const PAIRS_OF_A_KIND: usize = 3;

/// `agent` and `baseline` list the verdicts of `act` and then of `hold`. `reports` is the sum over both cases.
pub struct Kind {
    act: &'static [&'static str],
    hold: &'static [&'static str],
    label: Label,
    pub agent: [Verdict; 2],
    pub baseline: [Verdict; 2],
    pub reports: u64,
    pub sessions_a_report: u64,
}

static KINDS: [Kind; 4] = [
    Kind {
        act: &[B],
        hold: &[B, B],
        label: Label::Duplicate,
        agent: [Verdict::New, Verdict::Repeat],
        baseline: [Verdict::New, Verdict::Repeat],
        reports: 2,
        sessions_a_report: 2,
    },
    Kind {
        act: &[A],
        hold: &[A, A],
        label: Label::Duplicate,
        agent: [Verdict::New, Verdict::Repeat],
        baseline: [Verdict::New, Verdict::Repeat],
        reports: 2,
        sessions_a_report: 1,
    },
    Kind {
        act: &[B_AT_ANOTHER_BUILD, B],
        hold: &[B_WITH_ANOTHER_ARTIFACT, B],
        label: Label::Duplicate,
        agent: [Verdict::New, Verdict::Repeat],
        baseline: [Verdict::New, Verdict::New],
        reports: 3,
        sessions_a_report: 2,
    },
    Kind {
        act: &[B],
        hold: &[N],
        label: Label::Quiet,
        agent: [Verdict::New, Verdict::Quiet],
        baseline: [Verdict::New, Verdict::New],
        reports: 1,
        sessions_a_report: 2,
    },
];

pub struct Pair {
    pub kind: &'static Kind,
    pub cases: [Case; 2],
}

pub fn pairs() -> Vec<Pair> {
    let kinds = KINDS.iter().flat_map(|kind| [kind; PAIRS_OF_A_KIND]);
    let pairs = kinds.zip(1..).map(|(kind, nth)| {
        let act = case(&format!("p{nth:02}-act"), Label::Distinct, kind.act);
        let hold = case(&format!("p{nth:02}-hold"), kind.label, kind.hold);
        Pair {
            kind,
            cases: [act, hold],
        }
    });
    pairs.collect()
}

pub fn case(id: &str, label: Label, inputs: &[&str]) -> Case {
    let id = CaseId::new(id).expect("a valid id");
    let inputs = inputs.iter().map(|text| {
        let address = hex(ContentHash::of(text.as_bytes()).as_bytes());
        (address, Some(text.as_bytes().to_vec()))
    });
    let case = Case::new(id, Split::Dev, label, "atlas", inputs.collect(), None);
    case.expect("a case")
}
