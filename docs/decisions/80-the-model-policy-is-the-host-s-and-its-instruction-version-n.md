# The model policy is the host's, and its instruction version names it whole
Area: Kernel verbs

`tod_core::verbs::ModelPolicy` holds a model version, an instruction version, the instruction text and an output
limit, with the derives of `Lease` and a `new` over its fields in order. The host builds it, and a run supplies
none of its fields: the run's bytes for a turn are the `append` argument of `Kernel::model_call` alone.

The instruction version names the policy as a whole: a changed instruction text or a changed output limit is a
changed version, though the version's name says "instructions". The reason is that the version is the one field a
stored entry keeps of the policy beside the model, so an entry's reader tells two turns under different limits
or texts apart only by it. The kernel checks no relation between the version and the other fields; the host that
builds a policy keeps the rule. Inside one run the text itself stays: `model_call` refuses a turn whose
instruction text is not the first part of the run's last recorded request
(`80-model-call-is-the-one-path-to-a-model-reserved-before-and-se.md`), so a changed text starts a new run.

`tod_core::verbs::ModelOutcome` is closed: `Answered { output, stop, charge }`, `Faulted { recovery, charge }`
and `OverLimit`. `charge` is what the turn settled against its hold, and the hold's amount where the settle
failed. A settle that found no hold under the turn's id counts as failed here: the turn posted nothing, so it
reports the hold's amount, which is a conservative figure for the turn and no receipt of what the spend row
holds. The model that served stands in the output entry, where a reader of the run's trace finds it.
