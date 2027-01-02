use serde::Deserialize;
use serde::de::IgnoredAny;

const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

pub(super) struct Member<'a> {
    pub(super) key: String,
    ahead: &'a str,
    value: &'a str,
    behind: &'a str,
}

pub(super) fn members(text: &str) -> Option<Vec<Member<'_>>> {
    keyed(text, true)?.into_iter().collect()
}

/// `readable` gives no member for a value that is no object, and it passes over a member whose key holds an unpaired
/// surrogate, since such a key equals no field's name.
pub(super) fn readable(text: &str) -> Vec<Member<'_>> {
    keyed(text, false).into_iter().flatten().flatten().collect()
}

fn keyed(text: &str, strict: bool) -> Option<Vec<Option<Member<'_>>>> {
    split(text, ['{', '}'], |text| {
        let quoted = text.trim_start_matches(SPACE).starts_with('"');
        let (key, rest) = match read(text) {
            Some((key, rest)) => (Some(key), rest),
            None if strict || !quoted => return None,
            None => (None, read::<IgnoredAny>(text)?.1),
        };
        let rest = rest.trim_start_matches(SPACE).strip_prefix(':')?;
        let (value, tail) = element(rest)?;
        let next = tail.trim_start_matches(SPACE);
        let member = key.map(|key| Member {
            key,
            ahead: &text[..text.len() - tail.len() - value.len()],
            value,
            behind: &tail[..tail.len() - next.len()],
        });
        Some((member, next))
    })
}

pub(super) fn elements(text: &str) -> Option<Vec<&str>> {
    split(text, ['[', ']'], element)
}

pub(super) fn values<'a>(
    members: &[Member<'a>],
    name: &str,
) -> impl DoubleEndedIterator<Item = &'a str> {
    let named = members.iter().filter(move |member| member.key == name);
    named.map(|member| member.value)
}

pub(super) fn value<'a>(members: &[Member<'a>], name: &str) -> Option<&'a str> {
    values(members, name).next_back()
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
