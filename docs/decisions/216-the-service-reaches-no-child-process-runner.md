# The service reaches no child-process runner
Area: Service

R11 of issue #209 reads "`tod` holds no dependency on the child-process runner", and SV-16 of its catalog reads
"`tod` holds no dependency on the child-process runner". The package `tod` holds the optional dependency on
`tod-runner-child` behind the default feature `runner-child` as
`84-the-child-process-runner-is-built-behind-a-descriptor-check.md` landed it: that ticket put the feature into the
defaults so that the case of `crates/tod/tests/start.rs` runs under the workspace's default-feature test run, and it
rests the edge on the clause that no command of the binary starts a run or a worker. This ticket keeps that edge
by the decision panel's ruling, and in place of the two sentences it holds a narrower rule: the service's modules
name no item of `tod-runner-child`, and the service builds and passes its cases with the feature `runner-child`
off. The case `the_service_names_no_item_of_the_child_process_runner` of `crates/tod/tests/serve.rs` searches the
service's modules and its test tables for the crate; the pull request states the build and the run of the
service's cases without the feature.

The narrowing holds until the first command of the binary that steps a worker, which by issue #209's own words is
`load concurrent` of its sixth pull request. The feature set of a binary that runs a worker is ruled with that
ticket before it lands, and from that ticket on the search reads every file of `tod` on the path of a command
that steps a worker.
