# The spend fixture detects rounding of large charges
Area: Invariant tests

The full `Spend` conformance fixture stores `u64::MAX - 1` in `settled`. A store that converts the sum to
`f64` rounds it to 2^64. The cast back to `u64` saturates at `u64::MAX`, so the suite detects the changed
value on readback. Using `u64::MAX` itself would hide the loss of precision.
