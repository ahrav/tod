# `Scope` gains four fields in its level 1 shape
Area: Records

`Scope` gains four field lines in its level 1 stored shape, and its `schema_version` stays 1:

- `name: ScopeName`: what the scope is called, 1 to 64 bytes, each a lowercase ASCII letter, a digit, `_`, `-`
  or `.`. `Scope::new` gives the scope's own id as 32 lowercase hexadecimal digits.
- `aliases: AliasSet`: the scope's other names, at most 16 distinct values of the existing `Alias` (1 to 256
  bytes of text each), each held once. `Scope::new` gives the empty set.
- `purpose: Option<Purpose>`: one line on what the scope is for, 1 to 256 bytes with no character of the hidden
  set below. `None` is the one form of the empty purpose, and `Scope::new` gives it.
- `state: ScopeState`: `Active` or `Archived`. `Scope::new` gives `Active`.

This file adds to "Labels are short lowercase names; text types are opaque bounded text"
(`3-labels-are-short-lowercase-names-text-types-are-opaque-bound.md`), "The state enums stay closed"
(`3-the-state-enums-stay-closed.md`), "Constrained types decode through their checks"
(`34-constrained-types-decode-through-their-checks.md`) and "The rules that keep stored bytes stable"
(`34-the-rules-that-keep-stored-bytes-stable.md`).

`ScopeName` is a sixth label of the same definition as the five kind labels, and it names no kind, so the label
definition's docs say "label". Weighed: `Alias`, which admits line feeds and look-alike letters, so two names
that read alike could differ in their bytes.

`AliasSet` is a set over `Alias`, which keeps its bytes and its bound of 256. Its constructor takes aliases in
any order, keeps one of equal aliases, and refuses with `AliasSetError`, building nothing, where more than
`AliasSet::MAX_MEMBERS` (16) distinct aliases remain. Its members stand in the byte order of `Alias`, which is
the byte order of their texts, and that order is the order of the stored list: a count and each alias as a text.
A decode runs the set's checking conversion from a list: a stored list of more than 16 distinct members is
`FormError::InvalidValue`, and a stored list out of order or with a repeat is `FormError::NotCanonical`, as an
authority's sets are. So 17 stored members of which 16 are distinct are `NotCanonical`. Weighed: a plain list
with the count bound in the scope's well-formedness rule, about 30 lines less; a seventeenth alias would then
make the scope's whole chain ill-formed, so a naming field would take authority away. The type offers
`AliasSet::empty()`, `AliasSet::new`, its members in ascending byte order through `iter` and the bound
`MAX_MEMBERS`. The specification's decision 1 also names the set's length; the type leaves it out for now, since
no production code of this increment reads a scope's aliases, and the first reader that needs a length adds it.

`Purpose` is written by hand, since the bounded-text definition checks the bound alone. Its constructor and its
decode's conversion judge the text empty (`TextError::Empty`), then its length in bytes against 256
(`TextError::TooLong`), then each character against the hidden set (`TextError::HiddenPurposeChar`, the
variant appended last), so a purpose of 257 bytes that holds a line feed is `TooLong`. Every other character is
kept as given: letters of every script, combining marks and a space at either end. Weighed: `Statement`, with
4,096 bytes and many lines.

The hidden set is every control character (U+0000 to U+001F and U+007F to U+009F); U+2028 and U+2029; every
code point of the Default_Ignorable_Code_Point property of Unicode 18.0.0 (U+00AD, U+034F, U+061C, U+115F to
U+1160, U+17B4 to U+17B5, U+180B to U+180F, U+200B to U+200F, U+202A to U+202E, U+2060 to U+206F, U+3164,
U+FE00 to U+FE0F, U+FEFF, U+FFA0, U+FFF0 to U+FFF8, U+1BCA0 to U+1BCA3, U+1D173 to U+1D17A, U+E0000 to
U+E0FFF); and U+FFF9 to U+FFFB. Line feed and tab are in the set. The core writes the set out as these ranges
in one predicate of `crates/tod-core/src/records/text.rs`, which names the Unicode version. The set is part of
the stored form: a stored purpose that holds one of its characters is `InvalidValue`. The form starts strict,
so a later version may accept more with no stored purpose becoming unreadable, and it never has to refuse a
purpose it stored.

`ScopeState` joins the closed state enums in `crates/tod-core/src/records/states.rs`, with their attribute
lines: `Active`, then `Archived`, stored by declaration order as variants 0 and 1. A later variant is only
appended. Weighed: a flag or an optional time, neither of which takes a third state under the same field line.
No code of this increment reads `state`, `aliases` or `purpose`, and a write may set either state; what an
archived scope may do is package 11's.

The fields grant nothing. `Scope::new` keeps its five parameters and gives the nine values it gave before;
`Scope` gains no method; `Scope::is_well_formed` keeps its body; `decode` checks no rule between the four
fields; and the gate reads a scope's `authority` as before.

The place rule: a field that a ticket adds to `Scope` before the first deployment stands behind the last field
of the record's own that the default branch holds at that ticket's base, and ahead of the four common fields.
At this ticket's base that field is `budget`, so the record's own fields stand in this order: `id`, `parent`,
`goal_version`, `authority`, `budget`, `name`, `aliases`, `purpose`, `state`; then `scope`, `compartment`,
`created_at` and `schema_version`. No byte offset counted from either end of the other kinds' bodies moves, and
no golden of another kind changes.

The two `Scope` goldens, `scope_plain` and `scope_full`, change at level 1, with no level raise and no
conversion. The build plan's addition of 12 December 2026 asks for the fields "with a migration", and its
sentence "Existing scopes get their project name, an empty purpose and the state active" is met in the form
that has a subject today: the defaults of every scope that code builds. No stored `Scope` body of an earlier
binary exists, since no store outlives a test run, and "The rules that keep stored bytes stable" keeps level 1
until the first deployment and lets a golden change beside an entry that says why; this is that entry. A
default scope's body grows by 36 bytes: `20`, the 32 ASCII digits, then `00 00 00`. Weighed: raising `Scope`
alone to level 2, with a level for each kind, a frozen copy of the earlier shape and a conversion, at about 70
production and 190 test lines more and four recorded sentences replaced, to migrate bytes that stand nowhere.
The change is compatible in neither direction: neither binary is built to read the other's `Scope` body, and
that holds for every channel that carries one, a runner's record reply among them, since that reply carries the
stored body (`76-the-frame-s-body-bound-is-the-largest-stored-body-plus-a-rec.md`); a host and its runner peer
are built from the same change. The workspace holds no fallback read, no second struct of the earlier shape, no
conversion and no `serde`
attribute on the new types other than `try_from`. A store file made before the change is deleted, not
converted.
