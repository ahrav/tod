# The reader of referenced values is a child of the platform's client
Area: Listener and gate

At each start the entry resolves three references once each, through the reader of the new crate
`tod-reference-reader`. Each is the name of a value of the platform's secret store: `TOD_TLS_KEY`, a sealed value
that holds the listener's private key as PEM text; `TOD_TLS_CERT`, its certificate with its chain; and
`TOD_FRONT_CERT`, the trust anchor. `main` reads the three names from the environment from PR8 on; at this head the
entry takes them as `tod::serve::References` from its caller. No key stands in a file, a log or an error.

The reader is one type, `Reader`, with one function, `Reader::read`. It starts the platform's command-line client
as a child at a path that the entry takes as an argument and reads the child's output through a pipe into a buffer
of one allocation, `Zeroizing<Vec<u8>>`, which is zeroed on release; the value comes back as `Zeroizing<String>`.
The facts that LS-10 leaves open:

- The reference's grammar: ASCII letters, digits, `_`, `.`, `/` and `-`, not empty and with no leading `-`, so a
  reference is never read as an option. A reference outside it starts no child and reads `Fault::Reference`.
- The child's arguments, in order, from the client's public command reference for reading one parameter
  (https://docs.aws.amazon.com/cli/latest/reference/ssm/get-parameter.html): `ssm get-parameter
  --with-decryption --output json --no-cli-pager --cli-connect-timeout 2 --cli-read-timeout 5 --region <region>
  --name <reference>`. The region is the value of `--region` of the service's line.
- The answer: one JSON document, of which the reader reads `Parameter.Type` and `Parameter.Value`. A sealed value
  is one whose `Type` is `SecureString`, and the key, read as sealed, is refused with another type
  (`Fault::Clear`). The two certificates are read with any type.
- The child's environment is cleared and then set to fixed values alone, from the client's public page of
  environment variables (https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-envvars.html):
  `AWS_CONFIG_FILE` and `AWS_SHARED_CREDENTIALS_FILE` at `/dev/null`, `AWS_METADATA_SERVICE_NUM_ATTEMPTS=1`,
  `AWS_METADATA_SERVICE_TIMEOUT=1`, `AWS_MAX_ATTEMPTS=1`, `HOME` at `var/tod/client` of the root, which is also the
  child's working directory, `AWS_CLI_SESSION_ID_DISABLED=true` and `BOTO_CONFIG` at `/dev/null`. The session
  variable is absent from the public
  page; the client's own source, `awscli/telemetry.py` of version 2.38.0 as packaged on the builder's aarch64 host,
  reads it in `is_telemetry_disabled` and then opens no session database. A run of that client on that host with
  the fixed environment and `--with-decryption` left off wrote nothing under its home, and the same run without
  the variable wrote `.aws/cli/cache/session.db` there. `awscli/botocore/credentials.py` of the same client puts
  `BotoProvider` in its credential chain ahead of the instance role; with `BOTO_CONFIG` set it reads that path
  alone in the place of `/etc/boto.cfg` and `~/.boto`, and the null device holds no credentials. This closes the
  legacy Boto files in the chain of that client version; the credential with which the child signs on a host
  stays a line of PR8's host run. Standard input and standard error are the null device: the
  child holds both descriptors, so no file that it opens later takes their numbers.
- The client's home: the client reads command aliases from `.aws/cli/alias` and service models from `.aws/models`
  under its home (`awscli/alias.py` and `awscli/botocore/loaders.py` of 2.38.0), which `AWS_CONFIG_FILE` does
  not cover. Before each start of a child the reader refuses, with `Fault::Home` and no child started, a home
  that is itself a link, a home where an entry stands at either path, a component on the way to one that is not
  a directory of the home's owner with no write bit for a group or others, and a lookup that fails for a cause
  other than an absent entry. The check reads names before the spawn: it holds against entries that stand when
  the read begins and against other accounts that cannot write the checked directories; a process of the run's
  user that changes the home while a child runs stands outside it. The reader also refuses a client's path or a
  home that is not absolute with `Fault::Start`, and the entry
  makes the client's path absolute against its caller's working directory before its first write. Ahead of each
  start of a child the reader resolves both paths in its own process: it canonicalizes the client's path and the
  home, checks the resolved home for the two entries, and gives the child the resolved program and the resolved
  home as `HOME` and as its working directory. So a link on either path, such as one through `/proc/self`, names
  in the child what it named in the reader. A path that does not resolve reads `Fault::Start`, a failed lookup of
  the home's own name among them, and a home whose own name is a link still reads `Fault::Home`. The reader
  judges the home's own name ahead of that resolution, with the name's trailing separators and `.` components
  taken off: the system follows a link to satisfy either, so a linked home spelled `<home>/` or `<home>/.` reads
  `Fault::Home` as its bare name does. A link in a parent component stays allowed.
- The deadline and the wait are parameters of the reader. The entry's constant `tod::serve::READ_DEADLINE` is 5
  seconds, which `main` passes from PR8 on. The wait, `tod_reference_reader::Wait`, is given the end of the
  child's output and the deadline and says whether the output ended in time; `Box::new(Ended::within)` waits on the
  system's clock, and a case passes one that reports the deadline as passed at once, so a hung child is played
  with no real time. The deadline is counted from the instant before the spawn: `Ended::within` waits for the
  time left of it, and a result that it observes once the deadline is spent reads `Fault::Late`, its buffer
  zeroed. It covers the end of the output
  and the child's exit: the thread that reads the output then checks the child every millisecond
  (`tod_reference_reader::EXIT_POLL`) until it has exited, and reports both together. The spawn itself runs on
  the calling thread, and no timer interrupts it. A passed deadline, a fault and a panic of the wait each kill a
  child that has not exited and then poll it for its exit every millisecond for at most
  `tod_reference_reader::REAP`, 1 second, so a late read holds the start for the deadline, the spawn and at most
  that second. A read that ends in time joins the thread that read its output.

The output's bound is 16 KiB (`tod_reference_reader::BOUND`); a child that writes more is killed and reads
`Fault::Long`. A status other than 0 reads `Fault::Status` and output that is no answer `Fault::Answer`. Each fault
is a bare word, `Fault::word`, that holds no byte of the output. The deadline of 5 seconds and the bound of 16 KiB
are working figures. The reader parses the answer from the buffer through `serde`'s visitors: an object that
holds `Parameter` once, itself an object that holds the strings `Type` and `Value` once each. An array in the
place of either object, a repeated member or a missing one reads `Fault::Answer`, and other members are skipped
unread; the whole output must be UTF-8 before the parse starts, so a byte of a skipped member is judged as well.
A string in the place of either object reads `Fault::Answer` through a fixed error, so the parser's error holds
no byte of the output. The `Value` string moves into a `Zeroizing<String>` as soon as it is parsed.

What the zeroing covers: the reader's buffer, the `Value` string from the moment it is parsed, and the value it
returns. Copies of the key stand outside them and are released unzeroed, among them: a PEM value always holds
escaped line ends in JSON, so every key passes through `serde_json`'s own scratch buffer, which may also leave
earlier allocations behind as it grows; the PEM parser of `rustls-pki-types` collects the key's base64 text and
its decoded bytes in buffers of its own, a partial or skipped block's among them; and for a SEC1 key the TLS
library's `ring` provider builds two conversion buffers for each curve it tries, while it zeroes the decoded key
it is given. The signing key that the provider builds stays in memory for the listener's life. None of them
reaches a file, a log, an error value or a command line. A grandchild of the client that keeps the output's pipe
open keeps the thread that reads it, with its buffer, until it closes the pipe; the wait for the read ends at the
deadline, the spawn aside, and a late read ends the start.

The client's home, `var/tod/client`, is made with mode 0700 behind the open of `data` and judged as `var/tod`
is: a home that a group or others can write is refused, one that lacks an owner bit is given 0700, and one that
keeps the owner's bits with no write bit for a group or others, such as 0755, keeps its mode.

The client's path is one constant of the binary, `tod::serve::CLIENT_PROGRAM`, `/usr/bin/aws`, the path of the
package that the host image's public page describes (https://docs.aws.amazon.com/linux/al2023/ug/awscli2.html),
which PR8's `main` passes; nothing of the environment sets it.

Weighed by crates added and lines owned, the figures of issue #209: this reader adds no crate of the platform and
owns about 150 lines (312 after the review of this change, which adds to the normal graph of `tod` the 4 crates
of `serde_json`, `itoa`, `memchr` and `zmij`, which PR5's handlers read JSON through as well); the platform SDK's
signer crate with a metadata client and a transport written in the workspace adds 48 crates and about 340 lines;
the SDK's client of the store adds 116 crates and about 100 lines. Against the choice: the client is a host program outside the lock
file, and a second process holds the key for about a third of a second. The choice returns to this table where the
host image drops the client or an in-process signer enters the workspace (OQ22 of issue #209).
