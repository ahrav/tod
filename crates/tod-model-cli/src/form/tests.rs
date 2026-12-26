use serde::de::value::Error;
use serde::de::{DeserializeSeed, IntoDeserializer, MapAccess, Visitor};

use super::Place;

struct Reader<'a> {
    keys: std::vec::IntoIter<&'a str>,
    keys_asked: usize,
    values_asked: usize,
}

impl<'de> MapAccess<'de> for Reader<'_> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        self.keys_asked += 1;
        let key = self.keys.next();
        key.map(|key| seed.deserialize(key.into_deserializer()))
            .transpose()
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        self.values_asked += 1;
        seed.deserialize(().into_deserializer())
    }
}

#[test]
fn an_unlisted_key_is_refused_where_it_is_read() {
    let later: Vec<String> = (0..1_000).map(|at| format!("later-{at}")).collect();
    let body = Place::Body { max_output: 16 };
    for (place, elsewhere, free) in [
        (
            body,
            "role",
            "tool_choice stop_sequences temperature top_p top_k thinking",
        ),
        (Place::Turn, "top_k", "role"),
        (
            Place::Block,
            "role",
            "text cache_control citations id name input tool_use_id is_error thinking signature data",
        ),
        (
            Place::Tool,
            "id",
            "name input_schema description cache_control",
        ),
        (Place::Turns, "role", ""),
        (Place::Content, "text", ""),
        (Place::Tools, "name", ""),
    ] {
        for unlisted in ["other", elsewhere] {
            for ahead in ["", free] {
                let mut keys: Vec<&str> = ahead.split_whitespace().collect();
                let read = keys.len();
                keys.push(unlisted);
                keys.extend(later.iter().map(String::as_str));
                let mut reader = Reader {
                    keys: keys.into_iter(),
                    keys_asked: 0,
                    values_asked: 0,
                };
                let shown = format!("{unlisted} behind {ahead:?}");
                assert!(place.visit_map(&mut reader).is_err(), "{shown}");
                assert_eq!(
                    (reader.keys_asked, reader.values_asked),
                    (read + 1, read),
                    "{shown}"
                );
            }
        }
    }
}
