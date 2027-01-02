# Minting refuses a time outside the 48-bit range
Area: Records

This replaces the clamp in "Ids are 48 bits of time and 80 random bits, minted by a pure function". With the
same draw, the last representable millisecond and the next millisecond minted identical ids. `mint` returns
`None` for a time of 2^48 milliseconds or later, so ids minted at different milliseconds sort by time.
