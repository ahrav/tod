# The scope fields' cases hold what a planted defect would change
Area: Records

This entry adds to "`Scope` gains four fields in its level 1 shape"
(`136-scope-gains-four-fields-in-its-level-1-shape.md`) and "The default name is the text of the scope's own id,
and a field changes by a store commit" (`136-the-default-name-is-the-text-of-the-scope-s-own-id-and-a-fie.md`).
A probe planted defects one at a time in the code of the four fields, in the stored form's decode and in the
two record stores, and ran the workspace's cases against each. At the head before this entry the cases of the
four fields caught 146 of 163. The cases below are the ones a faulty build passed without.

- **An alias set compares its members byte for byte.** The set's unit case builds a set from `ci`, `CI `, ` CI`
  and `CI` and holds four members in byte order, and the stored form's case reads the same four back from a
  stored list. A set that counts two aliases as one where they differ in ASCII case or in an outer space fails
  both, at the constructor and at the decode's conversion.
- **The four fields carry no rule between them.** `a_full_archived_scope_is_well_formed` holds
  `Scope::is_well_formed` equal to `scope == id` under each of the 16 settings of `name`, `aliases`, `purpose`
  and `state`, for a root scope and for a delegated one, with an alias equal to the name in the settings that
  set aliases. `a_scope_with_any_setting_of_its_four_fields_decodes_as_stored` reads each of the same settings
  back from its stored bytes. A well-formedness rule or a decode rule that reads one of the four fails one of
  the two.
- **A versioned put changes the four fields.** The record store port's suite changes a scope's `name`,
  `aliases`, `purpose` and `state` beside its `created_at` in the record it puts under `Version(1)`, and reads
  the changed record back at version 2 from each store. This is the commit by which a host changes a field: the
  scope as read, with the field changed, under the version read. A store that keeps one of the four from the
  stored row on such a put fails the suite.
- **The public items stay public.** A doc example on `id_text` and one on `AliasSet::new` reach `id_text`,
  `AliasSet` and `AliasSetError` through `tod_core::records`, so `cargo test --doc` fails where the records
  module exports one of them no longer. The alias set's unit case holds `AliasSet::empty()` in a `const` item,
  so the case fails to build where `empty` is no `const fn`.

Two limits stand.

- The suite's full scope holds a purpose of 256 bytes in 255 characters, since one of its characters takes two
  bytes. A store that cuts a purpose at 255 characters reads that purpose back equal. Both adapters store a
  record's body as its bytes, whole, and the suite's alias of 256 characters fails a store that cuts an alias so.
- The cases of the core and of the stores observe no kernel verb. A gate that reads a scope's `state` passes
  them: the five authority cases of the kernel and of the sealed file build each scope `Active`, and what an
  archived scope may do under the kernel's verbs is package 11's.
