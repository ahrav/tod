# Sweep failures retain the evidence from the run that failed
Area: Simulation rig

This replaces the oracle-off failure format in the preceding entry. Either mode includes the failure detail,
fault words, digest and trace tail: a failure with the oracle off can pass when rerun with it on. Only
oracle-on failures include the two replay commands, since both commands enable the oracle.
