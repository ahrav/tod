# The parent's close is witnessed by the numbers of the descriptors the stores keep
Area: Workspace

This replaces one sentence of `docs/decisions/40-the-package-tod-wires-the-two-stores-behind-two-features.md`:
that the unit case `the_roots_parent_is_closed_before_either_store_is_made` "requires the record store's file to
hold that descriptor's number after `create`". The rest of that entry stands, and so does the case's claim: the
descriptor of the directory that holds the root closes behind its sync, before either store is made.

The witness changed because it rested on the order of the record store's opens. It held where the first
descriptor that the record store's `create` opens and keeps is its file. Ticket 160 opens each directory's handle
before an entry is made in it, so the record store's `create` opens a handle on the root and one on its own
directory ahead of its file, and closes both behind their syncs. Its file then stands two numbers above the
parent's, and after `create` no descriptor stands at the parent's number.

The case now names no open of either store. It runs its child process twice, each alone, where each open takes
the lowest free descriptor number, and lists the descriptors that the two stores keep after `create`. The first
run is the wiring as it stands. The control opens 32 spare descriptors ahead of the wiring, so the wiring's own
handle on the parent stands above them; its sync of the parent closes the spares and keeps a duplicate of the
parent's handle open across the stores' creation. The duplicate takes the lowest spare number, which is the number
of the parent's descriptor in the first run, and the control's stores are made beside it on spare numbers below
the wiring's own handle, so their numbers are the same whether or not the wiring closes that handle. The case
requires every descriptor that the stores keep to stand one number lower in the first run than in the control:
the parent's number was free while the first run's stores were made. Two further assertions hold the control's
shape, the duplicate at the first run's parent number and the control's stores below the wiring's own handle.
Each child first opens a descriptor on each free number below its highest open one, so that its free numbers are
one range whichever descriptors it inherits.

The duplicate alone is the weaker form: it takes the number above the parent's, the wiring's close frees the
parent's number in both runs, and a wiring that closes the parent behind both stores passes. With the spares, a
wiring that closes the parent behind both stores fails the case, and so does one that closes it between the two
stores. The comparison covers the descriptors that the stores keep. A store that held more than 31 descriptors at
once would fail the assertion on the control's shape, which names the bound.
