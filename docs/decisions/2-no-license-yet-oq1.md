# No license yet (OQ1)
Area: Workspace

The repository carries no license file and no `license` field, and every crate sets `publish = false`. This is
the working assumption held for the repository's owner, who chooses the license before a crate is published or
an outside contribution is accepted. `publish = false` also keeps the workspace's own crates out of the
dependency policy's license check, because that policy sets its private-crate setting to ignore unpublished
crates.
