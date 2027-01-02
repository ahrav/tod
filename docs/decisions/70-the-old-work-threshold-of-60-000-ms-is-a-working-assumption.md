# The old-work threshold of 60,000 ms is a working assumption
Area: Kernel verbs

`PENDING_AFTER_MS`, the old-work threshold a new cursor takes, is 60,000 ms. The campaign's lead holds it as a
working assumption taken from the budget of the measure `oldest_pending_age` (60 s) and from no measurement; no
command sets a bound or a threshold. The first deployment's readings replace it (the specification's OQ2).
