# The store's own scope is the last scope id
Area: Records

`ScopeId::STORE` is the scope id with all 128 bits set, the last value of the id's range; it adds one constant to
"Ids are 48 bits of time and 80 random bits, minted by a pure function", and every minted scope id sorts at or below
it. `Scope::store(created_at)` builds its record: no parent, the empty authority, a budget of zero, no pause time,
and the compartment of its own id, so the record is well formed. No scope names it as parent, so no chain walk loads
it. The record holds the store's pause: the store is paused while it holds a time. It exists from a store's first
pause on and nothing deletes it; `pause` and `resume` of the operator's commands write it, and no kernel verb puts a
`Scope`.
