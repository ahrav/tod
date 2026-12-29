//! Controls of the port suites. Each module holds a wrong adapter, which is the port's in-memory adapter with
//! one rule broken, and one case that runs the port's suite over it and passes where the suite panics with that
//! rule's message. The cases stand under `conformance::<port>::`, the filter by which the ports are graded.
//! Each case is a plain test that catches the suite's panic in `refuses`, because the grader counts a case by
//! its `ok` result line. The cases under `controls::`, outside that filter, hold the helper `refuses` to its two
//! failure messages.

#[path = "support/retrieval_set.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the loader")]
mod retrieval_set;

mod conformance {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// `refuses` runs `suite`, which runs a port's suite over a wrong adapter, and returns where the suite
    /// panics with a message that holds `rule` whole. It fails at one line where the suite returns, and at
    /// another where the suite panics with another message.
    pub(super) fn refuses(rule: &str, suite: impl FnOnce()) {
        let payload = match catch_unwind(AssertUnwindSafe(suite)) {
            Ok(()) => panic!("the suite returned without a panic; the control expects: {rule}"),
            Err(payload) => payload,
        };
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        assert!(
            message.contains(rule),
            "the suite panicked with another message: {message:?}; the control expects: {rule}"
        );
    }

    mod blob_store {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore, conformance};
        use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

        struct OneCompartment {
            inner: InMemoryBlobStore,
            compartment: CompartmentId,
        }

        impl BlobStore for OneCompartment {
            fn put(&self, _: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
                self.inner.put(self.compartment, bytes)
            }

            fn get(
                &self,
                _: CompartmentId,
                hash: &ContentHash,
            ) -> Result<Option<Vec<u8>>, PortError> {
                self.inner.get(self.compartment, hash)
            }
        }

        #[test]
        fn suite_refuses_one_compartment_for_every_blob() {
            let scope =
                ScopeId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range");
            let store = OneCompartment {
                inner: InMemoryBlobStore::new(),
                compartment: CompartmentId::of(scope),
            };
            let rule = "a hash put in one compartment is absent from another";
            refuses(rule, || conformance(&store, 1));
        }

        struct LongerAtTheBound {
            inner: InMemoryBlobStore,
            /// `get_within` reports a `Within` blob as `Longer` when its length is exactly `under` bytes below `bound`.
            under: u64,
        }

        impl BlobStore for LongerAtTheBound {
            fn put(
                &self,
                compartment: CompartmentId,
                bytes: &[u8],
            ) -> Result<ContentHash, PortError> {
                self.inner.put(compartment, bytes)
            }

            fn get(
                &self,
                compartment: CompartmentId,
                hash: &ContentHash,
            ) -> Result<Option<Vec<u8>>, PortError> {
                self.inner.get(compartment, hash)
            }

            fn get_within(
                &self,
                compartment: CompartmentId,
                hash: &ContentHash,
                bound: u64,
            ) -> Result<BoundedBlob, PortError> {
                Ok(match self.inner.get_within(compartment, hash, bound)? {
                    BoundedBlob::Within(bytes) if bytes.len() as u64 + self.under == bound => {
                        BoundedBlob::Longer(bytes.len() as u64)
                    }
                    answer => answer,
                })
            }
        }

        #[test]
        fn suite_refuses_a_blob_of_exactly_the_bound_read_as_longer() {
            let store = LongerAtTheBound {
                inner: InMemoryBlobStore::new(),
                under: 0,
            };
            let rule = "a read within the blob's length or more answers its bytes";
            refuses(rule, || conformance(&store, 1));
        }

        #[test]
        fn suite_refuses_a_blob_one_byte_under_the_bound_read_as_longer() {
            let store = LongerAtTheBound {
                inner: InMemoryBlobStore::new(),
                under: 1,
            };
            let rule = "a read within the blob's length or more answers its bytes";
            refuses(rule, || conformance(&store, 1));
        }
    }

    mod clock {
        use std::sync::atomic::{AtomicU64, Ordering};

        use super::refuses;
        use tod_core::ports::clock::{Clock, InMemoryClock, conformance};
        use tod_core::records::Timestamp;

        struct GoesBack {
            inner: InMemoryClock,
            readings: AtomicU64,
        }

        impl Clock for GoesBack {
            fn now(&self) -> Timestamp {
                let back = self.readings.fetch_add(1, Ordering::Relaxed);
                Timestamp::from_millis(self.inner.now().as_millis() - back)
            }
        }

        #[test]
        fn suite_refuses_readings_that_go_back() {
            let clock = GoesBack {
                inner: InMemoryClock::new(Timestamp::from_millis(1_000)),
                readings: AtomicU64::new(0),
            };
            refuses("two readings do not go back", || conformance(&clock));
        }
    }

    mod connector {
        use super::refuses;
        use tod_core::ports::connector::{
            Answer, Connector, Cover, Freshness, InMemoryConnector, Read, Revision, Stage, Window,
            conformance,
        };
        use tod_core::records::{ConnectorName, Timestamp};
        use tod_core::retention::Content;

        struct Wrong<F> {
            inner: InMemoryConnector,
            wrong: F,
        }

        impl<F: Fn(&InMemoryConnector, &Read) -> Answer + Send + Sync> Connector for Wrong<F> {
            fn read(&self, read: &Read) -> Answer {
                (self.wrong)(&self.inner, read)
            }
        }

        fn suite_over(
            rule: &str,
            wrong: impl Fn(&InMemoryConnector, &Read) -> Answer + Send + Sync,
        ) {
            let inner = InMemoryConnector::new(ConnectorName::new("wrong").expect("a label"));
            let connector = Wrong { inner, wrong };
            let stage = |stage| match stage {
                Stage::Point {
                    resource,
                    at,
                    bytes,
                } => connector.inner.hold(resource, at, bytes),
                Stage::Clock(at) => connector.inner.set_clock(at),
                Stage::Fault(fault) => connector.inner.fail(fault),
            };
            refuses(rule, || conformance(&connector, &stage, 1));
        }

        fn restated(answer: &Answer, freshness: Freshness) -> Answer {
            let (reference, observed) = (answer.reference().clone(), answer.observed());
            let (window, revision) = (answer.window(), answer.revision().cloned());
            let content = answer
                .content()
                .cloned()
                .expect("a whole or a part holds a content");
            Answer::whole(reference, observed, freshness, window, revision, content)
        }

        fn empty(answer: &Answer, read: &Read) -> Answer {
            let (reference, observed) = (answer.reference().clone(), answer.observed());
            let content = Content::new(Vec::new());
            Answer::whole(
                reference,
                observed,
                Freshness::Unstated,
                read.window,
                None,
                content,
            )
        }

        #[test]
        fn suite_refuses_an_empty_result_given_as_an_outage() {
            let rule = "a window that holds nothing reads whole with content of no byte";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                let nothing = answer.content().is_some_and(Content::is_empty);
                let (reference, observed) = (answer.reference().clone(), answer.observed());
                if nothing {
                    Answer::unavailable(reference, observed)
                } else {
                    answer
                }
            });
        }

        #[test]
        fn suite_refuses_a_window_ignored() {
            let rule = "a read of a window states the window asked";
            suite_over(rule, |inner, read| {
                inner.read(&Read {
                    resource: read.resource.clone(),
                    window: None,
                })
            });
        }

        #[test]
        fn suite_refuses_a_part_given_as_whole() {
            let rule = "a source in part answers part with a stated window inside the one asked";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                match answer.cover() {
                    Cover::Part(freshness) => restated(&answer, freshness),
                    Cover::Whole(_) | Cover::Denied | Cover::Unavailable => answer,
                }
            });
        }

        #[test]
        fn suite_refuses_a_part_that_holds_points_outside_its_window() {
            let rule = "a part holds the points inside its stated window alone";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                let freshness = match answer.cover() {
                    Cover::Part(freshness) => freshness,
                    Cover::Whole(_) | Cover::Denied | Cover::Unavailable => return answer,
                };
                let every = inner.read(&Read {
                    resource: read.resource.clone(),
                    window: None,
                });
                let content = every.content().cloned().expect("a part holds a content");
                let (reference, observed) = (answer.reference().clone(), answer.observed());
                let (window, revision) = (answer.window(), answer.revision().cloned());
                Answer::part(reference, observed, freshness, window, revision, content)
            });
        }

        #[test]
        fn suite_refuses_a_part_that_holds_the_point_at_its_windows_end() {
            let rule = "a part holds the points inside its stated window alone";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                let freshness = match answer.cover() {
                    Cover::Part(freshness) => freshness,
                    Cover::Whole(_) | Cover::Denied | Cover::Unavailable => return answer,
                };
                let asked = read.window.expect("the suite reads a part of a window");
                let (from, to) = (asked.from().as_millis(), asked.to().as_millis());
                let window = |to| Window::new(asked.from(), Timestamp::from_millis(to));
                // Under `Fault::InPart`, `asked` covers the first half of the window passed to `inner.read`.
                let every_asked = inner.read(&Read {
                    resource: read.resource.clone(),
                    window: window(to + (to - from)),
                });
                let content = every_asked.content().cloned();
                let content = content.expect("a part holds a content");
                let (reference, observed) = (answer.reference().clone(), answer.observed());
                let (stated, revision) = (window(to - 1), answer.revision().cloned());
                Answer::part(reference, observed, freshness, stated, revision, content)
            });
        }

        #[test]
        fn suite_refuses_a_lag_left_unstated() {
            let rule = "a stated lag answers whole and behind";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                let behind = answer.cover() == Cover::Whole(Freshness::Behind);
                if behind {
                    restated(&answer, Freshness::Unstated)
                } else {
                    answer
                }
            });
        }

        #[test]
        fn suite_refuses_a_denial_given_as_empty() {
            let rule = "a denied read answers denied with no window, revision or content, under the reference asked and the time staged";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                if answer.cover() == Cover::Denied {
                    empty(&answer, read)
                } else {
                    answer
                }
            });
        }

        #[test]
        fn suite_refuses_an_outage_given_as_empty() {
            let rule = "an outage answers unavailable with no window, revision or content, under the reference asked and the time staged";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                if answer.cover() == Cover::Unavailable {
                    empty(&answer, read)
                } else {
                    answer
                }
            });
        }

        #[test]
        fn suite_refuses_an_empty_whole_answer_without_its_window() {
            let rule = "a window that holds nothing reads whole with content of no byte";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                let nothing = answer.content().is_some_and(Content::is_empty);
                match answer.cover() {
                    Cover::Whole(freshness) if nothing => {
                        let (reference, observed) = (answer.reference().clone(), answer.observed());
                        let (revision, content) =
                            (answer.revision().cloned(), Content::new(Vec::new()));
                        Answer::whole(reference, observed, freshness, None, revision, content)
                    }
                    Cover::Whole(_) | Cover::Part(_) | Cover::Denied | Cover::Unavailable => answer,
                }
            });
        }

        #[test]
        fn suite_refuses_a_read_one_millisecond_past_the_window_asked() {
            let rule = "a read of a window holds the points inside it alone, in time order";
            suite_over(rule, |inner, read| {
                let Some(asked) = read.window else {
                    return inner.read(read);
                };
                let to = Timestamp::from_millis(asked.to().as_millis() + 1);
                let (resource, window) = (read.resource.clone(), Window::new(asked.from(), to));
                let answer = inner.read(&Read { resource, window });
                match answer.cover() {
                    Cover::Whole(freshness) => {
                        let (reference, observed) = (answer.reference().clone(), answer.observed());
                        let (window, revision) = (Some(asked), answer.revision().cloned());
                        let content = answer.content().cloned().expect("a whole holds a content");
                        Answer::whole(reference, observed, freshness, window, revision, content)
                    }
                    Cover::Part(_) | Cover::Denied | Cover::Unavailable => answer,
                }
            });
        }

        #[test]
        fn suite_refuses_a_part_that_states_a_window_outside_the_one_asked() {
            let rule = "a source in part answers part with a stated window inside the one asked";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                match answer.cover() {
                    Cover::Part(freshness) => {
                        let stated = answer.window().expect("a part of a window states a window");
                        let from = Timestamp::from_millis(stated.from().as_millis() - 1);
                        let (reference, observed) = (answer.reference().clone(), answer.observed());
                        let (window, revision) =
                            (Window::new(from, stated.to()), answer.revision().cloned());
                        let content = answer.content().cloned().expect("a part holds a content");
                        Answer::part(reference, observed, freshness, window, revision, content)
                    }
                    Cover::Whole(_) | Cover::Denied | Cover::Unavailable => answer,
                }
            });
        }

        #[test]
        fn suite_refuses_a_revision_that_holds_the_token() {
            let rule = "no reference and no stated revision holds the suite's token";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                match answer.cover() {
                    Cover::Whole(freshness) => {
                        let (reference, observed) = (answer.reference().clone(), answer.observed());
                        let (window, revision) = (answer.window(), Revision::new("canary:1z").ok());
                        let content = answer.content().cloned().expect("a whole holds a content");
                        Answer::whole(reference, observed, freshness, window, revision, content)
                    }
                    Cover::Part(_) | Cover::Denied | Cover::Unavailable => answer,
                }
            });
        }

        #[test]
        fn suite_refuses_a_held_resource_read_as_empty() {
            let rule = "a held resource reads back whole with its content under the reference asked and the time staged";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                if read.window.is_none() {
                    empty(&answer, read)
                } else {
                    answer
                }
            });
        }

        #[test]
        fn suite_refuses_a_lag_that_ignores_the_window() {
            let rule = "a stated lag holds the state before the last hold";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                if answer.cover() == Cover::Whole(Freshness::Behind) {
                    let resource = read.resource.clone();
                    inner.read(&Read {
                        resource,
                        window: None,
                    })
                } else {
                    answer
                }
            });
        }

        #[test]
        fn suite_refuses_a_part_stated_at_time_0() {
            let rule = "every answer states the reference asked and the time staged";
            suite_over(rule, |inner, read| {
                let answer = inner.read(read);
                match answer.cover() {
                    Cover::Part(freshness) => {
                        let (reference, observed) =
                            (answer.reference().clone(), Timestamp::from_millis(0));
                        let (window, revision) = (answer.window(), answer.revision().cloned());
                        let content = answer.content().cloned().expect("a part holds a content");
                        Answer::part(reference, observed, freshness, window, revision, content)
                    }
                    Cover::Whole(_) | Cover::Denied | Cover::Unavailable => answer,
                }
            });
        }
    }

    mod entropy {
        use std::sync::{Mutex, PoisonError};

        use super::refuses;
        use tod_core::ports::entropy::{Entropy, InMemoryEntropy, conformance};

        struct Twice {
            inner: InMemoryEntropy,
            held: Mutex<Option<u128>>,
        }

        impl Entropy for Twice {
            fn next_u128(&self) -> u128 {
                let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(draw) = held.take() {
                    return draw;
                }
                let draw = self.inner.next_u128();
                *held = Some(draw);
                draw
            }
        }

        #[test]
        fn suite_refuses_a_draw_given_twice() {
            let entropy = Twice {
                inner: InMemoryEntropy::new(7),
                held: Mutex::new(None),
            };
            let rule = "the draws of one sequence differ";
            refuses(rule, || conformance(&entropy, None));
        }
    }

    mod failure_bundles {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::failure_bundles::{
            BundleKey, FailureBundle, FailureBundles, InMemoryFailureBundles, conformance,
        };
        use tod_core::records::Locator;

        struct ShortBundle {
            inner: InMemoryFailureBundles,
            short: FailureBundle,
        }

        impl FailureBundles for ShortBundle {
            fn bundle(&self, key: &BundleKey) -> Result<Option<FailureBundle>, PortError> {
                Ok(self.inner.bundle(key)?.map(|_| self.short.clone()))
            }
        }

        #[test]
        fn suite_refuses_a_bundle_without_its_last_artifact() {
            let artifacts = ["artifacts/run-7/trace", "artifacts/run-7/log"]
                .map(|path| Locator::new(path).expect("a valid locator"));
            let bundle = |artifacts: &[Locator]| {
                let (build, invariant) = ("build-7".to_owned(), "i2".to_owned());
                let key = BundleKey::new("bundle-1");
                FailureBundle::new(key, build, 63, invariant, artifacts.to_vec())
            };
            let (whole, short) = (bundle(&artifacts), bundle(&artifacts[..1]));
            let inner = InMemoryFailureBundles::default();
            inner.prepare(whole.clone());
            let bundles = ShortBundle { inner, short };
            let unknown = BundleKey::new("bundle-2");
            let rule = "a prepared bundle reads back whole";
            refuses(rule, || conformance(&bundles, &whole, &unknown));
        }
    }

    mod intake {
        use super::refuses;
        use std::collections::BTreeMap;
        use std::sync::Mutex;
        use tod_core::port_error::PortError;
        use tod_core::ports::intake::{Arrival, Batch, InMemoryIntake, Intake, conformance};
        use tod_core::records::{Position, SourceId};

        struct KeepsNoAck(InMemoryIntake);

        impl Intake for KeepsNoAck {
            fn read(
                &self,
                source: &SourceId,
                after: Position,
                max: usize,
            ) -> Result<Batch, PortError> {
                self.0.read(source, after, max)
            }

            fn ack(&self, _: &SourceId, _: Position) -> Result<(), PortError> {
                Ok(())
            }

            fn last(&self, source: &SourceId) -> Result<Position, PortError> {
                self.0.last(source)
            }
        }

        #[test]
        fn suite_refuses_an_ack_that_keeps_nothing() {
            let intake = KeepsNoAck(InMemoryIntake::new());
            let push = |source: &SourceId, arrival: Arrival| {
                intake.0.push(source, arrival);
            };
            let rule = "an acknowledged delivery is not returned again";
            refuses(rule, || conformance(&intake, &push, 1));
        }

        type Answer = fn(&InMemoryIntake, &SourceId, Position) -> Position;

        struct WrongLast(InMemoryIntake, Answer);

        impl Intake for WrongLast {
            fn read(
                &self,
                source: &SourceId,
                after: Position,
                max: usize,
            ) -> Result<Batch, PortError> {
                self.0.read(source, after, max)
            }

            fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
                self.0.ack(source, through)
            }

            fn last(&self, source: &SourceId) -> Result<Position, PortError> {
                Ok((self.1)(&self.0, source, self.0.last(source)?))
            }
        }

        struct AnswersWhatWasRead(InMemoryIntake, Mutex<BTreeMap<SourceId, Position>>);

        impl Intake for AnswersWhatWasRead {
            fn read(
                &self,
                source: &SourceId,
                after: Position,
                max: usize,
            ) -> Result<Batch, PortError> {
                let batch = self.0.read(source, after, max)?;
                let mut read = self.1.lock().expect("a lock");
                let at = read.entry(source.clone()).or_insert(Position::START);
                *at = batch.position().max(*at);
                Ok(batch)
            }

            fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
                self.0.ack(source, through)
            }

            fn last(&self, source: &SourceId) -> Result<Position, PortError> {
                let read = self.1.lock().expect("a lock");
                Ok(read.get(source).copied().unwrap_or(Position::START))
            }
        }

        #[test]
        fn suite_refuses_a_last_that_departs_from_one_clause() {
            const FIFTH: Position = Position::new(5).expect("a valid position");
            fn above(at: Position) -> Position {
                Position::new(at.get() + 1).expect("a valid position")
            }
            fn main_source() -> SourceId {
                SourceId::new("conformance-1").expect("a valid source")
            }
            let wrong: [(&str, Answer); 8] = [
                (
                    "the last of a source with no delivery is where a read from the start stands",
                    |_, _, last| if last == Position::START { FIFTH } else { last },
                ),
                (
                    "the last of a source with no delivery is where a read from the start stands",
                    |inner, _, last| match last {
                        Position::START => inner.last(&main_source()).expect("last answers"),
                        nth => nth,
                    },
                ),
                (
                    "no read returns a position above the source's last",
                    |_, _, last| last.min(FIFTH),
                ),
                (
                    "the last of a source is its newest delivery's position",
                    |_, _, last| match last {
                        Position::START => last,
                        nth => above(nth),
                    },
                ),
                (
                    "an acknowledgement leaves the source's last",
                    |inner, source, last| match inner.acked(source) {
                        Position::START => last,
                        acked => acked,
                    },
                ),
                (
                    "the last of a source is a later push's position, acknowledged or not",
                    |inner, source, last| {
                        let unread = last > FIFTH && inner.acked(source) < last;
                        if unread { above(last) } else { last }
                    },
                ),
                (
                    "the last of a source is a later push's position, acknowledged or not",
                    |inner, source, last| match inner.acked(source) {
                        Position::START => last,
                        acked => last.max(above(acked)),
                    },
                ),
                (
                    "a push or an acknowledgement at one source leaves another's last",
                    |inner, _, last| last.max(inner.acked(&main_source())),
                ),
            ];
            for (rule, answer) in wrong {
                let intake = WrongLast(InMemoryIntake::new(), answer);
                let push = |source: &SourceId, arrival: Arrival| {
                    intake.0.push(source, arrival);
                };
                refuses(rule, || conformance(&intake, &push, 1));
            }
            let intake = AnswersWhatWasRead(InMemoryIntake::new(), Mutex::default());
            let push = |source: &SourceId, arrival: Arrival| {
                intake.0.push(source, arrival);
            };
            let rule = "the last of a source is its newest delivery's position";
            refuses(rule, || conformance(&intake, &push, 1));
        }
    }

    mod memory {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::memory::{InMemoryMemory, Memory, conformance};
        use tod_core::records::{Claim, CompartmentId, SubjectId};

        struct RecallsOne(InMemoryMemory);

        impl Memory for RecallsOne {
            fn remember(&self, claim: &Claim) -> Result<(), PortError> {
                self.0.remember(claim)
            }

            fn recall(
                &self,
                compartment: CompartmentId,
                subject: SubjectId,
            ) -> Result<Vec<Claim>, PortError> {
                let mut claims = self.0.recall(compartment, subject)?;
                claims.truncate(1);
                Ok(claims)
            }
        }

        #[test]
        fn suite_refuses_a_recall_of_one_claim() {
            let memory = RecallsOne(InMemoryMemory::default());
            let rule = "the remembered claims are recalled for their subject in their compartment";
            refuses(rule, || conformance(&memory, 1));
        }
    }

    mod retrieval {
        use std::collections::{BTreeMap, BTreeSet};
        use std::sync::{Arc, Mutex, PoisonError};

        use tod_core::identity::WorkspaceId;
        use tod_core::ports::retrieval::fixture::{Case, Deadline, Expect, Step};
        use tod_core::ports::retrieval::{
            BindAnswer, BindRequest, Binding, BindingId, Cover, Entry, FindAnswer, FindRequest,
            Found, Freshness, InMemoryRetrieval, MemoryKey, Offer, ReadAnswer, ReadRequest, Reply,
            Retrieval, Revision, Rule, Served, SourceName, Staging, VERSION, conformance,
        };

        use super::refuses;
        use crate::retrieval_set::{
            Bindings, FILES, Scripted, Staged, lay, load, only, parse, texts,
        };

        pub(super) struct Inner {
            pub(super) provider: Arc<InMemoryRetrieval>,
            staged: Staged,
            bindings: Bindings,
        }

        impl Inner {
            fn new(provider: Arc<InMemoryRetrieval>, staged: Staged) -> Self {
                let bindings = Bindings::default();
                Self {
                    provider,
                    staged,
                    bindings,
                }
            }

            fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
                self.bindings.bind(&*self.provider, request)
            }

            fn binding(&self, id: &BindingId) -> Option<Binding> {
                self.bindings.get(id)
            }

            fn records(
                &self,
                binding: &Binding,
                source: &SourceName,
                key: Option<&MemoryKey>,
            ) -> Vec<(Entry, Revision)> {
                let staged = self.staged.lock().unwrap_or_else(PoisonError::into_inner);
                let located = |entry: &Entry| {
                    entry.workspace == binding.identity().workspace()
                        && entry.source == *source
                        && key.is_none_or(|key| entry.key == *key)
                };
                let recorded = staged.iter().filter_map(|(staging, revision)| {
                    Some((recorded(staging)?, revision.clone()?))
                });
                recorded
                    .filter(|(entry, _)| located(entry))
                    .map(|(entry, revision)| (entry.clone(), revision))
                    .collect()
            }
        }

        fn recorded(staging: &Staging) -> Option<&Entry> {
            match staging {
                Staging::Record(entry) => Some(entry),
                Staging::Delete(..)
                | Staging::Hide(..)
                | Staging::TakeSource(..)
                | Staging::Available(_) => None,
                Staging::Restart
                | Staging::Fault(..)
                | Staging::HoldReply
                | Staging::ClearFaults => None,
            }
        }

        pub(super) type FindRule = fn(&Inner, &Binding, &FindRequest, FindAnswer) -> FindAnswer;

        type ReadRule = fn(&Inner, &Binding, &ReadRequest, ReadAnswer) -> ReadAnswer;

        struct Wrong {
            inner: Inner,
            find: FindRule,
            read: ReadRule,
        }

        impl Retrieval for Wrong {
            fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
                self.inner.bind(request)
            }

            fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
                let reply = self.inner.provider.find(request);
                let Some(binding) = self.inner.binding(&request.binding) else {
                    return reply;
                };
                match reply
                    .clone()
                    .accept(&request.call, request.call.deadline, &binding)
                {
                    Ok(answer) => {
                        let answer = (self.find)(&self.inner, &binding, request, answer);
                        Reply::served(request.call.id, request.binding.clone(), VERSION, answer)
                    }
                    Err(_) => reply,
                }
            }

            fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
                let reply = self.inner.provider.read(request);
                let Some(binding) = self.inner.binding(&request.binding) else {
                    return reply;
                };
                match reply
                    .clone()
                    .accept(&request.call, request.call.deadline, &binding)
                {
                    Ok(answer) => {
                        let answer = (self.read)(&self.inner, &binding, request, answer);
                        Reply::served(request.call.id, request.binding.clone(), VERSION, answer)
                    }
                    Err(_) => reply,
                }
            }
        }

        pub(super) fn wrong(find: FindRule, read: ReadRule) -> Scripted {
            Scripted::wrapped(|provider, staged| {
                Arc::new(Wrong {
                    inner: Inner::new(provider, staged),
                    find,
                    read,
                })
            })
        }

        pub(super) fn finds(
            _: &Inner,
            _: &Binding,
            _: &FindRequest,
            answer: FindAnswer,
        ) -> FindAnswer {
            answer
        }

        pub(super) fn reads(
            _: &Inner,
            _: &Binding,
            _: &ReadRequest,
            answer: ReadAnswer,
        ) -> ReadAnswer {
            answer
        }

        pub(super) fn row(rule: Rule, row: &str) -> String {
            format!("{}: {row}", rule.sentence())
        }

        fn part_as_whole(
            _: &Inner,
            _: &Binding,
            _: &FindRequest,
            answer: FindAnswer,
        ) -> FindAnswer {
            match answer {
                FindAnswer::Found(mut found) => {
                    for cover in found.covers.values_mut() {
                        *cover = match cover.clone() {
                            Cover::Whole(freshness) | Cover::Part(freshness) => {
                                Cover::Whole(freshness)
                            }
                            other @ (Cover::Denied | Cover::Unavailable) => other,
                        };
                    }
                    FindAnswer::Found(found)
                }
                other @ (FindAnswer::Unavailable | FindAnswer::Ended | FindAnswer::Rejected) => {
                    other
                }
            }
        }

        fn hidden_displaces(
            inner: &Inner,
            binding: &Binding,
            request: &FindRequest,
            answer: FindAnswer,
        ) -> FindAnswer {
            let principal = binding.identity().principal();
            let query = request.query.as_str().as_bytes();
            let matching = |entry: &Entry| {
                entry
                    .content
                    .as_bytes()
                    .windows(query.len())
                    .any(|w| w == query)
            };
            let hidden = request
                .sources
                .iter()
                .flat_map(|source| inner.records(binding, source, None));
            let hidden = hidden
                .filter(|(entry, _)| !entry.readers.contains(&principal) && matching(entry))
                .count();
            match answer {
                FindAnswer::Found(mut found) => {
                    let limit = request.limit.get();
                    if found.hits.len() + hidden > limit {
                        found.hits.truncate(limit.saturating_sub(hidden));
                        found.more = true;
                    }
                    FindAnswer::Found(found)
                }
                other @ (FindAnswer::Unavailable | FindAnswer::Ended | FindAnswer::Rejected) => {
                    other
                }
            }
        }

        fn hidden_denied(
            inner: &Inner,
            binding: &Binding,
            request: &ReadRequest,
            answer: ReadAnswer,
        ) -> ReadAnswer {
            let recorded = !inner
                .records(binding, &request.source, Some(&request.key))
                .is_empty();
            if recorded && answer == ReadAnswer::Missing {
                ReadAnswer::Denied
            } else {
                answer
            }
        }

        fn expected_served(
            inner: &Inner,
            binding: &Binding,
            request: &ReadRequest,
            answer: ReadAnswer,
        ) -> ReadAnswer {
            let kept = inner.records(binding, &request.source, Some(&request.key));
            let kept = kept
                .into_iter()
                .find(|(_, revision)| *revision == request.expected);
            match (answer, kept) {
                (ReadAnswer::Changed(_), Some((entry, revision))) => ReadAnswer::Content(Served {
                    content: entry.content,
                    revision,
                    provenance: entry.provenance,
                    freshness: Freshness::Unstated,
                }),
                (answer, _) => answer,
            }
        }

        fn outage_empty(
            _: &Inner,
            _: &Binding,
            request: &FindRequest,
            answer: FindAnswer,
        ) -> FindAnswer {
            if answer != FindAnswer::Unavailable {
                return answer;
            }
            let tod = (!request.candidates.is_empty()).then(SourceName::tod);
            let asked = tod.into_iter().chain(request.sources.iter().cloned());
            let covers = asked
                .map(|source| (source, Cover::Whole(Freshness::Unstated)))
                .collect();
            FindAnswer::Found(Found {
                hits: Vec::new(),
                more: false,
                covers,
            })
        }

        fn behind_its_find(
            inner: &Inner,
            binding: &Binding,
            request: &ReadRequest,
            answer: ReadAnswer,
        ) -> ReadAnswer {
            let kept = inner.records(binding, &request.source, Some(&request.key));
            let previous = kept.len().checked_sub(2).map(|place| kept[place].1.clone());
            match (answer, previous) {
                (ReadAnswer::Content(_), Some(previous)) => ReadAnswer::Changed(previous),
                (answer, _) => answer,
            }
        }

        fn every_workspace(
            provider: &InMemoryRetrieval,
            staging: &Staging,
            staged: &[(Staging, Option<Revision>)],
        ) -> Option<Revision> {
            if let Some(entry) = recorded(staging) {
                let seen = staged
                    .iter()
                    .filter_map(|(staged, _)| recorded(staged))
                    .map(|entry| entry.workspace);
                let others: BTreeSet<WorkspaceId> = seen
                    .filter(|workspace| *workspace != entry.workspace)
                    .collect();
                for workspace in others {
                    provider.record(Entry {
                        workspace,
                        ..entry.clone()
                    });
                }
            }
            lay(provider, staging, staged)
        }

        struct SessionKeyed {
            inner: Inner,
            scopes: Mutex<(BTreeMap<BindingId, String>, BTreeMap<String, BindingId>)>,
        }

        impl SessionKeyed {
            fn named(&self, made: &BindingId) -> Option<Binding> {
                let scopes = self.scopes.lock().unwrap_or_else(PoisonError::into_inner);
                let held = scopes.0.get(made).and_then(|scope| scopes.1.get(scope));
                held.and_then(|held| self.inner.binding(held))
            }
        }

        impl Retrieval for SessionKeyed {
            fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
                let reply = self.inner.bind(request);
                let Ok(BindAnswer::Bound(offer)) =
                    reply.clone().accept(&request.call, request.call.deadline)
                else {
                    return reply;
                };
                let held = request
                    .take(offer)
                    .expect("the provider's binding stands within its request");
                let session = request
                    .session
                    .as_ref()
                    .map_or("", |session| session.as_str());
                let scope = format!("{}-{session}", request.identity.workspace().scope());
                let mut scopes = self.scopes.lock().unwrap_or_else(PoisonError::into_inner);
                let made = BindingId::new(&format!("s-{}", scopes.0.len() + 1))
                    .expect("an id inside its bound");
                scopes.0.insert(made.clone(), scope.clone());
                scopes.1.insert(scope, held.id().clone());
                let (sources, operations) = (held.sources(), held.operations());
                let rebuilt = Offer::new(
                    request,
                    made,
                    held.version(),
                    sources,
                    operations,
                    held.ends(),
                );
                Reply::bind(
                    request.call.id,
                    BindAnswer::Bound(rebuilt.expect("an offered version")),
                )
            }

            fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
                let Some(held) = self.named(&request.binding) else {
                    return self.inner.provider.find(request);
                };
                let forwarded = FindRequest {
                    binding: held.id().clone(),
                    ..request.clone()
                };
                let reply = self.inner.provider.find(&forwarded);
                match reply
                    .clone()
                    .accept(&request.call, request.call.deadline, &held)
                {
                    Ok(answer) => {
                        Reply::served(request.call.id, request.binding.clone(), VERSION, answer)
                    }
                    Err(_) => reply,
                }
            }

            fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
                let Some(held) = self.named(&request.binding) else {
                    return self.inner.provider.read(request);
                };
                let forwarded = ReadRequest {
                    binding: held.id().clone(),
                    ..request.clone()
                };
                let reply = self.inner.provider.read(&forwarded);
                match reply
                    .clone()
                    .accept(&request.call, request.call.deadline, &held)
                {
                    Ok(answer) => {
                        Reply::served(request.call.id, request.binding.clone(), VERSION, answer)
                    }
                    Err(_) => reply,
                }
            }
        }

        #[test]
        fn suite_refuses_a_part_handed_on_as_the_whole() {
            let set = only(FILES[1], None);
            let factory = wrong(part_as_whole, reads);
            refuses(
                &row(
                    Rule::PartIsNotWhole,
                    "cases/outcomes.json find-source-in-part f2",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn each_row_of_the_contracts_rule_table_gives_its_rules_sentence() {
            let contract = crate::retrieval_set::directory().join("README.md");
            let contract = std::fs::read_to_string(contract).expect("the contract reads");
            let head = "| Rule word | Sentence |\n|---|---|\n";
            let (_, table) = contract.split_once(head).expect("a table of the rules");
            let mut seen = BTreeSet::new();
            for line in table.lines().take_while(|line| line.starts_with('|')) {
                let row = line.strip_prefix("| `");
                let row = row.and_then(|row| row.strip_suffix(" |")?.split_once("` | "));
                let (word, sentence) = row.expect("a row holds a word and a sentence");
                let rule: Rule = serde_json::from_value(word.into()).expect(word);
                assert_eq!(rule.sentence(), sentence, "{word}");
                assert!(seen.insert(rule), "{word} has one row");
            }
            assert_eq!(seen.len(), 24, "the table names 24 rules");
        }

        #[test]
        fn suite_states_the_broken_rules_sentence_in_its_refusal() {
            let set = only(FILES[1], Some("find-source-in-part"));
            let factory = wrong(part_as_whole, reads);
            refuses(
                "a part is never handed on as the whole: cases/outcomes.json find-source-in-part f2",
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_a_view_that_holds_a_fixtures_token() {
            const TOKEN: &str = "vexaqu7z";
            fn token() -> tod_core::ports::retrieval::View {
                tod_core::ports::retrieval::View::new(TOKEN).expect("a view")
            }
            let find: FindRule = |_, _, _, mut answer| {
                if let FindAnswer::Found(found) = &mut answer {
                    for cover in found.covers.values_mut() {
                        if let Cover::Whole(Freshness::Behind(view)) = cover {
                            *view = token();
                        } else if let Cover::Part(freshness) = cover {
                            *freshness = Freshness::Current(token());
                        }
                    }
                }
                answer
            };
            let read: ReadRule = |_, _, _, mut answer| {
                if let ReadAnswer::Content(served) = &mut answer {
                    served.freshness = match served.freshness {
                        Freshness::Behind(_) => Freshness::Behind(token()),
                        Freshness::Current(_) | Freshness::Unstated => Freshness::Current(token()),
                    };
                }
                answer
            };
            let rule = "no key, revision, view, source name or binding id holds a fixture's token";
            for (case, step) in [
                ("find-stated-lag", "f2"),
                ("find-source-in-part", "f2"),
                ("read-content-behind", "r1"),
                ("read-content", "r1"),
            ] {
                let set = only(FILES[1], Some(case));
                assert!(set.tokens().contains(TOKEN), "the set holds the token");
                refuses(&format!("{rule}: {} {case} {step}", FILES[1]), || {
                    drop(conformance(&wrong(find, read), &set))
                });
            }
        }

        #[test]
        fn suite_refuses_a_hidden_entry_that_displaces_a_visible_one() {
            let set = only(FILES[2], None);
            let factory = wrong(hidden_displaces, reads);
            refuses(
                &row(
                    Rule::HiddenChangesNothing,
                    "cases/hidden-match.json a-hidden-match-keeps-the-ranking f3",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_a_hidden_key_answered_denied() {
            let set = only(FILES[2], None);
            let factory = wrong(finds, hidden_denied);
            refuses(
                &row(
                    Rule::HiddenReadsAsAbsent,
                    "cases/hidden-match.json a-second-principal-learns-nothing r1",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_the_expected_revision_served_in_place_of_changed() {
            let set = only(FILES[3], None);
            let factory = wrong(finds, expected_served);
            refuses(
                &row(
                    Rule::ChangedCarriesTheRevision,
                    "cases/changed-revision.json with-path r2",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_an_outage_answered_as_an_empty_result() {
            let set = only(FILES[1], None);
            let factory = wrong(outage_empty, reads);
            refuses(
                &row(
                    Rule::OutageIsNotEmpty,
                    "cases/outcomes.json find-unavailable f2",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_entries_keyed_without_the_workspace() {
            let set = only(FILES[3], None);
            let mut factory = Scripted::new();
            factory.lay = every_workspace;
            refuses(
                &row(
                    Rule::WorkspacesApart,
                    "cases/changed-revision.json two-workspaces-one-key r1",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        pub(super) fn session_keyed() -> Scripted {
            Scripted::wrapped(|provider, staged| {
                let scopes = Mutex::default();
                Arc::new(SessionKeyed {
                    inner: Inner::new(provider, staged),
                    scopes,
                })
            })
        }

        #[test]
        fn suite_refuses_a_binding_scope_keyed_by_the_session_name() {
            let set = only(FILES[1], Some("two-principals-under-one-session"));
            let factory = session_keyed();
            refuses(
                &row(
                    Rule::ScopeOfItsOwn,
                    "cases/outcomes.json two-principals-under-one-session f2",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_a_read_served_behind_its_find() {
            let set = only(FILES[3], Some("read-behind-its-find"));
            let factory = wrong(finds, behind_its_find);
            refuses(
                &row(
                    Rule::ReadNotBehindItsFind,
                    "cases/changed-revision.json read-behind-its-find r1",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_a_call_step_that_lacks_its_rule_or_its_expectation() {
            let form = "a step holds one of stage, bind, find and read, with the keys of its kind";
            let plants: [Plant; 2] = [|step| step[0].rule = None, |step| step[0].expect = None];
            for (case, step, nth) in [
                ("bind-gives-a-binding", "b1", 0),
                ("find-hits", "f1", 1),
                ("read-content", "r1", 1),
            ] {
                for plant in plants {
                    let mut set = only(FILES[1], Some(case));
                    plant(&mut set.files[0].1.cases[0].steps[nth..]);
                    refuses(&format!("{case} {step}: {form}"), || {
                        drop(conformance(&Scripted::new(), &set))
                    });
                }
            }
        }

        type Plant = fn(&mut [Step]);

        #[test]
        fn fixture_refuses_format() {
            let committed = texts();
            let planted = |place: usize, unknown: bool| {
                let mut copy = committed.clone();
                let mut value: serde_json::Value =
                    serde_json::from_str(&copy[place].1).expect("a committed file reads");
                value["format"] = 2.into();
                if unknown {
                    value["shards"] = serde_json::Value::Array(Vec::new());
                }
                copy[place].1 = value.to_string();
                parse(&copy).expect_err(FILES[place])
            };
            for (place, name) in FILES.iter().enumerate() {
                let refused = planted(place, false);
                assert!(
                    refused.contains("the fixture's format is 1"),
                    "{name}: {refused}"
                );
            }
            let refused = planted(1, true);
            assert!(refused.contains("the fixture's format is 1"), "{refused}");
            let mut copy = committed.clone();
            let mut value: serde_json::Value =
                serde_json::from_str(&copy[2].1).expect("a committed file reads");
            value["contract"] = 2.into();
            copy[2].1 = value.to_string();
            let refused = parse(&copy).expect_err(FILES[2]);
            assert!(
                refused.contains("the fixture's contract version is 1"),
                "{refused}"
            );
            let twice =
                committed[0]
                    .1
                    .replacen("\"format\": 1,", "\"format\": 1, \"format\": 1,", 1);
            let mut copy = committed.clone();
            copy[0].1 = twice;
            assert!(
                parse(&copy).is_err(),
                "a file that states its format twice is refused"
            );
            assert!(parse(&committed).is_ok(), "the committed set loads");
            let mut copy = committed.clone();
            let mut value: serde_json::Value =
                serde_json::from_str(&copy[3].1).expect("a committed file reads");
            value["format"] = 2.into();
            let _contract = value
                .as_object_mut()
                .and_then(|file| file.remove("contract"));
            copy[3].1 = value.to_string();
            let refused = parse(&copy).expect_err(FILES[3]);
            assert!(refused.contains("the fixture's format is 1"), "{refused}");
            let doubled = committed[1]
                .1
                .replacen("\"format\": 1,", "\"format\": 2,", 1)
                .replacen("\"contract\": 1,", "\"contract\": 1, \"contract\": 1,", 1);
            let mut copy = committed.clone();
            copy[1].1 = doubled;
            let refused = parse(&copy).expect_err(FILES[1]);
            assert!(refused.contains("the fixture's format is 1"), "{refused}");
            let mut set = load();
            let case = set.files[0]
                .1
                .cases
                .iter_mut()
                .find(|case| case.id == "find-hits");
            let step = case.and_then(|case| case.steps.iter_mut().find(|step| step.id == "f1"));
            match step.and_then(|step| step.expect.as_mut()) {
                Some(Expect::Found(found)) => found.count = None,
                other => panic!("find-hits f1 is a found row: {other:?}"),
            }
            refuses(
                "cases/outcomes.json find-hits f1: a found row states its count unless a cover is part",
                || drop(conformance(&Scripted::new(), &set)),
            );
            let mut set = load();
            set.files[0].1.cases[1].steps[1].id = set.files[0].1.cases[1].steps[0].id.clone();
            refuses(
                "cases/outcomes.json bind-over-two-sources: the steps of a case have distinct ids",
                || drop(conformance(&Scripted::new(), &set)),
            );
            let mut set = load();
            let first = set.records.workspaces[0].id.clone();
            set.records.workspaces[1].id = format!("ffff{}", &first[4..]);
            refuses(
                "the workspaces and the principals of a set have distinct names",
                || drop(conformance(&Scripted::new(), &set)),
            );
            let scopes =
                "the workspaces and the principals of a set have distinct names and scope ids";
            let mut set = load();
            let harness = set.records.principals[1]
                .id
                .clone()
                .expect("a-harness-2 has an id");
            set.records.principals[3].id = Some(format!("ffff{}", &harness[4..]));
            refuses(scopes, || drop(conformance(&Scripted::new(), &set)));
            let mut set = load();
            let mut second = set.records.principals[0].clone();
            second.name = "a-user-3".to_owned();
            set.records.principals.push(second);
            refuses(scopes, || drop(conformance(&Scripted::new(), &set)));
            let mut set = load();
            let mut fourth = set.records.workspaces[0].clone();
            fourth.name = "c1".to_owned();
            fourth.id = format!("ffff{}", &fourth.id[4..]);
            set.records.workspaces.push(fourth);
            refuses(scopes, || drop(conformance(&Scripted::new(), &set)));
            let mut set = load();
            set.records.candidates[1].name = set.records.candidates[0].name.clone();
            refuses("the candidates of a set have distinct names", || {
                drop(conformance(&Scripted::new(), &set))
            });
            let mut set = load();
            set.records.workspaces.clear();
            set.records.principals.clear();
            set.records.entries.clear();
            set.files.truncate(1);
            let empty = |n: usize| Case {
                id: format!("c{n}"),
                steps: Vec::new(),
            };
            set.files[0].1.cases = (1..=65_535).map(empty).collect();
            assert!(
                conformance(&Scripted::new(), &set).calls.is_empty(),
                "65,535 cases play"
            );
            set.files[0].1.cases.push(empty(65_536));
            refuses(
                "cases/outcomes.json c65536: a set holds at most 65,535 cases",
                || drop(conformance(&Scripted::new(), &set)),
            );
            let plants: [(usize, &str, Plant); 8] = [
                (4, "b0", |steps| steps[0].under = Some(steps[0].id.clone())),
                (4, "s1", |steps| steps[1].expect = steps[0].expect.clone()),
                (4, "s1", |steps| steps[1].rule = steps[0].rule),
                (4, "s1", |steps| steps[1].deadline = Some(Deadline::Past)),
                (4, "s1", |steps| steps[1].under = Some(steps[0].id.clone())),
                (4, "s1", |steps| {
                    steps[1].earlier = Some(steps[0].id.clone())
                }),
                (1, "f1", |steps| {
                    steps[1].earlier = Some(steps[0].id.clone())
                }),
                (1, "r1", |steps| {
                    steps[2].earlier = Some(steps[0].id.clone())
                }),
            ];
            for (case, at, plant) in plants {
                let mut set = load();
                let planted = &mut set.files[0].1.cases[case];
                plant(&mut planted.steps);
                let id = planted.id.clone();
                refuses(
                    &format!("{id} {at}: a step holds one of stage, bind, find and read"),
                    || drop(conformance(&Scripted::new(), &set)),
                );
            }
            let mut set = load();
            set.files[0].1.format = 2;
            refuses("the fixture's format is 1", || {
                drop(conformance(&Scripted::new(), &set))
            });
            let mut set = load();
            set.records.contract = 2;
            refuses("the fixture's contract version is 1", || {
                drop(conformance(&Scripted::new(), &set))
            });
        }
    }

    mod retrieval_controls {
        use std::sync::Arc;

        use super::refuses;
        use super::retrieval::{FindRule, finds, reads, row, session_keyed, wrong};
        use crate::retrieval_set::{FILES, Scripted, only, parse, texts};
        use tod_core::ports::record_store::PageLimit;
        use tod_core::ports::retrieval::fixture::Set;
        use tod_core::ports::retrieval::{
            BindAnswer, BindRequest, Cover, Declined, Factory, FindAnswer, FindRequest, Found, Hit,
            InMemoryRetrieval, Logged, MemoryKey, Offer, ReadAnswer, ReadRequest, Refusal, Reply,
            Retrieval, Revision, Rule, SourceName, Staging, VERSION, conformance,
        };
        use tod_core::records::Timestamp;

        /// `planted` returns a `Set` containing only the selected case from `cases/outcomes.json` after replacing
        /// the selected step member. `place` holds the case's id, a space and the step's id. `plant` holds a
        /// JSON pointer under the step, `=`, and the JSON value that replaces the member.
        fn planted(place: &str, plant: &str) -> Set {
            let (case, at) = place.split_once(' ').expect("a case and a step");
            let (member, value) = plant.split_once('=').expect("a member and its value");
            let mut copy = texts();
            let mut file: serde_json::Value =
                serde_json::from_str(&copy[1].1).expect("a committed file reads");
            let cases = file["cases"].as_array_mut().into_iter().flatten();
            let mut steps = cases
                .filter(|played| played["id"] == case)
                .flat_map(|played| played["steps"].as_array_mut())
                .flatten();
            let step = steps.find(|step| step["id"] == at);
            let member = step.and_then(|step| step.pointer_mut(member));
            *member.expect("the step holds the member") =
                serde_json::from_str(value).expect("a planted value reads");
            copy[1].1 = file.to_string();
            let mut set = parse(&copy).unwrap_or_else(|refusal| panic!("{refusal}"));
            set.files.truncate(1);
            set.files[0].1.cases.retain(|played| played.id == case);
            set
        }

        fn altered(mut answer: FindAnswer, alter: impl FnOnce(&mut Found)) -> FindAnswer {
            if let FindAnswer::Found(found) = &mut answer {
                alter(found);
            }
            answer
        }

        #[test]
        fn suite_refuses_an_answer_outside_a_general_rule() {
            let unlimited: FindRule = |inner, binding, request, _| {
                let mut wide = request.clone();
                wide.limit = PageLimit::MAX;
                let reply = inner.provider.find(&wide);
                let answer = reply.accept(&wide.call, wide.call.deadline, binding);
                answer.expect("the provider answers the wider Find in time")
            };
            let rows: [(&str, &str, &str, FindRule); 10] = [
                (
                    "a Find holds at most its limit of hits",
                    "find-hits f1",
                    "/find/limit=1",
                    unlimited,
                ),
                (
                    "a Find holds at most its limit of hits",
                    "find-hits f2",
                    "/find/limit=1",
                    unlimited,
                ),
                (
                    "the hits of a Find are distinct",
                    "find-hits f1",
                    "/expect/found/count=3",
                    |_, _, _, answer| altered(answer, |found| found.hits.extend_from_within(..1)),
                ),
                (
                    "a Find with no hit under whole covers states more false",
                    "find-empty-is-a-value f1",
                    "/expect/found/more=true",
                    |_, _, _, answer| altered(answer, |found| found.more = true),
                ),
                (
                    "every asked source has one cover",
                    "two-principals-under-one-session f1",
                    r#"/expect/found/covers={"notes":"whole"}"#,
                    |_, _, _, answer| altered(answer, |found| drop(found.covers.pop_first())),
                ),
                (
                    "every record hit is a candidate at the version sent",
                    "bind-for-find-and-no-source f1",
                    r#"/expect/found/among/1/record/claim="c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1""#,
                    |_, _, request, answer| {
                        let stale = Hit::Record(request.candidates[0].key.clone(), 1);
                        altered(answer, |found| found.hits[1..].fill(stale))
                    },
                ),
                (
                    "every memory hit is of an asked source",
                    "bind-for-find-and-no-source f1",
                    r#"/expect/found/among/1={"memory":{"source":"tod","key":"k","revision":"1"}}"#,
                    |_, _, _, answer| {
                        let (key, label) = (MemoryKey::new("k"), Revision::new("1"));
                        let (key, label) = (key.expect("a key"), label.expect("a revision"));
                        let hit = Hit::Memory(SourceName::tod(), key, label);
                        altered(answer, |found| found.hits[1..].fill(hit))
                    },
                ),
                (
                    "no hit is of a source that is denied or unavailable",
                    "find-hits f1",
                    r#"/expect/found/covers/notes="denied""#,
                    |_, _, request, answer| {
                        let asked = request.sources[0].clone();
                        altered(answer, |found| {
                            drop(found.covers.insert(asked, Cover::Denied))
                        })
                    },
                ),
                (
                    "no key, revision, view, source name or binding id holds a fixture's token",
                    "find-hits f1",
                    "/expect/found/more=false",
                    |_, _, request, answer| {
                        let token = SourceName::new(request.query.as_str()).expect("a name");
                        altered(answer, |found| {
                            drop(found.covers.insert(token, Cover::Denied))
                        })
                    },
                ),
                (
                    "a reply names its call, its binding and its version, and is read by its deadline",
                    "find-held-reply f2",
                    r#"/expect="ended""#,
                    finds,
                ),
            ];
            for (rule, place, plant, find) in rows {
                let set = planted(place, plant);
                let factory = wrong(find, reads);
                refuses(&format!("{rule}: {} {place}", FILES[1]), || {
                    drop(conformance(&factory, &set))
                });
            }
        }

        type BindRule = fn(&InMemoryRetrieval, &BindRequest) -> Reply<BindAnswer>;

        struct Binds(Arc<InMemoryRetrieval>, BindRule);

        impl Retrieval for Binds {
            fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
                (self.1)(&self.0, request)
            }

            fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
                self.0.find(request)
            }

            fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
                self.0.read(request)
            }
        }

        #[test]
        fn suite_refuses_a_bind_answer_outside_a_general_rule() {
            let rows: [(&str, &str, BindRule); 3] = [
                (
                    Rule::BindingStatesTheRequest.sentence(),
                    "bind-gives-a-binding b1",
                    |_, request| {
                        Reply::bind(request.call.id, BindAnswer::Refused(Refusal::Session))
                    },
                ),
                (
                    "a binding stands within the Bind that asked for it",
                    "bind-refused-for-the-version b1",
                    |provider, request| {
                        let mut offered = request.clone();
                        offered.versions = [VERSION].into();
                        provider.bind(&offered)
                    },
                ),
                (
                    Rule::ScopeOfItsOwn.sentence(),
                    "bind-after-an-earlier-bind b2",
                    |_, request| InMemoryRetrieval::default().bind(request),
                ),
            ];
            for (rule, place, bind) in rows {
                let set = only(FILES[1], place.split(' ').next());
                let factory = Scripted::wrapped(|provider, _| Arc::new(Binds(provider, bind)));
                refuses(&format!("{rule}: {} {place}", FILES[1]), || {
                    drop(conformance(&factory, &set))
                });
            }
        }

        #[test]
        fn suite_refuses_an_answer_apart_from_a_planted_row() {
            let rows = [
                ("find-hits f1", "/expect/found/count=3"),
                ("find-hits f1", "/expect/found/among=[]"),
                (
                    "find-source-in-part f2",
                    r#"/expect/found/holds/0/memory/key="tone""#,
                ),
                ("find-hits f1", "/expect/found/more=true"),
                ("find-stated-lag f2", "/expect/found/behind=[]"),
                ("read-content r1", r#"/expect/content/text="x""#),
                ("read-content r1", r#"/expect/content/revision="2""#),
                ("read-content r1", r#"/expect/content/provenance="x""#),
                ("read-content-behind r1", "/expect/content/behind=false"),
                ("read-changed r2", r#"/expect/changed="1""#),
                ("read-content r1", r#"/expect="denied""#),
                ("read-changed r2", r#"/expect={"same_as":"r1"}"#),
                ("find-hits f1", r#"/expect="ended""#),
                ("bind-gives-a-binding b1", "/expect/bound/version=2"),
                ("bind-refused-for-scope b3", r#"/expect={"same_as":"b0"}"#),
                (
                    "bind-refused-for-the-version b1",
                    "/expect/refused_version/accepts=[2]",
                ),
                ("bind-gives-a-binding b1", r#"/expect="refused_scope""#),
                ("find-hits f3", r#"/expect={"dropped":"late"}"#),
                ("find-hits b2", r#"/bind/operations=["find"]"#),
                (
                    "bind-without-an-operation b2",
                    r#"/expect={"same_as":"b1"}"#,
                ),
                ("bind-refused-for-scope b1", r#"/expect="rejected""#),
                ("bind-unavailable b1", r#"/expect="rejected""#),
                ("bind-without-an-operation b1", r#"/expect="unavailable""#),
                ("find-unavailable f2", r#"/expect="ended""#),
                ("find-ended f2", r#"/expect="rejected""#),
                (
                    "find-rejected-with-nothing-to-search f1",
                    r#"/expect="unavailable""#,
                ),
                ("read-unavailable r2", r#"/expect="missing""#),
                ("read-ended r2", r#"/expect="missing""#),
                (
                    "read-rejected-for-an-operation-never-held r1",
                    r#"/expect="denied""#,
                ),
            ];
            for (place, plant) in rows {
                let set = planted(place, plant);
                let at = place.rsplit(' ').next();
                let step = set.steps().find(|step| Some(step.id.as_str()) == at);
                let rule = step
                    .and_then(|step| step.rule)
                    .expect("a call step names its rule");
                refuses(&row(rule, &format!("{} {place}", FILES[1])), || {
                    drop(conformance(&Scripted::new(), &set))
                });
            }
        }

        #[test]
        fn suite_refuses_a_same_as_bind_at_another_version() {
            let mut set = planted("find-hits b2", "/bind/versions=[1,2]");
            set.files[0].1.cases[0].steps.truncate(4);
            let newest: BindRule = |provider, request| {
                let reply = provider.bind(request);
                let answer = reply.clone().accept(&request.call, request.call.deadline);
                let Ok(BindAnswer::Bound(offer)) = answer else {
                    return reply;
                };
                let held = request.take(offer).expect("a binding within its request");
                let version = request.versions.last().copied().unwrap_or(VERSION);
                let (id, ends) = (held.id().clone(), held.ends());
                let (sources, grants) = (held.sources(), held.operations());
                let again = Offer::new(request, id, version, sources, grants, ends);
                Reply::bind(
                    request.call.id,
                    BindAnswer::Bound(again.expect("an offered version")),
                )
            };
            let factory = Scripted::wrapped(|provider, _| Arc::new(Binds(provider, newest)));
            refuses(
                &row(
                    Rule::AnswerFollowsTheRequest,
                    "cases/outcomes.json find-hits b2",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn suite_refuses_a_session_keyed_scope_that_serves_a_source_never_held() {
            let mut set = only(FILES[1], Some("two-principals-under-one-session"));
            set.files[0].1.cases[0].steps.retain(|step| step.id != "f2");
            let factory = session_keyed();
            refuses(
                &row(
                    Rule::ScopeOfItsOwn,
                    "cases/outcomes.json two-principals-under-one-session f3",
                ),
                || drop(conformance(&factory, &set)),
            );
        }

        struct Declines(Scripted, fn(&Staging) -> bool);

        impl Factory for Declines {
            fn port(&self) -> &dyn Retrieval {
                self.0.port()
            }

            fn now(&self) -> Timestamp {
                self.0.now()
            }

            fn stage(&self, staging: &Staging) -> Result<Option<Revision>, Declined> {
                if (self.1)(staging) {
                    return Err(Declined);
                }
                self.0.stage(staging)
            }

            fn reset_after_decline(&self) {
                self.0.reset_after_decline();
            }
        }

        #[test]
        fn suite_names_the_steps_behind_a_declined_fault_and_refuses_a_declined_state() {
            let set = only(FILES[1], Some("find-source-down"));
            let factory = Declines(Scripted::new(), |staging| {
                matches!(staging, Staging::Fault(..))
            });
            let unplayed = ["s1", "f2", "s2", "f3"];
            let unplayed = unplayed.map(|step| format!("{} find-source-down {step}", FILES[1]));
            assert_eq!(
                conformance(&factory, &set).not_played,
                unplayed,
                "SP-7 row 2: a declined fault leaves its step and the case's later steps unplayed"
            );
            let set = only(FILES[1], Some("bind-refused-for-scope"));
            let factory = Declines(Scripted::new(), |staging| *staging == Staging::Restart);
            refuses(
                "cases/outcomes.json bind-refused-for-scope s3: the factory declines a state",
                || drop(conformance(&factory, &set)),
            );
        }

        #[test]
        fn a_declined_clear_leaves_the_next_case_ready() {
            use tod_core::ports::retrieval::fixture::Stage;

            for case in ["find-held-reply", "find-unavailable"] {
                let mut set = only(FILES[1], None);
                let cases = &mut set.files[0].1.cases;
                cases.retain(|c| c.id == case || c.id == "read-content");
                let mut clear = cases[0].steps[2].clone();
                clear.id = "clear".into();
                clear.stage = Some(Stage::Clear);
                cases[0].steps.insert(3, clear);
                let factory = Declines(Scripted::new(), |s| *s == Staging::ClearFaults);
                let played = conformance(&factory, &set);
                assert_eq!(
                    played.not_played,
                    ["clear", "f2", "s2", "f3"].map(|id| format!("{} {case} {id}", FILES[1]))
                );
                assert!(
                    played
                        .calls
                        .contains(&format!("{} read-content r1", FILES[1]))
                );
            }
        }

        #[test]
        fn a_declined_clear_lifts_a_source_fault() {
            use tod_core::ports::retrieval::fixture::Stage;

            let mut set = only(FILES[1], Some("find-source-down"));
            let steps = &mut set.files[0].1.cases[0].steps;
            let mut clear = steps[2].clone();
            (clear.id, clear.stage) = ("clear".into(), Some(Stage::Clear));
            steps.insert(3, clear);
            let factory = Declines(Scripted::new(), |s| *s == Staging::ClearFaults);
            let played = conformance(&factory, &set);
            assert_eq!(played.not_played.len(), 4, "{:?}", played.not_played);
            let provider = &factory.0.provider;
            let log = provider.requests();
            let (Logged::Bind(bind), Logged::Find(find)) = (&log[0], &log[1]) else {
                panic!("find-source-down opens with a Bind and a Find")
            };
            let offered = provider.bind(bind).accept(&bind.call, bind.call.deadline);
            let Ok(BindAnswer::Bound(offer)) = offered else {
                panic!("the provider binds again: {offered:?}")
            };
            let binding = bind.take(offer).expect("a binding within its request");
            let again = FindRequest {
                binding: binding.id().clone(),
                ..find.clone()
            };
            let reply = provider.find(&again);
            let answer = reply.accept(&again.call, again.call.deadline, &binding);
            let whole = matches!(&answer, Ok(FindAnswer::Found(found))
                if found.covers.values().all(|cover| matches!(cover, Cover::Whole(_))));
            assert!(whole, "a declined clear leaves no source fault: {answer:?}");
        }

        #[test]
        fn suite_reads_a_label_recorded_twice_as_its_newest_revision() {
            let mut set = planted(
                "lag-beside-a-hidden-write s1",
                r#"/stage/record/revision="1""#,
            );
            set.files[0].1.cases[0]
                .steps
                .retain(|step| matches!(step.id.as_str(), "b1" | "s1" | "s2" | "f1"));
            refuses(
                &row(
                    Rule::LagIsStated,
                    "cases/outcomes.json lag-beside-a-hidden-write f1",
                ),
                || drop(conformance(&Scripted::new(), &set)),
            );
        }
    }

    mod router {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::router::{InMemoryRouter, Route, Router, conformance};
        use tod_core::records::{
            CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
            EventKind, ScopeId, SourceId, TaskId, Timestamp,
        };

        struct CorrelationFirst(InMemoryRouter);

        impl Router for CorrelationFirst {
            fn route(&self, event: &Event) -> Result<Route, PortError> {
                if event.correlation_id.is_some() {
                    return Ok(Route::New);
                }
                self.0.route(event)
            }
        }

        #[test]
        fn suite_refuses_a_correlation_id_ahead_of_the_named_task() {
            let at = Timestamp::from_millis(5);
            let mint = "a time inside the id range";
            let scope = ScopeId::mint(at, 1).expect(mint);
            let delivery = DeliveryId::new(
                SourceId::new("conformance").expect("a valid source"),
                DeliveryKey::new("router-1").expect("a valid key"),
            );
            let unbound = Event::new(
                EventId::mint(at, 1).expect(mint),
                delivery,
                EventKind::new("conformance").expect("a valid label"),
                ContentHash::of(b"router event"),
                scope,
                CompartmentId::of(scope),
                at,
            );
            let task = TaskId::mint(at, 1).expect(mint);
            let correlation = CorrelationId::mint(at, 1).expect(mint);
            let router = CorrelationFirst(InMemoryRouter);
            let rule = "the task an event names wins over its correlation id";
            refuses(rule, || conformance(&router, &unbound, task, correlation));
        }
    }

    mod runner {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::runner::{InMemoryRunner, RunPoll, Runner, Submitted, conformance};
        use tod_core::records::{CorrelationId, TaskId, Timestamp};
        use tod_core::run::RunReply;

        struct AlwaysNew(InMemoryRunner);

        impl Runner for AlwaysNew {
            fn submit(
                &self,
                correlation: CorrelationId,
                task: TaskId,
            ) -> Result<Submitted, PortError> {
                self.0.submit(correlation, task).map(|_| Submitted::New)
            }

            fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
                self.0.poll(run, task)
            }

            fn answer(
                &self,
                run: CorrelationId,
                task: TaskId,
                seq: u64,
                reply: RunReply,
            ) -> Result<(), PortError> {
                self.0.answer(run, task, seq, reply)
            }

            fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
                self.0.stop(run, task)
            }
        }

        #[test]
        fn suite_refuses_a_repeat_answered_new() {
            let tasks = [1, 2].map(|n| {
                TaskId::mint(Timestamp::from_millis(5), n).expect("a time inside the id range")
            });
            let runner = AlwaysNew(InMemoryRunner::default());
            let rule = "a repeat under one correlation id answers Duplicate, with another request or the same one";
            refuses(rule, || conformance(&runner, tasks, 1));
        }
    }

    mod search {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::search::{InMemorySearch, Search, conformance};
        use tod_core::records::{CompartmentId, Key};

        struct NoLimit(InMemorySearch);

        impl Search for NoLimit {
            fn index(
                &self,
                compartment: CompartmentId,
                key: Key,
                text: &str,
            ) -> Result<(), PortError> {
                self.0.index(compartment, key, text)
            }

            fn query(
                &self,
                compartment: CompartmentId,
                text: &str,
                _: usize,
            ) -> Result<Vec<Key>, PortError> {
                self.0.query(compartment, text, usize::MAX)
            }
        }

        #[test]
        fn suite_refuses_a_query_past_its_limit() {
            let search = NoLimit(InMemorySearch::default());
            let rule = "a query gives at most limit keys";
            refuses(rule, || conformance(&search, 1));
        }
    }

    mod secrets {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::secrets::{InMemorySecrets, Secret, Secrets, conformance};
        use tod_core::records::{ScopeId, Timestamp};

        struct OneScope {
            inner: InMemorySecrets,
            scope: ScopeId,
        }

        impl Secrets for OneScope {
            fn get(&self, _: ScopeId, name: &str) -> Result<Option<Secret>, PortError> {
                self.inner.get(self.scope, name)
            }
        }

        #[test]
        fn suite_refuses_one_scope_for_every_name() {
            let at = Timestamp::from_millis(5);
            let [scope, other] =
                [1, 2].map(|n| ScopeId::mint(at, n).expect("a time inside the id range"));
            let secret = Secret::new(b"s3cret\0".to_vec());
            let inner = InMemorySecrets::default();
            inner.set(scope, "token", secret.clone());
            let secrets = OneScope { inner, scope };
            let names = ["token", "other-token"];
            let rule = "a name set in one scope is absent in another";
            refuses(rule, || conformance(&secrets, scope, names, &secret, other));
        }
    }

    mod task_engine {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::task_engine::{InMemoryTaskEngine, TaskEngine, conformance};
        use tod_core::records::{FencingToken, TaskId, Timestamp, WorkerId};

        #[derive(Default)]
        struct GrantsHeld {
            holders: InMemoryTaskEngine,
            rivals: InMemoryTaskEngine,
        }

        impl TaskEngine for GrantsHeld {
            fn claim(
                &self,
                task: TaskId,
                worker: WorkerId,
            ) -> Result<Option<FencingToken>, PortError> {
                match self.holders.claim(task, worker)? {
                    Some(token) => Ok(Some(token)),
                    None => Ok(self
                        .rivals
                        .claim(task, worker)?
                        .and_then(FencingToken::successor)),
                }
            }
        }

        #[test]
        fn suite_refuses_a_grant_on_a_held_task() {
            let at = Timestamp::from_millis(5);
            let tasks = [1, 2].map(|n| TaskId::mint(at, n).expect("a time inside the id range"));
            let engine = GrantsHeld::default();
            let rule =
                "a second worker's claim on a held task gives none, and again after a refusal";
            refuses(rule, || conformance(&engine, tasks, 1));
        }
    }

    mod tracker {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::tracker::{InMemoryTracker, Item, ItemKey, Tracker, conformance};

        struct ShortItem {
            inner: InMemoryTracker,
            short: Item,
        }

        impl Tracker for ShortItem {
            fn item(&self, key: &ItemKey) -> Result<Option<Item>, PortError> {
                Ok(self.inner.item(key)?.map(|_| self.short.clone()))
            }
        }

        #[test]
        fn suite_refuses_an_item_without_its_last_comment() {
            let comments = ["please retest", "fixed in review"].map(str::to_owned);
            let item = |comments: &[String]| {
                let labels = vec!["triaged".to_owned(), "bug".to_owned()];
                let key = ItemKey::new("item-1");
                Item::new(key, "open".to_owned(), labels, comments.to_vec())
            };
            let (whole, short) = (item(&comments), item(&comments[..1]));
            let inner = InMemoryTracker::default();
            inner.prepare(whole.clone());
            let tracker = ShortItem { inner, short };
            let unknown = ItemKey::new("item-2");
            let rule = "a prepared item reads back whole";
            refuses(rule, || conformance(&tracker, &whole, &unknown));
        }
    }

    mod version_control {
        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::version_control::{
            Change, ChangeKey, InMemoryVersionControl, VersionControl, conformance,
        };
        use tod_core::records::CommitId;

        struct ShortChange {
            inner: InMemoryVersionControl,
            short: Change,
        }

        impl VersionControl for ShortChange {
            fn change(&self, key: &ChangeKey) -> Result<Option<Change>, PortError> {
                Ok(self.inner.change(key)?.map(|_| self.short.clone()))
            }
        }

        #[test]
        fn suite_refuses_a_change_without_its_last_review() {
            let reviews = ["request changes", "approve"].map(str::to_owned);
            let change = |reviews: &[String]| {
                let commit = CommitId::new("decade").expect("a valid commit");
                let key = ChangeKey::new("change-1");
                Change::new(key, "kernel".to_owned(), commit, reviews.to_vec())
            };
            let (whole, short) = (change(&reviews), change(&reviews[..1]));
            let inner = InMemoryVersionControl::default();
            inner.prepare(whole.clone());
            let version_control = ShortChange { inner, short };
            let unknown = ChangeKey::new("change-2");
            let rule = "a prepared change reads back whole";
            refuses(rule, || conformance(&version_control, &whole, &unknown));
        }
    }

    mod work_queue {
        use std::sync::{Mutex, PoisonError};

        use super::refuses;
        use tod_core::port_error::PortError;
        use tod_core::ports::work_queue::{InMemoryWorkQueue, WorkQueue, conformance};
        use tod_core::records::{TaskId, Timestamp};

        struct GivesTwice {
            inner: InMemoryWorkQueue,
            held: Mutex<Option<TaskId>>,
        }

        impl WorkQueue for GivesTwice {
            fn next(&self) -> Result<Option<TaskId>, PortError> {
                let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(task) = held.take() {
                    return Ok(Some(task));
                }
                let task = self.inner.next()?;
                *held = task;
                Ok(task)
            }
        }

        /// Two queued tasks expose the repeat on the second `next` call, before the suite checks for an empty
        /// queue.
        #[test]
        fn suite_refuses_a_task_given_twice() {
            let tasks = [1, 2].map(|n| {
                TaskId::mint(Timestamp::from_millis(5), n).expect("a time inside the id range")
            });
            let inner = InMemoryWorkQueue::default();
            for task in tasks {
                inner.push(task);
            }
            let queue = GivesTwice {
                inner,
                held: Mutex::new(None),
            };
            let rule = "each pushed task comes out once";
            refuses(rule, || conformance(&queue, &tasks));
        }
    }
}

mod controls {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::conformance::refuses;

    const RULE: &str = "two readings do not go back";

    /// The message `refuses` fails with when it judges `suite` by `RULE`.
    fn failure(suite: impl FnOnce()) -> Result<(), String> {
        catch_unwind(AssertUnwindSafe(|| refuses(RULE, suite))).map_err(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default()
        })
    }

    #[test]
    fn refuses_passes_a_panic_that_holds_the_rule() {
        let suite = || panic!("assertion `left == right` failed: {RULE}\n  left: 1\n right: 2");
        assert_eq!(failure(suite), Ok(()));
    }

    #[test]
    fn refuses_fails_a_suite_that_returns() {
        let message = failure(|| ()).expect_err("refuses fails a suite that returns");
        assert!(
            message.starts_with("the suite returned without a panic"),
            "{message}"
        );
    }

    /// Each half of the rule stands whole in the panic's message, so a helper that compares a part of the rule
    /// passes this panic.
    #[test]
    fn refuses_fails_a_panic_that_holds_the_rule_in_two_parts() {
        let (head, tail) = RULE.split_at(RULE.len() / 2);
        let message = failure(|| panic!("{head}, {tail}")).expect_err("refuses fails a split rule");
        assert!(
            message.starts_with("the suite panicked with another message"),
            "{message}"
        );
    }
}
