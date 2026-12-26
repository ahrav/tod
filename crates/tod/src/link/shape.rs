use std::num::NonZeroU32;

use serde::Deserialize;
use serde::de::IgnoredAny;

const VERSION: &str = r#""bedrock-2023-05-31""#;
const REMOVED: [&str; 2] = ["model", "stream"];
const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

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

pub(super) struct Member<'a> {
    key: String,
    ahead: &'a str,
    value: &'a str,
    behind: &'a str,
}

pub(super) fn members(text: &str) -> Option<Vec<Member<'_>>> {
    split(text, ['{', '}'], |text| {
        let (key, rest) = read(text)?;
        let rest = rest.trim_start_matches(SPACE).strip_prefix(':')?;
        let (value, tail) = element(rest)?;
        let next = tail.trim_start_matches(SPACE);
        let member = Member {
            key,
            ahead: &text[..text.len() - tail.len() - value.len()],
            value,
            behind: &tail[..tail.len() - next.len()],
        };
        Some((member, next))
    })
}

pub(super) fn elements(text: &str) -> Option<Vec<&str>> {
    split(text, ['[', ']'], element)
}

pub(super) fn value<'a>(members: &[Member<'a>], name: &str) -> Option<&'a str> {
    let found = members.iter().rfind(|member| member.key == name);
    found.map(|member| member.value)
}

pub(super) fn repeats(members: &[Member<'_>], names: &[&str]) -> bool {
    let twice = |name: &&str| members.iter().filter(|member| member.key == *name).count() > 1;
    names.iter().any(twice)
}

pub(super) fn object(members: &[Member<'_>], set: &[(&str, &str)]) -> String {
    let kept = members.iter().map(|member| {
        let given = set.iter().find(|(name, _)| *name == member.key);
        let value = given.map_or(member.value, |(_, value)| value);
        [member.ahead, value, member.behind].concat()
    });
    let absent = set
        .iter()
        .filter(|(name, _)| members.iter().all(|member| member.key != *name))
        .map(|(name, value)| format!(r#""{name}":{value}"#));
    format!("{{{}}}", kept.chain(absent).collect::<Vec<_>>().join(","))
}

fn split<'a, T>(
    text: &'a str,
    [open, close]: [char; 2],
    item: impl Fn(&'a str) -> Option<(T, &'a str)>,
) -> Option<Vec<T>> {
    let text = text.trim_matches(SPACE);
    let mut rest = text.strip_prefix(open)?.strip_suffix(close)?;
    let mut items = Vec::new();
    if rest.trim_start_matches(SPACE).is_empty() {
        return Some(items);
    }
    loop {
        let (found, tail) = item(rest)?;
        items.push(found);
        let next = tail.trim_start_matches(SPACE);
        if next.is_empty() {
            return Some(items);
        }
        rest = next.strip_prefix(',')?;
    }
}

fn element(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start_matches(SPACE);
    let (IgnoredAny, tail) = read(text)?;
    Some((&text[..text.len() - tail.len()], tail))
}

fn read<'a, T: Deserialize<'a>>(text: &'a str) -> Option<(T, &'a str)> {
    let mut values = serde_json::Deserializer::from_str(text).into_iter();
    let value = values.next()?.ok()?;
    Some((value, &text[values.byte_offset()..]))
}
