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

/// The words of a Quint text outside its comments: each a whole name, a string with its quotes, `==` or one other
/// sign. A doc comment is the word `///`. A comment or a string with no end gives `None`.
fn words(mut text: &str) -> Option<Vec<&str>> {
    let mut words = Vec::new();
    while let Some(first) = text.chars().next() {
        let through = |open: usize, end: &str| Some(open + text[open..].find(end)? + end.len());
        let behind = text.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        let end = match first {
            '"' => through(1, "\"")?,
            '/' if text.starts_with("//") => through(2, "\n")?,
            '/' if text.starts_with("/*") => through(2, "*/")?,
            '=' if text.starts_with("==") => 2,
            _ => first.len_utf8().max(text.len() - behind.len()),
        };
        match &text[..end] {
            word if word.starts_with("///") => words.push("///"),
            word if word.starts_with("//") || word.starts_with("/*") => (),
            word if word.trim().is_empty() => (),
            word => words.push(word),
        }
        text = &text[end..];
    }
    Some(words)
}

/// The most parentheses and braces that stand open at one place of a model that `definition` reads.
const DEPTH: usize = 32;

/// The words behind `header`, whose `def` and name stand together once at the top level of the module `tod_kernel`.
fn definition<'a>(model: &'a [&'a str], header: &[&'a str]) -> Option<&'a [&'a str]> {
    let (mut depth, mut kernel, mut places) = (0_usize, false, Vec::new());
    for (at, word) in model.iter().enumerate() {
        match *word {
            "(" | "{" => depth += 1,
            ")" | "}" => depth = depth.checked_sub(1)?,
            "module" if depth == 0 => kernel = model[at + 1..].starts_with(&["tod_kernel"]),
            "def" if kernel && depth == 1 && model.get(at + 1) == header.get(1) => places.push(at),
            _ => (),
        }
        (depth <= DEPTH).then_some(())?;
    }
    let once = depth == 0 && places.len() == 1;
    model[*places.first().filter(|_| once)?..].strip_prefix(header)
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

impl Reader<'_> {
    /// Takes the words of `form`, which single spaces part.
    fn take(&mut self, form: &str) -> bool {
        let mut rest = self.rest.iter();
        let taken = form.split(' ').all(|word| rest.next() == Some(&word));
        self.rest = if taken { rest.as_slice() } else { self.rest };
        taken
    }

    /// Whether the next word is the state `of` the input. A name that is no state of the core gives `None`.
    fn is(&mut self, of: &str) -> Option<bool> {
        let (word, rest) = self.rest.split_first()?;
        self.rest = rest;
        let state = word.strip_prefix('"')?.strip_suffix('"')?;
        self.names.contains(&state).then_some(state == of)
    }

    /// Whether one of the entries up to `end` holds. A comma parts each two, and one can stand behind the last.
    fn any(&mut self, end: &str, entry: fn(&mut Self) -> Option<bool>) -> Option<bool> {
        let mut value = entry(self)?;
        while self.take(",") && self.rest.first() != Some(&end) {
            value |= entry(self)?;
        }
        self.take(end).then_some(value)
    }

    fn term(&mut self) -> Option<bool> {
        if self.take("or {") {
            self.any("}", Self::chain)
        } else if self.take("not (") {
            let value = !self.chain()?;
            self.take(")").then_some(value)
        } else if self.take("(") {
            let value = self.chain()?;
            self.take(")").then_some(value)
        } else if self.take("src ==") {
            self.is(self.src)
        } else if self.take("dst ==") {
            self.is(self.dst)
        } else if self.take("Set (") {
            let value = self.any(")", |reader| reader.is(reader.dst))?;
            self.take(". contains ( dst )").then_some(value)
        } else {
            self.take("opened").then_some(self.opened?)
        }
    }

    /// Terms joined by `and`, then by `or`. In Quint `and` binds the tighter of the two.
    fn chain(&mut self) -> Option<bool> {
        let mut value = self.term()?;
        while self.take("and") {
            value &= self.term()?;
        }
        while self.take("or") {
            value |= self.term()?;
        }
        Some(value)
    }
}

/// The words that can follow a definition and its doc comments: the module's end, or a declaration's first word.
const ENDS: &str = "} pure val def action run temporal type const var assume import export";

/// The inputs on which the definition of `name` and `edge` differ. `None` says that `model` holds no single definition
/// of that name in the form that `Reader` reads, up to one of `ENDS`.
fn differences<S: Copy + PartialEq>(
    model: &str,
    name: &str,
    states: &[(S, &str)],
    opened: &[Option<bool>],
    edge: impl Fn(S, S, bool) -> Result<S, Refused<S>>,
) -> Option<Vec<String>> {
    let third = opened[0].map_or("", |_| ", opened: bool");
    let header = format!("def {name}(src: str, dst: str{third}): bool =");
    let (model, header) = (words(model)?, words(&header)?);
    let rest = definition(&model, &header)?;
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
                while reader.take("///") {}
                ENDS.split(' ').find(|end| reader.take(end))?;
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
    let wait = |from, to, _| machines::wait(from, to);
    let operation = |from, to, _| machines::operation(from, to);
    [
        differences(model, "waitEdge", &waits, &[None], wait),
        differences(model, "opEdge", &operations, &[None], operation),
        differences(model, "taskEdge", &tasks, &both, machines::task),
    ]
}

#[test]
fn the_models_three_edge_relations_are_the_cores_on_every_input() {
    assert_eq!(compared(MODEL), [const { Some(Vec::new()) }; 3]);
}

/// The relations of the controls.
const LIVE: [&str; 3] = [
    r#"src == "Open""#,
    r#"src == "Unknown" and dst == "Confirmed""#,
    r#"or { src == "Running" and (dst == "Done" or opened), Set("Done").contains(dst) }"#,
];

fn small<T: std::fmt::Display>([wait, operation, task]: [T; 3]) -> String {
    format!(
        "\nmodule tod_kernel {{
pure def waitEdge(src: str, dst: str): bool = {wait}
pure def opEdge(src: str, dst: str): bool = {operation}
pure def taskEdge(src: str, dst: str, opened: bool): bool = {task}
}}\n"
    )
}

/// On each input either a relation that always holds or one that never holds differs from the core's.
#[test]
fn each_input_that_differs_is_named() {
    let always = [
        r#"Set("Open", "Completed", "TimedOut", "Cancelled").contains(dst)"#,
        r#"Set("Intended", "Dispatched", "Confirmed", "Failed", "Unknown").contains(dst)"#,
        r#"Set("Pending", "Running", "Waiting", "Done", "Cancelled").contains(dst)"#,
    ];
    let never = always.map(|edge| format!("not({edge})"));
    let named = [compared(&small(always)), compared(&small(never))];
    let inputs = [0, 1, 2].map(|at| {
        let named = named.iter().flat_map(|named| named[at].iter().flatten());
        named.collect::<std::collections::BTreeSet<_>>().len()
    });
    assert_eq!(inputs, [16, 25, 50]);
}

/// `openedor` is a name of its own, and not `opened or`. A `#` stands for a doc comment.
#[test]
fn another_form_is_refused() {
    let forms = r#"openedor (not(opened)) | dst == "Running" or dst == "Waiting" and opened | src = = "Running" | or {}
| Set("Running", "Ended").contains(dst) | Set("Running").exists(s => s == dst) | src =/**/= "Running" | opened or or {}
| Set("Done",,).contains(dst) | or {opened,,} | or { opened opened } | or { opened, # opened, } | opened # or opened"#;
    for other in forms.replace('#', "\n/// not an arm\n").split('|') {
        let task = format!(r#"src == "Running" and ({other})"#);
        let found = compared(&small([LIVE[0], LIVE[1], &task]));
        assert_eq!(found[2], None, "{other}");
    }
    let third = compared(&small(LIVE.map(|edge| format!("{edge} or opened"))));
    assert_eq!(third[..2], [None, None]);
}

#[test]
fn what_stands_around_the_relations_is_told_from_them() {
    let other = small([r#"dst == "Open""#, r#"dst == "Failed""#, "opened"]);
    let (live, lines) = (small(LIVE), other.replace('\n', "\n// "));
    let (spaced, docs) = (live.replace("def ", "def  "), lines.replace("//", "///"));
    let marked = spaced.replace("kernel {", "kernel {\nval mark = \"/*\"");
    let away = |text: &str| text.replace("tod_kernel", "other");
    let local = "\nval last = { pure def taskEdge(src: str): bool = true\ntaskEdge(\"A\") }\n}";
    let read = compared(&live).map(Option::unwrap).map(Some);
    for text in [
        format!("/*{other}*/{lines}{docs}\n{marked}"),
        format!("{live}{}", away(&other)),
        format!("{}{live}", away(&other)),
        live.replace("\n}", local),
        live.replace("\npure", "\n/// A note.\ntype Mark = int\npure"),
        live.replace("\npure", "\naction go = true\npure"),
        small(LIVE.map(|edge| edge.replace("\")", "\",)").replace(" }", ", }"))),
    ] {
        assert_eq!(compared(&text), read, "{text}");
    }
    for text in [
        format!("/*{live}*/"),
        live.replace("\n}\n", &spaced.replace("\nmodule tod_kernel {", "")),
        away(&live),
        small(["true"; 3]) + &away(&live),
        small([LIVE[0], LIVE[1], "opened }"]),
        live.replace("\n}\n", "\nval last = true\n"),
        format!("{MODEL}/* pure def taskEdge"),
        format!("{MODEL}// pure def taskEdge"),
        format!("{MODEL}/// pure def taskEdge"),
        format!("{MODEL}\" pure def taskEdge"),
    ] {
        assert_eq!(compared(&text), [const { None }; 3], "{text}");
    }
}

#[test]
fn nesting_past_the_limit_is_refused() {
    for (open, close) in [("(", ")"), ("not(", ")"), ("or { ", " }")] {
        for (levels, read) in [(DEPTH - 1, true), (DEPTH, false)] {
            let task = open.repeat(levels) + "opened" + &close.repeat(levels);
            let found = compared(&small([LIVE[0], LIVE[1], &task]));
            assert_eq!(found[2].is_some(), read, "{levels} of {open}");
        }
    }
}
