#![allow(
    dead_code,
    reason = "each test binary takes the part of the fixture it needs"
)]

use std::fs;
#[cfg(feature = "listener-https")]
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(not(feature = "listener-https"))]
use tod::serve::health::{HealthFile, Status};
use tod::serve::host::{HostFns, XFS};
use tod::serve::setup::Opened;
#[cfg(feature = "listener-https")]
use tod::serve::wire::{self, Wired};
#[cfg(feature = "listener-https")]
use tod::serve::{Stops, stop::Stop};
#[cfg(not(feature = "listener-https"))]
use tod_core::ports::clock::InMemoryClock;
use tod_core::records::Timestamp;
use tod_store_sqlite::HostClock;

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::CertificateDer;

use super::{Case, LINE};

#[cfg(feature = "listener-https")]
#[path = "stand_in.rs"]
mod stand_in;
#[cfg(feature = "listener-https")]
pub use stand_in::*;

#[derive(Clone)]
pub struct StoreClock(Arc<AtomicU64>);

impl StoreClock {
    pub fn at(millis: u64) -> Self {
        Self(Arc::new(AtomicU64::new(millis)))
    }

    pub fn host(&self) -> HostClock {
        let reading = Arc::clone(&self.0);
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::SeqCst)))
    }

    pub fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    pub fn advance(&self, millis: u64) {
        self.0.fetch_add(millis, Ordering::SeqCst);
    }
}

/// `keys()` generates the listener credentials and the front's certificate in memory. `chain_pem` holds the leaf
/// and the intermediate that signs it, and `authority` is the root that signs the intermediate. `front_pem` holds
/// the front's self-signed certificate, and `front_key_pem` holds its private key.
pub struct Keys {
    pub key_pem: String,
    pub chain_pem: String,
    pub authority: CertificateDer<'static>,
    pub front_key_pem: String,
    pub front_pem: String,
}

pub fn keys() -> Keys {
    let authority = |name: &str| {
        let mut params = CertificateParams::new(Vec::new()).expect("parameters");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        (params, KeyPair::generate().expect("a key"))
    };
    let (root, root_key) = authority("case root");
    let root_cert = root.self_signed(&root_key).expect("the root");
    let (middle, middle_key) = authority("case intermediate");
    let middle_cert = middle
        .signed_by(&middle_key, &Issuer::new(root, root_key))
        .expect("the intermediate");
    let leaf_key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let leaf = leaf
        .signed_by(&leaf_key, &Issuer::new(middle, middle_key))
        .expect("the leaf");
    let (front_pem, front_key_pem) = front("case front");
    Keys {
        key_pem: leaf_key.serialize_pem(),
        chain_pem: leaf.pem() + &middle_cert.pem(),
        authority: root_cert.der().clone(),
        front_key_pem,
        front_pem,
    }
}

/// `front` returns a self-signed certificate with common name `name`, followed by its private key, both
/// in PEM text.
pub fn front(name: &str) -> (String, String) {
    let key = KeyPair::generate().expect("a key");
    let mut params = CertificateParams::new(Vec::new()).expect("parameters");
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
    let certificate = params.self_signed(&key).expect("the front's certificate");
    (certificate.pem(), key.serialize_pem())
}

pub fn fns() -> HostFns {
    HostFns {
        file_system: |_| Some(XFS.to_owned()),
        umask: || Some(0o022),
        file_limit: || Some(u64::MAX),
        sync: fs::File::sync_all,
        pause: |_| {},
        sole: |_| Ok(None),
        advise: |_| Ok(false),
        read_range: |_, _, _| Ok(0),
        leased: |_| Ok(false),
        read_pair: |_| None,
        system_millis: tod_host_os::system_millis,
    }
}

#[cfg(feature = "listener-https")]
pub fn wired(case: &Case, clock: &StoreClock) -> Wired {
    wired_at(case.root(), clock)
}

#[cfg(feature = "listener-https")]
pub fn wired_at(root: &Path, clock: &StoreClock) -> Wired {
    wired_with(root, clock, &keys())
}

#[cfg(feature = "listener-https")]
pub fn wired_with(root: &Path, clock: &StoreClock, keys: &Keys) -> Wired {
    wired_by(root, clock, keys, fns())
}

#[cfg(feature = "listener-https")]
pub fn wired_by(root: &Path, clock: &StoreClock, keys: &Keys, fns: HostFns) -> Wired {
    let args = tod::serve::args::parse(LINE.map(Into::into)).expect("the deployment's line");
    let stand_in = StandIn::serving(keys);
    let stops: Stops = Arc::new(|_: Stop<'_>| {});
    let reads = reads(&stand_in);
    let wired = wire::wire(&args, root, &clock.host(), &stops, reads, fns);
    wired.expect("the root wires")
}

#[cfg(feature = "listener-https")]
pub fn service_root(case: &Case, clock: &StoreClock) -> Opened {
    wired(case, clock).opened
}

#[cfg(not(feature = "listener-https"))]
pub fn service_root(case: &Case, clock: &StoreClock) -> Opened {
    let args = tod::serve::args::parse(LINE.map(Into::into)).expect("the deployment's line");
    let started = Arc::new(InMemoryClock::new(Timestamp::from_millis(clock.now())));
    let region = args.region().clone();
    let mut health = HealthFile::new(&case.layout(), region, started, Arc::new(|_| {}));
    health
        .write(Status::Starting)
        .expect("the service health file");
    tod::load::set_up(case.root(), &clock.host()).expect("the service stores")
}
