//! `fits` checks a forwarded body against the closed form in
//! `docs/decisions/543-a-forwarded-body-is-checked-against-a-closed-form.md`.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};

pub(crate) const VERSION: &str = "bedrock-2023-05-31";

pub(crate) fn fits(body: &[u8], max_output: u32) -> bool {
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    let mut reader = serde_json::Deserializer::from_str(text);
    let read = Place::Body { max_output }.deserialize(&mut reader);
    read.is_ok() && reader.end().is_ok()
}

#[derive(Clone, Copy)]
enum Place {
    Body { max_output: u32 },
    Turns,
    Turn,
    Content,
    Block,
    Tools,
    Tool,
}

type Keys = &'static [&'static str];

impl Place {
    fn members(self, kind: Option<&str>) -> Option<(Keys, Keys)> {
        let keys: (Keys, Keys) = match (self, kind) {
            (Self::Body { .. }, _) => (
                &["anthropic_version", "max_tokens", "messages"],
                &[
                    "system",
                    "tools",
                    "tool_choice",
                    "stop_sequences",
                    "temperature",
                    "top_p",
                    "top_k",
                    "thinking",
                ],
            ),
            (Self::Turn, _) => (&["role", "content"], &[]),
            (Self::Tool, None | Some("custom")) => (
                &["name", "input_schema"],
                &["description", "cache_control", "type"],
            ),
            (Self::Block, Some("text")) => (&["type", "text"], &["cache_control", "citations"]),
            (Self::Block, Some("tool_use")) => {
                (&["type", "id", "name", "input"], &["cache_control"])
            }
            (Self::Block, Some("tool_result")) => (
                &["type", "tool_use_id"],
                &["content", "is_error", "cache_control"],
            ),
            (Self::Block, Some("thinking")) => (&["type", "thinking", "signature"], &[]),
            (Self::Block, Some("redacted_thinking")) => (&["type", "data"], &[]),
            _ => return None,
        };
        Some(keys)
    }
}

fn ensure<E: Error>(in_form: bool) -> Result<(), E> {
    if in_form {
        Ok(())
    } else {
        Err(E::custom("outside the form"))
    }
}

impl<'de> DeserializeSeed<'de> for Place {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Place {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a value of the form")
    }

    fn visit_str<E: Error>(self, _: &str) -> Result<(), E> {
        ensure(matches!(self, Self::Content))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        let entry = match self {
            Self::Turns => Self::Turn,
            Self::Content => Self::Block,
            Self::Tools => Self::Tool,
            _ => return ensure(false),
        };
        while list.next_element_seed(entry)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut keys = BTreeSet::new();
        let mut kind = None;
        while let Some(key) = map.next_key::<String>()? {
            match (self, key.as_str()) {
                (Self::Body { .. }, "anthropic_version") => {
                    ensure(map.next_value::<String>()? == VERSION)?;
                }
                (Self::Body { max_output }, "max_tokens") => {
                    ensure((1..=max_output).contains(&map.next_value::<u32>()?))?;
                }
                (Self::Body { .. }, "messages") => map.next_value_seed(Self::Turns)?,
                (Self::Body { .. }, "tools") => map.next_value_seed(Self::Tools)?,
                (Self::Body { .. }, "system") | (Self::Turn | Self::Block, "content") => {
                    map.next_value_seed(Self::Content)?;
                }
                (Self::Block | Self::Tool, "type") => kind = Some(map.next_value::<String>()?),
                (
                    Self::Body { .. },
                    "tool_choice" | "stop_sequences" | "temperature" | "top_p" | "top_k"
                    | "thinking",
                )
                | (Self::Turn, "role")
                | (
                    Self::Block,
                    "text" | "cache_control" | "citations" | "id" | "name" | "input"
                    | "tool_use_id" | "is_error" | "thinking" | "signature" | "data",
                )
                | (Self::Tool, "name" | "input_schema" | "description" | "cache_control") => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => return ensure(false),
            }
            ensure(keys.insert(key))?;
        }
        let Some((needed, optional)) = self.members(kind.as_deref()) else {
            return ensure(false);
        };
        let whole = needed.iter().all(|key| keys.contains(*key));
        let listed =
            |key: &String| needed.contains(&key.as_str()) || optional.contains(&key.as_str());
        ensure(whole && keys.iter().all(listed))
    }
}

#[cfg(test)]
mod tests;
