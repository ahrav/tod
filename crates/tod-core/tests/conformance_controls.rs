//! Controls of the port suites. Each module holds a wrong adapter, which is the port's in-memory adapter with
//! one rule broken, and one case that runs the port's suite over it and passes where the suite panics with that
//! rule's message. The cases stand under `conformance::<port>::`, the filter by which the ports are graded.
//! Each case is a plain test that catches the suite's panic in `refuses`, because the grader counts a case by
//! its `ok` result line. The cases under `controls::`, outside that filter, hold the helper `refuses` to its two
//! failure messages.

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
                    BoundedBlob::Within(bytes) if bytes.len() as u64 == bound => {
                        BoundedBlob::Longer(bound)
                    }
                    answer => answer,
                })
            }
        }

        #[test]
        fn suite_refuses_a_blob_of_exactly_the_bound_read_as_longer() {
            let store = LongerAtTheBound {
                inner: InMemoryBlobStore::new(),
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
