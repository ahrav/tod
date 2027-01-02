# A quote allows three tokens a byte and an answer above it pauses the service
Area: Model access adapter

Ticket 787. The source says: "The cap holds under concurrent requests." The kernel keeps its book by the quote, and the
provider's bill stays under the cap only while no call is billed above its quote. The quote counted one input token for
each byte of a body, and a public reading counts 13 for a text of 10 bytes.

**The quote** is `price_in * (3 * len + framing) + price_out * max_output`, saturating. By that page the service brings
a text into another form ahead of its count, which can be up to three times as long. No bound of the provider covers
every body, so `TOKENS_A_BYTE` is an allowance under what is known. By the ticket, the greatest share in 123 answered
calls of two deployed roots was 0.384 tokens for a byte. The units of a region's window stay one for each byte: they
bound a rate, and a call that the service refuses for its rate costs nothing.

**The first answer above its quote.** `ModelCli` prices all input counts of an answer, those of the cache among them, and
its output, ahead of holding the cost to the quote. Where that price is above the quote it returns the answer at the
quote and keeps the figures as `ModelCli::excess`. While they stand, `forward` and `call` refuse each call unsent as
`Invalid`, with its id spent.

**The pause.** The kernel's port is `tod_model_cli::Followed`, the adapter with one function behind each `call` and
`forward`. Where an excess stands, that function pauses the store by the function of `tod pause`, and the answer is handed
on behind it. So the pause outlasts a death or a stop behind the answer, and the next start makes no call. The kernel
settles under that pause: the answer is stored, its charge is settled and no hold stays. `Stepper::step` calls the same
function behind its pass, for a pause that did not commit. Once a pause has committed, the excess is cleared and one line
on standard error gives the input tokens, the bytes of the body, the price and the quote. It names no text of the body and
no model. Where the pause does not commit, the answer is handed on, no line is said, the adapter goes on refusing, and the
next step tries again. The pause outlives a restart and ends by `tod resume`. The wrapper stands in the adapter's crate,
since `655-no-text-under-the-package-tod-s-src-implements-a-port-of-the.md` admits no port under `crates/tod/src`.

**The sentences that end.**
- `543-a-forwarded-body-is-checked-against-a-closed-form.md`: "A text token covers at least one byte of the body, and
  `framing` holds what the service counts beyond." It stands for the units alone. And "No line of this crate has to
  change to cover it: `price_in` can be given as the rate times the greatest count of tokens a byte."
- `543-an-answer-costs-at-most-its-quote-and-each-ending-has-a-clas.md`: "**The quote** is `price_in * (len + framing) +
  price_out * max_output`, saturating, from the given values alone."
- `544-a-region-s-budget-admits-a-call-before-its-child-starts.md`: "**A call's units** are the sizes of its quote: its
  length, `framing` and its output limit, saturating." And "Three more stand there as `Invalid`: a model outside its
  form, a given region outside its form, and a call above a region's whole budget." A call behind an excess is a fourth.

**Limits.** *The cap* is the source's sentence above.
- The allowance is no proof. This does not keep the cap for the calls in flight when a body is billed above it: one today.
- A death inside the call leaves nobody with the answer, and the whole hold is charged. This does not keep the cap for a
  bill above that hold.
- An output read as no answer is not priced (issue 817 is to take it), and a price given below the service's rate lowers
  the quote too. This does not keep the cap for a bill above the quote in either case: no line tells of it.
- While a pause does not commit, sessions start, lose their call at no charge and end, and no line tells why. It touches
  the time to a report. A death or a stop in that time loses the excess: this does not keep the cap for one more such call.
- A call with no answer, or a death inside one, charges the whole hold, whose input part is three times as large now. It
  touches the cost of a report, which can read too high by it. A scope near its cap refuses a call earlier, which touches
  no promise: that refusal is the cap.
- The pause is the whole service's. One body billed above the allowance, which a stranger's text can be, stops the model
  work of every project until an operator resumes. It touches the time to a report. Posts are taken in meanwhile.
