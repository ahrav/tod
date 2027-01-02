use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{
    DeserializeOwned, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor,
};
use tod_core::ports::model_access::{ModelAnswer, ModelError, ModelFault, StopReason, Usage};
use tod_core::records::{Cost, ModelVersion};
use tod_core::run::MAX_FRAME_BODY_LEN;

use crate::Ending;

/// `answer` returns `None` when `output.len() > MAX_ANSWER_LEN`. A `RunReply::Model` of `MAX_ANSWER_LEN` bytes
/// encodes to `MAX_FRAME_BODY_LEN` bytes: 1 tag byte, 3 length bytes and the output.
pub const MAX_ANSWER_LEN: usize = MAX_FRAME_BODY_LEN - 4;

#[derive(Deserialize)]
struct Answer<C> {
    content: Vec<C>,
    stop_reason: String,
    usage: Object<Counts>,
    model: Option<String>,
}

#[derive(Deserialize)]
struct Counts {
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
}

#[derive(Deserialize)]
pub(crate) struct Part {
    r#type: String,
}

struct Texts<'a>(&'a [Object<Part>], Vec<u8>);

impl<'de> DeserializeSeed<'de> for &mut Texts<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<(), D::Error> {
        reader.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for &mut Texts<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an answer with a list of content parts")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            if key == "content" {
                map.next_value_seed(&mut *self)?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut parts: A) -> Result<(), A::Error> {
        #[derive(Deserialize)]
        struct Text {
            text: String,
        }
        for Object(part) in self.0 {
            if part.r#type == "text" {
                let next = parts
                    .next_element::<Object<Text>>()?
                    .ok_or_else(|| serde::de::Error::custom("missing part"))?;
                self.1.extend_from_slice(next.0.text.as_bytes());
            } else {
                parts.next_element::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

pub(crate) fn joined(output: &[u8], parts: &[Object<Part>]) -> Option<Vec<u8>> {
    let mut texts = Texts(parts, Vec::new());
    serde_json::Deserializer::from_slice(output)
        .deserialize_map(&mut texts)
        .ok()?;
    Some(texts.1)
}

#[derive(Deserialize)]
struct ClientError {
    #[serde(rename = "Code")]
    code: String,
    #[serde(rename = "Message")]
    _message: String,
}

/// A derived reader accepts a list of its fields in order beside an object; `Object` accepts an object alone.
pub(crate) struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = Object<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Object<T>, A::Error> {
        T::deserialize(MapAccessDeserializer::new(map)).map(Object)
    }
}

fn object<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Option<T> {
    let text = std::str::from_utf8(bytes).ok()?;
    let Object(value) = serde_json::from_str(text).ok()?;
    Some(value)
}

pub(crate) fn answer<C: DeserializeOwned>(
    output: Vec<u8>,
    asked: &ModelVersion,
    cost: impl FnOnce(Usage) -> Cost,
) -> Option<(ModelAnswer, Vec<C>)> {
    if output.len() > MAX_ANSWER_LEN {
        return None;
    }
    let answer: Answer<C> = object(&output)?;
    let stop = match answer.stop_reason.as_str() {
        "end_turn" | "stop_sequence" | "tool_use" => StopReason::End,
        "max_tokens" | "model_context_window_exceeded" => StopReason::OutputLimit,
        "refusal" => StopReason::Refused,
        _ => return None,
    };
    let Object(counts) = answer.usage;
    let cached = counts.cache_read_input_tokens.unwrap_or(0);
    let written = counts.cache_creation_input_tokens.unwrap_or(0);
    let input = counts.input_tokens.saturating_add(cached);
    let usage = Usage {
        input: input.saturating_add(written),
        cached,
        output: counts.output_tokens,
    };
    let named = answer
        .model
        .and_then(|named| ModelVersion::new(&named).ok());
    let read = ModelAnswer {
        output,
        model: named.unwrap_or_else(|| asked.clone()),
        usage,
        cost: cost(usage),
        stop,
    };
    Some((read, answer.content))
}

pub(crate) fn fault(ending: Ending, error: &[u8]) -> ModelError {
    let (fault, detail) = match ending {
        Ending::NotStarted | Ending::Exited(252) => (
            ModelFault::Invalid,
            "the client did not start or refused its input",
        ),
        Ending::Held => (
            ModelFault::Overloaded,
            "the host held the call ahead of its client's start",
        ),
        Ending::Exited(253) => (ModelFault::Unauthorized, "the client found no credentials"),
        Ending::Exited(254) => service_fault(error),
        Ending::Exited(_) | Ending::Killed => (
            ModelFault::Unknown,
            "the client left no answer the adapter accepts",
        ),
    };
    ModelError::new(fault, detail)
}

fn service_fault(error: &[u8]) -> (ModelFault, &'static str) {
    let error: Option<ClientError> = object(error);
    match error.as_ref().map(|error| error.code.as_str()) {
        Some("ThrottlingException" | "TooManyRequestsException") => {
            (ModelFault::Throttled, "the service limited the rate")
        }
        Some("ServiceUnavailableException" | "ModelNotReadyException") => (
            ModelFault::Overloaded,
            "the service or its model was not ready",
        ),
        Some("ValidationException" | "ResourceNotFoundException") => {
            (ModelFault::Invalid, "the service refused the request")
        }
        Some(
            "AccessDeniedException"
            | "ExpiredTokenException"
            | "UnrecognizedClientException"
            | "InvalidSignatureException",
        ) => (ModelFault::Unauthorized, "the service refused the caller"),
        _ => (
            ModelFault::Server,
            "the service failed or gave an unknown error",
        ),
    }
}
