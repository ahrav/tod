use tod_core::records::ContentHash;
use tod_sim::bundle::Bundle;

use crate::support;

pub fn envelope(Bundle { text, .. }: &Bundle, source: &str) -> (String, String) {
    let digest = ContentHash::of(format!("{source}{text}").as_bytes());
    let id = support::hex(&digest.as_bytes()[..10]);
    let envelope = format!(
        r#"{{"at":"2026-12-29T00:00:00Z","body":{text},"feed":"dst","id":"{id}","port":"failure-bundle","source":"{source}","v":1}}"#
    );
    (id, envelope)
}
