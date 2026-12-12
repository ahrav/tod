# The engine loads no stored row past 4,194,304 bytes
Area: Intake spool

Every connection the crate opens sets the engine's length limit to 4,194,304 bytes. A row that `append` stores
stays under 2,097,152 bytes, so the limit refuses no row of the spool's own. A stored row past the limit, which
only another program can write, fails the read with the engine's code 18 before the engine loads it: the read
answers `Unavailable` and the handle closes, as for any engine error. A row under the limit and past a bound of
`append` is loaded and answered as damage. Before this entry the engine loaded a stored cell of any length up
to its own default of 1,000,000,000 bytes before `read` checked it. The limit is `rusqlite`'s `limits` feature,
which adds no crate.
