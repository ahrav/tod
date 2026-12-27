use std::num::NonZeroU32;

use super::members::{members, object, repeats, value};

const VERSION: &str = r#""bedrock-2023-05-31""#;
const REMOVED: [&str; 2] = ["model", "stream"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shaped {
    pub body: Vec<u8>,
    pub streamed: bool,
}

#[must_use]
pub fn shaped(body: &[u8], limit: NonZeroU32) -> Option<Shaped> {
    let mut members = members(std::str::from_utf8(body).ok()?)?;
    let most = limit.to_string();
    let within = |text: &&str| text.parse().is_ok_and(|asked: NonZeroU32| asked <= limit);
    let tokens = value(&members, "max_tokens").filter(within);
    let tokens = tokens.unwrap_or(&most);
    let set = [("max_tokens", tokens), ("anthropic_version", VERSION)];
    if repeats(&members, &REMOVED) || repeats(&members, &set.map(|(name, _)| name)) {
        return None;
    }
    let streamed = value(&members, "stream") == Some("true");
    members.retain(|member| !REMOVED.contains(&&*member.key));
    Some(Shaped {
        body: object(&members, &set).into_bytes(),
        streamed,
    })
}
