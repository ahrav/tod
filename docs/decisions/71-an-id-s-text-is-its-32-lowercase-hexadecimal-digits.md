# An id's text is its 32 lowercase hexadecimal digits
Area: Records

Each minted id, every type that the `minted_id!` macro defines, has one text: the 32 lowercase hexadecimal digits of
its 16 bytes, most significant first. `Display` writes it and `FromStr` reads it. `FromStr` checks the length and
that every byte is `0` to `9` or `a` to `f` before the numeric parse, so a sign, a `0x` prefix, an upper-case digit,
white space, a non-ASCII digit and every other length are refused with the unit error `IdTextError`. One id has one
text, and no id is matched by a prefix of its text. `Debug` and the stored form stay as they were.

A task id minted at 1 ms with the draw 2 prints `00000000000100000000000000000002`, and `ScopeId::STORE` prints 32
times `f`. This settles the text form of ids that the decision "Ids are 48 bits of time and 80 random bits, minted by
a pure function" left for later.
