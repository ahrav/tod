//! `user_version` counts the layout steps applied to the spool file.

/// The Tod intake spool's application id encodes ASCII `TodI`.
pub(crate) const APPLICATION_ID: i64 = 0x546F_6449;

pub(crate) const LAYOUT: i64 = 1;

pub(crate) const STEP_1: &str = "\
CREATE TABLE base (id INTEGER PRIMARY KEY CHECK (id = 1), position INTEGER NOT NULL CHECK (position >= 1)) STRICT;
CREATE TABLE source (name BLOB NOT NULL PRIMARY KEY, last INTEGER NOT NULL,
  acked INTEGER NOT NULL CHECK (acked >= 1 AND acked <= last)) STRICT, WITHOUT ROWID;
CREATE TABLE delivery (source BLOB NOT NULL, position INTEGER NOT NULL, key BLOB NOT NULL, kind BLOB NOT NULL,
  subjects BLOB NOT NULL CHECK (length(subjects) % 16 = 0), payload BLOB NOT NULL,
  correlation BLOB CHECK (correlation IS NULL OR length(correlation) = 16),
  task BLOB CHECK (task IS NULL OR length(task) = 16)) STRICT;
CREATE UNIQUE INDEX delivery_position ON delivery (source, position);
";

/// `schema` returns an empty string for a row if any text or blob cell exceeds `CELL` bytes.
pub(crate) const CELL: usize = 1_024;
const _: () = assert!(STEP_1.len() < CELL);
