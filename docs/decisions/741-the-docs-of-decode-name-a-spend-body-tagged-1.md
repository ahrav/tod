# The docs of decode name a spend body tagged 1
Area: Stored form

Three statements of `528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md` end with the change of ticket 741. It
corrects the rustdoc that the first two describe, and the third was too wide. `decode` and the stored form stay as they are.

- "The rustdoc of `decode` names `Event` and `TraceEntry` alone among the kinds it reads below their level". It now names a
  `Spend` with the tag 1 beside them, and gives `Malformed` for a `Spend` with the tag 2 in at most `MAX_BODY_LEN` bytes.
- "a cause that the doc of `FormError::Malformed` does not list". That doc now lists it.
- "A tag above 3 is `NewerThanReader` with the reader 3." Only a tag in its shortest form is. One that carries a needless
  byte is `NotCanonical`, as the docs of `decode` state for every kind.
