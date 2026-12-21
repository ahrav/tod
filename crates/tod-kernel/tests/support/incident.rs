use std::sync::{Arc, Mutex};

use tod_core::port_error::PortError;
use tod_core::ports::connector::{InMemoryConnector, Read, Window};
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelRequest, Submitted,
};
use tod_core::ports::record_store::{Record, Transaction};
use tod_core::records::{
    Authority, Budget, CompartmentId, Connection, ConnectionId, ConnectionState, ConnectorName,
    ConnectorVersion, ContentHash, CorrelationId, Cost, Locator, ModelVersion, ScopeId, Subject,
    SubjectId, SubjectKind, Timestamp, WorkerId,
};
use tod_core::retention::{Registered, Retention};
use tod_kernel::{Connectors, Kernel, Need};

use super::support::{Hooked, Rig, locked, tracker};

pub const MINUTE: u64 = 60_000;

/// The store's clock reads `STORE_AHEAD` milliseconds above the connectors' clock.
pub const STORE_AHEAD: u64 = 1_000;

pub const CAP: u64 = 1 << 50;

pub const fn hm(hours: u64, minutes: u64) -> u64 {
    (hours * 60 + minutes) * MINUTE
}

pub const CATALOG: &str = "catalog";
pub const DEPLOYS: &str = "deploys";
pub const TELEMETRY: &str = "telemetry";
pub const TRAFFIC: &str = "traffic";
pub const CHANGES: &str = "changes";
pub const CHANNEL: &str = "channel";

pub const CONNECTIONS: [(&str, Retention); 6] = [
    (CATALOG, Retention::Durable),
    (DEPLOYS, Retention::Durable),
    (TELEMETRY, Retention::Durable),
    (TRAFFIC, Retention::Durable),
    (CHANGES, Retention::ReferenceOnly),
    (CHANNEL, Retention::Transient),
];

pub const SERVICE: &str = "checkout/iad-prod";

/// `at` is the point's source time and `held` the script time of its `hold`.
pub struct Point {
    pub connection: &'static str,
    pub resource: &'static str,
    pub at: u64,
    pub held: u64,
    pub bytes: &'static [u8],
}

const fn point(
    connection: &'static str,
    resource: &'static str,
    at: u64,
    held: u64,
    bytes: &'static [u8],
) -> Point {
    Point {
        connection,
        resource,
        at,
        held,
        bytes,
    }
}

pub const POINTS: [Point; 12] = [
    point(
        CATALOG,
        "resolve",
        hm(8, 0),
        hm(8, 0),
        b"resolve: checkout in iad-prod maps to the board checkout-main; ",
    ),
    point(
        CATALOG,
        "dependencies",
        hm(8, 0),
        hm(8, 0),
        b"dependencies: checkout calls payments and inventory; ",
    ),
    point(
        CATALOG,
        "channels",
        hm(8, 0),
        hm(8, 0),
        b"channels: the team thread checkout-oncall; ",
    ),
    point(
        DEPLOYS,
        SERVICE,
        hm(9, 45),
        hm(9, 46),
        b"deploy dep-d41 of checkout at 09:45; ",
    ),
    point(
        TELEMETRY,
        SERVICE,
        hm(9, 20),
        hm(9, 21),
        b"errors begin tel-onset; ",
    ),
    point(
        TELEMETRY,
        SERVICE,
        hm(9, 40),
        hm(9, 41),
        b"503 rate holds tel-w1; ",
    ),
    point(
        TELEMETRY,
        SERVICE,
        hm(9, 58),
        hm(10, 3),
        b"a late 503 burst tel-late; ",
    ),
    point(
        TELEMETRY,
        SERVICE,
        hm(10, 3),
        hm(10, 4),
        b"latency rises tel-ext; ",
    ),
    point(
        TELEMETRY,
        SERVICE,
        hm(10, 30),
        hm(10, 38),
        b"dependency timeouts tel-w4; ",
    ),
    point(
        TRAFFIC,
        SERVICE,
        hm(9, 20),
        hm(9, 21),
        b"traffic moves to iad traffic-jump; ",
    ),
    point(
        CHANGES,
        "traffic-policy",
        hm(9, 10),
        hm(9, 11),
        b"the policy change body chg-body; ",
    ),
    point(
        CHANNEL,
        "thread/checkout",
        hm(9, 50),
        hm(9, 51),
        b"a teammate reports a traffic shift chan-1; ",
    ),
];

/// The tokens the two bars search for, by connection.
pub const TOKENS: [(&str, &str); 3] = [
    (DEPLOYS, "dep-d41"),
    (CHANGES, "chg-body"),
    (CHANNEL, "chan-1"),
];

/// `window` is in script time and `allowance` in minutes.
pub struct Ask {
    pub connection: &'static str,
    pub resource: &'static str,
    pub window: Option<(u64, u64)>,
    pub allowance: u64,
}

const fn ask(connection: &'static str, resource: &'static str) -> Ask {
    Ask {
        connection,
        resource,
        window: None,
        allowance: 0,
    }
}

const fn over(connection: &'static str, from: u64, to: u64, allowance: u64) -> Ask {
    Ask {
        connection,
        resource: SERVICE,
        window: Some((from, to)),
        allowance,
    }
}

/// `joins` names the first task on the arrival; `reads` is the tasks' read set at the arrival.
pub struct Arrival {
    pub at: u64,
    pub key: &'static str,
    pub text: &'static str,
    pub joins: bool,
    pub needs: &'static [Ask],
    pub reads: &'static [&'static str],
}

const ALL: &[&str] = &[CATALOG, DEPLOYS, TELEMETRY, TRAFFIC, CHANGES, CHANNEL];
const REVOKED: &[&str] = &[CATALOG, TELEMETRY, TRAFFIC, CHANGES, CHANNEL];

/// The script time of the commit that takes `deploys` from the tasks' read set.
pub const REVOKE: u64 = hm(10, 10);

pub const ARRIVALS: [Arrival; 4] = [
    Arrival {
        at: hm(10, 0),
        key: "alarm-1",
        text: "alarm: 503 on checkout in iad-prod\n",
        joins: false,
        needs: &[
            ask(CATALOG, "resolve"),
            ask(CATALOG, "dependencies"),
            ask(CATALOG, "channels"),
            over(DEPLOYS, hm(9, 30), hm(10, 0), 0),
            over(TELEMETRY, hm(9, 30), hm(10, 0), 4),
        ],
        reads: ALL,
    },
    Arrival {
        at: hm(10, 6),
        key: "latency-2",
        text: "latency alert on checkout\n",
        joins: true,
        needs: &[
            ask(CATALOG, "resolve"),
            over(DEPLOYS, hm(9, 30), hm(10, 0), 0),
            over(TELEMETRY, hm(9, 30), hm(10, 6), 4),
        ],
        reads: ALL,
    },
    Arrival {
        at: hm(10, 16),
        key: "report-3",
        text: "a teammate reports a shift of load\n",
        joins: true,
        needs: &[
            ask(CATALOG, "resolve"),
            ask(CATALOG, "channels"),
            ask(CHANNEL, "thread/checkout"),
            ask(CHANGES, "traffic-policy"),
            over(TRAFFIC, hm(9, 15), hm(10, 16), 0),
            over(TELEMETRY, hm(9, 15), hm(10, 0), 4),
            over(DEPLOYS, hm(9, 15), hm(10, 0), 0),
        ],
        reads: REVOKED,
    },
    Arrival {
        at: hm(10, 40),
        key: "alarm-4",
        text: "second alarm: 503 on checkout\n",
        joins: false,
        needs: &[
            ask(CATALOG, "resolve"),
            ask(CATALOG, "dependencies"),
            ask(CATALOG, "channels"),
            over(DEPLOYS, hm(10, 10), hm(10, 40), 0),
            over(TELEMETRY, hm(10, 10), hm(10, 40), 4),
        ],
        reads: REVOKED,
    },
];

pub const INSTRUCTIONS: &[u8] = b"name the cause of the incident from the evidence below\n";

/// The double answers the first row whose tokens the prompt holds and whose other tokens it lacks.
pub const ANSWERS: [(&[&str], &[&str], &str); 4] = [
    (&["traffic-jump", "tel-onset"], &[], "the traffic shift"),
    (&["tel-w4"], &[], "the dependency"),
    (&["dep-d41"], &["tel-w1"], "the deploy"),
    (&[], &[], "undetermined"),
];

pub fn holds(prompt: &[u8], token: &str) -> bool {
    prompt
        .windows(token.len())
        .any(|window| window == token.as_bytes())
}

pub fn conclude(prompt: &[u8]) -> &'static str {
    let row = ANSWERS.iter().find(|(with, without, _)| {
        with.iter().all(|token| holds(prompt, token))
            && !without.iter().any(|token| holds(prompt, token))
    });
    row.expect("the last row matches every prompt").2
}

/// `Double` forwards each call to the in-memory adapter, which logs the sent prompt, and replaces the output
/// with the answer of `conclude`.
pub struct Double {
    inner: Arc<InMemoryModelAccess>,
}

impl ModelAccess for Double {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        self.inner.quote(model, prompt_len, max_output)
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let mut answer = self.inner.call(correlation, request)?;
        answer.output = conclude(request.prompt).as_bytes().to_vec();
        Ok(answer)
    }
}

pub struct World {
    pub rig: Rig,
    pub model: Arc<InMemoryModelAccess>,
    pub applied: Arc<Mutex<Vec<Transaction>>>,
    pub connectors: Connectors,
    pub scripted: Vec<(
        &'static str,
        ConnectionId,
        CompartmentId,
        Arc<InMemoryConnector>,
    )>,
    pub subject: SubjectId,
    held: Mutex<u64>,
}

impl World {
    /// `durable` names a connection that the list registers `Durable` against its script.
    pub fn new(durable: Option<&str>) -> Self {
        let (mut rig, store) = Rig::over(Hooked::over);
        let model = Arc::new(InMemoryModelAccess::new(0));
        let mut ports = rig.ports.ports();
        ports.record_store = store.clone();
        ports.blob_store = rig.blobs.clone();
        ports.destination = rig.destination.clone();
        ports.model_access = Arc::new(Double {
            inner: model.clone(),
        });
        rig.kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        let (mut connectors, mut scripted) = (Connectors::default(), Vec::new());
        for (name, declared) in CONNECTIONS {
            let apart = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let (id, compartment) = (ConnectionId::new(name).unwrap(), CompartmentId::of(apart));
            let connector = ConnectorName::new(name).unwrap();
            let (version, manifest) = (
                ConnectorVersion::new("1").unwrap(),
                ContentHash::of(b"a manifest"),
            );
            let mut row = Connection::new(
                id.clone(),
                connector.clone(),
                version,
                manifest,
                apart,
                compartment,
                rig.at(),
            );
            row.state = ConnectionState::Admitted;
            rig.put(Record::Connection(row));
            let source = Arc::new(InMemoryConnector::new(connector));
            let declared = if durable == Some(name) {
                Retention::Durable
            } else {
                declared
            };
            assert!(connectors.register(id.clone(), Registered::new(source.clone(), declared)));
            scripted.push((name, id, compartment, source));
        }
        let kind = SubjectKind::new("service").unwrap();
        let subject = SubjectId::mint(rig.at(), rig.draw()).unwrap();
        let home = CompartmentId::of(rig.scope);
        rig.put(Record::Subject(Subject::new(
            subject,
            kind,
            rig.scope,
            home,
            rig.at(),
        )));
        let applied = Arc::new(Mutex::new(Vec::new()));
        let log = applied.clone();
        store.record_commits(move |commit| locked(&log).push(commit.clone()));
        let world = Self {
            rig,
            model,
            applied,
            connectors,
            scripted,
            subject,
            held: Mutex::new(0),
        };
        let mut scope = world
            .rig
            .scope_record(world.rig.scope, None, &[world.rig.scope]);
        scope.authority = world.authority(ALL);
        scope.budget = Budget::capped_at(Cost::from_billionths(CAP));
        world.rig.put(Record::Scope(scope));
        world
    }

    pub fn connector(&self, name: &str) -> &Arc<InMemoryConnector> {
        &self.entry(name).3
    }

    pub fn id(&self, name: &str) -> &ConnectionId {
        &self.entry(name).1
    }

    fn entry(
        &self,
        name: &str,
    ) -> &(
        &'static str,
        ConnectionId,
        CompartmentId,
        Arc<InMemoryConnector>,
    ) {
        let entry = self.scripted.iter().find(|entry| entry.0 == name);
        entry.expect("a scripted connection")
    }

    /// The tasks' scope reads its own compartment and the compartment of each connection of `reads`.
    fn authority(&self, reads: &[&str]) -> Authority {
        let own = Authority::empty().with_read(CompartmentId::of(self.rig.scope));
        let authority = reads.iter().fold(own, |authority, name| {
            authority.with_read(self.entry(name).2)
        });
        authority.with_publish(tracker())
    }

    /// The revoke puts the stored scope row with the read set of `REVOKED` and its goal version raised by one.
    pub fn revoke(&self) {
        let Record::Scope(mut scope) = self
            .rig
            .row(&tod_core::records::Key::Scope(self.rig.scope))
            .into_record()
        else {
            panic!("the tasks' scope row");
        };
        scope.authority = self.authority(REVOKED);
        scope.goal_version = scope
            .goal_version
            .successor()
            .expect("a goal version below the bound");
        self.rig.put(Record::Scope(scope));
    }

    /// `clock` sets each connector's clock to `script` and both stores' clocks `STORE_AHEAD` above it, and holds
    /// each point whose `held` time lies before `script` and after the last call's time.
    pub fn clock(&self, script: u64) {
        let mut held = locked(&self.held);
        for point in POINTS
            .iter()
            .filter(|point| *held <= point.held && point.held < script)
        {
            let resource = Locator::new(point.resource).unwrap();
            let at = Timestamp::from_millis(point.at);
            self.connector(point.connection)
                .hold(resource, at, point.bytes.to_vec());
        }
        *held = script;
        for (_, _, _, connector) in &self.scripted {
            connector.set_clock(Timestamp::from_millis(script));
        }
        let store = Timestamp::from_millis(script + STORE_AHEAD);
        self.rig.ports.record_store().set(store);
        self.rig.ports.clock().set(store);
    }

    pub fn need(&self, ask: &Ask) -> Need {
        let at = Timestamp::from_millis;
        let window = ask
            .window
            .map(|(from, to)| Window::new(at(from), at(to)).expect("a window in order"));
        Need {
            connection: self.id(ask.connection).clone(),
            read: Read {
                resource: Locator::new(ask.resource).unwrap(),
                window,
            },
            allowance: ask.allowance * MINUTE,
        }
    }

    pub fn commits(&self) -> Vec<Transaction> {
        locked(&self.applied).clone()
    }
}

impl World {
    /// The stored payload of the trace entry at `id`, read through the observer and the unlogged blob store.
    pub fn payload(&self, id: tod_core::records::TraceId) -> Vec<u8> {
        let row = self
            .rig
            .row(&tod_core::records::Key::TraceEntry(id))
            .into_record();
        let Record::TraceEntry(entry) = row else {
            panic!("a trace entry under {id:?}");
        };
        let tod_core::records::PayloadRef::Stored(hash) = entry.payload_ref else {
            panic!("a stored payload");
        };
        let blobs = self.rig.ports.ports().blob_store;
        let bytes = blobs.get(entry.compartment, &hash).unwrap();
        bytes.expect("the payload's blob stands")
    }
}
