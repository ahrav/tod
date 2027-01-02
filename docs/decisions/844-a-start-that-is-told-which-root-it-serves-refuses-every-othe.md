# A start that is told which root it serves refuses every other root and an absent one
Area: Service

Ticket 844, an addition to the start of issue #209. Where `data` is absent a start makes a fresh root and serves it. That is
right once in the life of a root. Later an absent `data` says that the disk of the root is not there, and the fresh root
answers posts with 202 while the real one stands untouched. A root that another start left at the path is served the same way.

## The rule

1. **The id of a root** is the id of the scope of its source `intake`. A first start commits that scope ahead of the rename
   to `data`. It is drawn from the host's clock and entropy. No word of the binary changes it, and a whole copy keeps it. A
   root that a drill, a load or a fixture makes from a seed can repeat one, and none of them is a root of a service.
2. **The setting** `TOD_ROOT` holds that id as 32 lowercase hexadecimal digits. `main` reads it in the arm of `tod serve`
   alone. Any other value ends the start at status 1 with `tod serve: root: TOD_ROOT: outside its form`, ahead of any path.
3. **The look** (`look`, `crates/tod/src/serve/setup.rs`) stands ahead of every step of today's start that reaches the disk.
   `var`, `var/tod` and `data` have to stand as directories of the run's user. It takes the locks of the last two, and the
   start keeps both to its end: it locks `data` no second time and builds none. By `Rows` of `tod-store-sqlite` it reads the
   cursor of `intake` and then its scope, from the main file and the whole commits of the log, at layouts 2, 3 and 4. It
   opens no handle of the engine. The same id goes on into today's start, which checks all that it checked before.
4. **A refusal writes nothing:** no byte, no mode and no name. An old `health.json` keeps the word of the process before, and
   the line on standard error with status 1 is the word of this start.
5. **Without the setting** every start, every refusal and their order are those of today.

Behind `tod serve: stores: <path>: ` a refusal reads `absent, and TOD_ROOT names a root that stands`, `TOD_ROOT differs from
the stored root, <id>`, `a rollback journal stands beside the store`, `no record store`, `not read: <what>`, or `the cursor of
intake or its scope does not read as a root scope`. A held root keeps `tod serve: another process holds the root`.

## What was weighed

- *A word that only forbids a fresh root* serves another root at the same path.
- *The id of the file system* names a volume. A root that was laid back on another volume would be refused.
- *A mark file* is a new name in each root, and no root of an earlier build holds it.
- *A line of `tod status`* changes its output for each reader. The refusal under 32 digits `f` prints the id.

## The limits

- Two hosts that each hold a whole copy of one root both pass. Which copy serves, and how fresh it is, stays the
  deployment's duty. There this does not keep "Losing a worker or a host loses no work" by itself.
- A start with no setting still makes a fresh root over an empty mount point. This does not keep the same promise there, and
  the runbook's page of a first configured start says so.
- An earlier build passes over the setting, so on the way back this does not keep the rule of this file's title.
- A `var` or a `var/tod` whose mode keeps its user out ends a named start, where today's start sets the mode first. A refusal
  changes no mode, by item 4. This touches no promise.
- Where the main file and its log are not of one life, the look answers what the engine would, and a refusal can print that
  id. Under a matching name the landed check of entry 493 judges the pair. This touches no promise.
