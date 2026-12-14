# The store's own scope is the last scope id
Area: Records

`ScopeId::STORE` is the scope id with all 128 bits set, the last value of the id's range; it adds one constant to
"Ids are 48 bits of time and 80 random bits, minted by a pure function", and every minted scope id sorts at or below
it. `Scope::store(created_at)` builds its record: no parent, the empty authority, a budget of zero, no pause time,
and the compartment of its own id, so the record is well formed. The kernel's chain walk stops at the store's id as
an unresolved chain before it loads that row, so a scope that names it as parent resolves no chain. The key is
reserved by its writers: neither `ScopeId::mint` nor the record's validation refuses a scope at it, and the operator's
`pause` and `resume` commands of U8, a later unit, are to be its only writers. `bind` and the mark read a row there
whose fields other than `created_at` and `paused_at` differ from `Scope::store` as `Unavailable`. The record holds the store's pause: the store is paused while it holds a time. It exists from a store's first
pause on and nothing deletes it; `pause` and `resume` of the operator's commands, U8's later work, are to write it, and no kernel verb
puts a `Scope`.
