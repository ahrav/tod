//! The eval and replay rig. A recorded case is one JSON file whose inputs carry their own bytes under their
//! content addresses (`case`), the recorder makes a case from a finished task's handled events (`recorder`),
//! and the later modules hold the seam of a version under test (`version`), the replay of a case and of a
//! directory (`replay`), the intervals and paired counts (`interval`), and the report of two versions
//! (`report`) with its text (`render`).

pub mod case;
pub mod interval;
pub mod recorder;
pub mod render;
pub mod replay;
pub mod report;
pub mod vary;
pub mod version;
