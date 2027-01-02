mod acceptance {
    mod p1 {
        mod prompt_rebuilt_exactly {
            use std::collections::BTreeSet;
            use std::sync::{Arc, Mutex, PoisonError};

            use tod_core::port_error::PortError;
            use tod_core::ports::blob_store::BlobStore;
            use tod_core::ports::clock::InMemoryClock;
            use tod_core::ports::record_store::{
                Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
            };
            use tod_core::ports::wiring::{InMemoryPorts, Ports};
            use tod_core::records::{
                CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, Event, EventId,
                EventKind, EvidenceRef, InstructionVersion, Key, Locator, ModelVersion, PayloadRef,
                RunId, ScopeId, SourceId, TaskId, Timestamp, TraceEntry, TraceId, WorkerId,
            };
            use tod_core::trace::{Manifest, TraceContext, TraceError, TraceLabel, TracePayload};
            use tod_kernel::{Kernel, KernelError};

            const MAX_PAYLOAD: u64 = 8192;

            pub(super) fn seed() -> u64 {
                match std::env::var("TOD_SEED") {
                    Err(std::env::VarError::NotPresent) => 0,
                    Ok(text) => text.parse().expect("TOD_SEED must be a decimal u64"),
                    Err(error) => panic!("TOD_SEED is unreadable: {error}"),
                }
            }

            /// SplitMix64.
            struct Draws(u64);

            impl Draws {
                fn next(&mut self) -> u64 {
                    self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    let mut z = self.0;
                    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                    z ^ (z >> 31)
                }

                fn within(&mut self, low: u64, high: u64) -> u64 {
                    low + self.next() % (high - low + 1)
                }

                fn index(&mut self, len: usize) -> usize {
                    usize::try_from(self.next() % len as u64).expect("an index fits usize")
                }

                fn bytes(&mut self, len: u64) -> Vec<u8> {
                    (0..len).map(|_| self.next().to_le_bytes()[0]).collect()
                }

                /// A payload of `low` to `MAX_PAYLOAD` bytes.
                fn payload(&mut self, low: u64) -> Vec<u8> {
                    let len = self.within(low, MAX_PAYLOAD);
                    self.bytes(len)
                }

                /// An addition drawn at random: a new event (one in ten a copy of an earlier event's or output's
                /// bytes), a model output, an earlier event listed again (`events` holds the prompt position of
                /// each new event), or the separator.
                fn addition(&mut self, events: &[usize], payloads: &[Vec<u8>]) -> Addition {
                    match self.next() % 10 {
                        5 | 6 => Addition::Output(self.payload(0)),
                        7 if !events.is_empty() => {
                            Addition::RepeatEvent(events[self.index(events.len())])
                        }
                        8 if !payloads.is_empty() => {
                            Addition::Event(payloads[self.index(payloads.len())].clone())
                        }
                        9 => Addition::Separator,
                        _ => Addition::Event(self.payload(0)),
                    }
                }
            }

            enum Addition {
                Event(Vec<u8>),
                Output(Vec<u8>),
                /// The event at this zero-based position of the prompt, listed again.
                RepeatEvent(usize),
                Separator,
            }

            struct Turn {
                additions: Vec<Addition>,
                breakpoints: Vec<u64>,
            }

            struct Schedule {
                head: [Vec<u8>; 2],
                separator: Vec<u8>,
                turns: Vec<Turn>,
                foreign_event: Vec<u8>,
                foreign_blob: Vec<u8>,
                foreign_output: Vec<u8>,
                output: Vec<u8>,
            }

            #[derive(Clone, Copy, PartialEq, Eq)]
            enum Forced {
                FourBreakpoints,
                LastBreakpointIsCount,
                EmptyEvent,
                EmptyOutput,
                RepeatEvent,
                CopyEvent,
                Separator,
                Output,
            }

            impl Schedule {
                fn draw(seed: u64) -> Self {
                    let mut draws = Draws(seed);
                    let head = [draws.payload(1), draws.payload(1)];
                    let separator = {
                        let len = draws.within(1, 16);
                        draws.bytes(len)
                    };
                    let count = usize::try_from(draws.within(16, 24)).expect("at most 24 turns");
                    // Each `plan` feature uses one interior turn; the separator uses two, so a part of the last
                    // turn follows every forced part.
                    let mut order: Vec<usize> = (1..count - 1).collect();
                    for at in (1..order.len()).rev() {
                        let other = draws.index(at + 1);
                        order.swap(at, other);
                    }
                    let mut forced = vec![None; count];
                    let plan = [
                        Forced::FourBreakpoints,
                        Forced::LastBreakpointIsCount,
                        Forced::EmptyEvent,
                        Forced::EmptyOutput,
                        Forced::RepeatEvent,
                        Forced::CopyEvent,
                        Forced::Separator,
                        Forced::Separator,
                        Forced::Output,
                    ];
                    for (feature, &turn) in plan.iter().zip(&order) {
                        forced[turn] = Some(*feature);
                    }
                    // The bytes of each event and output so far, and the prompt position of each new event.
                    let mut payloads: Vec<Vec<u8>> = Vec::new();
                    let mut events: Vec<usize> = Vec::new();
                    let mut parts = 2_u64;
                    let mut turns = Vec::with_capacity(count);
                    for (turn, feature) in forced.into_iter().enumerate() {
                        let added = usize::try_from(draws.within(1, 3)).expect("at most 3");
                        let slot = draws.index(added);
                        let mut empty_end = None;
                        let mut additions = Vec::with_capacity(added);
                        for at in 0..added {
                            let after = parts + at as u64 + 1;
                            let addition = if turn == 0 && at == 0 {
                                // The session's first payload opens with 0xff, which no UTF-8 text holds.
                                let mut bytes = draws.payload(1);
                                bytes[0] = 0xff;
                                Addition::Event(bytes)
                            } else {
                                match feature.filter(|_| at == slot) {
                                    // The session's first event, which is never empty.
                                    Some(Forced::RepeatEvent) => Addition::RepeatEvent(events[0]),
                                    Some(Forced::CopyEvent) => Addition::Event(payloads[0].clone()),
                                    Some(Forced::Output) => Addition::Output(draws.payload(1)),
                                    Some(Forced::Separator) => Addition::Separator,
                                    Some(Forced::EmptyEvent) => {
                                        empty_end = Some(after);
                                        Addition::Event(Vec::new())
                                    }
                                    Some(Forced::EmptyOutput) => {
                                        empty_end = Some(after);
                                        Addition::Output(Vec::new())
                                    }
                                    Some(
                                        Forced::FourBreakpoints | Forced::LastBreakpointIsCount,
                                    )
                                    | None => draws.addition(&events, &payloads),
                                }
                            };
                            match &addition {
                                Addition::Event(bytes) => {
                                    let position = parts + at as u64;
                                    events.push(usize::try_from(position).expect("fits usize"));
                                    payloads.push(bytes.clone());
                                }
                                Addition::Output(bytes) => payloads.push(bytes.clone()),
                                Addition::RepeatEvent(_) | Addition::Separator => {}
                            }
                            additions.push(addition);
                        }
                        parts += added as u64;
                        let mut breakpoints = BTreeSet::new();
                        let wanted = match feature {
                            Some(Forced::FourBreakpoints) => 4,
                            Some(Forced::LastBreakpointIsCount) => {
                                breakpoints.insert(parts);
                                draws.within(1, 4)
                            }
                            Some(
                                Forced::EmptyEvent
                                | Forced::EmptyOutput
                                | Forced::RepeatEvent
                                | Forced::CopyEvent
                                | Forced::Separator
                                | Forced::Output,
                            )
                            | None => draws.within(0, 4),
                        };
                        breakpoints.extend(empty_end);
                        let wanted = usize::try_from(wanted.min(parts)).expect("at most 4");
                        while breakpoints.len() < wanted {
                            breakpoints.insert(draws.within(1, parts));
                        }
                        turns.push(Turn {
                            additions,
                            breakpoints: breakpoints.into_iter().collect(),
                        });
                    }
                    // The payloads that only the second compartment holds are longer than any payload, and so
                    // than any manifest too (at most 160 bytes plus 34 for each of at most 74 parts), and differ
                    // in length from one another: no blob of the first compartment equals one of them.
                    let max = usize::try_from(MAX_PAYLOAD).expect("fits usize");
                    let mut foreign_event = draws.payload(1);
                    foreign_event.resize(max + 2, 0xa5);
                    let mut foreign_blob = draws.payload(1);
                    foreign_blob.resize(max + 1, 0xa5);
                    let mut foreign_output = draws.payload(1);
                    foreign_output.resize(max + 3, 0xa5);
                    Self {
                        head,
                        separator,
                        turns,
                        foreign_event,
                        foreign_blob,
                        foreign_output,
                        output: draws.payload(1),
                    }
                }
            }

            type Pair = (CompartmentId, ContentHash);

            /// The blob port of the session, which keeps the compartment and the hash of every put and every get
            /// it passes on, each logged before the call goes on.
            struct Recording {
                inner: Arc<dyn BlobStore>,
                puts: Mutex<Vec<Pair>>,
                gets: Mutex<Vec<Pair>>,
            }

            impl Recording {
                fn over(inner: Arc<dyn BlobStore>) -> Arc<Self> {
                    Arc::new(Self {
                        inner,
                        puts: Mutex::new(Vec::new()),
                        gets: Mutex::new(Vec::new()),
                    })
                }

                fn puts(&self) -> Vec<Pair> {
                    self.puts
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clone()
                }

                /// Runs `call` and returns its result with the gets it made.
                fn reads<T>(&self, call: impl FnOnce() -> T) -> (T, Vec<Pair>) {
                    let log = || self.gets.lock().unwrap_or_else(PoisonError::into_inner);
                    let from = log().len();
                    let result = call();
                    let gets = log()[from..].to_vec();
                    (result, gets)
                }
            }

            impl BlobStore for Recording {
                fn put(
                    &self,
                    compartment: CompartmentId,
                    bytes: &[u8],
                ) -> Result<ContentHash, PortError> {
                    self.puts
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((compartment, ContentHash::of(bytes)));
                    self.inner.put(compartment, bytes)
                }

                fn get(
                    &self,
                    compartment: CompartmentId,
                    hash: &ContentHash,
                ) -> Result<Option<Vec<u8>>, PortError> {
                    self.gets
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((compartment, *hash));
                    self.inner.get(compartment, hash)
                }
            }

            /// A request of the session: its id, the count of parts it lists, its breakpoints and its prompt's
            /// length and hash, as the case composed them.
            struct Request {
                id: TraceId,
                parts: usize,
                breakpoints: Vec<u64>,
                total_len: u64,
                prompt_hash: ContentHash,
            }

            /// A request outside the session: the manifest it was recorded with, what its rebuild gives (the
            /// prompt's bytes or the refusal), the blob reads of that rebuild where the case knows each one, and
            /// what it shows.
            struct Listed {
                id: TraceId,
                manifest: Manifest,
                rebuild: Result<Vec<u8>, TraceError>,
                gets: Option<Vec<Pair>>,
                what: &'static str,
            }

            /// What the recording half hands to the rebuilding half: the case's own copy of every part's bytes,
            /// the requests, the puts and the blobs it made in each compartment.
            struct Recorded {
                parts: Vec<EvidenceRef>,
                part_bytes: Vec<Vec<u8>>,
                requests: Vec<Request>,
                listed: Vec<Listed>,
                output: TraceId,
                sibling_output: TraceId,
                pointer: TraceId,
                pointer_request: TraceId,
                no_manifest: TraceId,
                /// The one read of that entry's rebuild: its manifest's hash, in the second compartment.
                no_manifest_get: Pair,
                puts: Vec<Pair>,
                made: BTreeSet<Pair>,
            }

            fn mint_scope(draw: u128) -> ScopeId {
                ScopeId::mint(Timestamp::from_millis(1), draw).expect("time 1 has ids")
            }

            /// A context whose compartment is bounded by a scope other than the entry's own scope.
            pub(super) fn context(draw: u128) -> TraceContext {
                let mut context = TraceContext::new(
                    TaskId::mint(Timestamp::from_millis(1), draw + 10).expect("time 1 has ids"),
                    RunId::mint(Timestamp::from_millis(1), draw + 20).expect("time 1 has ids"),
                    Cost::from_billionths(1_000 + u64::try_from(draw).expect("a small draw")),
                    mint_scope(draw),
                    CompartmentId::of(mint_scope(draw + 30)),
                );
                context.model_version = Some(ModelVersion::new("model-1").expect("a version"));
                context.instruction_version =
                    Some(InstructionVersion::new("instructions-1").expect("a version"));
                context
            }

            /// A second scope of the first compartment.
            fn sibling() -> TraceContext {
                TraceContext {
                    compartment: context(1).compartment,
                    ..context(3)
                }
            }

            fn kernel(ports: Ports) -> Kernel {
                let worker = WorkerId::mint(Timestamp::from_millis(1), 7).expect("time 1 has ids");
                Kernel::new(ports, worker)
            }

            fn trace_result<T>(result: Result<T, KernelError>) -> Result<T, TraceError> {
                result.map_err(|error| match error {
                    KernelError::Trace(error) => error,
                    other => panic!("a trace refusal was expected, got {other:?}"),
                })
            }

            fn trace_error<T: std::fmt::Debug>(result: Result<T, KernelError>) -> TraceError {
                match trace_result(result) {
                    Err(error) => error,
                    Ok(value) => panic!("a trace refusal was expected, got {value:?}"),
                }
            }

            fn entry(ports: &Ports, id: TraceId) -> TraceEntry {
                let row = ports.record_store.get(&Key::TraceEntry(id));
                match row.expect("the store reads").map(Versioned::into_record) {
                    Some(Record::TraceEntry(entry)) => entry,
                    other => panic!("a trace entry was expected, got {other:?}"),
                }
            }

            /// Every record of every kind with its store version, through the record port.
            fn rows(store: &dyn RecordStore) -> Vec<Versioned> {
                RecordKind::ALL
                    .into_iter()
                    .flat_map(|kind| store.scan(kind).expect("the store scans"))
                    .collect()
            }

            fn in_one(gets: &[Pair], compartment: CompartmentId) -> bool {
                gets.iter().all(|(read, _)| *read == compartment)
            }

            /// The two head parts of every refused request, with their bytes.
            type Head = [(EvidenceRef, Vec<u8>); 2];

            /// The recording half's writers over one set of ports.
            struct Session {
                ports: Ports,
                kernel: Kernel,
                recording: Arc<Recording>,
                minted: u128,
            }

            impl Session {
                /// A blob put, then the event's commit.
                fn event(&mut self, context: &TraceContext, bytes: &[u8]) -> EventId {
                    let hash = self.blob(context.compartment, bytes);
                    self.minted += 1;
                    let id = EventId::mint(Timestamp::from_millis(1), self.minted)
                        .expect("time 1 has ids");
                    let delivery = DeliveryId::new(
                        SourceId::new("session").expect("a source name"),
                        DeliveryKey::new(&format!("d{}", self.minted)).expect("a delivery key"),
                    );
                    let now = self
                        .ports
                        .record_store
                        .now()
                        .expect("the store clock reads");
                    let record = Event::new(
                        id,
                        delivery,
                        EventKind::new("message").expect("a label"),
                        hash,
                        context.scope,
                        context.compartment,
                        now,
                    );
                    let put = Transaction::new().put(Record::Event(record), Expect::Absent);
                    self.ports
                        .record_store
                        .commit(put)
                        .expect("the event commits");
                    id
                }

                fn blob(&self, compartment: CompartmentId, bytes: &[u8]) -> ContentHash {
                    self.ports
                        .blob_store
                        .put(compartment, bytes)
                        .expect("the blob store takes the blob")
                }

                fn output(&self, context: &TraceContext, bytes: &[u8]) -> TraceId {
                    self.record(
                        context,
                        TraceLabel::Output,
                        TracePayload::Bytes(bytes.to_vec()),
                    )
                }

                /// A pointer entry to bytes of `hash` held elsewhere.
                fn pointer(
                    &self,
                    context: &TraceContext,
                    label: TraceLabel,
                    hash: ContentHash,
                ) -> TraceId {
                    let locator = Locator::new("snapshot/1").expect("a locator");
                    self.record(context, label, TracePayload::Pointer { locator, hash })
                }

                fn record(
                    &self,
                    context: &TraceContext,
                    label: TraceLabel,
                    payload: TracePayload,
                ) -> TraceId {
                    self.kernel
                        .record_trace(context, label.kind(), payload)
                        .expect("the entry is recorded")
                }

                /// Records a request that passes its checks, and shows that it reads one compartment.
                fn request(&self, context: &TraceContext, manifest: &Manifest) -> TraceId {
                    let (id, gets) = self
                        .recording
                        .reads(|| self.kernel.record_model_request(context, manifest));
                    assert!(
                        in_one(&gets, context.compartment),
                        "recording reads one compartment"
                    );
                    id.expect("the request is recorded")
                }
            }

            /// A part one request lists after a head of two parts, and the refusal that part gives at recording
            /// and at rebuild.
            struct Probe {
                part: EvidenceRef,
                at: usize,
                bytes: Vec<u8>,
                refusal: TraceError,
                what: &'static str,
            }

            impl Probe {
                /// The head's two parts with the probe inserted at its index, and the true length and hash of
                /// their bytes, so the probe is the manifest's one fault.
                fn manifest(&self, head: &Head) -> Manifest {
                    let mut parts = vec![head[0].0, head[1].0];
                    parts.insert(self.at, self.part);
                    let mut whole = vec![head[0].1.clone(), head[1].1.clone()];
                    whole.insert(self.at, self.bytes.clone());
                    let whole = whole.concat();
                    Manifest::new(parts, vec![], whole.len() as u64, ContentHash::of(&whole))
                        .expect("no breakpoints")
                }

                /// The blob reads a correct kernel makes for the parts up to the probe: the head parts before
                /// it, then the probe's own hash when it is a bare blob. A record of another compartment, a
                /// missing record and a pointer entry are refused before any read of their bytes.
                fn gets(&self, compartment: CompartmentId, head: &Head) -> Vec<Pair> {
                    let mut gets: Vec<Pair> = head[..self.at]
                        .iter()
                        .map(|(_, bytes)| (compartment, ContentHash::of(bytes)))
                        .collect();
                    if let EvidenceRef::Blob(hash) = self.part {
                        gets.push((compartment, hash));
                    }
                    gets
                }
            }

            /// The session's turns: a head of two blobs, then each turn's parts and one request over the whole
            /// prompt so far.
            fn record_turns(
                session: &mut Session,
                home: &TraceContext,
                schedule: &Schedule,
            ) -> (Vec<EvidenceRef>, Vec<Vec<u8>>, Vec<Request>) {
                let mut parts = Vec::new();
                let mut part_bytes = Vec::new();
                for bytes in &schedule.head {
                    parts.push(EvidenceRef::Blob(session.blob(home.compartment, bytes)));
                    part_bytes.push(bytes.clone());
                }
                let separator =
                    EvidenceRef::Blob(session.blob(home.compartment, &schedule.separator));
                let mut requests = Vec::with_capacity(schedule.turns.len());
                for turn in &schedule.turns {
                    for addition in &turn.additions {
                        let (part, bytes) = match addition {
                            Addition::Event(bytes) => (
                                EvidenceRef::Event(session.event(home, bytes)),
                                bytes.clone(),
                            ),
                            Addition::Output(bytes) => (
                                EvidenceRef::Trace(session.output(home, bytes)),
                                bytes.clone(),
                            ),
                            Addition::RepeatEvent(at) => (parts[*at], part_bytes[*at].clone()),
                            Addition::Separator => (separator, schedule.separator.clone()),
                        };
                        parts.push(part);
                        part_bytes.push(bytes);
                    }
                    let whole = part_bytes.concat();
                    let (total_len, prompt_hash) = (whole.len() as u64, ContentHash::of(&whole));
                    let manifest = Manifest::new(
                        parts.clone(),
                        turn.breakpoints.clone(),
                        total_len,
                        prompt_hash,
                    )
                    .expect("the schedule's breakpoints rise within the parts");
                    requests.push(Request {
                        id: session.request(home, &manifest),
                        parts: parts.len(),
                        breakpoints: turn.breakpoints.clone(),
                        total_len,
                        prompt_hash,
                    });
                }
                (parts, part_bytes, requests)
            }

            /// The records and blobs of the refusals, and the probes over them.
            fn probes(session: &mut Session, schedule: &Schedule, pointer: TraceId) -> Vec<Probe> {
                let foreign = context(2);
                let foreign_event = session.event(&foreign, &schedule.foreign_event);
                let foreign_blob = session.blob(foreign.compartment, &schedule.foreign_blob);
                let foreign_output = session.output(&foreign, &schedule.foreign_output);
                // Records of the second compartment whose bytes the first compartment holds as well.
                let mirrored_event = session.event(&foreign, &schedule.head[0]);
                let mirrored_output = session.output(&foreign, &schedule.head[1]);
                let foreign_pointer = session.pointer(
                    &foreign,
                    TraceLabel::Output,
                    ContentHash::of(&schedule.output),
                );
                let never_event =
                    EventId::mint(Timestamp::from_millis(1), u128::MAX).expect("time 1 has ids");
                let never_trace = TraceId::mint(Timestamp::from_millis(1), u128::MAX - 1)
                    .expect("time 1 has ids");
                let probe = |part, at, bytes: &[u8], refusal, what| Probe {
                    part,
                    at,
                    bytes: bytes.to_vec(),
                    refusal,
                    what,
                };
                vec![
                    probe(
                        EvidenceRef::Event(foreign_event),
                        2,
                        &schedule.foreign_event,
                        TraceError::ForeignPart(2),
                        "an event of the second compartment is a foreign part",
                    ),
                    probe(
                        EvidenceRef::Blob(foreign_blob),
                        1,
                        &schedule.foreign_blob,
                        TraceError::MissingPart(1),
                        "a blob that only the second compartment holds is a missing part",
                    ),
                    probe(
                        EvidenceRef::Trace(foreign_output),
                        2,
                        &schedule.foreign_output,
                        TraceError::ForeignPart(2),
                        "an entry of the second compartment is a foreign part",
                    ),
                    probe(
                        EvidenceRef::Event(mirrored_event),
                        2,
                        &schedule.head[0],
                        TraceError::ForeignPart(2),
                        "an event of the second compartment is foreign though its bytes are local",
                    ),
                    probe(
                        EvidenceRef::Trace(mirrored_output),
                        2,
                        &schedule.head[1],
                        TraceError::ForeignPart(2),
                        "an entry of the second compartment is foreign though its bytes are local",
                    ),
                    probe(
                        EvidenceRef::Trace(foreign_pointer),
                        2,
                        &schedule.output,
                        TraceError::ForeignPart(2),
                        "a pointer entry of the second compartment is foreign before it is a pointer",
                    ),
                    probe(
                        EvidenceRef::Event(never_event),
                        1,
                        &[],
                        TraceError::MissingPart(1),
                        "an event never recorded is a missing part",
                    ),
                    probe(
                        EvidenceRef::Trace(never_trace),
                        2,
                        &[],
                        TraceError::MissingPart(2),
                        "an entry never recorded is a missing part",
                    ),
                    probe(
                        EvidenceRef::Trace(pointer),
                        2,
                        &schedule.output,
                        TraceError::PointerPart(2),
                        "a part that names a pointer entry is refused",
                    ),
                ]
            }

            fn head_len(head: &Head) -> u64 {
                (head[0].1.len() + head[1].1.len()) as u64
            }

            /// The refusals at recording. Each reads its parts in the request's compartment alone before any
            /// write, so it adds no blob and no record.
            fn refuse_at_recording(
                session: &Session,
                home: &TraceContext,
                head: &Head,
                probes: &[(Probe, Manifest)],
                pointer: TraceId,
            ) {
                let puts = session.recording.puts().len();
                let before = rows(&*session.ports.record_store);
                let refuse = |manifest: &Manifest| {
                    let call = || trace_error(session.kernel.record_model_request(home, manifest));
                    session.recording.reads(call)
                };
                for (probe, manifest) in probes {
                    let (refusal, gets) = refuse(manifest);
                    assert_eq!(refusal, probe.refusal, "{}", probe.what);
                    assert_eq!(
                        gets,
                        probe.gets(home.compartment, head),
                        "{}: recording reads the request's compartment alone",
                        probe.what
                    );
                }
                let short = |parts: Vec<EvidenceRef>, stated| {
                    let manifest = Manifest::new(parts, vec![1], stated, ContentHash::of(b"any"))
                        .expect("one breakpoint within the parts");
                    let (refusal, gets) = refuse(&manifest);
                    assert!(
                        in_one(&gets, home.compartment),
                        "recording reads one compartment"
                    );
                    refusal
                };
                let len = head_len(head);
                for stated in [len + 1, len - 1, 0] {
                    assert_eq!(
                        short(vec![head[0].0, head[1].0], stated),
                        TraceError::LengthMismatch {
                            stated,
                            actual: u128::from(len)
                        },
                        "a total_len off the parts' sum is refused with the whole sum"
                    );
                }
                assert_eq!(
                    short(vec![head[0].0, head[1].0, EvidenceRef::Trace(pointer)], 0),
                    TraceError::PointerPart(2),
                    "a part's refusal outranks a length the prefix already passed"
                );
                assert_eq!(
                    session.recording.puts().len(),
                    puts,
                    "a request refused by its checks puts no blob"
                );
                assert_eq!(
                    rows(&*session.ports.record_store),
                    before,
                    "a request refused by its checks commits no record"
                );
            }

            /// Requests outside the session. Two pass the recording checks: a wrong prompt hash, which recording
            /// trusts, and a part recorded under another scope of the same compartment. The rest skip the checks,
            /// written with `record_trace`, so each refusal comes from the rebuild's own reads; each states its
            /// prompt's true hash.
            fn record_outside(
                session: &Session,
                home: &TraceContext,
                head: &Head,
                probes: Vec<(Probe, Manifest)>,
                outputs: (TraceId, TraceId, &[u8]),
            ) -> Vec<Listed> {
                let (sibling_output, pointer, output) = outputs;
                let heads = vec![head[0].0, head[1].0];
                let mut listed = Vec::new();
                let wrong = Manifest::new(
                    heads.clone(),
                    vec![],
                    head_len(head),
                    ContentHash::of(b"not the prompt"),
                )
                .expect("no breakpoints");
                listed.push(Listed {
                    id: session.request(home, &wrong),
                    manifest: wrong,
                    rebuild: Err(TraceError::PromptHashMismatch),
                    gets: None,
                    what: "a wrong prompt hash is recorded and refused at rebuild",
                });
                let whole = [&head[0].1[..], &head[1].1, output].concat();
                let parts = vec![head[0].0, head[1].0, EvidenceRef::Trace(sibling_output)];
                let len = whole.len() as u64;
                let sibling = Manifest::new(parts, vec![], len, ContentHash::of(&whole))
                    .expect("no breakpoints");
                listed.push(Listed {
                    id: session.request(home, &sibling),
                    manifest: sibling,
                    rebuild: Ok(whole),
                    gets: None,
                    what: "a part of another scope of the compartment rebuilds",
                });

                let mut forge = |manifest: Manifest, rebuild, gets: Vec<Pair>, what| {
                    let bytes = manifest
                        .to_bytes()
                        .expect("the manifest is within its bound");
                    let hash = ContentHash::of(&bytes);
                    let id = session.record(home, TraceLabel::Request, TracePayload::Bytes(bytes));
                    let gets = [vec![(home.compartment, hash)], gets].concat();
                    listed.push(Listed {
                        id,
                        manifest,
                        rebuild,
                        gets: Some(gets),
                        what,
                    });
                };
                for (probe, manifest) in probes {
                    let gets = probe.gets(home.compartment, head);
                    forge(manifest, Err(probe.refusal), gets, probe.what);
                }
                // Lengths below the sum: the rebuild reads every part and states the whole sum, and a later
                // part's refusal outranks the length.
                let head_gets: Vec<Pair> = head
                    .iter()
                    .map(|(_, bytes)| (home.compartment, ContentHash::of(bytes)))
                    .collect();
                let heads_whole = [&head[0].1[..], &head[1].1].concat();
                let short = Manifest::new(heads.clone(), vec![], 0, ContentHash::of(&heads_whole))
                    .expect("no breakpoints");
                let len = u128::from(head_len(head));
                let mismatch = TraceError::LengthMismatch {
                    stated: 0,
                    actual: len,
                };
                let what = "a total_len below the sum is refused at rebuild with the whole sum";
                forge(short, Err(mismatch), head_gets.clone(), what);
                let whole = [&heads_whole[..], output].concat();
                let parts = vec![head[0].0, head[1].0, EvidenceRef::Trace(pointer)];
                let pointed = Manifest::new(parts, vec![], 0, ContentHash::of(&whole))
                    .expect("no breakpoints");
                let what = "a pointer part at rebuild outranks a length the prefix already passed";
                forge(pointed, Err(TraceError::PointerPart(2)), head_gets, what);
                listed
            }

            /// An entry of the second compartment whose manifest only the first compartment holds, and the one
            /// read its rebuild makes.
            fn no_manifest(session: &Session, first_request: TraceId) -> (TraceId, Pair) {
                let foreign = context(2);
                let id = TraceId::mint(Timestamp::from_millis(1), 99).expect("time 1 has ids");
                let payload_ref = entry(&session.ports, first_request).payload_ref;
                let PayloadRef::Stored(hash) = payload_ref else {
                    panic!("a request's payload is a stored manifest");
                };
                let record = TraceEntry::new(
                    id,
                    foreign.task,
                    foreign.run,
                    TraceLabel::Request.kind(),
                    payload_ref,
                    foreign.cost,
                    foreign.scope,
                    foreign.compartment,
                    session
                        .ports
                        .record_store
                        .now()
                        .expect("the store clock reads"),
                );
                let put = Transaction::new().put(Record::TraceEntry(record), Expect::Absent);
                session
                    .ports
                    .record_store
                    .commit(put)
                    .expect("the entry commits");
                (id, (foreign.compartment, hash))
            }

            /// Writes the session and the refused requests through `ports` and returns what the rebuilds check.
            /// The recording wrapper and every `Kernel` over it are dropped when it returns.
            fn record(ports: Ports, schedule: &Schedule) -> Recorded {
                let recording = Recording::over(Arc::clone(&ports.blob_store));
                // The recording kernels mint every trace id at time 0, apart from the case's own ids at time 1.
                let ports = Ports {
                    blob_store: recording.clone(),
                    clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
                    ..ports
                };
                let mut session = Session {
                    kernel: kernel(ports.clone()),
                    ports,
                    recording,
                    minted: 0,
                };
                let (home, foreign) = (context(1), context(2));
                let (parts, part_bytes, requests) = record_turns(&mut session, &home, schedule);
                let head = [
                    (parts[0], part_bytes[0].clone()),
                    (parts[1], part_bytes[1].clone()),
                ];
                let output = session.output(&home, &schedule.output);
                let sibling_output = session.output(&sibling(), &schedule.output);
                let pointer =
                    session.pointer(&home, TraceLabel::Output, ContentHash::of(&schedule.output));
                let probes: Vec<(Probe, Manifest)> = probes(&mut session, schedule, pointer)
                    .into_iter()
                    .map(|probe| {
                        let manifest = probe.manifest(&head);
                        (probe, manifest)
                    })
                    .collect();
                let foreign_only = [
                    &schedule.foreign_event,
                    &schedule.foreign_blob,
                    &schedule.foreign_output,
                ];
                for bytes in foreign_only {
                    let hash = ContentHash::of(bytes);
                    assert_eq!(
                        session.ports.blob_store.get(home.compartment, &hash),
                        Ok(None),
                        "the first compartment holds no copy of a foreign-only payload"
                    );
                }
                refuse_at_recording(&session, &home, &head, &probes, pointer);
                let outputs = (sibling_output, pointer, &schedule.output[..]);
                let listed = record_outside(&session, &home, &head, probes, outputs);
                let hash = ContentHash::of(&schedule.output);
                let pointer_request = session.pointer(&home, TraceLabel::Request, hash);
                let (no_manifest, no_manifest_get) = no_manifest(&session, requests[0].id);

                let home_blobs = part_bytes
                    .iter()
                    .chain([&schedule.separator, &schedule.output]);
                let foreign_blobs = foreign_only
                    .into_iter()
                    .chain([&schedule.head[0], &schedule.head[1]]);
                let made = home_blobs
                    .map(|bytes| (home.compartment, ContentHash::of(bytes)))
                    .chain(foreign_blobs.map(|bytes| (foreign.compartment, ContentHash::of(bytes))))
                    .collect();
                Recorded {
                    parts,
                    part_bytes,
                    requests,
                    listed,
                    output,
                    sibling_output,
                    pointer,
                    pointer_request,
                    no_manifest,
                    no_manifest_get,
                    puts: session.recording.puts(),
                    made,
                }
            }

            /// The session holds each feature the case names, on every seed.
            fn holds_every_feature(recorded: &Recorded, separator: &[u8]) {
                let requests = &recorded.requests;
                let bytes = &recorded.part_bytes;
                assert!((16..=24).contains(&requests.len()));
                assert!(
                    requests
                        .iter()
                        .any(|request| request.breakpoints.len() == 4)
                );
                assert!(
                    requests
                        .iter()
                        .any(|request| request.breakpoints.last() == Some(&(request.parts as u64)))
                );
                let after_empty = |event: bool| {
                    requests.iter().any(|request| {
                        request.breakpoints.iter().any(|&count| {
                            let at = usize::try_from(count).expect("a count of parts") - 1;
                            bytes[at].is_empty()
                                && matches!(recorded.parts[at], EvidenceRef::Event(_)) == event
                        })
                    })
                };
                assert!(after_empty(true), "a breakpoint follows an empty event");
                assert!(
                    after_empty(false),
                    "a breakpoint follows an empty model output"
                );
                assert!(bytes.iter().any(|part| std::str::from_utf8(part).is_err()));
                // One pass in prompt order: a part counts as a repeat or a copy only against what came before.
                let mut listed = BTreeSet::new();
                let mut payloads: BTreeSet<&[u8]> = BTreeSet::new();
                let (mut repeated_event, mut copied_event) = (false, false);
                for (part, bytes) in recorded.parts.iter().zip(bytes) {
                    let first = listed.insert(*part);
                    if let EvidenceRef::Event(_) = part
                        && !bytes.is_empty()
                    {
                        if !first {
                            repeated_event = true;
                        } else if payloads.contains(bytes.as_slice()) {
                            copied_event = true;
                        }
                    }
                    if first && !matches!(part, EvidenceRef::Blob(_)) {
                        payloads.insert(bytes);
                    }
                }
                assert!(
                    recorded
                        .parts
                        .iter()
                        .zip(bytes)
                        .any(|(part, bytes)| matches!(part, EvidenceRef::Trace(_))
                            && !bytes.is_empty()),
                    "a model output is a part"
                );
                assert!(repeated_event, "an event is listed again");
                assert!(copied_event, "a new event repeats an earlier payload");
                // The count starts after the head, whose blobs can hold the separator's bytes.
                let separator = EvidenceRef::Blob(ContentHash::of(separator));
                let parts = &recorded.parts;
                let between = (2..parts.len() - 1)
                    .filter(|&at| parts[at] == separator)
                    .count();
                assert!(
                    between >= 2,
                    "the separator blob stands twice with a part on each side"
                );
            }

            /// The stored manifest of a request, decoded, with its stored size and the place and hash it is stored
            /// under.
            fn manifest_of(ports: &Ports, id: TraceId) -> (Manifest, usize, Pair) {
                let entry = entry(ports, id);
                assert_eq!(entry.kind, TraceLabel::Request.kind());
                let PayloadRef::Stored(hash) = entry.payload_ref else {
                    panic!("a request's payload is a stored manifest");
                };
                let bytes = ports
                    .blob_store
                    .get(entry.compartment, &hash)
                    .expect("the blob store reads")
                    .expect("the manifest is stored");
                let manifest = Manifest::from_blob(&bytes, &hash).expect("the manifest decodes");
                (manifest, bytes.len(), (entry.compartment, hash))
            }

            /// Every rebuild: the session's prompts byte for byte, and each request outside the session and each
            /// refusal by its exact result, each reading its entry's compartment alone.
            fn check_rebuilds(ports: &Ports, rebuilding: &Recording, recorded: &Recorded) {
                let home = context(1).compartment;
                let foreign = context(2).compartment;
                let rebuild = |id| rebuilding.reads(|| kernel(ports.clone()).rebuild_prompt(id));
                for request in &recorded.requests {
                    let parts = &recorded.part_bytes[..request.parts];
                    let whole = parts.concat();
                    let mut ends = Vec::with_capacity(parts.len());
                    let mut end = 0;
                    for part in parts {
                        end += part.len() as u64;
                        ends.push(end);
                    }
                    let offsets: Vec<u64> = request
                        .breakpoints
                        .iter()
                        .map(|&count| ends[usize::try_from(count).expect("a count of parts") - 1])
                        .collect();
                    let (prompt, gets) = rebuild(request.id);
                    let prompt = prompt.expect("the prompt rebuilds");
                    assert!(
                        prompt.bytes() == whole,
                        "the rebuilt bytes equal the composed prompt"
                    );
                    assert_eq!(prompt.breakpoint_offsets(), offsets);
                    assert!(in_one(&gets, home), "a rebuild reads one compartment");
                    if parts.iter().filter(|part| !part.is_empty()).count() >= 2 {
                        let hash = ContentHash::of(&whole);
                        assert!(
                            recorded.puts.iter().all(|(_, put)| *put != hash),
                            "no put holds a whole prompt"
                        );
                        for compartment in [home, foreign] {
                            let held = ports.blob_store.get(compartment, &hash);
                            assert_eq!(held, Ok(None), "no blob holds a whole prompt");
                        }
                    }
                }

                for listed in &recorded.listed {
                    let (result, gets) = rebuild(listed.id);
                    let what = listed.what;
                    match (trace_result(result), &listed.rebuild) {
                        (Ok(prompt), Ok(whole)) => {
                            assert!(prompt.bytes() == whole, "{what}: the bytes are the prompt");
                            assert_eq!(prompt.breakpoint_offsets(), &[] as &[u64], "{what}");
                        }
                        (Err(error), Err(refusal)) => assert_eq!(&error, refusal, "{what}"),
                        (got, wanted) => panic!("{what}: the rebuild gave {got:?}, not {wanted:?}"),
                    }
                    assert!(
                        in_one(&gets, home),
                        "{what}: a rebuild reads one compartment"
                    );
                    if let Some(expected) = &listed.gets {
                        assert_eq!(&gets, expected, "{what}: the rebuild reads what it must");
                    }
                }
                let refused = |id| {
                    let (result, gets) = rebuild(id);
                    (trace_error(result), gets)
                };
                let never =
                    TraceId::mint(Timestamp::from_millis(1), u128::MAX).expect("time 1 has ids");
                assert_eq!(refused(never), (TraceError::UnknownTrace, vec![]));
                for id in [recorded.output, recorded.pointer, recorded.pointer_request] {
                    assert_eq!(refused(id), (TraceError::NotARequest, vec![]));
                }
                assert_eq!(
                    refused(recorded.no_manifest),
                    (TraceError::MissingManifest, vec![recorded.no_manifest_get]),
                    "a rebuild reads its entry's compartment alone"
                );
            }

            /// Each recorded entry holds the context it was recorded with.
            fn check_fields(ports: &Ports, recorded: &Recorded) {
                let home = context(1);
                for (id, label, context) in [
                    (recorded.output, TraceLabel::Output, home.clone()),
                    (recorded.requests[0].id, TraceLabel::Request, home),
                    (recorded.sibling_output, TraceLabel::Output, sibling()),
                ] {
                    let entry = entry(ports, id);
                    assert_eq!(entry.id, id);
                    assert_eq!(entry.kind, label.kind());
                    assert_eq!(
                        (entry.task, entry.run, entry.cost),
                        (context.task, context.run, context.cost)
                    );
                    assert_eq!(
                        (entry.scope, entry.compartment),
                        (context.scope, context.compartment)
                    );
                    assert_eq!(entry.model_version, context.model_version);
                    assert_eq!(entry.instruction_version, context.instruction_version);
                }
            }

            /// Each stored manifest holds the references, the breakpoints, the length and the hash its request
            /// supplied, stands in the first compartment and stays within its bound, and so shorter than the
            /// foreign blob. Returns where each is stored.
            fn check_manifests(
                ports: &Ports,
                recorded: &Recorded,
                foreign_blob: usize,
            ) -> BTreeSet<Pair> {
                let home = context(1).compartment;
                let mut manifests = BTreeSet::new();
                let mut stored = |id, parts: usize| {
                    let (manifest, size, pair) = manifest_of(ports, id);
                    assert_eq!(
                        pair.0, home,
                        "a request's manifest stands in its compartment"
                    );
                    assert!(
                        size as u64 <= 160 + 34 * parts as u64,
                        "the manifest stays within its bound"
                    );
                    assert!(
                        size < foreign_blob,
                        "the foreign blob is longer than any manifest"
                    );
                    assert!(manifests.insert(pair), "each request has its own manifest");
                    manifest
                };
                for request in &recorded.requests {
                    let manifest = stored(request.id, request.parts);
                    assert_eq!(
                        manifest.parts(),
                        &recorded.parts[..request.parts],
                        "the manifest lists the supplied parts"
                    );
                    assert_eq!(manifest.breakpoints(), request.breakpoints);
                    assert_eq!(
                        (manifest.total_len(), manifest.prompt_hash()),
                        (request.total_len, request.prompt_hash),
                        "the manifest states the supplied length and hash"
                    );
                }
                for listed in &recorded.listed {
                    let manifest = stored(listed.id, listed.manifest.parts().len());
                    assert_eq!(
                        manifest, listed.manifest,
                        "{}: the stored manifest",
                        listed.what
                    );
                }
                manifests
            }

            /// The scenario over any ports: `open` gives the ports, once to record the session and once more,
            /// after the first ports, every `Kernel` over them and the recording wrapper are dropped, to rebuild.
            /// The returned set contains the request IDs the store scan must list exactly once, including
            /// `recorded.no_manifest`.
            pub(super) fn scenario(
                seed: u64,
                open: &mut dyn FnMut() -> Ports,
            ) -> BTreeSet<TraceId> {
                let schedule = Schedule::draw(seed);
                let recorded = record(open(), &schedule);
                let ports = open();
                // The rebuilds read through a second recording wrapper, which shows that they put nothing and
                // which compartment each reads.
                let rebuilding = Recording::over(Arc::clone(&ports.blob_store));
                let ports = Ports {
                    blob_store: rebuilding.clone(),
                    ..ports
                };
                holds_every_feature(&recorded, &schedule.separator);
                let before = rows(&*ports.record_store);
                check_rebuilds(&ports, &rebuilding, &recorded);
                assert_eq!(rebuilding.puts(), vec![], "a rebuild puts no blob");
                assert_eq!(
                    rows(&*ports.record_store),
                    before,
                    "a rebuild writes no record"
                );
                check_fields(&ports, &recorded);
                let manifests = check_manifests(&ports, &recorded, schedule.foreign_blob.len());

                // The puts: the distinct byte strings of each compartment, and one manifest for each request.
                assert!(recorded.made.is_disjoint(&manifests));
                let puts: BTreeSet<_> = recorded.puts.iter().copied().collect();
                let expected: BTreeSet<_> = recorded.made.union(&manifests).copied().collect();
                assert!(
                    puts == expected,
                    "the puts are the distinct payloads and the manifests"
                );
                let session = recorded.requests.iter().map(|request| request.id);
                let outside = recorded.listed.iter().map(|listed| listed.id);
                let ids: Vec<TraceId> = session
                    .chain(outside)
                    .chain([recorded.no_manifest])
                    .collect();
                let stored: BTreeSet<TraceId> = ids.iter().copied().collect();
                assert_eq!(stored.len(), ids.len(), "each request has an id of its own");
                stored
            }

            #[test]
            fn in_memory() {
                let seed = seed();
                let ports = InMemoryPorts::new(seed);
                scenario(seed, &mut || ports.ports());
            }

            #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
            #[test]
            fn on_disk() {
                use std::fs::{DirBuilder, Permissions};
                use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
                use std::path::Path;

                use tod::stores;
                use tod_blob_fs::{Durability, FsBlobStore};
                use tod_store_sqlite::SqliteStore;

                type Pair = (Arc<SqliteStore>, Arc<FsBlobStore>);

                fn last_references((records, blobs): Pair) -> Pair {
                    assert_eq!(
                        Arc::strong_count(&records),
                        1,
                        "a record store reference is alive"
                    );
                    assert_eq!(
                        Arc::strong_count(&blobs),
                        1,
                        "a blob store reference is alive"
                    );
                    (records, blobs)
                }

                let seed = seed();
                let scratch = Path::new(env!("CARGO_TARGET_TMPDIR"));
                let case = format!("prompt-rebuilt-exactly-on-disk-{seed}");
                let case = stores::Scratch::new(scratch, &case).expect("a new scratch directory");
                let root = case.path().to_path_buf();
                let fresh = root.join("fresh");
                let compartments = [context(1).compartment, context(2).compartment];

                let memory = InMemoryPorts::new(seed);
                let mut held: Option<Pair> = None;
                let mut reopened = 0;
                let stored = scenario(seed, &mut || {
                    let opened = match held.take() {
                        None => stores::create(&root).expect("both stores are made"),
                        Some(pair) => {
                            drop(last_references(pair));
                            reopened += 1;
                            stores::open(&root).expect("both stores open again")
                        }
                    };
                    let records = Arc::new(opened.records);
                    let blobs = Arc::new(opened.blobs);
                    held = Some((Arc::clone(&records), Arc::clone(&blobs)));
                    Ports {
                        record_store: records,
                        blob_store: blobs,
                        ..memory.ports()
                    }
                });
                assert_eq!(
                    reopened, 1,
                    "the scenario dropped and reopened the stores once"
                );
                let (records, blobs) =
                    last_references(held.take().expect("the scenario opened the stores"));
                drop(blobs);

                DirBuilder::new()
                    .mode(0o700)
                    .create(&fresh)
                    .expect("a directory for the new blob store");
                std::fs::set_permissions(&fresh, Permissions::from_mode(0o700))
                    .expect("the new blob store's directory is private");
                let blobs = FsBlobStore::create(&fresh.join(stores::BLOBS), Durability::Full)
                    .expect("a new blob store");
                let ports = Ports {
                    record_store: records,
                    blob_store: Arc::new(blobs),
                    ..memory.ports()
                };
                let requests: Vec<TraceId> = ports
                    .record_store
                    .scan(RecordKind::TraceEntry)
                    .expect("the entries scan")
                    .into_iter()
                    .filter_map(|row| match row.into_record() {
                        Record::TraceEntry(entry)
                            if entry.kind == TraceLabel::Request.kind()
                                && matches!(entry.payload_ref, PayloadRef::Stored(_)) =>
                        {
                            Some(entry.id)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(requests.len() >= 16, "the session's requests are stored");
                assert_eq!(
                    requests.len(),
                    stored.len(),
                    "the scan lists each request the scenario stored once: {requests:?}"
                );
                assert_eq!(
                    requests.into_iter().collect::<BTreeSet<_>>(),
                    stored,
                    "the scan lists the requests the scenario stored"
                );
                for id in stored {
                    let rebuilt = kernel(ports.clone()).rebuild_prompt(id);
                    assert_eq!(trace_error(rebuilt), TraceError::MissingManifest);
                }
                drop(ports);
                let metadata = std::fs::symlink_metadata(&root).expect("the case's root stands");
                assert!(metadata.is_dir(), "the case's root is a directory");
                assert_eq!(metadata.mode() & 0o022, 0, "the case's root is private");
                case.remove_stores(&fresh, &compartments)
                    .expect("the new blob store is removed by name");
                case.remove_stores(&root, &compartments)
                    .expect("the stores are removed by name");
                assert!(!root.exists(), "the case's directory is removed");
            }
        }

        #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
        mod level_1_prompt_rebuilt_exactly {
            use std::os::unix::fs::MetadataExt;
            use std::path::Path;
            use std::sync::Arc;

            use rusqlite::{Connection, OpenFlags, params};
            use tod::stores;
            use tod_blob_fs::FsBlobStore;
            use tod_core::ports::record_store::{Record, RecordKind};
            use tod_core::ports::wiring::{InMemoryPorts, Ports};
            use tod_core::records::{Cause, Key, TraceEntry, decode};
            use tod_store_sqlite::{FILE_NAME, SqliteStore};

            use super::prompt_rebuilt_exactly::{context, scenario, seed};

            type Pair = (Arc<SqliteStore>, Arc<FsBlobStore>);
            type Row = (u8, Vec<u8>, Vec<u8>);
            /// `Made` stores `(device, inode)` pairs for the record store file first and its directory second.
            type Made = [(u64, u64); 2];

            /// `tail` holds the level 2 fields of `entry`. An entry with a model version comes from the kernel and
            /// cites a trace entry; the entry that `record` plants has neither. The tasks of this fixture are made by
            /// hand and have no first entry, so the cited id is read from the entry itself and not compared:
            /// `runs_traced` of the kernel's cases and `run_paths` of the simulation hold which entry is cited.
            fn tail(entry: &TraceEntry) -> Vec<u8> {
                let cause = match &entry.cause {
                    Cause::By(Key::TraceEntry(first)) if entry.model_version.is_some() => {
                        [&[2, 5][..], &first.to_bytes()].concat()
                    }
                    Cause::Unrecorded if entry.model_version.is_none() => vec![1],
                    _ => panic!("the cause of {entry:?}"),
                };
                [&[0][..], &cause, &[0; 5]].concat()
            }

            fn identities(root: &Path) -> Made {
                let dir = root.join(stores::RECORDS);
                [dir.join(FILE_NAME), dir].map(|path| {
                    let found = std::fs::symlink_metadata(&path)
                        .expect("the record store's directory and file read");
                    (found.dev(), found.ino())
                })
            }

            fn connect(root: &Path, made: Made) -> Connection {
                // The test resolves symlinks in `root` so SQLite receives the resolved root when opening the store
                // with `SQLITE_OPEN_NOFOLLOW`.
                let root = std::fs::canonicalize(root).expect("the case's root resolves");
                let connection = Connection::open_with_flags(
                    root.join(stores::RECORDS).join(FILE_NAME),
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
                )
                .expect("the test's own connection opens the record store's file");
                assert_eq!(
                    identities(&root),
                    made,
                    "the record store's directory and file are those `stores::create` made"
                );
                connection
            }

            fn rows(connection: &Connection) -> Vec<Row> {
                let mut statement = connection
                    .prepare("SELECT kind, key, body FROM record WHERE kind IN (?1, ?2) ORDER BY kind, key")
                    .expect("the rows' query prepares");
                let kinds = (RecordKind::Event.code(), RecordKind::TraceEntry.code());
                statement
                    .query_map(params![kinds.0, kinds.1], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .and_then(Iterator::collect)
                    .expect("the rows read")
            }

            fn form_level(connection: &Connection) -> i64 {
                connection
                    .query_one("SELECT form_level FROM meta WHERE id = 1", [], |row| {
                        row.get(0)
                    })
                    .expect("the meta row reads")
            }

            fn lower(connection: &Connection) -> Vec<Row> {
                use tod_core::records::{DeliveredBy, Event};

                let mut lowered = Vec::new();
                for (code, key, mut body) in rows(connection) {
                    let kind = [RecordKind::Event, RecordKind::TraceEntry]
                        .into_iter()
                        .find(|kind| kind.code() == code)
                        .expect("a kind of the two");
                    assert_eq!(body[0], 2, "the store wrote the body at level 2");
                    let level_2 = decode(kind, &body).expect("the level 2 body decodes");
                    let (stored, filled, cut) = match level_2 {
                        Record::Event(event) => {
                            assert_eq!(
                                body.last(),
                                Some(&0),
                                "the event's last byte is `delivered_by`"
                            );
                            let filled = Event {
                                delivered_by: DeliveredBy::Unrecorded,
                                ..event.clone()
                            };
                            (Record::Event(event), Record::Event(filled), 1)
                        }
                        Record::TraceEntry(entry) => {
                            let tail = tail(&entry);
                            assert!(
                                body.ends_with(&tail),
                                "the entry ends in the fields of a new entry"
                            );
                            let filled = TraceEntry {
                                trace: None,
                                cause: Cause::Legacy,
                                inputs: Vec::new(),
                                started_at: None,
                                ended_at: None,
                                component: None,
                                outcome: None,
                                ..entry.clone()
                            };
                            let stored = TraceEntry {
                                cause: Cause::Legacy,
                                ..entry
                            };
                            (
                                Record::TraceEntry(stored),
                                Record::TraceEntry(filled),
                                tail.len(),
                            )
                        }
                        other => panic!("a row of {kind:?} holds {other:?}"),
                    };
                    let len = body.len() - cut;
                    body.truncate(len);
                    assert_eq!(
                        body[len - 1],
                        2,
                        "the last level 1 byte is `schema_version`"
                    );
                    body[0] = 1;
                    body[len - 1] = 1;
                    let changed = connection
                        .execute(
                            "UPDATE record SET body = ?1 WHERE kind = ?2 AND key = ?3",
                            params![body, code, key],
                        )
                        .expect("the body cell is lowered");
                    assert_eq!(changed, 1, "one row is lowered");
                    let read: Vec<u8> = connection
                        .query_one(
                            "SELECT body FROM record WHERE kind = ?1 AND key = ?2",
                            params![code, key],
                            |row| row.get(0),
                        )
                        .expect("the lowered body reads");
                    assert_eq!(read, body, "the row holds the lowered body");
                    assert_eq!(read[0], 1, "the lowered body's tag is 1");
                    assert_eq!(
                        decode(kind, &read),
                        Ok(filled),
                        "the lowered body decodes to the record with the fill's values"
                    );
                    assert_eq!(
                        decode(kind, &read),
                        Ok(stored),
                        "the lowered body decodes to the level 2 body's record, an entry's cause apart"
                    );
                    lowered.push((code, key, read));
                }
                lowered
            }

            fn last_references((records, blobs): Pair) -> Pair {
                assert_eq!(
                    Arc::strong_count(&records),
                    1,
                    "a record store reference is alive"
                );
                assert_eq!(
                    Arc::strong_count(&blobs),
                    1,
                    "a blob store reference is alive"
                );
                (records, blobs)
            }

            #[test]
            fn on_disk() {
                let seed = seed();
                let scratch = Path::new(env!("CARGO_TARGET_TMPDIR"));
                let case = format!("level-1-prompt-rebuilt-exactly-on-disk-{seed}");
                let case = stores::Scratch::new(scratch, &case).expect("a new scratch directory");
                let root = case.path().to_path_buf();
                let compartments = [context(1).compartment, context(2).compartment];

                let memory = InMemoryPorts::new(seed);
                let mut held: Option<Pair> = None;
                let mut made: Option<Made> = None;
                let mut lowered: Vec<Row> = Vec::new();
                let mut opens = 0;
                scenario(seed, &mut || {
                    let opened = match held.take() {
                        None => {
                            let opened = stores::create(&root).expect("both stores are made");
                            made = Some(identities(&root));
                            opened
                        }
                        Some(pair) => {
                            drop(last_references(pair));
                            let connection = connect(&root, made.expect("the stores were made"));
                            assert_eq!(form_level(&connection), 3, "the store was made at level 3");
                            lowered = lower(&connection);
                            let changed = connection
                                .execute("UPDATE meta SET form_level = 1 WHERE id = 1", [])
                                .expect("the meta row is lowered");
                            assert_eq!(changed, 1, "one meta row is lowered");
                            assert_eq!(
                                rows(&connection),
                                lowered,
                                "the rows hold the lowered bodies ahead of the adapter's open"
                            );
                            connection.close().expect("the test's connection closes");
                            stores::open(&root).expect("both stores open again")
                        }
                    };
                    opens += 1;
                    let records = Arc::new(opened.records);
                    let blobs = Arc::new(opened.blobs);
                    held = Some((Arc::clone(&records), Arc::clone(&blobs)));
                    Ports {
                        record_store: records,
                        blob_store: blobs,
                        ..memory.ports()
                    }
                });
                assert_eq!(opens, 2, "the scenario opened the stores twice");
                drop(last_references(
                    held.take().expect("the scenario opened the stores"),
                ));

                let event = RecordKind::Event.code();
                let events = lowered.iter().filter(|(code, ..)| *code == event).count();
                let entries = lowered.len() - events;
                assert!(
                    events >= 1 && entries >= 1,
                    "lowered {events} events and {entries} trace entries"
                );
                let connection = connect(&root, made.expect("the stores were made"));
                assert_eq!(
                    form_level(&connection),
                    3,
                    "the second open raised the store"
                );
                let after = rows(&connection);
                assert!(
                    after.iter().all(|(_, _, body)| body[0] == 1),
                    "every lowered body keeps tag 1"
                );
                assert_eq!(
                    after, lowered,
                    "the open and the reads keep every lowered body"
                );
                connection.close().expect("the test's connection closes");
                case.remove_stores(&root, &compartments)
                    .expect("the stores are removed by name");
                assert!(!root.exists(), "the case's directory is removed");
            }
        }
    }
}
