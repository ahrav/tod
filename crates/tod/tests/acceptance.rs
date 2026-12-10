mod acceptance {
    mod p1 {
        mod prompt_rebuilt_exactly {
            use std::collections::{BTreeMap, BTreeSet};
            use std::sync::{Arc, Mutex, PoisonError};

            use tod_core::port_error::PortError;
            use tod_core::ports::blob_store::BlobStore;
            use tod_core::ports::record_store::{Expect, Record, Transaction};
            use tod_core::ports::wiring::{InMemoryPorts, Ports};
            use tod_core::records::{
                CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, Event, EventId,
                EventKind, EvidenceRef, InstructionVersion, Key, Locator, ModelVersion, PayloadRef,
                RunId, ScopeId, SourceId, TaskId, Timestamp, TraceEntry, TraceId, WorkerId,
            };
            use tod_core::trace::{Manifest, TraceContext, TraceError, TraceLabel, TracePayload};
            use tod_kernel::{Kernel, KernelError};

            const MAX_PAYLOAD: u64 = 8192;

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
            }

            enum Addition {
                Event(Vec<u8>),
                Output(Vec<u8>),
                RepeatEvent(usize),
                CopyEvent(usize),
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
                BreakpointAfterEmpty,
                RepeatEvent,
                CopyEvent,
                Separator,
                Output,
            }

            impl Schedule {
                fn draw(seed: u64) -> Self {
                    let mut draws = Draws(seed);
                    let payload = |draws: &mut Draws, low: u64| {
                        let len = draws.within(low, MAX_PAYLOAD);
                        draws.bytes(len)
                    };
                    let head = [payload(&mut draws, 1), payload(&mut draws, 1)];
                    let separator = {
                        let len = draws.within(1, 16);
                        draws.bytes(len)
                    };
                    let count = usize::try_from(draws.within(16, 24)).expect("at most 24 turns");
                    // The turns after the first, shuffled; the first eight take the forced features, so each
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
                        Forced::BreakpointAfterEmpty,
                        Forced::RepeatEvent,
                        Forced::CopyEvent,
                        Forced::Separator,
                        Forced::Separator,
                        Forced::Output,
                    ];
                    for (feature, &turn) in plan.iter().zip(&order) {
                        forced[turn] = Some(*feature);
                    }
                    let (mut parts, mut events, mut payloads) = (2_u64, 0_usize, 0_usize);
                    let mut turns = Vec::with_capacity(count);
                    for (turn, feature) in forced.into_iter().enumerate() {
                        let added = usize::try_from(draws.within(1, 3)).expect("at most 3");
                        let slot = draws.index(added);
                        let mut empty_end = None;
                        let mut additions = Vec::with_capacity(added);
                        for at in 0..added {
                            let addition = if turn == 0 && at == 0 {
                                // The session's first payload opens with 0xff, which no UTF-8 text holds.
                                let mut bytes = payload(&mut draws, 1);
                                bytes[0] = 0xff;
                                Addition::Event(bytes)
                            } else {
                                match feature.filter(|_| at == slot) {
                                    // The session's first event, which is never empty.
                                    Some(Forced::RepeatEvent) => Addition::RepeatEvent(0),
                                    Some(Forced::CopyEvent) => Addition::CopyEvent(0),
                                    Some(Forced::Output) => {
                                        Addition::Output(payload(&mut draws, 1))
                                    }
                                    Some(Forced::Separator) => Addition::Separator,
                                    Some(Forced::BreakpointAfterEmpty) => {
                                        empty_end = Some(parts + at as u64 + 1);
                                        if draws.next().is_multiple_of(2) {
                                            Addition::Event(Vec::new())
                                        } else {
                                            Addition::Output(Vec::new())
                                        }
                                    }
                                    _ => match draws.next() % 10 {
                                        5 | 6 => Addition::Output(payload(&mut draws, 0)),
                                        7 if events > 0 => {
                                            Addition::RepeatEvent(draws.index(events))
                                        }
                                        8 if payloads > 0 => {
                                            Addition::CopyEvent(draws.index(payloads))
                                        }
                                        9 => Addition::Separator,
                                        _ => Addition::Event(payload(&mut draws, 0)),
                                    },
                                }
                            };
                            match addition {
                                Addition::Event(_) | Addition::CopyEvent(_) => {
                                    events += 1;
                                    payloads += 1;
                                }
                                Addition::Output(_) => payloads += 1,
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
                            _ => draws.within(0, 4),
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
                    Self {
                        head,
                        separator,
                        turns,
                        foreign_event: payload(&mut draws, 1),
                        foreign_blob: payload(&mut draws, 1),
                        foreign_output: payload(&mut draws, 1),
                        output: payload(&mut draws, 1),
                    }
                }
            }

            /// The blob port of the session, which keeps the compartment and the hash of every put it passes on.
            struct Recording {
                inner: Arc<dyn BlobStore>,
                puts: Mutex<Vec<(CompartmentId, ContentHash)>>,
            }

            impl Recording {
                fn puts(&self) -> Vec<(CompartmentId, ContentHash)> {
                    self.puts
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .clone()
                }
            }

            impl BlobStore for Recording {
                fn put(
                    &self,
                    compartment: CompartmentId,
                    bytes: &[u8],
                ) -> Result<ContentHash, PortError> {
                    let hash = self.inner.put(compartment, bytes)?;
                    self.puts
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((compartment, ContentHash::of(bytes)));
                    Ok(hash)
                }

                fn get(
                    &self,
                    compartment: CompartmentId,
                    hash: &ContentHash,
                ) -> Result<Option<Vec<u8>>, PortError> {
                    self.inner.get(compartment, hash)
                }
            }

            /// A request the session recorded: its id, the count of parts it lists and its breakpoints.
            struct Request {
                id: TraceId,
                parts: usize,
                breakpoints: Vec<u64>,
            }

            /// What the recording half hands to the rebuilding half: the case's own copy of every part's bytes,
            /// the requests, the puts and the byte strings it made in each compartment.
            struct Recorded {
                parts: Vec<EvidenceRef>,
                part_bytes: Vec<Vec<u8>>,
                requests: Vec<Request>,
                wrong_hash: TraceId,
                output: TraceId,
                pointer: TraceId,
                pointer_request: TraceId,
                no_manifest: TraceId,
                forged: Vec<(TraceId, TraceError)>,
                puts: Vec<(CompartmentId, ContentHash)>,
                made: BTreeMap<CompartmentId, BTreeSet<Vec<u8>>>,
            }

            fn compartment(draw: u128) -> (ScopeId, CompartmentId) {
                let scope = ScopeId::mint(Timestamp::from_millis(1), draw).expect("time 1 has ids");
                (scope, CompartmentId::of(scope))
            }

            fn context(draw: u128) -> TraceContext {
                let (scope, compartment) = compartment(draw);
                TraceContext {
                    task: TaskId::mint(Timestamp::from_millis(1), draw + 10)
                        .expect("time 1 has ids"),
                    run: RunId::mint(Timestamp::from_millis(1), draw + 20).expect("time 1 has ids"),
                    cost: Cost::from_billionths(1_000 + u64::try_from(draw).expect("a small draw")),
                    scope,
                    compartment,
                    model_version: Some(ModelVersion::new("model-1").expect("a version")),
                    instruction_version: Some(
                        InstructionVersion::new("instructions-1").expect("a version"),
                    ),
                }
            }

            fn kernel(ports: Ports) -> Kernel {
                let worker = WorkerId::mint(Timestamp::from_millis(1), 7).expect("time 1 has ids");
                Kernel::new(ports, worker)
            }

            fn trace_error(result: Result<TraceId, KernelError>) -> TraceError {
                match result {
                    Err(KernelError::Trace(error)) => error,
                    other => panic!("a trace refusal was expected, got {other:?}"),
                }
            }

            /// Writes the session and the refused requests through `ports` and returns what the rebuilds check.
            /// The recording wrapper and every `Kernel` over it are dropped when it returns.
            fn record(ports: Ports, schedule: Schedule) -> Recorded {
                let recording = Arc::new(Recording {
                    inner: Arc::clone(&ports.blob_store),
                    puts: Mutex::new(Vec::new()),
                });
                let ports = Ports {
                    blob_store: recording.clone(),
                    ..ports
                };
                let kernel = kernel(ports.clone());
                let home = context(1);
                let foreign = context(2);
                let mut made: BTreeMap<CompartmentId, BTreeSet<Vec<u8>>> = BTreeMap::new();
                let mut minted = 0_u128;
                let mut event = |compartment: &TraceContext, bytes: &[u8]| {
                    let hash = ports
                        .blob_store
                        .put(compartment.compartment, bytes)
                        .expect("the blob store takes the payload");
                    minted += 1;
                    let id =
                        EventId::mint(Timestamp::from_millis(1), minted).expect("time 1 has ids");
                    let delivery = DeliveryId::new(
                        SourceId::new("session").expect("a source name"),
                        DeliveryKey::new(&format!("d{minted}")).expect("a delivery key"),
                    );
                    let now = ports.record_store.now().expect("the store clock reads");
                    let record = Event::new(
                        id,
                        delivery,
                        EventKind::new("message").expect("a label"),
                        hash,
                        compartment.scope,
                        compartment.compartment,
                        now,
                    );
                    let put = Transaction::new().put(Record::Event(record), Expect::Absent);
                    ports.record_store.commit(put).expect("the event commits");
                    id
                };

                let mut parts = Vec::new();
                let mut part_bytes = Vec::new();
                let mut events = Vec::new();
                let mut payloads: Vec<Vec<u8>> = Vec::new();
                let blob = |bytes: &[u8]| {
                    let hash = ports
                        .blob_store
                        .put(home.compartment, bytes)
                        .expect("the blob store takes the blob");
                    EvidenceRef::Blob(hash)
                };
                for bytes in &schedule.head {
                    parts.push(blob(bytes));
                    part_bytes.push(bytes.clone());
                }
                let separator = blob(&schedule.separator);
                made.entry(home.compartment).or_default().extend(
                    schedule
                        .head
                        .iter()
                        .cloned()
                        .chain([schedule.separator.clone()]),
                );

                let mut requests = Vec::with_capacity(schedule.turns.len());
                for turn in schedule.turns {
                    for addition in turn.additions {
                        let (part, bytes) = match addition {
                            Addition::Event(bytes) => {
                                let id = event(&home, &bytes);
                                events.push((id, bytes.clone()));
                                payloads.push(bytes.clone());
                                (EvidenceRef::Event(id), bytes)
                            }
                            Addition::CopyEvent(index) => {
                                let bytes = payloads[index].clone();
                                let id = event(&home, &bytes);
                                events.push((id, bytes.clone()));
                                payloads.push(bytes.clone());
                                (EvidenceRef::Event(id), bytes)
                            }
                            Addition::Output(bytes) => {
                                let payload = TracePayload::Bytes(bytes.clone());
                                let id = kernel
                                    .record_trace(&home, TraceLabel::Output.kind(), payload)
                                    .expect("the output is recorded");
                                payloads.push(bytes.clone());
                                (EvidenceRef::Trace(id), bytes)
                            }
                            Addition::RepeatEvent(index) => {
                                let (id, bytes) = events[index].clone();
                                (EvidenceRef::Event(id), bytes)
                            }
                            Addition::Separator => (separator, schedule.separator.clone()),
                        };
                        made.entry(home.compartment)
                            .or_default()
                            .insert(bytes.clone());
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
                    let id = kernel
                        .record_model_request(&home, &manifest)
                        .expect("the request is recorded");
                    requests.push(Request {
                        id,
                        parts: parts.len(),
                        breakpoints: turn.breakpoints,
                    });
                }

                // The refusals. Each refused request reads its parts before any put, so it adds no blob.
                let (first, second) = (parts[0], parts[1]);
                let head_len = part_bytes[..2].iter().map(Vec::len).sum::<usize>() as u64;
                let foreign_event = event(&foreign, &schedule.foreign_event);
                let foreign_blob = ports
                    .blob_store
                    .put(foreign.compartment, &schedule.foreign_blob)
                    .expect("the blob store takes the blob");
                made.entry(foreign.compartment).or_default().extend([
                    schedule.foreign_event.clone(),
                    schedule.foreign_blob.clone(),
                ]);
                let output = kernel
                    .record_trace(
                        &home,
                        TraceLabel::Output.kind(),
                        TracePayload::Bytes(schedule.output.clone()),
                    )
                    .expect("the output is recorded");
                made.entry(home.compartment)
                    .or_default()
                    .insert(schedule.output.clone());
                let pointer = kernel
                    .record_trace(
                        &home,
                        TraceLabel::Output.kind(),
                        TracePayload::Pointer {
                            locator: Locator::new("snapshot/1").expect("a locator"),
                            hash: ContentHash::of(&schedule.output),
                        },
                    )
                    .expect("the pointer entry is recorded");
                let foreign_output = kernel
                    .record_trace(
                        &foreign,
                        TraceLabel::Output.kind(),
                        TracePayload::Bytes(schedule.foreign_output.clone()),
                    )
                    .expect("the output is recorded");
                made.entry(foreign.compartment)
                    .or_default()
                    .insert(schedule.foreign_output.clone());
                let puts = recording.puts().len();
                let refuse = |parts: Vec<EvidenceRef>, total_len: u64| {
                    let manifest =
                        Manifest::new(parts, vec![1], total_len, ContentHash::of(b"any"))
                            .expect("one breakpoint within the parts");
                    trace_error(kernel.record_model_request(&home, &manifest))
                };
                let foreign_len = schedule.foreign_event.len() as u64;
                assert_eq!(
                    refuse(
                        vec![first, second, EvidenceRef::Event(foreign_event)],
                        head_len + foreign_len
                    ),
                    TraceError::ForeignPart(2),
                    "an event of the second compartment is a foreign part"
                );
                assert_eq!(
                    refuse(
                        vec![first, EvidenceRef::Blob(foreign_blob), second],
                        head_len + schedule.foreign_blob.len() as u64
                    ),
                    TraceError::MissingPart(1),
                    "a blob that only the second compartment holds is a missing part"
                );
                assert_eq!(
                    refuse(
                        vec![first, second, EvidenceRef::Trace(foreign_output)],
                        head_len + schedule.foreign_output.len() as u64
                    ),
                    TraceError::ForeignPart(2),
                    "an entry of the second compartment is a foreign part"
                );
                assert_eq!(
                    refuse(vec![first, second, EvidenceRef::Trace(pointer)], head_len),
                    TraceError::PointerPart(2),
                    "a part that names a pointer entry is refused"
                );
                for stated in [head_len + 1, head_len - 1] {
                    assert_eq!(
                        refuse(vec![first, second], stated),
                        TraceError::LengthMismatch {
                            stated,
                            actual: head_len
                        },
                        "a total_len off by one is refused"
                    );
                }
                assert_eq!(
                    recording.puts().len(),
                    puts,
                    "a refused request puts no blob"
                );
                let wrong = Manifest::new(
                    vec![first, second],
                    vec![],
                    head_len,
                    ContentHash::of(b"not the prompt"),
                )
                .expect("no breakpoints");
                let wrong_hash = kernel
                    .record_model_request(&home, &wrong)
                    .expect("recording trusts the stated prompt hash");

                // Request entries that skip the recording checks, written with `record_trace`, so each refusal
                // below comes from the rebuild's own reads. Each states its prompt's true length and hash.
                let (head0, head1) = (&part_bytes[0], &part_bytes[1]);
                let forge = |part: EvidenceRef, at: usize, bytes: &[u8]| {
                    let mut parts = vec![first, second];
                    parts.insert(at, part);
                    let mut whole = vec![head0.clone(), head1.clone()];
                    whole.insert(at, bytes.to_vec());
                    let whole = whole.concat();
                    let manifest =
                        Manifest::new(parts, vec![], whole.len() as u64, ContentHash::of(&whole))
                            .expect("no breakpoints");
                    let payload = TracePayload::Bytes(manifest.to_bytes());
                    kernel
                        .record_trace(&home, TraceLabel::Request.kind(), payload)
                        .expect("the forged request is recorded")
                };
                let forged = vec![
                    (
                        forge(
                            EvidenceRef::Event(foreign_event),
                            2,
                            &schedule.foreign_event,
                        ),
                        TraceError::ForeignPart(2),
                    ),
                    (
                        forge(EvidenceRef::Blob(foreign_blob), 1, &schedule.foreign_blob),
                        TraceError::MissingPart(1),
                    ),
                    (
                        forge(
                            EvidenceRef::Trace(foreign_output),
                            2,
                            &schedule.foreign_output,
                        ),
                        TraceError::ForeignPart(2),
                    ),
                ];
                let pointer_request = kernel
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
                let Some(Record::TraceEntry(first_request)) = ports
                    .record_store
                    .get(&Key::TraceEntry(requests[0].id))
                    .expect("the store reads")
                    .map(|row| row.into_record())
                else {
                    panic!("the first request's entry is stored");
                };
                let no_manifest =
                    TraceId::mint(Timestamp::from_millis(1), 99).expect("time 1 has ids");
                let entry = TraceEntry::new(
                    no_manifest,
                    foreign.task,
                    foreign.run,
                    TraceLabel::Request.kind(),
                    first_request.payload_ref,
                    foreign.cost,
                    foreign.scope,
                    foreign.compartment,
                    ports.record_store.now().expect("the store clock reads"),
                );
                let put = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
                ports.record_store.commit(put).expect("the entry commits");
                Recorded {
                    parts,
                    part_bytes,
                    requests,
                    wrong_hash,
                    output,
                    pointer,
                    pointer_request,
                    no_manifest,
                    forged,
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
                assert!(requests.iter().any(|request| {
                    request.breakpoints.iter().any(|&count| {
                        bytes[usize::try_from(count).expect("a count of parts") - 1].is_empty()
                    })
                }));
                assert!(bytes.iter().any(|part| std::str::from_utf8(part).is_err()));
                let mut seen = BTreeMap::new();
                let (mut repeated_event, mut repeated_blob) = (false, false);
                for (part, bytes) in recorded.parts.iter().zip(bytes) {
                    let again = seen.insert(*part, bytes).is_some();
                    match part {
                        EvidenceRef::Event(_) if again && !bytes.is_empty() => {
                            repeated_event = true
                        }
                        EvidenceRef::Blob(_) if again => repeated_blob = true,
                        _ => {}
                    }
                }
                let payloads: Vec<_> = seen
                    .iter()
                    .filter(|(part, _)| !matches!(part, EvidenceRef::Blob(_)))
                    .collect();
                let copied_event = payloads.iter().any(|(part, bytes)| {
                    matches!(part, EvidenceRef::Event(_))
                        && !bytes.is_empty()
                        && payloads
                            .iter()
                            .any(|(other, same)| other != part && same == bytes)
                });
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

            /// The scenario over any ports: `open` gives the ports, once to record the session and once more,
            /// after the first ports, every `Kernel` over them and the recording wrapper are dropped, to rebuild.
            pub(super) fn scenario(seed: u64, open: &mut dyn FnMut() -> Ports) {
                let schedule = Schedule::draw(seed);
                let recorded = record(open(), schedule);
                let ports = open();
                // The rebuilds read through a second recording wrapper, which shows that they put nothing.
                let rebuilding = Arc::new(Recording {
                    inner: Arc::clone(&ports.blob_store),
                    puts: Mutex::new(Vec::new()),
                });
                let ports = Ports {
                    blob_store: rebuilding.clone(),
                    ..ports
                };
                let home = context(1);
                let foreign = context(2).compartment;
                holds_every_feature(&recorded);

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
                    let prompt = kernel(ports.clone())
                        .rebuild_prompt(request.id)
                        .expect("the prompt rebuilds");
                    assert!(
                        prompt.bytes() == whole,
                        "the rebuilt bytes equal the composed prompt"
                    );
                    assert_eq!(prompt.breakpoint_offsets(), offsets);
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

                let refused = |id| match kernel(ports.clone()).rebuild_prompt(id) {
                    Err(KernelError::Trace(error)) => error,
                    other => panic!("a trace refusal was expected, got {other:?}"),
                };
                assert_eq!(refused(recorded.wrong_hash), TraceError::PromptHashMismatch);
                let never =
                    TraceId::mint(Timestamp::from_millis(1), u128::MAX).expect("time 1 has ids");
                assert_eq!(refused(never), TraceError::UnknownTrace);
                assert_eq!(refused(recorded.output), TraceError::NotARequest);
                assert_eq!(refused(recorded.pointer), TraceError::NotARequest);
                assert_eq!(refused(recorded.pointer_request), TraceError::NotARequest);
                assert_eq!(refused(recorded.no_manifest), TraceError::MissingManifest);
                for (id, error) in &recorded.forged {
                    assert_eq!(&refused(*id), error, "the rebuild reads one compartment");
                }
                assert_eq!(rebuilding.puts(), vec![], "a rebuild puts no blob");

                // Each recorded entry holds the context it was recorded with.
                for (id, label) in [
                    (recorded.output, TraceLabel::Output),
                    (recorded.requests[0].id, TraceLabel::Request),
                ] {
                    let row = ports.record_store.get(&Key::TraceEntry(id));
                    let Some(Record::TraceEntry(entry)) =
                        row.expect("the store reads").map(|row| row.into_record())
                    else {
                        panic!("the entry is stored");
                    };
                    assert_eq!(entry.id, id);
                    assert_eq!(entry.kind, label.kind());
                    assert_eq!(
                        (entry.task, entry.run, entry.cost),
                        (home.task, home.run, home.cost)
                    );
                    assert_eq!(
                        (entry.scope, entry.compartment),
                        (home.scope, home.compartment)
                    );
                    assert_eq!(entry.model_version, home.model_version);
                    assert_eq!(entry.instruction_version, home.instruction_version);
                }

                // The puts: the distinct byte strings of each compartment, and one manifest for each request.
                let mut manifests = BTreeSet::new();
                let ids = recorded
                    .requests
                    .iter()
                    .map(|request| (request.id, request.parts))
                    .chain(recorded.forged.iter().map(|(id, _)| (*id, 3)));
                for (id, parts) in ids.chain([(recorded.wrong_hash, 2)]) {
                    let entry = ports
                        .record_store
                        .get(&Key::TraceEntry(id))
                        .expect("the store reads");
                    let Some(Record::TraceEntry(entry)) = entry.map(|row| row.into_record()) else {
                        panic!("the request's entry is stored");
                    };
                    assert_eq!(entry.kind, TraceLabel::Request.kind());
                    let PayloadRef::Stored(hash) = entry.payload_ref else {
                        panic!("a request's payload is a stored manifest");
                    };
                    let bytes = ports
                        .blob_store
                        .get(home.compartment, &hash)
                        .expect("the blob store reads")
                        .expect("the manifest is stored");
                    assert!(
                        bytes.len() <= 160 + 34 * parts,
                        "the manifest stays within its bound"
                    );
                    assert!(
                        manifests.insert((home.compartment, hash)),
                        "each request has its own manifest"
                    );
                }
                let made: BTreeSet<(CompartmentId, ContentHash)> = recorded
                    .made
                    .iter()
                    .flat_map(|(&compartment, made)| {
                        made.iter()
                            .map(move |bytes| (compartment, ContentHash::of(bytes)))
                    })
                    .collect();
                assert!(made.is_disjoint(&manifests));
                let puts: BTreeSet<_> = recorded.puts.iter().copied().collect();
                let expected: BTreeSet<_> = made.union(&manifests).copied().collect();
                assert!(
                    puts == expected,
                    "the puts are the distinct payloads and the manifests"
                );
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
