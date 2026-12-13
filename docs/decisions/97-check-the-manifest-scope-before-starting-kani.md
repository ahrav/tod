# Check the manifest scope before starting Kani
Area: Formal evidence

This replaces rule 1 of `97-one-runner-cargo-xtask-formal.md`. The text check must see the same flag table
that Kani reads. A line that looks like a header inside a multiline string is not a table; an escaped key
can name Kani without containing the literal text `kani`.

The root and core manifests must be readable UTF-8 regular files whose canonical paths equal their paths
under the canonical checkout root. Otherwise the runner returns `UNRUN kani table: <path> unreadable`.
This prevents a link below the root from resolving differently in the runner's and prover's directories.

The root manifest must contain the literal header `[workspace.metadata.kani.flags]` immediately followed
by `package = ["tod-core"]`. Only blank lines may follow in that table: a blank line does not end a TOML
table. Every root line containing `kani` must be the header. In the core manifest, a line containing `kani`
must set the exact key `unexpected_cfgs` in `[lints.rust]`. A header can start after spaces or tabs in either
manifest. A backslash or either triple-quote delimiter anywhere in either manifest breaks the rule. A text
violation gives `UNRUN kani table: <path> line <n>`; a missing required line at EOF names the next line.
