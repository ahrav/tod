//! The operation id, derived from what the action is and where it goes.

use super::{CompartmentId, DestinationId, EffectKind, Serves, TaskId};

/// The version of the encoding that the operation id hashes. A change of the encoding takes a new version.
const ENCODING_VERSION: u8 = 1;
/// The tag byte of `Serves::Goal` in the encoding, which the task id's 16 bytes follow.
const SERVES_GOAL: u8 = 0;
/// The tag byte of `Serves::Finding`, which the subject id's 16 bytes follow.
const SERVES_FINDING: u8 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
/// The id of one logical action on a destination: a BLAKE3 digest of five inputs, the compartment, the task's
/// id, the task's `serves` value, the effect kind and the destination. A goal-serving task's operation id takes
/// the task's id: where `serves` is `Goal`, the encoded field is the goal tag byte followed by the task id's 16
/// bytes. Where `serves` is `Finding(subject)`, the encoded field is the finding tag byte followed by the
/// subject id's 16 bytes, and the task's id stays out of the digest, so two tasks that serve one finding keep
/// one id for one kind and destination. A takeover keeps the task, so the same action keeps its id across
/// attempts, replacement workers and new wordings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OperationId([u8; 32]);

impl OperationId {
    /// The id of the action of kind `kind` on `destination`, for the task `task` in `compartment` that serves
    /// `serves`.
    ///
    /// The digest covers the encoding version, then each of four fields as its length in 8 little-endian bytes and
    /// its bytes, so no two different tuples of the four fields behind the version share an encoding. Where `serves`
    /// is `Finding(subject)`, a call with another `task` gives the same id.
    ///
    /// The `serves` field is the goal tag byte followed by
    /// the task id's 16 bytes where `serves` is `Goal`, and the finding tag byte followed by the subject id's 16
    /// bytes where `serves` is `Finding(subject)`; in the second case the task's id stays out of the digest. The
    /// payload, the worker, the run, the attempt, the time and every random draw stay out.
    #[must_use]
    pub fn derive(
        compartment: CompartmentId,
        task: TaskId,
        serves: Serves,
        kind: &EffectKind,
        destination: &DestinationId,
    ) -> Self {
        let mut hasher = blake3::Hasher::new();
        let (kind, destination) = (kind.as_str().as_bytes(), destination.as_str().as_bytes());
        Self::encode(compartment, task, serves, kind, destination, |bytes| {
            hasher.update(bytes);
        });
        Self(*hasher.finalize().as_bytes())
    }

    /// Feeds `emit` the input that `derive` hashes: the version byte, then each of four encoded fields as its
    /// length in 8 little-endian bytes and its bytes.
    pub(crate) fn encode(
        compartment: CompartmentId,
        task: TaskId,
        serves: Serves,
        kind: &[u8],
        destination: &[u8],
        mut emit: impl FnMut(&[u8]),
    ) {
        emit(&[ENCODING_VERSION]);
        let mut field = |bytes: &[u8]| {
            emit(&(bytes.len() as u64).to_le_bytes());
            emit(bytes);
        };
        field(&compartment.scope().to_bytes());
        let (tag, id) = match serves {
            Serves::Goal => (SERVES_GOAL, task.to_bytes()),
            Serves::Finding(subject) => (SERVES_FINDING, subject.to_bytes()),
        };
        let mut tagged = [0; 17];
        tagged[0] = tag;
        tagged[1..].copy_from_slice(&id);
        field(&tagged);
        field(kind);
        field(destination);
    }

    /// The digest's 32 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::OperationId;
    use crate::records::{
        CompartmentId, DestinationId, EffectKind, ScopeId, Serves, SubjectId, TaskId, Timestamp,
    };

    /// A destination of exactly 256 bytes (`DestinationId::MAX_LEN`), so its length prefix needs a second byte.
    /// It holds 255 characters, mixed case and a space at each end.
    fn long_destination() -> String {
        format!(" Track\u{e9}r{} ", "x".repeat(246))
    }

    fn mint_scope(millis: u64, draw: u128) -> ScopeId {
        ScopeId::mint(Timestamp::from_millis(millis), draw).unwrap()
    }

    fn task(draw: u128) -> TaskId {
        TaskId::mint(Timestamp::from_millis(5), draw).unwrap()
    }

    fn subject(draw: u128) -> SubjectId {
        SubjectId::mint(Timestamp::from_millis(3), draw).unwrap()
    }

    fn id(
        scope_draw: u128,
        task_draw: u128,
        serves: Serves,
        kind: &str,
        destination: &str,
    ) -> OperationId {
        derive(
            CompartmentId::of(mint_scope(9, scope_draw)),
            task(task_draw),
            serves,
            kind,
            destination,
        )
    }

    fn derive(
        compartment: CompartmentId,
        task: TaskId,
        serves: Serves,
        kind: &str,
        destination: &str,
    ) -> OperationId {
        OperationId::derive(
            compartment,
            task,
            serves,
            &EffectKind::new(kind).unwrap(),
            &DestinationId::new(destination).unwrap(),
        )
    }

    #[test]
    fn equal_for_equal_inputs_and_apart_for_any_change() {
        let finding = Serves::Finding(subject(4));
        let base = id(1, 7, finding, "comment", "tracker");
        assert_eq!(base, id(1, 7, finding, "comment", "tracker"));
        for changed in [
            id(2, 7, finding, "comment", "tracker"),
            id(1, 7, Serves::Finding(subject(5)), "comment", "tracker"),
            id(1, 7, Serves::Goal, "comment", "tracker"),
            id(1, 7, finding, "label", "tracker"),
            id(1, 7, finding, "comment", "mail"),
            id(1, 7, finding, "comment", "Tracker"),
        ] {
            assert_ne!(base, changed);
        }
    }

    #[test]
    fn goal_tasks_of_one_compartment_get_apart_ids() {
        let first = id(1, 7, Serves::Goal, "comment", "tracker");
        let second = id(1, 8, Serves::Goal, "comment", "tracker");
        assert_ne!(first, second);
    }

    #[test]
    fn a_goal_task_keeps_its_id_across_calls() {
        let first = id(1, 7, Serves::Goal, "comment", "tracker");
        assert_eq!(first, id(1, 7, Serves::Goal, "comment", "tracker"));
        assert_ne!(first, id(1, 7, Serves::Goal, "label", "tracker"));
        assert_ne!(first, id(1, 7, Serves::Goal, "comment", "mail"));
    }

    #[test]
    fn tasks_that_serve_one_finding_share_one_id() {
        let finding = Serves::Finding(subject(4));
        assert_eq!(
            id(1, 7, finding, "comment", "tracker"),
            id(1, 8, finding, "comment", "tracker")
        );
    }

    #[test]
    fn inputs_are_kept_apart() {
        assert_ne!(
            id(1, 7, Serves::Goal, "ab", "c"),
            id(1, 7, Serves::Goal, "a", "bc")
        );
    }

    #[test]
    fn digest_follows_the_recorded_encoding() {
        // The test builds the version 1 digest input independently of `OperationId::derive`.
        let scope = mint_scope(0x0102_0304_0506, 0x0708_090a_0b0c_0d0e_0f10);
        let scope_bytes = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let task = TaskId::mint(
            Timestamp::from_millis(0x8182_8384_8586),
            0x8788_898a_8b8c_8d8e_8f90,
        )
        .unwrap();
        let goal = [
            0, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d, 0x8e,
            0x8f, 0x90,
        ];
        let subject = SubjectId::mint(
            Timestamp::from_millis(0xf1f2_f3f4_f5f6),
            0xf7f8_f9fa_fbfc_fdfe_ff00,
        )
        .unwrap();
        let finding = [
            1, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd, 0xfe,
            0xff, 0,
        ];
        for (serves, tagged) in [(Serves::Goal, &goal), (Serves::Finding(subject), &finding)] {
            let destination = long_destination();
            assert_eq!((destination.len(), destination.chars().count()), (256, 255));
            let mut expected = vec![1];
            for field in [&scope_bytes[..], tagged, b"comment", destination.as_bytes()] {
                expected.extend_from_slice(&(field.len() as u64).to_le_bytes());
                expected.extend_from_slice(field);
            }
            assert_eq!(
                expected[expected.len() - 264..][..8],
                [0, 1, 0, 0, 0, 0, 0, 0]
            );
            let derived = derive(
                CompartmentId::of(scope),
                task,
                serves,
                "comment",
                &destination,
            );
            assert_eq!(derived.as_bytes(), blake3::hash(&expected).as_bytes());
        }
    }
}
