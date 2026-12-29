use tod_core::records::ContentHash;
use tod_sim::bundle::Bundle;

use crate::support;

pub struct Sent {
    pub id: String,
    pub envelope: String,
}

pub fn sent(bundle: &Bundle, source: &str) -> Sent {
    let body = std::str::from_utf8(&bundle.bytes).expect("a text");
    let digest = ContentHash::of(&[source.as_bytes(), &bundle.bytes].concat());
    let id = support::hex(&digest.as_bytes()[..10]);
    let envelope = format!(
        r#"{{"at":"2026-12-29T00:00:00Z","body":{body},"feed":"dst","id":"{id}","port":"failure-bundle","source":"{source}","v":1}}"#
    );
    Sent { id, envelope }
}
