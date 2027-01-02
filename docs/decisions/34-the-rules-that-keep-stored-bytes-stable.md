# The rules that keep stored bytes stable
Area: Stored form

No map, float or pointer-sized integer stands in a stored type. A set such as `Authority` encodes in sorted order,
so the `Ord` of a set's member type is part of the stored form. Fields keep their order and their types. Enum
variants are only appended; serde numbers them by declaration order, whatever discriminant they carry. A record
gains a field only at its end, after every existing field, with a default. At level 1 the four common fields end
each record, as "The nine records keep one plain form, frozen at the seal" has it; that layout describes the level 1
shape, and a field added later stands after `schema_version`. The wire format reads a struct as a fixed sequence of
fields, so every added field is a level change, and the conversion from the frozen copy of the old shape supplies
the default. Every change of stored bytes, or of the values a stored type accepts, raises the level by one in the
same commit. A writer stamps a level only on values that level accepts: a record that holds a variant or a value
first accepted at a newer level, whether read from a store or built in memory, is written at that newer level or
refused with a named error, and never mapped to an older value. Key bytes and index column bytes never change, and a
new projection is a new column. The values a stored identity accepts, the key identities and `DeliveryId` among
them, never narrow: a key, a reference in a body and an index column all hold the same identity, so a change that
refuses an identity once accepted needs a migration of keys, references and index columns together, which a level
raise of the body alone does not give. A golden constant is never edited. The rules bind from the first store that
outlives a test run, the first deployment's. Until then the level stays 1, and a golden changes only beside an entry
of this file that says why.

A level raise is read before it is written. The level is both what the writer stamps and the highest level the
reader takes, so a binary rolled back past a raise refuses the new bodies with `NewerThanReader`. The first raise
designs its own rollout: it splits the reader's highest level from the writer's level, replacing "the form adds no
second constant", and it states which release raises a store's form level and how the open-time and commit-time
checks of the store's level treat a release whose reader level is above its writer level. A release that reads a
record at a newer level writes it back at that level or refuses the put with a named error, and never narrows it,
so a read followed by a put drops no field.

The key bytes order a kind's keys; the delivery bytes serve lookups by equality alone, since their length prefix
sorts the source `b` before `aa`.

Three consequences follow for later shapes. A frozen copy of an old shape names only frozen types and literal
defaults, so a later change of a live type cannot move the old bytes. No `skip`, `skip_serializing_if`, `flatten`,
`untagged` or `tag` attribute stands on a stored type, since each makes the bytes depend on more than the field
values in order; the same holds for `default`, `other`, `with`, `serialize_with`, `deserialize_with`, `from` and
`into`. The one `serde` attribute on a stored type is `try_from`, and the one hand-written encoding, the minted
ids', writes fixed-size bytes that the goldens pin. And `T` to `Option<T>`, an array to a list, and `u8` to a wider
integer each change bytes, so each is a level change. Widening among `u16`, `u32` and `u64` keeps the bytes and
changes the values a type accepts, and a signed integer or a `bool` in place of an unsigned one changes the meaning
of a byte; each of these is a level change as well.
