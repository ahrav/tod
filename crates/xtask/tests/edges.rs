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

/// The text behind a definition's `=` and one input of it. A form that it does not read gives `None`.
struct Reader<'a> {
    rest: &'a str,
    names: &'a [&'a str],
    src: &'a str,
    dst: &'a str,
    opened: bool,
}

impl<'a> Reader<'a> {
    fn take(&mut self, word: &str) -> bool {
        let rest = self.rest.trim_start().strip_prefix(word);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn state(&mut self) -> Option<&'a str> {
        let (name, rest) = self.rest.trim_start().strip_prefix('"')?.split_once('"')?;
        self.rest = rest;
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
            value = self.opened;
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

/// The inputs on which the definition of `name` and `edge` differ. `None` says that `model` holds a block comment, or
/// no single definition of that name in the form that `Reader` reads, up to the next definition.
fn differences<S: Copy + PartialEq>(
    model: &str,
    name: &str,
    states: &[(S, &str)],
    opened: &[bool],
    edge: impl Fn(S, S, bool) -> Result<S, Refused<S>>,
) -> Option<Vec<String>> {
    let third = if opened.len() > 1 {
        ", opened: bool"
    } else {
        ""
    };
    let header = format!("\npure def {name}(src: str, dst: str{third}): bool =");
    let (_, rest) = model.split_once(&header)?;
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
                if edge(from, to, opened) != legal.then_some(to).ok_or(Refused { from, to }) {
                    found.push(format!("{src} to {dst}, opened: {opened}"));
                }
            }
        }
    }
    let words = model.split_whitespace().collect::<Vec<_>>();
    let defined = |pair: &&[&str]| pair[0].ends_with("def") && pair[1].starts_with(name);
    let single = words.windows(2).filter(defined).count() == 1;
    (single && !model.contains("/*")).then_some(found)
}

/// The differences of `waitEdge`, `opEdge` and `taskEdge`, in this order.
fn compared(model: &str) -> [Option<Vec<String>>; 3] {
    let waits = states!(WaitState: Open Completed TimedOut Cancelled);
    let operations = states!(OperationState: Intended Dispatched Confirmed Failed Unknown);
    let tasks = states!(TaskState: Pending Running Waiting Done Cancelled);
    [
        differences(model, "waitEdge", &waits, &[false], |from, to, _| {
            machines::wait(from, to)
        }),
        differences(model, "opEdge", &operations, &[false], |from, to, _| {
            machines::operation(from, to)
        }),
        differences(model, "taskEdge", &tasks, &[false, true], machines::task),
    ]
}

#[test]
fn the_models_three_edge_relations_are_the_cores_on_every_input() {
    assert_eq!(compared(MODEL), [const { Some(Vec::new()) }; 3]);
}

/// The control of the case above: the one input that a wider task edge admits is named, and another form is refused.
#[test]
fn a_relation_that_differs_is_named_and_another_form_is_refused() {
    let held = r#"Set("Running", "Cancelled").contains(dst) or (dst == "Waiting" and opened) or (dst == "Done" and not(opened))"#;
    assert_eq!(MODEL.matches(held).count(), 1);
    let task = |text: &str| compared(&MODEL.replace(held, text))[2].clone();
    let wider =
        r#"Set("Running", "Done", "Cancelled").contains(dst) or (dst == "Waiting" and opened)"#;
    let named = "Running to Done, opened: true".to_owned();
    assert_eq!(task(wider), Some(vec![named]));
    for other in [
        r#"Set("Running", "Ended").contains(dst)"#,
        r#"dst == "Running" or dst == "Waiting" and opened"#,
        r#"Set("Running").exists(s => s == dst)"#,
    ] {
        assert_eq!(task(other), None, "{other}");
    }
    for more in ["// pure def taskEdge", "pure def  taskEdge", "/* */"] {
        assert_eq!(compared(&format!("{MODEL}{more}"))[2], None, "{more}");
    }
}
