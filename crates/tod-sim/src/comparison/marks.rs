//! `export` gives the items that the judging seats mark, and `Marks::read` takes one mark of each family for each item.

use std::collections::BTreeMap;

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
        match (self, mark) {
            (Self::Report { .. }, Mark::Actionable) | (Self::Cause { .. }, Mark::Supported) => {
                Some(true)
            }
            (Self::Report { .. }, Mark::NotActionable)
            | (Self::Cause { .. }, Mark::Unsupported) => Some(false),
            _ => None,
        }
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
            for content in [Some(Content::report(row)), Content::cause(row)] {
                let Some(content) = content else { continue };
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

#[derive(Serialize)]
struct Items<'a> {
    v: u64,
    reports: Vec<Item<'a>>,
    causes: Vec<Item<'a>>,
}

impl Export<'_> {
    #[must_use]
    pub fn text(&self) -> String {
        let items = self.0.iter().map(|(item, content)| Item { item, content });
        let (reports, causes) =
            items.partition(|item| matches!(item.content, Content::Report { .. }));
        let items = Items {
            v: 1,
            reports,
            causes,
        };
        serde_json::to_string(&items).expect("the items have a JSON form")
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

words!(Family: A, B);

#[derive(Clone, Copy, Deserialize)]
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
        let mut both = BTreeMap::new();
        for item in export.0.keys() {
            let Some([Some(a), Some(b)]) = given.get(item) else {
                return Err(refusal("missing", item));
            };
            both.insert(item.clone(), *a && *b);
        }
        Ok(Self(both))
    }

    #[must_use]
    pub fn actionable(&self, report: &Row<'_>) -> bool {
        self.0[&Content::report(report).id()]
    }

    #[must_use]
    pub fn supported(&self, report: &Row<'_>) -> bool {
        Content::cause(report).is_some_and(|cause| self.0[&cause.id()])
    }

    #[must_use]
    pub fn accepted(&self, scores: &Scores<'_>) -> usize {
        let first = scores.found().filter_map(|one| one.first);
        first.filter(|report| self.actionable(report)).count()
    }
}
