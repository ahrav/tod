//! Holds the model's three edge relations against the core's. `Reader` reads the definitions of `waitEdge`, `opEdge`
//! and `taskEdge` out of the text of `quint/tod_kernel.qnt`, in the small form in which they are written, and
//! `compared` holds each against `machines::wait`, `machines::operation` and `machines::task` for all 16, 25 and 50
//! inputs. The comparison covers these three relations alone. It says nothing about the model's actions, their guards
//! or the order of steps.

use tod_core::machines::{self, Refused};
use tod_core::records::{OperationState, TaskState, WaitState};

const MODEL: &str = include_str!("../../../quint/tod_kernel.qnt");

/// Each state of `$kind` with its name. The `match` fails the build until the list holds every state of the core.
macro_rules! states {
    ($kind:ident: $($state:ident)*) => {{
        let _ = |state: $kind| match state { $($kind::$state => ()),* };
        [$(($kind::$state, stringify!($state))),*]
    }};
}

/// The words of a Quint text outside its comments: each a whole name, a string with its quotes or one other sign.
fn words(mut text: &str) -> Vec<&str> {
    let in_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut words = Vec::new();
    while let Some(first) = text.chars().next() {
        let through = |open: &str, end: &str| {
            let at = text.strip_prefix(open)?.find(end);
            Some(at.map_or(text.len(), |at| open.len() + at + end.len()))
        };
        let comment = through("//", "\n").or_else(|| through("/*", "*/"));
        let name = text.find(|c| !in_name(c)).unwrap_or(text.len());
        let word = through("\"", "\"").unwrap_or(name.max(first.len_utf8()));
        if comment.is_none() && !first.is_whitespace() {
            words.push(&text[..word]);
        }
        text = &text[comment.unwrap_or(word)..];
    }
    words
}

/// The words behind a definition's `=` and one input of it, with no `opened` where the relation has two arguments. A
/// form that it does not read gives `None`.
struct Reader<'a> {
    rest: &'a [&'a str],
    names: &'a [&'a str],
    src: &'a str,
    dst: &'a str,
    opened: Option<bool>,
}

impl<'a> Reader<'a> {
    fn take(&mut self, text: &'a str) -> bool {
        let rest = self.rest.strip_prefix(&words(text)[..]);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn state(&mut self) -> Option<&'a str> {
        let (word, rest) = self.rest.split_first()?;
        self.rest = rest;
        let name = word.strip_prefix('"')?.strip_suffix('"')?;
        self.names.contains(&name).then_some(name)
    }

    fn term(&mut self) -> Option<bool> {
        let (mut value, mut closed) = (false, true);
        if self.take("or {") {
            while closed && !self.take("}") {
                value |= self.chain()?;
                closed = self.take(",");
            }
        } else if self.take("not(") {
            value = !self.chain()?;
            closed = self.take(")");
        } else if self.take("(") {
            value = self.chain()?;
            closed = self.take(")");
        } else if self.take("src == ") {
            value = self.state()? == self.src;
        } else if self.take("dst == ") {
            value = self.state()? == self.dst;
        } else if self.take("Set(") {
            value = self.state()? == self.dst;
            while self.take(",") {
                value |= self.state()? == self.dst;
            }
            closed = self.take(").contains(dst)");
        } else {
            closed = self.take("opened");
            value = self.opened?;
        }
        closed.then_some(value)
    }

    /// Terms joined by `and`, then by `or`. In Quint `and` binds the tighter of the two.
    fn chain(&mut self) -> Option<bool> {
        let mut value = self.term()?;
        while self.take("and ") {
            value &= self.term()?;
        }
        while self.take("or ") {
            value |= self.term()?;
        }
        Some(value)
    }
}

/// The inputs on which the definition of `name` and `edge` differ. `None` says that `model` holds no single definition
/// of that name in the form that `Reader` reads, up to the next definition.
fn differences<S: Copy + PartialEq>(
    model: &str,
    name: &str,
    states: &[(S, &str)],
    opened: &[Option<bool>],
    edge: impl Fn(S, S, bool) -> Result<S, Refused<S>>,
) -> Option<Vec<String>> {
    let third = opened[0].map_or("", |_| ", opened: bool");
    let header = format!("def {name}(src: str, dst: str{third}): bool =");
    let (words, header) = (words(model), words(&header));
    let mut places = (0..words.len()).filter(|&at| words[at..].starts_with(&["def", name]));
    let (Some(place), None) = (places.next(), places.next()) else {
        return None;
    };
    let rest = words[place..].strip_prefix(&header[..])?;
    let names = &states.iter().map(|(_, name)| *name).collect::<Vec<_>>();
    let mut found = Vec::new();
    for &(from, src) in states {
        for &(to, dst) in states {
            for &opened in opened {
                let mut reader = Reader {
                    rest,
                    names,
                    src,
                    dst,
                    opened,
                };
                let legal = reader.chain()?;
                ["pure ", "val ", "def "].iter().find(|w| reader.take(w))?;
                let expected = legal.then_some(to).ok_or(Refused { from, to });
                if edge(from, to, opened == Some(true)) != expected {
                    found.push(format!("{src} to {dst}, opened: {opened:?}"));
                }
            }
        }
    }
    Some(found)
}

/// The differences of `waitEdge`, `opEdge` and `taskEdge`, in this order.
fn compared(model: &str) -> [Option<Vec<String>>; 3] {
    let waits = states!(WaitState: Open Completed TimedOut Cancelled);
    let operations = states!(OperationState: Intended Dispatched Confirmed Failed Unknown);
    let tasks = states!(TaskState: Pending Running Waiting Done Cancelled);
    let both = [Some(false), Some(true)];
    [
        differences(model, "waitEdge", &waits, &[None], |from, to, _| {
            machines::wait(from, to)
        }),
        differences(model, "opEdge", &operations, &[None], |from, to, _| {
            machines::operation(from, to)
        }),
        differences(model, "taskEdge", &tasks, &both, machines::task),
    ]
}

#[test]
fn the_models_three_edge_relations_are_the_cores_on_every_input() {
    assert_eq!(compared(MODEL), [const { Some(Vec::new()) }; 3]);
}

/// The relations of the controls. Each differs from the core's on one input.
const WAIT: &str = r#"src == "Open""#;
const OPERATION: &str = r#"or {
  src == "Intended" and dst == "Dispatched",
  src == "Dispatched" and Set("Confirmed", "Failed", "Unknown").contains(dst),
  src == "Unknown" and dst == "Confirmed",
}"#;
const TASK: &str = r#"or {
  src == "Pending" and Set("Running", "Cancelled").contains(dst),
  src == "Running" and (Set("Running", "Done", "Cancelled").contains(dst) or (dst == "Waiting" and opened)),
  src == "Waiting" and Set("Running", "Pending", "Cancelled").contains(dst),
}"#;

fn small(wait: &str, operation: &str, task: &str) -> String {
    format!(
        "
pure def waitEdge(src: str, dst: str): bool = {wait}
pure def opEdge(src: str, dst: str): bool = {operation}
pure def taskEdge(src: str, dst: str, opened: bool): bool = {task}
val last = true
"
    )
}

#[test]
fn each_relation_that_differs_is_named() {
    let named = [
        "Open to Open, opened: None",
        "Unknown to Failed, opened: None",
        "Running to Done, opened: Some(true)",
    ];
    let found = compared(&small(WAIT, OPERATION, TASK));
    assert_eq!(found, named.map(|input| Some(vec![input.to_owned()])));
}

/// `openedor` is a name of its own, and `opened or` in its place would hold for each input.
#[test]
fn another_form_is_refused() {
    for other in [
        r#"openedor (not(opened))"#,
        r#"Set("Running", "Ended").contains(dst)"#,
        r#"dst == "Running" or dst == "Waiting" and opened"#,
        r#"Set("Running").exists(s => s == dst)"#,
    ] {
        let task = format!(r#"src == "Running" and ({other})"#);
        assert_eq!(compared(&small(WAIT, OPERATION, &task))[2], None, "{other}");
    }
}

#[test]
fn a_relation_of_two_arguments_that_names_a_third_is_refused() {
    let third = |edge: &str| format!("{edge} or opened");
    let found = compared(&small(&third(WAIT), &third(OPERATION), TASK));
    assert_eq!(found[..2], [None, None]);
}

/// The comments hold definitions in the form that `Reader` reads. The live ones have two spaces behind `def`.
#[test]
fn a_definition_in_a_comment_is_passed_over() {
    let other = small(r#"dst == "Open""#, r#"dst == "Failed""#, "opened");
    let (live, lines) = (small(WAIT, OPERATION, TASK), other.replace('\n', "\n// "));
    let spaced = live.replace("def ", "def  ");
    let text = format!("/*{other}*/{lines}\nval mark = \"/*\"{spaced}");
    assert_eq!(compared(&text), compared(&live));
    assert_eq!(compared(&format!("/*{other}*/")), [const { None }; 3]);
}

#[test]
fn a_second_definition_is_refused() {
    let once = small(WAIT, OPERATION, TASK);
    let twice = once.replace("def ", "def  ") + &once;
    assert_eq!(compared(&twice), [const { None }; 3]);
}
