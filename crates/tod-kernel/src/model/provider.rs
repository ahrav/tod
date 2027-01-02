use std::collections::BTreeSet;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelFault, ProviderRequest};
use tod_core::ports::record_store::Transaction;
use tod_core::records::{
    ContentHash, ContentHasher, CorrelationId, Cost, EvidenceRef, Key, RunId, Spend, Task,
};
use tod_core::trace::{
    MAX_MANIFEST_LEN, Manifest, ManifestError, TraceError, TraceLabel, run_entry_id,
};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy, ProviderPolicy};

use super::{ENDS, MAX_ANSWER_LEN, NOTHING, Turn, malformed};
use crate::trace::{check_parts, kind_only};
use crate::{Kernel, KernelError, Look};

const PART_LEN: usize = 8_192;

/// A body's manifest reserves 47 bytes of `MAX_MANIFEST_LEN` for its frame and allows 33 bytes for each blob part.
const MOST_BODY_PARTS: usize = (MAX_MANIFEST_LEN - 47) / 33;

/// `ModelOutcome::OverLimit` with `Some(ModelFault::Overloaded)` says that no call was made, since the policy's `Look`
/// has no room for it now. In every other pair the `ModelFault` is `Some` where the call's `ModelError` became the
/// `ModelOutcome`, and `None` elsewhere.
type Classed = (ModelOutcome, Option<ModelFault>);

/// A provider call's policy, and the look that the call asks for room.
type Asked<'a> = (&'a ProviderPolicy, Option<&'a Look>);

/// `KeptRun` carries state between provider calls for one run in host memory. `waits_since` is the moment of the first
/// `Look` with no room for the request that waits now, and `None` while no request waits.
pub(crate) struct KeptRun {
    run: RunId,
    pub(crate) waits_since: Option<u64>,
    retains: bool,
    next_request: u64,
    body: Vec<u8>,
    stored_parts: Vec<ContentHash>,
    hashed_parts: Option<(usize, ContentHasher)>,
}

impl KeptRun {
    pub(crate) const fn of(run: RunId) -> Self {
        Self {
            run,
            waits_since: None,
            retains: true,
            next_request: 0,
            body: Vec::new(),
            stored_parts: Vec::new(),
            hashed_parts: None,
        }
    }

    fn for_one_call(run: RunId) -> Self {
        Self {
            retains: false,
            ..Self::of(run)
        }
    }

    pub(crate) const fn run(&self) -> RunId {
        self.run
    }

    /// `shared` counts the leading parts of `body` whose bytes equal the parts of `self.body` at the same index. `keep`
    /// leaves those bytes in place. `stored_parts` and `hashed_parts` describe `body`.
    fn keep(
        &mut self,
        body: &[u8],
        shared: usize,
        stored_parts: Vec<ContentHash>,
        hashed_parts: Option<(usize, ContentHasher)>,
    ) {
        if !self.retains {
            return;
        }
        (self.stored_parts, self.hashed_parts) = (stored_parts, hashed_parts);
        self.body.truncate(shared * PART_LEN);
        self.body.extend_from_slice(&body[self.body.len()..]);
        debug_assert!(self.body == body, "the kept bytes are the body's");
        debug_assert_eq!(self.stored_parts.len(), body.len().div_ceil(PART_LEN));
    }
}

impl Kernel {
    /// `provider_call` forwards `body` at most once per call, after reserving the quoted cost and successfully
    /// recording `body`.
    ///
    /// An answer longer than `MAX_ANSWER_LEN` becomes `ModelOutcome::Faulted` with `ModelRecovery::Retry`, and the
    /// charge equals the full hold. `MAX_ANSWER_LEN` is 1,048,577 bytes.
    ///
    /// `provider_call` commits a `TraceLabel::Request` entry. `model_call` returns `KernelError::Contended` when its
    /// selected position for the same `task` and `run` holds that `TraceLabel::Request` entry.
    ///
    /// Behind its reads of the task and of the run's checkpoint, `provider_call` returns `KernelError::Unavailable` ahead
    /// of the quote where the scopes or the compartments of the two differ, also where no call waited. No verb moves a
    /// stored task. A write that moves the compartment alone behind the reservation's plan leaves a hold, which the call's
    /// own settle or the next start clears, and a payload with no entry. Nothing is sent.
    ///
    /// The call takes the first position with no `TraceLabel::Request` entry of `run` and no hold whose `call` names
    /// `run` and that position. Where `reserve_placed` reads such a hold behind that walk, `provider_call` returns
    /// `KernelError::Contended` ahead of the send. The calls of one `run` are made one behind the other:
    /// `docs/decisions/764-a-position-that-an-open-hold-of-the-run-names-is-taken.md`.
    ///
    /// Commit order and refusals:
    /// `docs/decisions/241-provider-call-is-a-second-caller-of-the-model-access-port.md`.
    ///
    /// `model_call`, `provider_call`, and `run_tool` return `KernelError::Paused` when a read of the store scope finds
    /// `paused_at` set: `docs/decisions/243-model-call-provider-call-and-run-tool-refuse-under-the-store.md`.
    ///
    /// After `ModelAccess::forward` runs, `provider_call` returns `KernelError::OutcomeUnknown` where `Turn::close`
    /// returns `KernelError::Contended`:
    /// `docs/decisions/547-a-provider-call-that-contends-behind-its-send-answers-outcom.md`.
    pub fn provider_call(
        &self,
        lease: &Lease,
        run: RunId,
        policy: &ProviderPolicy,
        body: &[u8],
        limit: Cost,
    ) -> Result<ModelOutcome, KernelError> {
        let kept = &mut KeptRun::for_one_call(run);
        let (outcome, _) =
            self.charged_provider_call(lease, (policy, None), body, Some(limit), kept);
        outcome.map(|(outcome, _)| outcome)
    }

    pub(crate) fn charged_provider_call(
        &self,
        lease: &Lease,
        asked: Asked<'_>,
        body: &[u8],
        limit: Option<Cost>,
        kept: &mut KeptRun,
    ) -> (Result<Classed, KernelError>, Cost) {
        let mut charged = NOTHING;
        let outcome = self.provider_turn(lease, asked, body, limit, &mut charged, kept);
        (outcome, charged)
    }

    fn provider_turn(
        &self,
        lease: &Lease,
        (policy, room): Asked<'_>,
        body: &[u8],
        limit: Option<Cost>,
        charged: &mut Cost,
        kept: &mut KeptRun,
    ) -> Result<Classed, KernelError> {
        let (run, mut waits_since) = (kept.run, kept.waits_since.take());
        let (task, mut admission, store, checkpoint) = self.begun(lease, run)?;
        if (checkpoint.scope, checkpoint.compartment) != (task.scope, task.compartment) {
            return Err(KernelError::Unavailable);
        }
        let position = self.request_position(&task, run, kept.next_request)?;
        kept.next_request = position;
        let model = &self.ports.model_access;
        let hold = model.quote(&policy.model, body.len() as u64, policy.max_output);
        if limit.is_none_or(|limit| hold > limit) {
            return Ok((ModelOutcome::OverLimit, None));
        }
        if room.is_some_and(|full| full(body.len() as u64, Some(&mut waits_since))) {
            kept.waits_since = waits_since;
            return Ok((ModelOutcome::OverLimit, Some(ModelFault::Overloaded)));
        }
        let correlation = self.mint(CorrelationId::mint)?;
        let placed = Some((task.scope, task.compartment));
        let call = Some((run, position));
        let (scope, hold) = self.reserve_placed(lease, correlation, hold, placed, call)?;
        let turn = Turn {
            kernel: self,
            lease,
            task: &task,
            run,
            policy: &ModelPolicy::new(
                policy.model.clone(),
                policy.instructions.clone(),
                Vec::new(),
                policy.max_output,
            ),
            position,
            store,
            scope,
            hold,
        };
        let recorded = turn.record_body(&mut admission, body, kept);
        let sent = recorded.map(|()| {
            kept.next_request = position.saturating_add(1);
            let request = ProviderRequest {
                body,
                model: &policy.model,
                max_output: policy.max_output,
            };
            model.forward(correlation, &request).and_then(bounded)
        });
        let class = match &sent {
            Ok(Err(error)) => Some(error.fault()),
            _ => None,
        };
        let forwarded = sent.is_ok();
        match turn.close(sent, &admission, charged) {
            Err(KernelError::Contended) if forwarded => Err(KernelError::OutcomeUnknown),
            closed => closed.map(|outcome| (outcome, class)),
        }
    }

    /// `request_position` reads the spend row of `task.scope` once, and passes over each position that a hold's `call`
    /// names with `run`. The walk takes no lock: two calls of one run at once can find one position, and
    /// `reserve_placed` then returns `Contended` to the call whose plan reads the other's hold. See
    /// `docs/decisions/764-a-position-that-an-open-hold-of-the-run-names-is-taken.md`.
    fn request_position(
        &self,
        task: &Task,
        run: RunId,
        mut position: u64,
    ) -> Result<u64, KernelError> {
        let spend = self.load::<Spend>(&Key::Spend(task.scope))?;
        let holds = spend.map_or_else(Vec::new, |(row, _)| row.holds);
        let calls = holds.into_iter().filter_map(|hold| hold.call);
        let own = calls.filter(|(caller, _)| *caller == run);
        let held: BTreeSet<u64> = own.map(|(_, position)| position).collect();
        let stands = |label, position| {
            self.run_entry(run_entry_id(run, label, position), task, run, label)
                .map(|entry| entry.is_some())
        };
        while held.contains(&position) || stands(TraceLabel::Request, position)? {
            position = position.checked_add(1).ok_or(KernelError::OutOfRange)?;
        }
        for label in ENDS {
            if stands(label, position)? {
                return Err(KernelError::Contended);
            }
        }
        Ok(position)
    }
}

impl Turn<'_> {
    /// A matching hash in `kept` skips the batch write for that index; `check_parts` still reads every part.
    /// `record_body` updates `kept` after `check_parts` succeeds, even if the subsequent listing hash check fails.
    fn record_body(
        &self,
        admission: &mut Transaction,
        body: &[u8],
        kept: &mut KeptRun,
    ) -> Result<(), KernelError> {
        let (kernel, home) = (self.kernel, self.task.compartment);
        manifest_fits(body.len()).map_err(malformed)?;
        let parts: Vec<&[u8]> = body.chunks(PART_LEN).collect();
        let hashes = parts
            .iter()
            .zip(kept.body.chunks(PART_LEN).zip(&kept.stored_parts));
        let same = hashes.take_while(|(part, (last, _))| *part == last);
        let mut hashes: Vec<_> = same.map(|(_, (_, hash))| *hash).collect();
        let shared = hashes.len();
        hashes.extend(parts[shared..].iter().map(|part| ContentHash::of(part)));
        let listed = |index: usize| kept.stored_parts.get(index) == Some(&hashes[index]);
        let hashed = kept.hashed_parts.as_ref();
        let hashed = hashed.filter(|(count, _)| *count <= shared).cloned();
        let (count, mut hasher) = hashed.unwrap_or_default();
        let last = count.max(parts.len().saturating_sub(1));
        parts[count..last]
            .iter()
            .for_each(|part| hasher.update(part));
        let hashed = kept.retains.then(|| (last, hasher.clone()));
        parts[last..].iter().for_each(|part| hasher.update(part));
        let hash = hasher.finish();
        debug_assert_eq!(hash, ContentHash::of(body), "the resumed hash of the body");
        let refs = hashes.iter().copied().map(EvidenceRef::Blob).collect();
        let manifest =
            Manifest::new(refs, Vec::new(), body.len() as u64, hash).map_err(malformed)?;
        let listing = manifest.to_bytes().map_err(malformed)?;
        let fresh = (0..parts.len()).filter(|&index| !listed(index));
        let fresh = fresh.map(|index| parts[index]).chain([&listing[..]]);
        let blobs = &kernel.ports.blob_store;
        let stored = blobs.put_batch(home, &fresh.collect::<Vec<_>>());
        let stored = stored.map_err(|error| kind_only(error.into()))?;
        let read = |index: usize, bound| match kernel.read_within(home, &hashes[index], bound)? {
            BoundedBlob::Absent => Err(TraceError::MissingPart(index)),
            BoundedBlob::Within(bytes) if bytes == parts[index] => Ok(bytes.len() as u64),
            BoundedBlob::Within(_) => Err(TraceError::PartMismatch(index)),
            BoundedBlob::Longer(len) => Ok(len),
        };
        let mended = |index: usize, _: &EvidenceRef, bound| {
            let found = read(index, bound);
            if !listed(index) || !is_unstored(&found, parts[index].len() as u64) {
                return found;
            }
            blobs.put(home, parts[index])?;
            read(index, bound)
        };
        check_parts(&manifest, mended).map_err(kind_only)?;
        kept.keep(body, shared, hashes, hashed);
        let expected = ContentHash::of(&listing);
        if stored.last() != Some(&expected) {
            return Err(KernelError::Contended);
        }
        let context = self.context(NOTHING);
        let absent = ENDS.map(|label| self.id(label));
        self.admit(admission, TraceLabel::Request, &context, expected, &absent)
    }
}

/// A `Refused` read triggers the same repair attempt for a listed part as `MissingPart` or `PartMismatch`.
fn is_unstored(found: &Result<u64, TraceError>, len: u64) -> bool {
    match found {
        Ok(found) => *found != len,
        Err(TraceError::MissingPart(_) | TraceError::PartMismatch(_)) => true,
        Err(TraceError::Port(error)) => error.kind() == PortErrorKind::Refused,
        Err(_) => false,
    }
}

fn manifest_fits(len: usize) -> Result<(), ManifestError> {
    if len.div_ceil(PART_LEN) > MOST_BODY_PARTS {
        return Err(ManifestError::TooLong);
    }
    Ok(())
}

fn bounded(answer: ModelAnswer) -> Result<ModelAnswer, ModelError> {
    if answer.output.len() <= MAX_ANSWER_LEN {
        Ok(answer)
    } else {
        Err(ModelError::new(ModelFault::Unknown, ""))
    }
}

#[cfg(test)]
mod tests {
    use tod_core::records::{ContentHash, ContentHasher, EvidenceRef, RunId, Timestamp};
    use tod_core::trace::{MAX_MANIFEST_LEN, Manifest, ManifestError};

    use super::{KeptRun, MOST_BODY_PARTS, PART_LEN, manifest_fits};

    fn run() -> RunId {
        RunId::mint(Timestamp::from_millis(1), 1).expect("a time inside the id range")
    }

    #[test]
    fn keep_holds_the_whole_body_behind_any_count_of_shared_parts() {
        let whole: Vec<u8> = (0..=250).cycle().take(3 * PART_LEN + 7).collect();
        let mut changed = whole.clone();
        changed[2 * PART_LEN] ^= 1;
        let bodies = [
            (&whole[..], 0),
            (&whole[..], 4),
            (&changed[..], 2),
            (&whole[..2 * PART_LEN], 2),
            (&[], 0),
            (&whole[..9], 0),
        ];
        let mut kept = KeptRun::of(run());
        for (body, shared) in bodies {
            let parts: Vec<_> = body.chunks(PART_LEN).map(ContentHash::of).collect();
            let prefix = &body[..body.len().min(shared * PART_LEN)];
            let mut hasher = ContentHasher::default();
            hasher.update(prefix);
            kept.keep(body, shared, parts.clone(), Some((shared, hasher)));
            assert_eq!(kept.body, body, "{shared} shared parts");
            assert_eq!(kept.stored_parts, parts, "{shared} shared parts");
            let hashed = kept.hashed_parts.as_ref();
            let hashed = hashed.map(|(count, hasher)| (*count, hasher.finish()));
            assert_eq!(hashed, Some((shared, ContentHash::of(prefix))));
        }
    }

    #[test]
    fn keep_holds_no_byte_of_a_body_for_one_call() {
        let mut kept = KeptRun::for_one_call(run());
        let body = [7; PART_LEN];
        let hashed = Some((0, ContentHasher::default()));
        kept.keep(&body, 0, vec![ContentHash::of(&body)], hashed);
        assert_eq!((kept.run(), kept.body.capacity()), (run(), 0));
        assert!(kept.stored_parts.is_empty() && kept.hashed_parts.is_none());
    }

    #[test]
    fn the_most_body_parts_fill_the_manifest_bound_at_every_length() {
        let encoded = |parts: usize, len: u64| {
            let blank = ContentHash::of(b"");
            let parts = vec![EvidenceRef::Blob(blank); parts];
            let manifest = Manifest::new(parts, Vec::new(), len, blank).unwrap();
            manifest.to_bytes().map(|bytes| bytes.len())
        };
        assert_eq!(MOST_BODY_PARTS, 31_773);
        assert_eq!(
            encoded(MOST_BODY_PARTS, u64::MAX),
            Ok(MAX_MANIFEST_LEN - 20),
            "the most parts at the widest length leave less than one part's 33 bytes"
        );
        assert_eq!(
            encoded(MOST_BODY_PARTS + 1, 0),
            Err(ManifestError::TooLong),
            "one part more passes the bound at the narrowest length"
        );
    }

    #[test]
    fn a_body_of_the_most_parts_fits_the_manifest() {
        let most = 31_773 * 8_192;
        for len in [0, 1, most - 8_192, most] {
            assert_eq!(manifest_fits(len), Ok(()), "{len} bytes");
        }
        for len in [most + 1, most + 8_192] {
            assert_eq!(
                manifest_fits(len),
                Err(ManifestError::TooLong),
                "{len} bytes"
            );
        }
    }
}
