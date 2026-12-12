# Episode 2 waits for a claimable successor lease
Area: Simulation rig

This replaces the successor-token and expiry conditions for episode 2 in
`26-how-each-episode-meets-its-trigger.md`. The other trigger conditions and episodes stay the same.

The other slot claims at the later of the store's current reading and one millisecond past the stored
expiry. Its new fencing token and its new expiry must both be strictly below `u64::MAX`, as `Kernel::claim`
requires. If either cannot be issued, the episode stays pending. Otherwise a claim refused for lack of
token or clock range would consume the episode without testing a stale holder.
