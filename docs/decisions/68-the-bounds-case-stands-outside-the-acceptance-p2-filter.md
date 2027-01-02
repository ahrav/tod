# The bounds case stands outside the acceptance::p2:: filter
Area: Invariant tests

Ticket 68 requires that `cargo test -p tod --test acceptance_p2 -- acceptance::p2::` match its two cases and
no other, and the plan for the ticket adds a third case: the largest arrival the spool's `append` takes,
taken in by the kernel's intake and bound by `bind`. That case stands in the same binary under `bounds::`,
so it runs with every run of the binary and the filter still matches two cases.
