//! Each onset of a watched condition is one `Note`, whose id derives from the facts that fix the onset.

use super::{
    CompartmentId, ContentHash, EventId, FencingToken, Key, Note, NoteId, OperationId, ScopeId,
    SourceId, TaskId, Timestamp,
};

/// The version of the encoding that an alert id's draw hashes. A change of the encoding takes a new version.
const ENCODING_VERSION: u8 = 1;

/// The kind of an alert, with a code that an alert id's digest hashes and a fixed text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AlertKind {
    /// No good check of a source within its staleness bound.
    StaleIntake,
    /// A pending event of a source older than its old-work threshold.
    OldWork,
    /// The store's pause.
    Pause,
    /// The scope denies a reservation that would exceed its cap.
    Budget,
    /// `claim` refuses a task at or above `RESTART_BOUND` grants since its last committed step.
    RestartBound,
    /// `dispatch` or `payloads_stand` found the payload of an operation or of a pending event missing.
    OperationUnheld,
}

impl AlertKind {
    /// The code an alert id's draw hashes. A code never changes and is never reused.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::StaleIntake => 1,
            Self::OldWork => 2,
            Self::Pause => 3,
            Self::Budget => 4,
            Self::RestartBound => 5,
            Self::OperationUnheld => 6,
        }
    }

    /// The kind's one text, which names no evaluation time. An alert note holds its hash as `body`.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::StaleIntake => "tod alert v1: stale intake",
            Self::OldWork => "tod alert v1: old work",
            Self::Pause => "tod alert v1: pause",
            Self::Budget => "tod alert v1: budget",
            Self::RestartBound => "tod alert v1: restart bound",
            Self::OperationUnheld => "tod alert v1: operation unheld",
        }
    }
}

/// One onset of an alert's condition. A stale-intake and an old-work alert are about a source's cursor; a pause
/// is about the store's scope, and `expected` is the store version that the pause's commit expects of that
/// scope's record, 0 where the record is absent. For a budget alert, `version` is the store version of the scope
/// row that the refusing plan read. A restart alert is about a task, and `token` is the fencing token of the
/// task's last grant, so each stand of a task at the bound has its own alert. An unheld alert is about the task of
/// `operation` or of `event`, and `onset` is that record's `created_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alert {
    StaleIntake {
        source: SourceId,
        onset: Timestamp,
    },
    OldWork {
        source: SourceId,
        onset: Timestamp,
    },
    Pause {
        scope: ScopeId,
        onset: Timestamp,
        expected: u64,
    },
    Budget {
        scope: ScopeId,
        onset: Timestamp,
        version: u64,
    },
    RestartBound {
        task: TaskId,
        onset: Timestamp,
        token: FencingToken,
    },
    OperationUnheld {
        task: TaskId,
        onset: Timestamp,
        operation: OperationId,
    },
    EventUnheld {
        task: TaskId,
        onset: Timestamp,
        event: EventId,
    },
}

impl Alert {
    #[must_use]
    pub const fn kind(&self) -> AlertKind {
        match self {
            Self::StaleIntake { .. } => AlertKind::StaleIntake,
            Self::OldWork { .. } => AlertKind::OldWork,
            Self::Pause { .. } => AlertKind::Pause,
            Self::Budget { .. } => AlertKind::Budget,
            Self::RestartBound { .. } => AlertKind::RestartBound,
            Self::OperationUnheld { .. } | Self::EventUnheld { .. } => AlertKind::OperationUnheld,
        }
    }

    /// The key of the record the alert is about: the source's cursor, the scope, or the task.
    #[must_use]
    pub fn subject(&self) -> Key {
        match self {
            Self::StaleIntake { source, .. } | Self::OldWork { source, .. } => {
                Key::SourceCursor(source.clone())
            }
            Self::Pause { scope, .. } | Self::Budget { scope, .. } => Key::Scope(*scope),
            Self::RestartBound { task, .. }
            | Self::OperationUnheld { task, .. }
            | Self::EventUnheld { task, .. } => Key::Task(*task),
        }
    }

    /// The scope's creation time for a budget alert, the task's creation time for a restart alert, the operation's
    /// or event's creation time for an unheld alert, or the start of the condition for other kinds.
    #[must_use]
    pub const fn onset(&self) -> Timestamp {
        match self {
            Self::StaleIntake { onset, .. }
            | Self::OldWork { onset, .. }
            | Self::Pause { onset, .. }
            | Self::Budget { onset, .. }
            | Self::RestartBound { onset, .. }
            | Self::OperationUnheld { onset, .. }
            | Self::EventUnheld { onset, .. } => *onset,
        }
    }

    /// The kind's text.
    #[must_use]
    pub const fn text(&self) -> &'static str {
        self.kind().text()
    }

    /// The alert's note id: `NoteId::mint(onset, draw)`, `None` where an onset other than an event's passes
    /// 2^48 - 1 ms. The draw is
    /// the first 16 bytes, as a big-endian number, of the BLAKE3 digest of the version byte and then each field
    /// as its length in 8 little-endian bytes and its bytes: the kind's code; the subject's record kind code
    /// followed by its key bytes; and for a pause the expected store version, for a budget alert the observed
    /// store version, for a restart alert the fencing token, in 8 little-endian bytes; and for an unheld alert the
    /// bytes of the operation id or of the event id. An event's onset past 2^48 - 1 ms is held to it. The onset
    /// stands in the id's time and stays out of the digest, so every evaluation of one episode gives one id.
    #[must_use]
    pub fn id(&self) -> Option<NoteId> {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&[ENCODING_VERSION]);
        let mut field = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        field(&[self.kind().code()]);
        let subject = self.subject();
        let mut keyed = vec![subject.kind().code()];
        keyed.extend_from_slice(&subject.to_bytes());
        field(&keyed);
        match self {
            Self::Pause { expected, .. } => field(&expected.to_le_bytes()),
            Self::Budget { version, .. } => field(&version.to_le_bytes()),
            Self::RestartBound { token, .. } => field(&token.get().to_le_bytes()),
            Self::OperationUnheld { operation, .. } => field(operation.as_bytes()),
            Self::EventUnheld { event, .. } => field(&event.to_bytes()),
            Self::StaleIntake { .. } | Self::OldWork { .. } => {}
        }
        let digest = hasher.finalize();
        let mut head = [0; 16];
        head.copy_from_slice(&digest.as_bytes()[..16]);
        let onset = match self {
            Self::EventUnheld { onset, .. } => Timestamp::from_millis((1 << 48) - 1).min(*onset),
            _ => self.onset(),
        };
        NoteId::mint(onset, u128::from_be_bytes(head))
    }

    /// The alert's note in `scope` and `compartment`, the subject's, at the store's time `at`: the derived id,
    /// the hash of the kind's text as `body`, the subject's key as its one source and no subject id. `None`
    /// where the id is `None`. The caller puts the text into that compartment's blob store before the commit.
    /// An unheld alert's note uses the `scope` and `compartment` of the operation or the event.
    #[must_use]
    pub fn note(&self, scope: ScopeId, compartment: CompartmentId, at: Timestamp) -> Option<Note> {
        let body = ContentHash::of(self.text().as_bytes());
        let mut note = Note::new(self.id()?, body, scope, compartment, at);
        note.sources = vec![self.subject()];
        Some(note)
    }
}

#[cfg(test)]
mod tests;
