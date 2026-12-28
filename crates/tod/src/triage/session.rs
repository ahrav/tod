use std::ffi::OsString;

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::TaskId;

use super::inputs::{Snapshot, snapshot};
use crate::session::{self, Settings};

pub const GOAL: &[u8] = include_bytes!("../../goal/triage.md");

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
) -> Result<(Vec<OsString>, Snapshot), Unlaunched> {
    launch_with(session::launch, settings, (records, blobs), task)
}

pub fn launch_with(
    launch: fn(&Settings, TaskId, &[u8]) -> session::Launched,
    settings: &Settings,
    (records, blobs): (&dyn RecordStore, &dyn BlobStore),
    task: TaskId,
) -> Result<(Vec<OsString>, Snapshot), Unlaunched> {
    let inputs = snapshot(records, blobs, task).map_err(Unlaunched::Read)?;
    let words = launch(settings, task, GOAL).map_err(Unlaunched::Session)?;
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
            Ok(Act::Replay) => "replay",
            Err(refusal) => panic!("{form}: {refusal:?}"),
        });
        let mut acts: Vec<_> = acts.collect();
        acts.sort_unstable();
        assert_eq!(acts, ["new", "new with a cause", "quiet"]);
    }

    #[test]
    fn the_goal_file_names_the_form_of_a_replay_as_the_check_admits_it() {
        let goal = std::str::from_utf8(GOAL).unwrap();
        let spans = goal.split('`').skip(1).step_by(2);
        let forms: Vec<_> = spans.filter(|span| span.starts_with('{')).collect();
        assert_eq!(forms, [r#"{"act":"replay"}"#]);
        let checked = check(TurnEnd::EndTurn, forms[0].as_bytes());
        assert_eq!(checked, Ok(Act::Replay));
    }
}
