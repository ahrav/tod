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

#[cfg(test)]
mod tests {
    use super::GOAL;
    use crate::link::TurnEnd;
    use crate::peer::document::{Act, check};

    #[test]
    fn each_form_that_the_goal_file_shows_is_admitted_by_the_check() {
        let goal = std::str::from_utf8(GOAL).unwrap();
        let forms = goal.lines().filter(|line| line.starts_with('{'));
        let acts = forms.map(|form| match check(TurnEnd::EndTurn, form.as_bytes()) {
            Ok(Act::New(None)) => "new",
            Ok(Act::New(Some(_))) => "new with a cause",
            Ok(Act::Quiet) => "quiet",
            Err(refusal) => panic!("{form}: {refusal:?}"),
        });
        let mut acts: Vec<_> = acts.collect();
        acts.sort_unstable();
        assert_eq!(acts, ["new", "new with a cause", "quiet"]);
    }
}
