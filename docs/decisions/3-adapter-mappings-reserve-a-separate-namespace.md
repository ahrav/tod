# Adapter mappings reserve a separate namespace
Area: Records

This qualifies the mapping rule in "Labels are short lowercase names; text types are opaque bounded text".
An adapter that maps native values reserves a subset of valid outputs for mappings. It encodes literals in
that subset too, so a native delivery key equal to the mapped form of a longer key still gets a distinct
`DeliveryId`. A key that an intake adapter takes for a delivery that carries none stands in that subset as well,
and it never equals a literal key, a mapped key or another delivery's taken key of its source, so dedupe can never
drop a distinct delivery. The first intake adapter's ticket shows this by a test. The mapping must be stable
across workers and restarts and one-to-one over the supported native values. If the adapter cannot meet those
conditions within the bound, it fails the read without advancing or acknowledging the cursor.
