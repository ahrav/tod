use std::ffi::OsString;

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{ContentHash, TaskId};

use super::hands::Hands;
use super::inputs::{Delivered, Laid, Snapshot, snapshot};
use crate::session::{self, Settings};

pub const GOAL: &[u8] = include_bytes!("../../goal/triage.md");
pub const INVESTIGATION: &[u8] = include_bytes!("../../goal/investigation.md");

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
    launch_with(session::launch, settings, (records, blobs), task, None)
}

pub fn launch_with(
    launch: fn(&Settings, TaskId, &[u8]) -> session::Launched,
    settings: &Settings,
    (records, blobs): (&dyn RecordStore, &dyn BlobStore),
    task: TaskId,
    hands: Option<&Hands>,
) -> Result<(Vec<OsString>, Snapshot), Unlaunched> {
    let mut inputs = snapshot(records, blobs, task).map_err(Unlaunched::Read)?;
    let mut goal = GOAL;
    if let Some(Hands { found, known, .. }) = hands {
        goal = INVESTIGATION;
        inputs.delivered = Some(Delivered {
            delivery: found.delivery.clone(),
            bundle: Some(found.bundle.clone()),
        });
        inputs.laid = Some(Laid {
            binary: found.binary.clone(),
            evidence: ContentHash::of(found.evidence.as_bytes()),
            known: ContentHash::of(known),
        });
    }
    let words = launch(settings, task, goal).map_err(Unlaunched::Session)?;
    Ok((words, inputs))
}

#[cfg(test)]
mod tests {
    use tod_core::ports::blob_store::InMemoryBlobStore;
    use tod_core::ports::record_store::{
        Expect, InMemoryRecordStore, Record, RecordStore, Transaction,
    };
    use tod_core::records::{
        CompartmentId, ScopeId, Serves, SourceCursor, SourceId, Task, TaskId, Timestamp,
    };

    use super::GOAL;
    use crate::link::TurnEnd;
    use crate::peer::document::{Act, check};
    use crate::session::Settings;
    use crate::triage::session::{Unlaunched, launch_with};

    #[test]
    fn a_launch_ends_ahead_of_its_session_where_a_stored_project_s_scope_is_absent() {
        let at = Timestamp::from_millis(5);
        let scope = ScopeId::mint(at, 1).unwrap();
        let (id, home) = (TaskId::mint(at, 7).unwrap(), CompartmentId::of(scope));
        let source = SourceId::new("p-1").unwrap();
        let cursor = SourceCursor::new(source, 60_000, scope, home, at);
        let task = Task::new(id, Serves::Goal, scope, home, at);
        let (records, blobs) = (InMemoryRecordStore::new(), InMemoryBlobStore::new());
        let rows = Transaction::new()
            .put(Record::Task(task), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
        records.commit(rows).unwrap();
        let settings = Settings {
            sessions: "/s".into(),
            working: "/w".into(),
            pairs: Vec::new(),
            program: Vec::new(),
        };
        let starts = |_: &Settings, _, _: &[u8]| -> crate::session::Launched { unreachable!() };
        let launched = launch_with(starts, &settings, (&records, &blobs), id, None);
        assert!(matches!(launched, Err(Unlaunched::Read(_))), "{launched:?}");
    }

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
