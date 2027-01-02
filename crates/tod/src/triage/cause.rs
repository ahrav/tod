use serde::Serialize;
use tod_core::records::SubjectId;

use crate::peer::document::{Cause, is_identifier};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoCause {
    NoPlace,
    NoQuote,
    NotKnown,
    Reporter,
    NoneFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub finding: SubjectId,
    pub tree: String,
    pub file: String,
}

pub fn cause(
    said: &Cause,
    print: &[u8],
    place: impl FnOnce(&str, &str) -> Result<String, NoCause>,
) -> Result<(), NoCause> {
    quoted(&said.quote, print)?;
    apart(&place(&said.file, &said.function)?, print)
}

/// `same` takes the first `Known` of `known` whose `finding` and `tree` match, and `apart` judges the `String` that
/// `source` returns for its `file`. `source` runs once, behind `quoted` and that match.
pub fn same(
    (finding, quote): (SubjectId, &str),
    print: &[u8],
    (tree, known): (&str, &[Known]),
    source: impl FnOnce(&str) -> Result<String, NoCause>,
) -> Result<(), NoCause> {
    quoted(quote, print)?;
    let listed = |entry: &&Known| entry.finding == finding && entry.tree == tree;
    let entry = known.iter().find(listed).ok_or(NoCause::NotKnown)?;
    apart(&source(&entry.file)?, print)
}

fn quoted(quote: &str, print: &[u8]) -> Result<(), NoCause> {
    let mut runs = print.windows(quote.len().max(1));
    let stands = runs.any(|run| run == quote.as_bytes());
    stands.then_some(()).ok_or(NoCause::NoQuote)
}

fn apart(source: &str, print: &[u8]) -> Result<(), NoCause> {
    let head = reporter(print).map(|name| format!("pub fn {name}("));
    let holds = head.is_some_and(|head| source.lines().any(|line| line.starts_with(&head)));
    (!holds).then_some(()).ok_or(NoCause::Reporter)
}

/// `reporter` reads the first line of `print` that starts with two spaces and returns its first word where
/// `is_identifier` holds. `tod-sim` prints a violation as such a line: `  <function> <clause>: <state>`.
fn reporter(print: &[u8]) -> Option<&str> {
    let mut lines = print.split(|byte| *byte == b'\n');
    let line = lines.find(|line| line.starts_with(b"  "))?;
    let mut words = line.split(u8::is_ascii_whitespace);
    let word = std::str::from_utf8(words.find(|word| !word.is_empty())?).ok()?;
    is_identifier(word).then_some(word)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tod_core::records::SubjectId;

    use super::NoCause::{self, NoPlace, NoQuote, NoneFound, NotKnown, Reporter};
    use super::{Known, apart, cause, same};
    use crate::link::TurnEnd;
    use crate::peer::document::{Act, Refusal, check};
    use crate::triage::place::{place, source, tests::Tree};

    const QUOTE: &str = "end_work I6.i: planned task 3";
    const PRINT: &str = "tod-sim: case tasks failed at seed 31\n\
        failure: end_work(I6.i): 1 violation(s) at snapshot 9, store time 5 ms\n  \
        end_work I6.i: planned task 3\nwords: crash\n  #0 kind=tick at the end";

    fn id(last: &str) -> String {
        format!("{last:0>32}")
    }

    fn known() -> Vec<Known> {
        let entry = |(last, tree, file): (_, &str, &str)| Known {
            finding: id(last).parse::<SubjectId>().unwrap(),
            tree: tree.into(),
            file: file.into(),
        };
        let wheel = [("a", "other", "end.rs"), ("a", "own", "wheel.rs")];
        let other = [("b", "own", "end.rs"), ("c", "other", "wheel.rs")];
        let unread = [("d", "own", "absent.rs"), ("e", "own", "a/../wheel.rs")];
        [wheel, other, unread]
            .concat()
            .into_iter()
            .map(entry)
            .collect()
    }

    fn judged(tree: &Tree, print: &str, document: &Value) -> Result<(), NoCause> {
        let print = print.as_bytes();
        match check(TurnEnd::EndTurn, document.to_string().as_bytes()).unwrap() {
            Act::Cause(said) => cause(&said, print, |file, name| place(&tree.0, file, name)),
            Act::Same(finding, quote) => {
                let listed = ("own", &known()[..]);
                same((finding, &quote), print, listed, |file| {
                    source(&tree.0, file)
                })
            }
            act => panic!("{act:?}"),
        }
    }

    fn with(document: &Value, member: &str, value: &str) -> Value {
        let mut document = document.clone();
        document[member] = match member {
            "finding" => id(value).into(),
            _ => value.into(),
        };
        document
    }

    fn sound(quote: &str) -> [Value; 2] {
        let cause = json!({"act": "cause", "file": "wheel.rs", "function": "tick", "cause": "c"});
        let same = json!({"act": "same", "finding": id("a")});
        [cause, same].map(|document| with(&document, "quote", quote))
    }

    fn tree(name: &str) -> Tree {
        let wheel = "fn tick() {}\n    pub fn end_work() {}\n";
        let end = "fn tick() {}\npub fn end_work(last: &Snapshot) {}\n";
        Tree::new(
            name,
            &[("wheel.rs", wheel), ("end.rs", end), ("a/b.rs", "")],
        )
    }

    #[test]
    fn one_member_changed_in_a_sound_answer_gives_the_fixed_word_of_its_check() {
        let tree = tree("words");
        let [cause, other] = &sound(QUOTE);
        assert_eq!(judged(&tree, PRINT, cause), Ok(()));
        assert_eq!(judged(&tree, PRINT, other), Ok(()));
        for (document, member, values, word) in [
            (cause, "file", ["absent.rs", "a"], NoPlace),
            (cause, "function", ["tock", "ticks"], NoPlace),
            (other, "finding", ["d", "e"], NoPlace),
            (other, "finding", ["c", "f"], NotKnown),
            (
                cause,
                "quote",
                ["the timer is late", "no-quote reporter"],
                NoQuote,
            ),
            (
                other,
                "quote",
                ["the timer is late", "no-quote reporter"],
                NoQuote,
            ),
        ] {
            for value in values {
                let refused = judged(&tree, PRINT, &with(document, member, value));
                assert_eq!(refused, Err(word), "{member} {value}");
            }
        }
        let said = (known()[1].finding, QUOTE);
        let empty = same(said, PRINT.as_bytes(), ("own", &[]), |_| panic!("a read"));
        assert_eq!(empty, Err(NotKnown));
        let words = json!([NoPlace, NoQuote, NotKnown, Reporter, NoneFound]);
        let texts = [
            "no-place",
            "no-quote",
            "not-known",
            "reporter",
            "none-found",
        ];
        assert_eq!(words, json!(texts));
    }

    #[test]
    fn a_quote_is_a_run_of_the_prints_own_bytes() {
        let tree = tree("quote");
        let held = "tod-sim: case tasks|  end_work I6.i: planned|kind=tick at the end";
        let other = "end_work I6.i: planned task 4|end_work I6.i:  planned task 3|\
            End_work I6.i: planned task 3|end_work I6.i: planned task 3 |kind=tick at the end.";
        for (quotes, expected) in [(held, Ok(())), (other, Err(NoQuote))] {
            for quote in quotes.split('|') {
                for document in sound(quote) {
                    assert_eq!(judged(&tree, PRINT, &document), expected, "{quote}");
                }
            }
        }
        assert_eq!(judged(&tree, "", &sound(QUOTE)[0]), Err(NoQuote));
        for document in sound("planned task 3\nwords: crash") {
            assert!(PRINT.contains(document["quote"].as_str().unwrap()));
            let checked = check(TurnEnd::EndTurn, document.to_string().as_bytes());
            assert_eq!(checked, Err(Refusal::Text));
        }
    }

    #[test]
    fn the_file_of_the_check_that_reported_is_no_place_for_a_cause_or_a_known_finding() {
        let on = "  end_work I6.i: z|  end_work|   end_work z|  end_work\tz\r\n  other z";
        let off = "  #1 kind=x\n  end_work I6.i: z|  \n  end_work z|  end_work: z|  9 z\n  end_work z|\
             end_work z|\tend_work z|end_work z|  other z\n  end_work z|";
        let tree = tree("reporter");
        let [cause, same] = sound("timer never advanced");
        let barred = [with(&cause, "file", "end.rs"), with(&same, "finding", "b")];
        for (rows, expected) in [(on, Err(Reporter)), (off, Ok(()))] {
            for lines in rows.split('|') {
                let print = format!("timer never advanced\nfailure: end_work(I6.i): 1\n{lines}\n");
                for document in &barred {
                    assert_eq!(judged(&tree, &print, document), expected, "{lines:?}");
                }
                for document in [&cause, &same] {
                    assert_eq!(judged(&tree, &print, document), Ok(()), "{lines:?}");
                }
            }
        }
        assert_eq!(
            apart("x\npub fn end_work(", PRINT.as_bytes()),
            Err(Reporter)
        );
        let other = "    pub fn end_work(|fn end_work(|pub(crate) fn end_work(|pub fn end_works(|\
            pub fn bend_work(|// pub fn end_work(";
        for line in other.split('|') {
            assert_eq!(apart(line, PRINT.as_bytes()), Ok(()), "{line}");
        }
    }
}
