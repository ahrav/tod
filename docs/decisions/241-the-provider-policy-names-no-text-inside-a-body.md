# The provider policy names no text inside a body
Area: Kernel verbs

`tod_core::verbs::ProviderPolicy` holds a model version, an instruction version and an output limit. The host builds it
and a run supplies none of its fields: the run's bytes for a call are the `body` argument of `Kernel::provider_call`
alone. This adds to `80-the-model-policy-is-the-host-s-and-its-instruction-version-n.md`, whose `ModelPolicy` also
holds an instruction text.

- **`max_output` is in the adapter's unit,** as the field of `ModelPolicy` is. The quote reads it, `forward` is handed
  it, and by sentence 2 of the file on `forward` an adapter refuses a body whose own limit stands above it.
- **`instructions` names the policy whole.** Each stored entry of a call keeps this version, so a changed output limit is
  a changed version. The `request` and the `fault` entry keep the policy's model beside it, and the `output` entry the
  model that served. A provider request can hold instructions of its own. Those are bytes of the body, the kernel does
  not read them, and the version says nothing about them.
- **The turn's form of the policy.** The verb makes a `ModelPolicy` with an empty instruction text from the policy's two
  versions, because the model path's private turn takes that type. The empty text reaches no entry and no request.
