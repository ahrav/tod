//! `export` gives the items that the judging seats mark, and `Marks::read` takes one mark of each family for each item.
//! `docs/decisions/696-the-judges-export-names-no-arm-and-each-item-takes-one-mark.md` specifies the `export` and `marks`
//! file formats and the errors `Marks::read` can return.

use std::collections::BTreeMap;
use std::iter;

use serde::{Deserialize, Serialize};

use super::arm::Record;
use super::labels::{Kind, Severity};
use super::scores::{Row, Scores, rows};
use super::set::{Part, Refusal, digest, refusal, rule, shape};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Bundle<'a> {
    build: &'a str,
    seed: &'a str,
    invariant: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Defect<'a> {
    kind: Kind,
    severity: Severity,
    fix: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
enum Content<'a> {
    Report {
        bundle: Bundle<'a>,
        defect: Option<Defect<'a>>,
    },
    Cause {
        bundle: Bundle<'a>,
        cause: &'a str,
        fix: &'a str,
    },
}

impl<'a> Content<'a> {
    fn report(row: &Row<'a>) -> Self {
        let defect = row.defect.map(|defect| Defect {
            kind: defect.kind,
            severity: defect.severity,
            fix: &defect.fix,
        });
        let bundle = bundle(row);
        Self::Report { bundle, defect }
    }

    fn cause(row: &Row<'a>) -> Option<Self> {
        Some(Self::Cause {
            bundle: bundle(row),
            cause: row.record.cause.as_deref()?,
            fix: &row.defect?.fix,
        })
    }

    fn id(&self) -> String {
        let text = serde_json::to_string(self).expect("an item has a JSON form");
        digest(text.as_bytes())[..16].to_owned()
    }

    fn counts(&self, mark: Mark) -> Option<bool> {
        let (yes, no) = match self {
            Self::Report { .. } => (Mark::Actionable, Mark::NotActionable),
            Self::Cause { .. } => (Mark::Supported, Mark::Unsupported),
        };
        (mark == yes || mark == no).then_some(mark == yes)
    }
}

fn bundle<'a>(row: &Row<'a>) -> Bundle<'a> {
    Bundle {
        build: &row.event.build,
        seed: &row.event.seed,
        invariant: row.event.invariant(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export<'a>(BTreeMap<String, Content<'a>>);

pub fn export<'a>(part: &'a Part, arms: &[&'a [Record]]) -> Result<Export<'a>, Refusal> {
    let mut items = BTreeMap::new();
    for records in arms {
        for row in rows(part, records)?.iter().filter(|row| row.is_report()) {
            for content in iter::once(Content::report(row)).chain(Content::cause(row)) {
                let id = content.id();
                let one_content = items.get(&id).is_none_or(|held| *held == content);
                rule(one_content, "one-id", &id)?;
                items.insert(id, content);
            }
        }
    }
    Ok(Export(items))
}

#[derive(Serialize)]
struct Item<'a> {
    item: &'a str,
    #[serde(flatten)]
    content: &'a Content<'a>,
}

impl Export<'_> {
    #[must_use]
    pub fn reports_text(&self) -> String {
        self.text("reports", |item| matches!(item, Content::Report { .. }))
    }

    #[must_use]
    pub fn causes_text(&self) -> String {
        self.text("causes", |item| matches!(item, Content::Cause { .. }))
    }

    fn text(&self, list: &str, holds: fn(&Content<'_>) -> bool) -> String {
        let items = self.0.iter().filter(|(_, content)| holds(content));
        let items: Vec<_> = items
            .map(|(item, content)| Item { item, content })
            .collect();
        let items = serde_json::to_string(&items).expect("the items have a JSON form");
        format!(r#"{{"v":1,"{list}":{items}}}"#)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    v: u64,
    marks: Vec<Given>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Given {
    item: String,
    family: Family,
    mark: Mark,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Family {
    A,
    B,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Mark {
    Actionable,
    NotActionable,
    Supported,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marks(BTreeMap<String, bool>);

impl Marks {
    pub fn read(export: &Export<'_>, text: &[u8]) -> Result<Self, Refusal> {
        let document: Document = shape("marks", text)?;
        rule(document.v == 1, "version", "marks")?;
        let mut given: BTreeMap<String, [Option<bool>; 2]> = BTreeMap::new();
        for Given { item, family, mark } in document.marks {
            let content = export.0.get(&item);
            let content = content.ok_or_else(|| refusal("unknown", &item))?;
            let counts = content.counts(mark);
            let counts = counts.ok_or_else(|| refusal("other-kind", &item))?;
            let families = given.entry(item.clone()).or_default();
            let earlier = families[family as usize].replace(counts);
            rule(earlier.is_none(), "twice", &item)?;
        }
        let both = export.0.keys().map(|item| match given.get(item) {
            Some([Some(a), Some(b)]) => Ok((item.clone(), *a && *b)),
            _ => Err(refusal("missing", item)),
        });
        both.collect::<Result<_, _>>().map(Self)
    }

    fn counted(&self, report: &Row<'_>, content: &Content<'_>) -> bool {
        let (id, case) = (content.id(), &report.event.case);
        let counted = self.0.get(&id).copied();
        counted.unwrap_or_else(|| panic!("{case}: the item {id} is not in the marked export"))
    }

    #[must_use]
    pub fn actionable(&self, report: &Row<'_>) -> bool {
        assert!(report.is_report(), "{}: no report", report.event.case);
        self.counted(report, &Content::report(report))
    }

    /// `supported` returns `None` for a report whose `record.cause` is `None`, and `Some(false)` for a report that states a
    /// cause while its `defect` is `None`.
    #[must_use]
    pub fn supported(&self, report: &Row<'_>) -> Option<bool> {
        assert!(report.is_report(), "{}: no report", report.event.case);
        report.record.cause.as_ref()?;
        Some(Content::cause(report).is_some_and(|cause| self.counted(report, &cause)))
    }

    /// `accepted` panics if, for any `first_report` in `scores.found()`, `self.0` has no entry for the report item's id.
    #[must_use]
    pub fn accepted(&self, scores: &Scores<'_>) -> usize {
        let first = scores.found().filter_map(|one| one.first_report);
        first.filter(|report| self.actionable(report)).count()
    }
}
