# One port error, in its own module
Area: Records

`PortError` stands in `crates/tod-core/src/port_error.rs`, beside `records`. Every fallible port method returns it
except the record store's commit, which returns its `CommitError`; the record store's reads return it, so it
precedes every port. `Clock::now` and `Entropy::next_u128` return their value alone. It holds a `PortErrorKind`
and a detail for a person to read. Each kind is defined by what the adapter knows of the call's effect:
`Unavailable`, the adapter knows the call took no effect, because the port was not reached or declined it on a
condition that can pass, such as a rate limit; `Refused`, the adapter knows the call took no effect, because the
port rejected it definitively; `OutcomeUnknown`, the request may have left and no valid answer came back, as after
a lost response, a dropped request, a timeout or reset after sending, or a response that fails validation. On a
read, `OutcomeUnknown` is a failed read. The kind is `#[non_exhaustive]`, so the core can add a kind without
breaking a match in another crate. A caller outside the core that acts on a failed call treats a kind it does not
know as `OutcomeUnknown` on a call that writes, which keeps an unknown kind out of `Failed` (I2), and as a failed
read on a read; a test that expects one exact kind may still fail on any other.

`PortError::new` keeps a detail of up to 1,024 bytes whole and cuts a longer one at a character boundary,
ending it with `\u{2026}` within the bound, so the failure an intake cursor stores stays bounded, a reader sees
the cut, and the constructor never fails. The mark is a hint for a person: a complete detail can end with the
same character, and the two forms are not told apart. `Display` writes the kind as a phrase (`unavailable`,
`refused`, `outcome unknown`), then `": "` and the detail where the detail is not empty, with control
characters, the backslash, the Unicode line and paragraph separators and the bidirectional formatting
characters written as escapes, so a line feed and a literal backslash and `n` display apart; `detail()`
returns the detail as kept, unescaped. The escaping covers `Display` alone and can make its output longer than
1,024 bytes.
