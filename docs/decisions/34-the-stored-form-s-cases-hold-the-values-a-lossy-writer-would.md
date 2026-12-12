# The stored form's cases hold the values a lossy writer would change
Area: Stored form

This entry adds to "The rules that keep stored bytes stable". A planted-defect probe of the cases under
`records::form::` found that a writer or a reader could pass them while it changed a value the fixtures never held:
a text with a tab, a byte order mark or upper case, a text or a list cut at a length the fixtures stayed under, an id
or a hash of all zero bytes read as absent, a set written in another order than its members' bytes, an enum number
past the last read as a known variant. A later edit can make each of these changes through a `serde` attribute or a
hand-written encoding, which the consequences above rule out, and the cases are what refuses such an edit. The cases
therefore hold:

- a source key, the delivery bytes, each bounded text and a port error's detail for 24 characters (white space,
  control characters, both cases, a combining mark, a byte order mark and every UTF-8 width), each at the start, in
  the middle and at the end of a text, and each text at its bound written whole;
- each label type against every ASCII byte: its 39 bytes are read and the other 89 are refused;
- `u64::MAX` in each numeric field, an id, a hash and an operation id of all zero bytes and of all one bits, in a
  body and as a key, and each optional id, time and failure set to zero bytes;
- each of the six lists with 128 members in descending order, two neighbours equal and a later member equal to
  them; an authority's two sets in the byte order of members that differ by case, by a leading space, by a trailing
  number, by UTF-8 width and in an id's first, last and high bits; and a read set of 65,000 members whose last two
  are exchanged, which is `NotCanonical`;
- a `Wait` in each of its four states, the first unused number of each stored enum, a newer tag at each varint
  width, shortest and padded, and a body version above 32 bits;
- the level 1 bound of each label, each bounded text and the detail as a literal, `MAX_BODY_LEN` as a literal, and
  the length at which the bounded output asks for each capacity;
- a record of each kind whose fields of one type hold one value: a scope that is its own parent and reads its own
  compartment, a task that is its own parent, a link from a subject to itself, a wait whose deadline is its
  creation, a note that cites itself twice. `decode` judges no field against another, so each decodes as stored.

The golden table stays at 21 bodies. The added bodies are built inside their cases from the same fixtures, so no
golden constant is added or edited. One change of a record passes the cases under `records::form::`: `Wait.trigger`
and `Wait.cancel_rule` declared in each other's place. Each has one variant, written as `00`, so no stored byte
changes, and `records::nine_records_keep_the_plain_form` fails. The first second variant of either enum needs a
`Wait` body that holds it.
