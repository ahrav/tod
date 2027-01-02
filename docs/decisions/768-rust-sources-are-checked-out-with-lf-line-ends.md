# Rust sources are checked out with LF line ends
Area: Workspace

The root `.gitattributes` holds the line `*.rs text eol=lf`. Git then writes the line ends of a Rust source as the
index holds them, under every value of `core.autocrlf` and `core.eol`, and stores LF when such a file is added.

The case `records::nine_records_keep_the_plain_form` of `tod-core` embeds `src/records/day_one.rs` and finds each
record by its derive line between two line feeds, with the struct line behind it. With `core.autocrlf` at `true`, a
checkout without the attribute holds CRLF there, and the case fails on a correct source. The attribute gives every
checkout the text that the case reads, so the search stays exact.
