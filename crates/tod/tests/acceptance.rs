mod acceptance {
    mod p1 {
        mod prompt_rebuilt_exactly {
            use std::collections::BTreeSet;
            use std::sync::{Arc, Mutex, PoisonError};

            use tod_core::port_error::PortError;
            use tod_core::ports::blob_store::BlobStore;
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

            /// The most parts a request lists: the head's two and three for each of 24 turns.
            const MAX_PARTS: u64 = 2 + 3 * 24;

            fn seed() -> u64 {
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
                /// bytes), a model output, an earlier event listed again, or the separator.
                fn addition(&mut self, events: usize, payloads: &[Vec<u8>]) -> Addition {
                    match self.next() % 10 {
                        5 | 6 => Addition::Output(self.payload(0)),
                        7 if events > 0 => Addition::RepeatEvent(self.index(events)),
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
                /// The session's event of this ordinal, listed again.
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
                    // The turns after the first, shuffled; the first nine take the forced features, so each
                    // feature, and the separator twice, stands on a turn of its own.
                    let mut order: Vec<usize> = (1..count).collect();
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
                    // The bytes of each event and output so far, and the count of events.
                    let mut payloads: Vec<Vec<u8>> = Vec::new();
                    let (mut parts, mut events) = (2_u64, 0_usize);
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
                                    Some(Forced::RepeatEvent) => Addition::RepeatEvent(0),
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
                                    | None => draws.addition(events, &payloads),
                                }
                            };
                            match &addition {
                                Addition::Event(bytes) => {
                                    events += 1;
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
                    let foreign_event = draws.payload(1);
                    // One byte longer than any payload, and so longer than any manifest too (at most 160 bytes
                    // plus 34 for each of at most 74 parts): no blob of the first compartment equals it.
                    let mut foreign_blob = draws.payload(1);
                    foreign_blob
                        .resize(usize::try_from(MAX_PAYLOAD).expect("fits usize") + 1, 0xa5);
                    Self {
                        head,
                        separator,
                        turns,
                        foreign_event,
                        foreign_blob,
                        foreign_output: draws.payload(1),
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

            /// A request of the session: its id, the count of parts it lists and its breakpoints.
            struct Request {
                id: TraceId,
                parts: usize,
                breakpoints: Vec<u64>,
            }

            /// A request outside the session, listed with no breakpoints: its parts, its stated length and hash,
            /// and what its rebuild gives, the prompt's bytes or the refusal.
            struct Listed {
                id: TraceId,
                parts: Vec<EvidenceRef>,
                total_len: u64,
                prompt_hash: ContentHash,
                rebuild: Result<Vec<u8>, TraceError>,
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
                puts: Vec<Pair>,
                made: BTreeSet<Pair>,
            }

            fn mint_scope(draw: u128) -> ScopeId {
                ScopeId::mint(Timestamp::from_millis(1), draw).expect("time 1 has ids")
            }

            /// A context whose compartment is bounded by a scope other than the entry's own scope.
            fn context(draw: u128) -> TraceContext {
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

            fn trace_error<T: std::fmt::Debug>(result: Result<T, KernelError>) -> TraceError {
                match result {
                    Err(KernelError::Trace(error)) => error,
                    other => panic!("a trace refusal was expected, got {other:?}"),
                }
            }

            fn entry(ports: &Ports, id: TraceId) -> TraceEntry {
                let row = ports.record_store.get(&Key::TraceEntry(id));
                match row.expect("the store reads").map(Versioned::into_record) {
                    Some(Record::TraceEntry(entry)) => entry,
                    other => panic!("a trace entry was expected, got {other:?}"),
                }
            }

            /// Every trace entry with its store version, through the record port.
            fn entries(store: &dyn RecordStore) -> Vec<Versioned> {
                store.scan(RecordKind::TraceEntry).expect("the store scans")
            }

            fn in_one(gets: &[Pair], compartment: CompartmentId) -> bool {
                gets.iter().all(|(read, _)| *read == compartment)
            }

            /// The recording half's writers over one set of ports.
            struct Session {
                ports: Ports,
                kernel: Kernel,
                minted: u128,
            }

            impl Session {
                /// A blob put, then the event's commit.
                fn event(&mut self, context: &TraceContext, bytes: &[u8]) -> EventId {
                    let hash = self
                        .ports
                        .blob_store
                        .put(context.compartment, bytes)
                        .expect("the blob store takes the payload");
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
                    let payload = TracePayload::Bytes(bytes.to_vec());
                    self.kernel
                        .record_trace(context, TraceLabel::Output.kind(), payload)
                        .expect("the output is recorded")
                }
            }

            /// A part one request lists where its prompt's head has two parts, and the refusal that part gives at
            /// recording and at rebuild.
            struct Probe {
                part: EvidenceRef,
                at: usize,
                bytes: Vec<u8>,
                refusal: TraceError,
                /// The part's bytes stand in the second compartment alone, so no read names their hash.
                foreign_only: bool,
                what: &'static str,
            }

            impl Probe {
                /// The head's two parts with the probe inserted at its index, and the true length and hash of
                /// their bytes, so the probe is the manifest's one fault.
                fn manifest(&self, head: &[(EvidenceRef, Vec<u8>); 2]) -> Manifest {
                    let mut parts = vec![head[0].0, head[1].0];
                    parts.insert(self.at, self.part);
                    let mut whole = vec![head[0].1.clone(), head[1].1.clone()];
                    whole.insert(self.at, self.bytes.clone());
                    let whole = whole.concat();
                    Manifest::new(parts, vec![], whole.len() as u64, ContentHash::of(&whole))
                        .expect("no breakpoints")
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
                let mut events: Vec<(EventId, Vec<u8>)> = Vec::new();
                let mut requests = Vec::with_capacity(schedule.turns.len());
                for turn in &schedule.turns {
                    for addition in &turn.additions {
                        let (part, bytes) = match addition {
                            Addition::Event(bytes) => {
                                let id = session.event(home, bytes);
                                events.push((id, bytes.clone()));
                                (EvidenceRef::Event(id), bytes.clone())
                            }
                            Addition::Output(bytes) => (
                                EvidenceRef::Trace(session.output(home, bytes)),
                                bytes.clone(),
                            ),
                            Addition::RepeatEvent(index) => {
                                let (id, bytes) = events[*index].clone();
                                (EvidenceRef::Event(id), bytes)
                            }
                            Addition::Separator => (separator, schedule.separator.clone()),
                        };
                        parts.push(part);
                        part_bytes.push(bytes);
                    }
                    let whole = part_bytes.concat();
                    let manifest = Manifest::new(
                        parts.clone(),
                        turn.breakpoints.clone(),
                        whole.len() as u64,
                        ContentHash::of(&whole),
                    )
                    .expect("the schedule's breakpoints rise within the parts");
                    let id = session
                        .kernel
                        .record_model_request(home, &manifest)
                        .expect("the request is recorded");
                    requests.push(Request {
                        id,
                        parts: parts.len(),
                        breakpoints: turn.breakpoints.clone(),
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
                let never_event =
                    EventId::mint(Timestamp::from_millis(1), u128::MAX).expect("time 1 has ids");
                let never_trace = TraceId::mint(Timestamp::from_millis(1), u128::MAX - 1)
                    .expect("time 1 has ids");
                let probe = |part, at, bytes: &[u8], refusal, foreign_only, what| Probe {
                    part,
                    at,
                    bytes: bytes.to_vec(),
                    refusal,
                    foreign_only,
                    what,
                };
                vec![
                    probe(
                        EvidenceRef::Event(foreign_event),
                        2,
                        &schedule.foreign_event,
                        TraceError::ForeignPart(2),
                        true,
                        "an event of the second compartment is a foreign part",
                    ),
                    probe(
                        EvidenceRef::Blob(foreign_blob),
                        1,
                        &schedule.foreign_blob,
                        TraceError::MissingPart(1),
                        false,
                        "a blob that only the second compartment holds is a missing part",
                    ),
                    probe(
                        EvidenceRef::Trace(foreign_output),
                        2,
                        &schedule.foreign_output,
                        TraceError::ForeignPart(2),
                        true,
                        "an entry of the second compartment is a foreign part",
                    ),
                    probe(
                        EvidenceRef::Event(mirrored_event),
                        2,
                        &schedule.head[0],
                        TraceError::ForeignPart(2),
                        false,
                        "an event of the second compartment is foreign though its bytes are local",
                    ),
                    probe(
                        EvidenceRef::Trace(mirrored_output),
                        2,
                        &schedule.head[1],
                        TraceError::ForeignPart(2),
                        false,
                        "an entry of the second compartment is foreign though its bytes are local",
                    ),
                    probe(
                        EvidenceRef::Event(never_event),
                        1,
                        &[],
                        TraceError::MissingPart(1),
                        false,
                        "an event never recorded is a missing part",
                    ),
                    probe(
                        EvidenceRef::Trace(never_trace),
                        2,
                        &[],
                        TraceError::MissingPart(2),
                        false,
                        "an entry never recorded is a missing part",
                    ),
                    probe(
                        EvidenceRef::Trace(pointer),
                        2,
                        &schedule.output,
                        TraceError::PointerPart(2),
                        false,
                        "a part that names a pointer entry is refused",
                    ),
                ]
            }

            /// Writes the session and the refused requests through `ports` and returns what the rebuilds check.
            /// The recording wrapper and every `Kernel` over it are dropped when it returns.
            fn record(ports: Ports, schedule: &Schedule) -> Recorded {
                let recording = Recording::over(Arc::clone(&ports.blob_store));
                let ports = Ports {
                    blob_store: recording.clone(),
                    ..ports
                };
                let mut session = Session {
                    kernel: kernel(ports.clone()),
                    ports,
                    minted: 0,
                };
                let (home, foreign) = (context(1), context(2));
                let (parts, part_bytes, requests) = record_turns(&mut session, &home, schedule);
                let head = [
                    (parts[0], part_bytes[0].clone()),
                    (parts[1], part_bytes[1].clone()),
                ];
                let head_len = (head[0].1.len() + head[1].1.len()) as u64;

                let output = session.output(&home, &schedule.output);
                let sibling_output = session.output(&sibling(), &schedule.output);
                let pointer = session
                    .kernel
                    .record_trace(
                        &home,
                        TraceLabel::Output.kind(),
                        TracePayload::Pointer {
                            locator: Locator::new("snapshot/1").expect("a locator"),
                            hash: ContentHash::of(&schedule.output),
                        },
                    )
                    .expect("the pointer entry is recorded");
                let probes = probes(&mut session, schedule, pointer);
                let foreign_blob = ContentHash::of(&schedule.foreign_blob);
                assert_eq!(
                    session
                        .ports
                        .blob_store
                        .get(home.compartment, &foreign_blob),
                    Ok(None),
                    "the first compartment holds no copy of the foreign blob"
                );

                // The refusals at recording. Each reads its parts in the request's compartment alone before any
                // write, so it adds no blob and no record.
                let (puts, rows) = (
                    recording.puts().len(),
                    entries(&*session.ports.record_store),
                );
                for probe in &probes {
                    let manifest = probe.manifest(&head);
                    let (result, gets) =
                        recording.reads(|| session.kernel.record_model_request(&home, &manifest));
                    assert_eq!(trace_error(result), probe.refusal, "{}", probe.what);
                    assert!(
                        in_one(&gets, home.compartment),
                        "recording reads one compartment"
                    );
                    let hash = ContentHash::of(&probe.bytes);
                    assert!(
                        !probe.foreign_only || gets.iter().all(|(_, read)| *read != hash),
                        "a foreign part's bytes are never read"
                    );
                }
                let refuse = |parts: Vec<EvidenceRef>, stated| {
                    let manifest = Manifest::new(parts, vec![1], stated, ContentHash::of(b"any"))
                        .expect("one breakpoint within the parts");
                    trace_error(session.kernel.record_model_request(&home, &manifest))
                };
                for stated in [head_len + 1, head_len - 1, 0] {
                    assert_eq!(
                        refuse(vec![head[0].0, head[1].0], stated),
                        TraceError::LengthMismatch {
                            stated,
                            actual: head_len
                        },
                        "a total_len off the parts' sum is refused with the whole sum"
                    );
                }
                assert_eq!(
                    refuse(vec![head[0].0, head[1].0, EvidenceRef::Trace(pointer)], 0),
                    TraceError::PointerPart(2),
                    "a part's refusal outranks a length the prefix already passed"
                );
                assert_eq!(
                    recording.puts().len(),
                    puts,
                    "a request refused by its checks puts no blob"
                );
                assert_eq!(
                    entries(&*session.ports.record_store),
                    rows,
                    "a request refused by its checks commits no record"
                );

                // Requests outside the session. A wrong prompt hash is recorded, since recording trusts it. A part
                // recorded under another scope of the same compartment is a part like any other.
                let mut listed = Vec::new();
                let mut checked = |parts: Vec<EvidenceRef>, total_len, prompt_hash, rebuild| {
                    let manifest = Manifest::new(parts.clone(), vec![], total_len, prompt_hash)
                        .expect("no breakpoints");
                    let id = session
                        .kernel
                        .record_model_request(&home, &manifest)
                        .expect("the request is recorded");
                    listed.push(Listed {
                        id,
                        parts,
                        total_len,
                        prompt_hash,
                        rebuild,
                    });
                };
                let wrong = ContentHash::of(b"not the prompt");
                let heads = vec![head[0].0, head[1].0];
                checked(heads, head_len, wrong, Err(TraceError::PromptHashMismatch));
                let whole = [&head[0].1[..], &head[1].1, &schedule.output].concat();
                let listing = vec![head[0].0, head[1].0, EvidenceRef::Trace(sibling_output)];
                let hash = ContentHash::of(&whole);
                checked(listing, whole.len() as u64, hash, Ok(whole));

                // Request entries that skip the recording checks, written with `record_trace`, so each refusal
                // below comes from the rebuild's own reads. Each states its prompt's true length and hash.
                for probe in &probes {
                    let manifest = probe.manifest(&head);
                    let bytes = manifest
                        .to_bytes()
                        .expect("the manifest is within its bound");
                    let id = session
                        .kernel
                        .record_trace(
                            &home,
                            TraceLabel::Request.kind(),
                            TracePayload::Bytes(bytes),
                        )
                        .expect("the forged request is recorded");
                    listed.push(Listed {
                        id,
                        parts: manifest.parts().to_vec(),
                        total_len: manifest.total_len(),
                        prompt_hash: manifest.prompt_hash(),
                        rebuild: Err(probe.refusal.clone()),
                    });
                }
                let pointer_request = session
                    .kernel
                    .record_trace(
                        &home,
                        TraceLabel::Request.kind(),
                        TracePayload::Pointer {
                            locator: Locator::new("snapshot/2").expect("a locator"),
                            hash: ContentHash::of(&schedule.output),
                        },
                    )
                    .expect("the pointer entry is recorded");
                // An entry of the second compartment whose manifest only the first compartment holds.
                let no_manifest =
                    TraceId::mint(Timestamp::from_millis(1), 99).expect("time 1 has ids");
                let record = TraceEntry::new(
                    no_manifest,
                    foreign.task,
                    foreign.run,
                    TraceLabel::Request.kind(),
                    entry(&session.ports, requests[0].id).payload_ref,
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

                let home_blobs = part_bytes
                    .iter()
                    .chain([&schedule.separator, &schedule.output]);
                let foreign_blobs = [
                    &schedule.foreign_event,
                    &schedule.foreign_blob,
                    &schedule.foreign_output,
                    &schedule.head[0],
                    &schedule.head[1],
                ];
                let made = home_blobs
                    .map(|bytes| (home.compartment, ContentHash::of(bytes)))
                    .chain(
                        foreign_blobs
                            .into_iter()
                            .map(|bytes| (foreign.compartment, ContentHash::of(bytes))),
                    )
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
                    puts: recording.puts(),
                    made,
                }
            }

            /// The session holds each feature the case names, on every seed.
            fn holds_every_feature(recorded: &Recorded) {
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
                let mut blobs_after_head = BTreeSet::new();
                let (mut repeated_event, mut copied_event, mut repeated_blob) =
                    (false, false, false);
                for (at, (part, bytes)) in recorded.parts.iter().zip(bytes).enumerate() {
                    let first = listed.insert(*part);
                    match part {
                        EvidenceRef::Event(_) if !bytes.is_empty() => {
                            if !first {
                                repeated_event = true;
                            } else if payloads.contains(bytes.as_slice()) {
                                copied_event = true;
                            }
                        }
                        EvidenceRef::Blob(_) if at >= 2 && !blobs_after_head.insert(*part) => {
                            repeated_blob = true;
                        }
                        _ => {}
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
                assert!(repeated_blob, "the separator blob is listed more than once");
            }

            /// The stored manifest of a request, decoded.
            fn manifest_of(ports: &Ports, id: TraceId) -> (Manifest, usize) {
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
                (manifest, bytes.len())
            }

            /// The scenario over any ports: `open` gives the ports, once to record the session and once more,
            /// after the first ports, every `Kernel` over them and the recording wrapper are dropped, to rebuild.
            pub(super) fn scenario(seed: u64, open: &mut dyn FnMut() -> Ports) {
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
                let home = context(1);
                let foreign = context(2).compartment;
                holds_every_feature(&recorded);
                let rows = entries(&*ports.record_store);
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
                    assert!(
                        in_one(&gets, home.compartment),
                        "a rebuild reads one compartment"
                    );
                    if parts.iter().filter(|part| !part.is_empty()).count() >= 2 {
                        let hash = ContentHash::of(&whole);
                        assert!(
                            recorded.puts.iter().all(|(_, put)| *put != hash),
                            "no put holds a whole prompt"
                        );
                        for compartment in [home.compartment, foreign] {
                            let held = ports.blob_store.get(compartment, &hash);
                            assert_eq!(held, Ok(None), "no blob holds a whole prompt");
                        }
                    }
                }

                for listed in &recorded.listed {
                    let (result, gets) = rebuild(listed.id);
                    match (trace_result(result), &listed.rebuild) {
                        (Ok(prompt), Ok(whole)) => {
                            assert!(
                                prompt.bytes() == whole,
                                "the rebuilt bytes equal the prompt"
                            );
                            assert_eq!(prompt.breakpoint_offsets(), &[] as &[u64]);
                        }
                        (Err(error), Err(refusal)) => {
                            assert_eq!(&error, refusal, "the rebuild reads one compartment");
                        }
                        (got, wanted) => panic!("the rebuild gave {got:?}, not {wanted:?}"),
                    }
                    assert!(
                        in_one(&gets, home.compartment),
                        "a rebuild reads one compartment"
                    );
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
                let (error, gets) = refused(recorded.no_manifest);
                assert_eq!(error, TraceError::MissingManifest);
                assert!(
                    in_one(&gets, foreign),
                    "a rebuild reads its entry's compartment"
                );
                assert_eq!(rebuilding.puts(), vec![], "a rebuild puts no blob");
                assert_eq!(
                    entries(&*ports.record_store),
                    rows,
                    "a rebuild writes no record"
                );

                // Each recorded entry holds the context it was recorded with.
                for (id, label, context) in [
                    (recorded.output, TraceLabel::Output, home.clone()),
                    (recorded.requests[0].id, TraceLabel::Request, home.clone()),
                    (recorded.sibling_output, TraceLabel::Output, sibling()),
                ] {
                    let entry = entry(&ports, id);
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

                // Each stored manifest holds the references, the breakpoints, the length and the hash the request
                // supplied, and stays within its bound.
                let mut manifests = BTreeSet::new();
                let mut check = |id, parts: &[EvidenceRef], breakpoints: &[u64], len, hash| {
                    let (manifest, size) = manifest_of(&ports, id);
                    assert_eq!(
                        manifest.parts(),
                        parts,
                        "the manifest lists the supplied parts"
                    );
                    assert_eq!(manifest.breakpoints(), breakpoints);
                    assert_eq!(
                        (manifest.total_len(), manifest.prompt_hash()),
                        (len, hash),
                        "the manifest states the supplied length and hash"
                    );
                    assert!(
                        size as u64 <= 160 + 34 * parts.len() as u64,
                        "the manifest stays within its bound"
                    );
                    let hash = ContentHash::of(&manifest.to_bytes().expect("within its bound"));
                    assert!(
                        manifests.insert((home.compartment, hash)),
                        "each request has its own manifest"
                    );
                };
                for request in &recorded.requests {
                    let whole = recorded.part_bytes[..request.parts].concat();
                    check(
                        request.id,
                        &recorded.parts[..request.parts],
                        &request.breakpoints,
                        whole.len() as u64,
                        ContentHash::of(&whole),
                    );
                }
                for listed in &recorded.listed {
                    let (len, hash) = (listed.total_len, listed.prompt_hash);
                    check(listed.id, &listed.parts, &[], len, hash);
                }
                assert!(recorded.parts.len() as u64 <= MAX_PARTS);

                // The puts: the distinct byte strings of each compartment, and one manifest for each request.
                assert!(recorded.made.is_disjoint(&manifests));
                let puts: BTreeSet<_> = recorded.puts.iter().copied().collect();
                let expected: BTreeSet<_> = recorded.made.union(&manifests).copied().collect();
                assert!(
                    puts == expected,
                    "the puts are the distinct payloads and the manifests"
                );
            }

            fn trace_result<T>(result: Result<T, KernelError>) -> Result<T, TraceError> {
                result.map_err(|error| match error {
                    KernelError::Trace(error) => error,
                    other => panic!("a trace refusal was expected, got {other:?}"),
                })
            }

            #[test]
            fn in_memory() {
                let seed = seed();
                let ports = InMemoryPorts::new(seed);
                scenario(seed, &mut || ports.ports());
            }
        }
    }
}
