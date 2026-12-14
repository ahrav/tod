# The hidden set, its cost and the first channel adapter's duties
Area: Tasks, ledger and gate

**The strip.** The writer of envelope format 1 decodes the run's bytes as UTF-8 by the standard library's lossy
decoding, with one U+FFFD for each maximal ill-formed sequence (`ff` gives `ef bf bd`; `f1 80 61` gives one
U+FFFD and `a`; `c0 80` gives two U+FFFD). It then drops every character of the hidden set but line feed and
tab, by the predicate `Purpose` uses ("`Scope` gains four fields in its level 1 shape",
`136-scope-gains-four-fields-in-its-level-1-shape.md`). The set is every control character (U+0000 to U+001F
and U+007F to U+009F); U+2028 and U+2029; every code point of the Default_Ignorable_Code_Point property of
Unicode 18.0.0; and U+FFF9 to U+FFFB. So no control character but line feed and tab stays, no bidirectional
control, U+061C, U+200E and U+200F among them, and no joiner or variation selector. The strip uses code points,
not display width: it keeps combining marks outside the set, such as U+0301 COMBINING ACUTE ACCENT. A terminal
escape sequence without its introducer is plain text, so the strip disarms every such sequence with no parser.
Stripping a stripped body changes nothing, and an empty body is legal.

**The label is inert by its alphabet.** A `ScopeName` holds lowercase ASCII letters, digits, `_`, `-` and `.`
alone.

**Where the strip runs.** At the intent alone. The mark, a send again, the reader and a later release change no
byte of a stored envelope and refuse none for a character of its body. The strip is the writer's behaviour and
no part of format 1, so a later set reaches the messages formed after it. The kernel rewrites no link.

**The cost.** Joiners and variation selectors go, so some scripts and emoji sequences reach the owner changed.
This is the choice of "hidden Unicode" as the whole hidden set, which the decision panel ruled. Weighed: the
bidirectional and tag ranges alone, which keep those texts whole and leave those channels open, and which the
panel refused; refusing a live body in place of stripping it, which would let one stray character of a run's
output hold a message to the owner back; a rule that keeps a selector where it belongs, which needs the emoji
data and is left to the security suite's cycle.

**What the rule leaves open.** Look-alike letters reach the owner as written. Format 1 bounds no body: the
stored bytes are at most the header plus three times the run's bytes. Nothing bounds the count or the rate of
messages. No link is rewritten.

**The first channel adapter's six duties.** The first adapter that carries messages to the owner registers
under `owner` and owes these:

1. Decode with the core's reader, `tod_core::message::read`.
2. Render the label, the task id and the body as plain text, whatever set stripped the body.
3. Make no link live and load no remote content.
4. Present UTF-8.
5. Render the header on lines of its own, in a place or a form that body text cannot produce.
6. Give a receipt that holds no byte derived from the payload or its hash, since a run reads the receipt as stored.
