use std::ffi::OsString;

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::TaskId;

use super::inputs::{Inputs, delivered};
use crate::session::{self, Settings};

const GOAL: &[u8] = include_bytes!("../../goal/triage.md");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unlaunched {
    Read(PortError),
    Session(session::Unlaunched),
}

pub fn launch(
    settings: &Settings,
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    task: TaskId,
) -> Result<(Vec<OsString>, Inputs), Unlaunched> {
    let inputs = delivered(records, blobs, task).map_err(Unlaunched::Read)?;
    let words = session::launch(settings, task, GOAL).map_err(Unlaunched::Session)?;
    Ok((words, inputs))
}
