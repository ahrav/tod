# The default name is the text of the scope's own id, and a field changes by a store commit
Area: Records

A scope's default name is the text of its own id: the 32 lowercase hexadecimal digits of the id's 16 bytes,
most significant first, leading zeros kept. One public function of the core gives that text,
`records::id_text(bytes: [u8; 16]) -> String`, and takes the 16 bytes that every id type's `to_bytes` gives, so a
later change that needs an id as text calls it too. `ScopeName::of(id)` calls it and cannot fail, since 32
digits of `0` to `9` and `a` to `f` are a valid label; `Scope::new` names each scope it builds so. The in-memory
sandbox adapter writes the same expression inline and keeps it.

No record holds a project name, so the id is the one name every scope has from its first write. Weighed: a
name drawn from the compartment, which every scope of the compartment would share. An operator names a
deployment's scopes by a later write.

A name, an alias set, a purpose or a state changes by a host's store commit that puts the scope as read, the
whole row with that one field changed, under the version read. A writer never builds the scope anew with
`Scope::new`, which would drop its parent, its goal version and the other fields it read. A scope built by
struct update from another scope's fields under a new id carries that scope's name until its builder sets one.

This increment holds no more than that. Names and aliases are not unique across scopes and resolve nothing; an
alias may equal a name; an alias keeps its exact bytes, so the first reader that shows one strips at its edge;
no rule orders the two states; and the path that admits and renames a scope is a later package's.

This file adds to "Labels are short lowercase names; text types are opaque bounded text"
(`3-labels-are-short-lowercase-names-text-types-are-opaque-bound.md`), "The state enums stay closed"
(`3-the-state-enums-stay-closed.md`), "Constrained types decode through their checks"
(`34-constrained-types-decode-through-their-checks.md`) and "The rules that keep stored bytes stable"
(`34-the-rules-that-keep-stored-bytes-stable.md`).
