# What `decode` checks across fields
Area: Stored form

Nothing beyond the tag rule and the canonical check. The two cross-field rules of the records, a scope's own `scope`
(`Scope::is_well_formed`) and a task's holder and expiry (`Task::is_well_formed`), stay with the kernel, so a body
that breaks one decodes as stored. The canonical check above compares bytes and reads no rule between fields.
