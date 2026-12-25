# call and forward spend correlation ids in one set
Area: Ports

This replaces one sentence of point 2 of `80-the-model-access-port-after-its-first-caller.md`: "The reach of a spent id
is one adapter value and `call` alone". The reach is now one adapter value and both sending methods, `call` and
`forward`. The third sentence of the rustdoc of `ModelAccess::call` gains the second method, and its other sentences
keep their bytes.

A correlation id pairs one reservation with one attempt. With a set for each method, a caller that asked both methods
under one id would send twice against one hold, and the cap would count one of the two. With one set the second
attempt answers `Invalid` and sends nothing, whichever method made the first.

The rest of the rule stands as it was. `submit` keeps ids of its own: it takes an id that `call` or `forward` spent as
new, and an id that `submit` took is fresh for either. Another adapter value keeps another history. A later attempt
under a spent id answers at once and waits for no other. The id is spent by a faulted attempt as by an answered one.
