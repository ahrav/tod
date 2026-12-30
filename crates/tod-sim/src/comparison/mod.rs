//! The frozen set of labeled simulation failures: `set` reads one part of it, and `labels` that part's
//! `labels.json`.
//! `arm` and `reports` make each arm's records, `extract` shortens a failure's evidence, `scores` judges the records
//! by the labels, and `marks` exports the reports and reads the judges' marks.

macro_rules! words {
    ($name:ident: $($value:ident),+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum $name {
            $($value),+
        }
    };
}

pub mod arm;
pub mod extract;
pub mod labels;
pub mod marks;
pub mod paired;
pub mod reports;
pub mod scores;
pub mod set;
pub mod table;
