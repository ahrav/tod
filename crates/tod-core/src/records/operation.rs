//! The operation id, derived from what the action is and where it goes.

use super::{CompartmentId, DestinationId, EffectKind, Serves};

/// The version of the encoding that the operation id hashes. A change of the encoding takes a new version.
const ENCODING_VERSION: u8 = 1;
/// The tag byte of `Serves::Goal` in the encoding.
const SERVES_GOAL: u8 = 0;
/// The tag byte of `Serves::Finding`, which the subject id's 16 bytes follow.
const SERVES_FINDING: u8 = 1;

/// The id of one logical action on a destination: a BLAKE3 digest of the compartment, what the task serves,
/// the effect kind and the destination. The same action keeps its id across attempts, workers and wordings.
/// Requests with the same `compartment`, `serves`, `kind` and `destination` identify one operation, so the
/// tasks of one compartment that serve `Serves::Goal` share one id for each kind and destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OperationId([u8; 32]);

impl OperationId {
    /// The id of the action of kind `kind` on `destination`, for a task in `compartment` that serves `serves`.
    ///
    /// The digest covers the encoding version, then each input as its length in 8 little-endian bytes and its
    /// bytes, so no two different inputs share an encoding. The payload, the worker, the run, the attempt, the
    /// time and every random draw stay out.
    #[must_use]
    pub fn derive(
        compartment: CompartmentId,
        serves: Serves,
        kind: &EffectKind,
        destination: &DestinationId,
    ) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&[ENCODING_VERSION]);
        let mut field = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        field(&compartment.scope().to_bytes());
        match serves {
            Serves::Goal => field(&[SERVES_GOAL]),
            Serves::Finding(subject) => {
                let mut bytes = [0; 17];
                bytes[0] = SERVES_FINDING;
                bytes[1..].copy_from_slice(&subject.to_bytes());
                field(&bytes);
            }
        }
        field(kind.as_str().as_bytes());
        field(destination.as_str().as_bytes());
        Self(*hasher.finalize().as_bytes())
    }

    /// The digest's 32 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::OperationId;
    use crate::records::{
        CompartmentId, DestinationId, EffectKind, ScopeId, Serves, SubjectId, Timestamp,
    };

    /// `DESTINATION` occupies 8 UTF-8 bytes, so its byte length differs from both its character count (7) and
    /// the byte length of `"comment"` (7).
    const DESTINATION: &str = "Track\u{e9}r";

    fn mint_scope(millis: u64, draw: u128) -> ScopeId {
        ScopeId::mint(Timestamp::from_millis(millis), draw).unwrap()
    }

    fn id(scope: u128, serves: Serves, kind: &str, destination: &str) -> OperationId {
        derive(
            CompartmentId::of(mint_scope(9, scope)),
            serves,
            kind,
            destination,
        )
    }

    fn derive(
        compartment: CompartmentId,
        serves: Serves,
        kind: &str,
        destination: &str,
    ) -> OperationId {
        OperationId::derive(
            compartment,
            serves,
            &EffectKind::new(kind).unwrap(),
            &DestinationId::new(destination).unwrap(),
        )
    }

    #[test]
    fn equal_for_equal_inputs_and_apart_for_any_change() {
        let subject = |draw| SubjectId::mint(Timestamp::from_millis(3), draw).unwrap();
        let finding = Serves::Finding(subject(4));
        let base = id(1, finding, "comment", "tracker");
        assert_eq!(base, id(1, finding, "comment", "tracker"));
        for changed in [
            id(2, finding, "comment", "tracker"),
            id(1, Serves::Finding(subject(5)), "comment", "tracker"),
            id(1, Serves::Goal, "comment", "tracker"),
            id(1, finding, "label", "tracker"),
            id(1, finding, "comment", "mail"),
            id(1, finding, "comment", "Tracker"),
        ] {
            assert_ne!(base, changed);
        }
    }

    #[test]
    fn goal_tasks_of_one_compartment_share_an_id() {
        // The parent and child scopes' tasks both serve the goal in the parent's compartment.
        let compartment = CompartmentId::of(mint_scope(9, 1));
        let parent = derive(compartment, Serves::Goal, "comment", "tracker");
        let child = derive(compartment, Serves::Goal, "comment", "tracker");
        assert_eq!(parent, child);
        let other = CompartmentId::of(mint_scope(9, 2));
        assert_ne!(parent, derive(other, Serves::Goal, "comment", "tracker"));
    }

    #[test]
    fn inputs_are_kept_apart() {
        assert_ne!(
            id(1, Serves::Goal, "ab", "c"),
            id(1, Serves::Goal, "a", "bc")
        );
    }

    #[test]
    fn digest_follows_the_recorded_encoding() {
        // The test builds the version 1 digest input independently of `OperationId::derive`.
        let scope = mint_scope(0x0102_0304_0506, 0x0708_090a_0b0c_0d0e_0f10);
        let scope_bytes = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let subject = SubjectId::mint(
            Timestamp::from_millis(0xf1f2_f3f4_f5f6),
            0xf7f8_f9fa_fbfc_fdfe_ff00,
        )
        .unwrap();
        let finding = [
            1, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd, 0xfe,
            0xff, 0,
        ];
        for (serves, tagged) in [
            (Serves::Goal, &[0][..]),
            (Serves::Finding(subject), &finding),
        ] {
            let mut expected = vec![1];
            for field in [&scope_bytes[..], tagged, b"comment", DESTINATION.as_bytes()] {
                expected.extend_from_slice(&(field.len() as u64).to_le_bytes());
                expected.extend_from_slice(field);
            }
            let derived = derive(CompartmentId::of(scope), serves, "comment", DESTINATION);
            assert_eq!(derived.as_bytes(), blake3::hash(&expected).as_bytes());
        }
    }
}
