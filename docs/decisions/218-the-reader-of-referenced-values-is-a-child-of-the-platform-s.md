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
The five facts that LS-10 leaves open:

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
  child's working directory, and `AWS_CLI_SESSION_ID_DISABLED=true`. That last variable is absent from the public
  page; the client's own source, `awscli/telemetry.py` of version 2.38.0 as packaged on the builder's aarch64 host,
  reads it in `is_telemetry_disabled` and then opens no session database. A run of that client on that host with
  the fixed environment and `--with-decryption` left off wrote nothing under its home, and the same run without
  the variable wrote `.aws/cli/cache/session.db` there. Standard input and standard error are the null device: the
  child holds both descriptors, so no file that it opens later takes their numbers.
- The deadline and the wait are parameters of the reader. The entry's constant `tod::serve::READ_DEADLINE` is 5
  seconds, which `main` passes from PR8 on. The wait, `tod_reference_reader::Wait`, is given the end of the
  child's output and the deadline and says whether the output ended in time; `Box::new(Ended::within)` waits on the
  system's clock, and a case passes one that reports the deadline as passed at once, so a hung child is played
  with no real time. A passed deadline kills and reaps the child and reads `Fault::Late`. The deadline covers the
  end of the output; behind it the reader waits for the child's status, which the client gives as it exits.

The output's bound is 16 KiB (`tod_reference_reader::BOUND`); a child that writes more is killed and reads
`Fault::Long`. A status other than 0 reads `Fault::Status` and output that is no answer `Fault::Answer`. Each fault
is a bare word, `Fault::word`, that holds no byte of the output. The deadline of 5 seconds and the bound of 16 KiB
are working figures. `serde_json` parses the answer from the buffer as an object, so an array in the place of an
object reads `Fault::Answer`, and the reader moves the `Value` member's string into the `Zeroizing<String>` with no
copy before it reads `Type`. A value with escapes passes through the parser's own scratch buffer, which is
released unzeroed.

The client's path is one constant of the binary, `tod::serve::CLIENT_PROGRAM`, `/usr/bin/aws`, the path of the
package that the host image's public page describes (https://docs.aws.amazon.com/linux/al2023/ug/awscli2.html),
which PR8's `main` passes; nothing of the environment sets it.

Weighed by crates added and lines owned: this reader adds 0 crates to the normal graph and owns about 150 lines;
the platform SDK's signer crate with a metadata client and a transport written in the workspace adds 48 crates and
about 340 lines; the SDK's client of the store adds 116 crates and about 100 lines. Against the choice: the client
is a host program outside the lock file, and a second process holds the key for about a third of a second. The
choice returns to this table where the host image drops the client or an in-process signer enters the workspace
(OQ22 of issue #209).
