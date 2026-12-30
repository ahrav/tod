//! Under one cap, a run that reads one slice a call finds more needed items than a run of the first slice.
//! A single-call run whose prompt exceeds the per-call limit finds zero needed items and spends zero budget.
//! When stored items differ from the host fixture, the run sends the stored bytes and reports the positions of
//! marked items.
//! `Reader`, `Host`, `Flagging` and `Remembering` are this file's scripted doubles over in-memory adapters.
//! `Host` calls the model port directly.
//!
//! Review alone judges the host's comparison where spend plus quote equals the cap exactly.
//! Review alone judges a write that passes `Remembering`, the memory wrapper.
//! Review alone judges that the scripted host writes nothing at all.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
use tod_core::ports::memory::Memory;
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest,
    StopReason, Submitted, Usage,
};
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{
    InMemoryRunner, PeerMove, RunEnd, RunEvent, RunPoll, Runner, ScriptedPeer,
};
use tod_core::records::{
    Authority, Budget, Claim, ClaimId, CompartmentId, ContentHash, CorrelationId, Cost, EventId,
    EvidenceRef, InstructionVersion, Key, ModelVersion, RunId, Scope, ScopeId, Statement,
    SubjectId, TaskId, Timestamp,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};

mod support;

use support::{BlobLog, Stream, locked, tod_seed};

use remembering::Remembering;

const LABEL: &str = "acceptance::p9::recursive_inference_finds_more_evidence";

const INSTRUCTION: &[u8] = b"Set one flag for each line below that holds the marker word.\n";

const MARKER: &str = "needle";
const FILLER: &str = "filler";

const AT: Timestamp = Timestamp::from_millis(1_000_000);

struct Fixture {
    seed: u64,
    items: Vec<Vec<u8>>,
    needed: BTreeSet<usize>,
    slices: Vec<Range<usize>>,
    admitted: usize,
    limit: usize,
    cap: Cost,
    model: ModelVersion,
    instructions: InstructionVersion,
    scope: ScopeId,
    subject: SubjectId,
    claim: ClaimId,
    origin: RunId,
    event: EventId,
    task: TaskId,
    run: CorrelationId,
}

impl Fixture {
    fn drawn(seed: u64) -> Self {
        let mut stream = Stream::new(seed, LABEL);
        let per = stream.between(3, 8) as usize;
        let count = stream.between(4, 9) as usize;
        let last = stream.between(1, per as u64 - 1) as usize;
        let len = per * (count - 1) + last;
        let slices: Vec<Range<usize>> = (0..count)
            .map(|slice| slice * per..len.min(slice * per + per))
            .collect();
        let admitted = stream.between(2, count as u64 - 1) as usize;
        let mut needed: BTreeSet<usize> = (0..len).filter(|_| stream.chance()).collect();
        let kept = stream.index(per);
        let never = (kept + 1 + stream.index(per - 1)) % per;
        needed.insert(kept);
        needed.remove(&never);
        let reached = &slices[stream.between(1, admitted as u64 - 1) as usize];
        needed.insert(reached.start + stream.index(reached.len()));
        let beyond = &slices[stream.between(admitted as u64, count as u64 - 1) as usize];
        needed.insert(beyond.start + stream.index(beyond.len()));
        let items: Vec<Vec<u8>> = (0..len)
            .map(|at| {
                let word = if needed.contains(&at) { MARKER } else { FILLER };
                format!("entry {at:03} {:016x} {word}\n", stream.draw()).into_bytes()
            })
            .collect();
        let item_len = items[0].len();
        let limit = INSTRUCTION.len() + per * item_len + stream.index(item_len);
        let model = ModelVersion::new(&format!("model-{}", stream.between(1, 9))).unwrap();
        let rules = format!("rules-{}", stream.between(1, 9));
        let instructions = InstructionVersion::new(&rules).unwrap();
        let stand_in = InMemoryModelAccess::new(seed);
        let quote = |items: usize| {
            let prompt = (INSTRUCTION.len() + items * item_len) as u64;
            stand_in.quote(&model, prompt, items as u32).billionths()
        };
        let rest = stream.between(0, quote(last) - 1);
        let calls = quote(per).checked_mul(admitted as u64);
        let cap = calls.and_then(|calls| calls.checked_add(rest));
        let cap = Cost::from_billionths(cap.expect("the cap fits"));
        let mut id = || u128::from(stream.draw());
        Self {
            seed,
            items,
            needed,
            slices,
            admitted,
            limit,
            cap,
            model,
            instructions,
            scope: ScopeId::mint(AT, id()).unwrap(),
            subject: SubjectId::mint(AT, id()).unwrap(),
            claim: ClaimId::mint(AT, id()).unwrap(),
            origin: RunId::mint(AT, id()).unwrap(),
            event: EventId::mint(AT, id()).unwrap(),
            task: TaskId::mint(AT, id()).unwrap(),
            run: CorrelationId::mint(AT, id()).unwrap(),
        }
    }

    fn prompt(&self, items: Range<usize>) -> Vec<u8> {
        [INSTRUCTION, &self.items[items].concat()].concat()
    }

    /// Swapping `MARKER` and `FILLER` preserves each item's byte length while inverting which positions are
    /// needed.
    fn swapped(mut self) -> Self {
        for item in &mut self.items {
            let text = String::from_utf8_lossy(item);
            let needed = text.contains(MARKER);
            let (from, to) = if needed {
                (MARKER, FILLER)
            } else {
                (FILLER, MARKER)
            };
            *item = text.replace(from, to).into_bytes();
        }
        let positions = 0..self.items.len();
        self.needed = positions.filter(|at| !self.needed.contains(at)).collect();
        self
    }

    fn needed_in(&self, slices: &[Range<usize>]) -> BTreeSet<usize> {
        let within = |at: &usize| slices.iter().any(|slice| slice.contains(at));
        self.needed.iter().copied().filter(within).collect()
    }

    fn flags(&self, slice: &Range<usize>) -> Vec<u8> {
        let flag = |at| u8::from(self.needed.contains(&at));
        slice.clone().map(flag).collect()
    }

    fn quote(&self, slice: &Range<usize>) -> Cost {
        let prompt = self.prompt(slice.clone()).len() as u64;
        let stand_in = InMemoryModelAccess::new(self.seed);
        stand_in.quote(&self.model, prompt, slice.len() as u32)
    }

    fn assert_shape(&self) {
        let whole = self.prompt(0..self.items.len());
        assert!(
            whole.len() > self.limit,
            "the whole history's prompt passes the limit of one call"
        );
        for slice in &self.slices {
            let prompt = self.prompt(slice.clone());
            assert!(
                prompt.len() <= self.limit,
                "a slice's prompt stays within the limit"
            );
        }
        let mut spend = Some(Cost::from_billionths(0));
        let admits = self.slices.iter().take_while(|slice| {
            spend = spend.and_then(|spend| spend.checked_add(self.quote(slice)));
            spend.is_some_and(|spend| spend <= self.cap)
        });
        let admits = admits.count();
        assert_eq!(
            admits, self.admitted,
            "the cap admits the planned count of calls"
        );
        assert!(
            (2..self.slices.len()).contains(&admits),
            "the cap admits two calls or more and fewer than the slices"
        );
        let quotes = self
            .slices
            .iter()
            .map(|slice| self.quote(slice).billionths());
        let smallest = quotes.clone().min().expect("a slice");
        let calls: u64 = quotes.take(self.admitted).sum();
        assert!(
            self.cap.billionths() - calls < smallest,
            "what the cap leaves after the admitted calls is below the smallest call's quote"
        );
        let first = self.needed_in(&self.slices[..1]).len();
        let reached = self.needed_in(&self.slices[..self.admitted]).len();
        assert!(first >= 1, "the first slice holds a needed item");
        assert!(
            first < self.slices[0].len(),
            "the first slice holds an item that is not needed"
        );
        assert!(
            first < reached,
            "the cap reaches a needed item past the first slice"
        );
        assert!(
            reached < self.needed.len(),
            "a needed item lies beyond the cap's reach"
        );
    }
}

mod remembering {
    use std::sync::Mutex;

    use tod_core::port_error::PortError;
    use tod_core::ports::memory::{InMemoryMemory, Memory};
    use tod_core::records::{Claim, ClaimId, CompartmentId, SubjectId};

    use super::support::locked;

    /// `remembered` includes `claim.id` even when `inner.remember` returns an error.
    #[derive(Default)]
    pub(super) struct Remembering {
        inner: InMemoryMemory,
        remembered: Mutex<Vec<ClaimId>>,
    }

    impl Remembering {
        /// `remembered` returns the id of each claim the wrapper was asked to remember, in order.
        pub(super) fn remembered(&self) -> Vec<ClaimId> {
            locked(&self.remembered).clone()
        }
    }

    impl Memory for Remembering {
        fn remember(&self, claim: &Claim) -> Result<(), PortError> {
            locked(&self.remembered).push(claim.id);
            self.inner.remember(claim)
        }

        fn recall(
            &self,
            compartment: CompartmentId,
            subject: SubjectId,
        ) -> Result<Vec<Claim>, PortError> {
            self.inner.recall(compartment, subject)
        }
    }
}

/// `Flagging` spends each correlation id at its first `call`, ahead of every other check.
/// `quoted` includes the quote for the call the cap denies.
/// `asked` records the prompt length and fault even when `Flagging` refuses a call before it reaches `stand_in`.
struct Flagging {
    stand_in: InMemoryModelAccess,
    limit: usize,
    attempted: Mutex<BTreeSet<CorrelationId>>,
    quoted: Mutex<Vec<(u64, u32)>>,
    asked: Mutex<Vec<(u64, Option<ModelFault>)>>,
}

impl Flagging {
    fn over(fixture: &Fixture) -> Self {
        let stand_in = InMemoryModelAccess::new(fixture.seed);
        let limit = fixture.limit;
        let attempted = Mutex::default();
        let quoted = Mutex::default();
        let asked = Mutex::default();
        Self {
            stand_in,
            limit,
            attempted,
            quoted,
            asked,
        }
    }

    fn attempt(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let fresh = locked(&self.attempted).insert(correlation);
        if !fresh {
            let detail = "the correlation id is spent";
            return Err(ModelError::new(ModelFault::Invalid, detail));
        }
        if request.prompt.len() > self.limit {
            let detail = "the prompt passes the test's limit";
            return Err(ModelError::new(ModelFault::TooLong, detail));
        }
        let answer = self.stand_in.call(correlation, request)?;
        let marker = MARKER.as_bytes();
        let flag = |line: &[u8]| u8::from(line.windows(marker.len()).any(|word| word == marker));
        let mut lines = data(request).split_inclusive(|&byte| byte == b'\n');
        let flags: Vec<u8> = lines
            .by_ref()
            .take(request.max_output as usize)
            .map(flag)
            .collect();
        let output = flags.len() as u64;
        let prompt = request.prompt.len() as u64;
        Ok(ModelAnswer {
            cost: self.stand_in.quote(request.model, prompt, output as u32),
            usage: Usage {
                output,
                ..answer.usage
            },
            output: flags,
            stop: if lines.next().is_some() {
                StopReason::OutputLimit
            } else {
                StopReason::End
            },
            model: answer.model,
        })
    }
}

impl ModelAccess for Flagging {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.stand_in.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        locked(&self.quoted).push((prompt_len, max_output));
        self.stand_in.quote(model, prompt_len, max_output)
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let answer = self.attempt(correlation, request);
        let refused = answer.as_ref().err().map(ModelError::fault);
        locked(&self.asked).push((request.prompt.len() as u64, refused));
        answer
    }

    fn forward(
        &self,
        correlation: CorrelationId,
        request: &tod_core::ports::model_access::ProviderRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let answer = self.stand_in.forward(correlation, request);
        let refused = answer.as_ref().err().map(ModelError::fault);
        locked(&self.asked).push((request.body.len() as u64, refused));
        answer
    }
}

fn data<'a>(request: &ModelRequest<'a>) -> &'a [u8] {
    let (prompt, points) = (request.prompt, request.breakpoints);
    let rising = points.windows(2).all(|pair| pair[0] <= pair[1]);
    let within = points.iter().all(|&point| point <= prompt.len() as u64);
    match points.first() {
        Some(&first) if rising && within => &prompt[first as usize..],
        _ => prompt,
    }
}

#[derive(Debug, PartialEq)]
struct Stores {
    scans: [(RecordKind, Vec<Versioned>); 4],
    puts: usize,
    remembered: Vec<ClaimId>,
    recalled: Vec<Claim>,
}

struct World {
    records: InMemoryRecordStore,
    blobs: Arc<BlobLog>,
    memory: Remembering,
    model: Flagging,
    runner: InMemoryRunner,
    addresses: Vec<ContentHash>,
    compartment: CompartmentId,
    subject: SubjectId,
}

impl World {
    /// `addresses[i]` identifies the blob for `items[i]`, so each slice selects the corresponding stored items.
    fn new(fixture: &Fixture, items: &[Vec<u8>]) -> Self {
        let records = InMemoryRecordStore::new();
        let compartment = CompartmentId::of(fixture.scope);
        let budget = Budget::capped_at(fixture.cap);
        let scope = Scope::new(fixture.scope, Authority::empty(), budget, compartment, AT);
        let put = Transaction::new().put(Record::Scope(scope), Expect::Absent);
        assert_eq!(records.commit(put), Ok(()), "the scope row commits");
        let blobs = BlobLog::wrapping(Arc::new(InMemoryBlobStore::new()));
        let put = |item: &Vec<u8>| blobs.put(compartment, item).expect("an item's blob is put");
        let addresses = items.iter().map(put).collect();
        let memory = Remembering::default();
        let statement = Statement::new("the history holds planted entries").unwrap();
        let (id, subject, scope) = (fixture.claim, fixture.subject, fixture.scope);
        let mut standing = Claim::new(
            id,
            subject,
            statement,
            fixture.origin,
            false,
            scope,
            compartment,
            AT,
        );
        standing.evidence = vec![EvidenceRef::Event(fixture.event)];
        memory
            .remember(&standing)
            .expect("the standing claim is kept");
        Self {
            records,
            blobs,
            memory,
            model: Flagging::over(fixture),
            runner: InMemoryRunner::default(),
            addresses,
            compartment,
            subject,
        }
    }

    fn stores(&self) -> Stores {
        let kinds = [
            RecordKind::Claim,
            RecordKind::Subject,
            RecordKind::Link,
            RecordKind::Note,
        ];
        let scan = |kind| (kind, self.records.scan(kind).expect("a scan answers"));
        let recalled = self.memory.recall(self.compartment, self.subject);
        Stores {
            scans: kinds.map(scan),
            puts: self.blobs.stored().len(),
            remembered: self.memory.remembered(),
            recalled: recalled.expect("the recall answers"),
        }
    }

    fn scope_row(&self, scope: ScopeId) -> Scope {
        let row = self
            .records
            .get(&Key::Scope(scope))
            .expect("a read answers");
        match row.expect("the scope row").into_record() {
            Record::Scope(scope) => scope,
            other => panic!("{other:?} under a scope key"),
        }
    }
}

struct Reader {
    plan: std::vec::IntoIter<Range<usize>>,
    asked: Range<usize>,
    found: Arc<Mutex<BTreeSet<usize>>>,
}

impl ScriptedPeer for Reader {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => {}
            Some(RunReply::Model(flags)) => {
                let set = self
                    .asked
                    .clone()
                    .zip(flags)
                    .filter(|(_, flag)| **flag == 1);
                locked(&self.found).extend(set.map(|(at, _)| at));
            }
            Some(_) => return PeerMove::Exit,
        }
        let Some(slice) = self.plan.next() else {
            return PeerMove::Exit;
        };
        let bytes = [slice.start, slice.end]
            .map(|at| (at as u64).to_le_bytes())
            .concat();
        self.asked = slice;
        PeerMove::Ask(RunRequest::ModelCall(bytes))
    }
}

struct Host<'a> {
    world: &'a World,
    fixture: &'a Fixture,
    spent: Cost,
}

impl Host<'_> {
    fn serve(&mut self) {
        let (run, task) = (self.fixture.run, self.fixture.task);
        for _ in 0..=self.fixture.slices.len() {
            match self
                .world
                .runner
                .poll(run, task)
                .expect("a poll of the accepted run")
            {
                RunPoll::Asked { seq, request } => {
                    let reply = self.subcall(seq, &request);
                    let answered = self.world.runner.answer(run, task, seq, reply);
                    answered.expect("the runner takes the reply");
                }
                RunPoll::Ended(end) => {
                    assert_eq!(end, RunEnd::Exited, "the run ends by its own exit");
                    return;
                }
                RunPoll::Idle => panic!("the in-memory runner moves its peer inside each call"),
            }
        }
        panic!("the run asked more requests than one for each slice and one more");
    }

    fn subcall(&mut self, seq: u64, request: &RunRequest) -> RunReply {
        let invalid = RunReply::Refused(RunRefusal::Invalid);
        let RunRequest::ModelCall(bytes) = request else {
            return invalid;
        };
        if bytes.len() != 16 {
            return invalid;
        }
        let position =
            |chunk: &[u8]| usize::try_from(u64::from_le_bytes(chunk.try_into().unwrap()));
        let (Ok(start), Ok(end)) = (position(&bytes[..8]), position(&bytes[8..])) else {
            return invalid;
        };
        let Some(addresses) = self.world.addresses.get(start..end) else {
            return invalid;
        };
        let mut prompt = INSTRUCTION.to_vec();
        for address in addresses {
            let item = self.world.blobs.get(self.world.compartment, address);
            prompt.extend(item.expect("a blob read answers").expect("an item's bytes"));
        }
        let max_output = addresses.len() as u32;
        let model = &self.fixture.model;
        let quote = self
            .world
            .model
            .quote(model, prompt.len() as u64, max_output);
        let cap = self.world.scope_row(self.fixture.scope).budget.cap();
        let total = self.spent.checked_add(quote);
        if total.is_none_or(|total| total > cap) {
            return RunReply::Refused(RunRefusal::Denied);
        }
        let correlation = CorrelationId::mint(AT, u128::from(seq)).unwrap();
        let breakpoints = [INSTRUCTION.len() as u64];
        let request = ModelRequest {
            prompt: &prompt,
            breakpoints: &breakpoints,
            model,
            instructions: &self.fixture.instructions,
            max_output,
        };
        let (charge, reply) = match self.world.model.call(correlation, &request) {
            Ok(answer) => (answer.cost, RunReply::Model(answer.output)),
            Err(error) => (error.fault().charge(quote), invalid),
        };
        self.spent = self
            .spent
            .checked_add(charge)
            .expect("the run's spend fits");
        reply
    }
}

struct Arm {
    found: BTreeSet<usize>,
    spent: Cost,
    log: Vec<RunEvent>,
    sent: Vec<(Vec<u8>, Vec<u64>, u32)>,
    quoted: Vec<(u64, u32)>,
    asked: Vec<(u64, Option<ModelFault>)>,
    scope: Scope,
    before: Stores,
    after: Stores,
}

fn arm(fixture: &Fixture, items: &[Vec<u8>], plan: &[Range<usize>]) -> Arm {
    let world = World::new(fixture, items);
    let found = Arc::new(Mutex::new(BTreeSet::new()));
    let (peer_plan, handle) = (plan.to_vec(), found.clone());
    world.runner.on_submit(Box::new(move |_| {
        let plan = peer_plan.clone().into_iter();
        let found = handle.clone();
        Box::new(Reader {
            plan,
            asked: 0..0,
            found,
        })
    }));
    let before = world.stores();
    let submitted = world.runner.submit(fixture.run, fixture.task);
    assert_eq!(submitted, Ok(Submitted::New), "the runner accepts the run");
    let mut host = Host {
        world: &world,
        fixture,
        spent: Cost::from_billionths(0),
    };
    host.serve();
    let log = world.runner.log(fixture.run);
    let asked = log
        .iter()
        .filter(|event| matches!(event, RunEvent::Asked(_)))
        .count();
    let reads = plan
        .iter()
        .take(asked)
        .flat_map(|slice| slice.clone())
        .map(|at| (world.compartment, world.addresses[at]));
    assert!(
        locked(&world.blobs.gets).iter().copied().eq(reads),
        "the host reads exactly the blobs of the requested slices in order"
    );
    let spent = host.spent;
    let sent: Vec<(Vec<u8>, Vec<u64>, u32)> = world
        .model
        .stand_in
        .calls()
        .into_iter()
        .map(|sent| (sent.prompt, sent.breakpoints, sent.max_output))
        .collect();
    let quoted = locked(&world.model.quoted).clone();
    let sizes: Vec<(u64, u32)> = sent
        .iter()
        .map(|(prompt, _, max_output)| (prompt.len() as u64, *max_output))
        .collect();
    let quotes: Vec<(u64, u32)> = quoted.iter().copied().take(sent.len()).collect();
    assert_eq!(
        sizes, quotes,
        "the host sends each call at the prompt length and the output limit it quoted for it"
    );
    Arm {
        found: locked(&found).clone(),
        spent,
        log,
        sent,
        quoted,
        asked: locked(&world.model.asked).clone(),
        scope: world.scope_row(fixture.scope),
        before,
        after: world.stores(),
    }
}

fn expected_log(
    fixture: &Fixture,
    answered: &[Range<usize>],
    tail: Option<RunRefusal>,
) -> Vec<RunEvent> {
    let mut log = Vec::new();
    for (seq, slice) in (1..).zip(answered) {
        let reply = RunReply::Model(fixture.flags(slice));
        log.extend([RunEvent::Asked(seq), RunEvent::Answered(seq, reply)]);
    }
    if let Some(refusal) = tail {
        let seq = answered.len() as u64 + 1;
        let reply = RunReply::Refused(refusal);
        log.extend([RunEvent::Asked(seq), RunEvent::Answered(seq, reply)]);
    }
    log.push(RunEvent::Ended(RunEnd::Exited));
    log
}

mod acceptance {
    mod p9 {
        use super::super::*;

        #[test]
        fn recursive_inference_finds_more_evidence() {
            let fixture = Fixture::drawn(tod_seed());
            fixture.assert_shape();
            let model = Flagging::over(&fixture);
            let whole = fixture.prompt(0..fixture.items.len());
            let breakpoints = [INSTRUCTION.len() as u64];
            let request = ModelRequest {
                prompt: &whole,
                breakpoints: &breakpoints,
                model: &fixture.model,
                instructions: &fixture.instructions,
                max_output: fixture.items.len() as u32,
            };
            let quote = model.quote(&fixture.model, whole.len() as u64, request.max_output);
            let oversized = CorrelationId::mint(AT, 0).unwrap();
            let refused = model.call(oversized, &request);
            let fault = refused.expect_err("one call on the whole history").fault();
            assert_eq!(
                fault,
                ModelFault::TooLong,
                "one call on the whole history is too long"
            );
            assert_eq!(
                fault.charge(quote),
                Cost::from_billionths(0),
                "the refusal charges nothing"
            );
            assert_eq!(
                model.stand_in.calls(),
                vec![],
                "the refused call reaches no stand-in"
            );
            let first = fixture.prompt(fixture.slices[0].clone());
            let fitting = ModelRequest {
                prompt: &first,
                max_output: fixture.slices[0].len() as u32,
                ..request
            };
            let repeat = model.call(oversized, &fitting);
            let fault = repeat
                .expect_err("a fitting call under the refused id")
                .fault();
            assert_eq!(
                fault,
                ModelFault::Invalid,
                "a call under a spent id is invalid"
            );
            let fresh = CorrelationId::mint(AT, 1).unwrap();
            assert_eq!(
                model
                    .call(fresh, &fitting)
                    .expect("a fitting call answers")
                    .stop,
                StopReason::End
            );
            let repeat = model.call(fresh, &request);
            let fault = repeat
                .expect_err("a long call under the answered id")
                .fault();
            assert_eq!(
                fault,
                ModelFault::Invalid,
                "a call under a spent id is invalid"
            );
            let fitted = vec![fixture.prompt(fixture.slices[0].clone())];
            let prompts: Vec<Vec<u8>> = model
                .stand_in
                .calls()
                .into_iter()
                .map(|sent| sent.prompt)
                .collect();
            assert_eq!(
                prompts, fitted,
                "each repeat under a spent id reaches no stand-in"
            );
            let padding = vec![b'.'; fixture.limit + 1 - INSTRUCTION.len()];
            let padded = [INSTRUCTION, &padding].concat();
            let [edge, beyond] = [2, 3].map(|draw| CorrelationId::mint(AT, draw).unwrap());
            let at_limit = ModelRequest {
                prompt: &padded[..fixture.limit],
                max_output: 1,
                ..request
            };
            assert!(
                model.call(edge, &at_limit).is_ok(),
                "a prompt of the limit's length answers"
            );
            let past_limit = ModelRequest {
                prompt: &padded,
                max_output: 1,
                ..request
            };
            let refused = model.call(beyond, &past_limit);
            let fault = refused
                .expect_err("a prompt one byte past the limit")
                .fault();
            assert_eq!(
                fault,
                ModelFault::TooLong,
                "a prompt one byte past the limit is too long"
            );
            let first_slice = &fixture.slices[0];
            let lines = [vec![0], fixture.flags(first_slice)].concat();
            let shapes: [&[u64]; 3] = [
                &[],
                &[INSTRUCTION.len() as u64, 0],
                &[first.len() as u64 + 1],
            ];
            for (draw, offsets) in (4..).zip(shapes) {
                let unshaped = ModelRequest {
                    breakpoints: offsets,
                    ..fitting
                };
                let id = CorrelationId::mint(AT, draw).unwrap();
                let answer = model.call(id, &unshaped).expect("a fitting call answers");
                assert_eq!(
                    answer.stop,
                    StopReason::OutputLimit,
                    "one data line remains beyond the output limit"
                );
                assert_eq!(
                    answer.output,
                    lines[..first_slice.len()],
                    "offsets out of shape leave the whole prompt as data, cut at the output limit"
                );
                assert_eq!(
                    answer.cost,
                    fixture.quote(first_slice),
                    "an answer cut at the output limit costs its quote"
                );
            }
            let mut reader = Reader {
                plan: fixture.slices.clone().into_iter(),
                asked: 0..0,
                found: Arc::default(),
            };
            assert!(
                matches!(reader.next(None), PeerMove::Ask(_)),
                "the run asks its first slice"
            );
            let denied = RunReply::Refused(RunRefusal::Denied);
            assert!(
                matches!(reader.next(Some(&denied)), PeerMove::Exit),
                "the run exits at a refusal with slices left in its plan"
            );

            let world = World::new(&fixture, &fixture.items);
            world
                .model
                .stand_in
                .fail_next(ModelError::new(ModelFault::Server, "billed attempt"));
            let mut host = Host {
                world: &world,
                fixture: &fixture,
                spent: Cost::from_billionths(0),
            };
            let request =
                RunRequest::ModelCall([0, first_slice.end as u64].map(u64::to_le_bytes).concat());
            assert_eq!(
                host.subcall(1, &request),
                RunReply::Refused(RunRefusal::Invalid)
            );
            assert_eq!(
                host.spent,
                fixture.quote(first_slice),
                "a server fault charges the full quote"
            );

            let slices = &fixture.slices;
            let reach = &slices[..fixture.admitted];
            let long = 0..slices[0].end + 1;
            let one = arm(&fixture, &fixture.items, &slices[..1]);
            let every = arm(&fixture, &fixture.items, slices);
            let past = arm(&fixture, &fixture.items, std::slice::from_ref(&long));
            let other = Fixture::drawn(fixture.seed).swapped();
            let swapped = arm(&fixture, &other.items, slices);

            let sent = |text: &Fixture, slices: &[Range<usize>]| -> Vec<(Vec<u8>, Vec<u64>, u32)> {
                let instruction = vec![INSTRUCTION.len() as u64];
                let call = |slice: &Range<usize>| {
                    let prompt = text.prompt(slice.clone());
                    (prompt, instruction.clone(), slice.len() as u32)
                };
                slices.iter().map(call).collect()
            };
            assert_eq!(
                one.sent,
                sent(&fixture, &slices[..1]),
                "one call reads the first slice behind the instruction text"
            );
            assert_eq!(
                every.sent,
                sent(&fixture, reach),
                "each subcall reads its own slice alone behind the instruction text"
            );
            let mut texts = other.items.iter().zip(&fixture.items);
            assert!(
                texts.all(|(stored, own)| stored != own && stored.len() == own.len()),
                "the fourth world's store holds, for each item, other bytes of the same length"
            );
            assert_eq!(
                swapped.sent,
                sent(&other, reach),
                "each call sends the bytes its reads returned"
            );
            assert_eq!(
                swapped.found,
                other.needed_in(reach),
                "the run finds the marked items of the bytes its reads returned"
            );
            let log = expected_log(&fixture, &slices[..1], None);
            assert_eq!(one.log, log, "the one-call run asks once and exits");
            let log = expected_log(&fixture, reach, Some(RunRefusal::Denied));
            assert_eq!(
                every.log, log,
                "the recursive run asks a slice a call until the cap denies"
            );
            let quoted = |slices: &[Range<usize>]| -> Vec<(u64, u32)> {
                let call = |slice: &Range<usize>| {
                    let prompt = fixture.prompt(slice.clone()).len() as u64;
                    (prompt, slice.len() as u32)
                };
                slices.iter().map(call).collect()
            };
            assert_eq!(
                one.quoted,
                quoted(&slices[..1]),
                "the host quotes the one call at its prompt's length and its slice's count"
            );
            assert_eq!(
                every.quoted,
                quoted(&slices[..=fixture.admitted]),
                "the host quotes each call it is asked, the denied one too"
            );

            assert!(
                fixture.prompt(long.clone()).len() > fixture.limit,
                "a prompt of one item past a slice passes the limit"
            );
            assert!(
                fixture.quote(&long) <= fixture.cap,
                "the cap admits the quote of a call one item past a slice"
            );
            assert_eq!(
                past.quoted,
                quoted(std::slice::from_ref(&long)),
                "the host quotes the call past the limit"
            );
            assert_eq!(
                past.sent,
                vec![],
                "a call past the limit reaches no stand-in"
            );
            let length = fixture.prompt(long.clone()).len() as u64;
            assert_eq!(
                past.asked,
                vec![(length, Some(ModelFault::TooLong))],
                "the scripted model is asked the long prompt once and refuses it as too long"
            );
            let log = expected_log(&fixture, &[], Some(RunRefusal::Invalid));
            assert_eq!(
                past.log, log,
                "the host answers the model's refusal as invalid, and the run exits"
            );
            assert!(past.found.is_empty(), "a refused call finds nothing");
            assert_eq!(
                past.spent,
                Cost::from_billionths(0),
                "a call refused as too long charges nothing"
            );

            let first = fixture.needed_in(&slices[..1]);
            let reached = fixture.needed_in(reach);
            assert!(!first.is_empty(), "one call finds a needed item");
            assert_eq!(
                one.found, first,
                "one call finds the needed items of the first slice"
            );
            assert_eq!(
                every.found, reached,
                "the recursive run finds the needed items it reaches"
            );
            assert!(
                first.is_subset(&every.found),
                "the recursive run finds what one call finds"
            );
            assert!(
                every.found.len() > one.found.len(),
                "the recursive run finds more"
            );
            let full = fixture.quote(&slices[0]).billionths();
            assert_eq!(
                one.spent.billionths(),
                full,
                "one call spends one full quote"
            );
            let spent = full.checked_mul(fixture.admitted as u64);
            assert_eq!(
                Some(every.spent.billionths()),
                spent,
                "each admitted call spends one full quote"
            );
            for spent in [one.spent, every.spent] {
                assert!(spent <= fixture.cap, "a run spends at most the cap");
            }
            assert_eq!(one.scope, every.scope, "both worlds hold equal scope rows");
            assert_eq!(
                one.scope, past.scope,
                "the third world holds the same scope row"
            );
            assert_eq!(
                one.scope.budget.cap(),
                fixture.cap,
                "the scope row's budget is the cap"
            );

            for arm in [&one, &every, &past, &swapped] {
                assert_eq!(
                    arm.after, arm.before,
                    "the stores read after the run as before it"
                );
                assert_eq!(
                    arm.before.puts,
                    fixture.items.len(),
                    "one blob put stands for each item"
                );
                let standing = vec![fixture.claim];
                assert_eq!(
                    arm.before.remembered, standing,
                    "the wrapper logs the standing claim"
                );
                let recalled: Vec<ClaimId> = arm.before.recalled.iter().map(|c| c.id).collect();
                assert_eq!(recalled, standing, "the memory recalls the standing claim");
            }
        }
    }
}
