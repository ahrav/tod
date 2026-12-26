# Shadow service load recipes

Run one load at a time on a fresh, private XFS root. These examples exercise the default release build, its fixed peer and the file destination. Keep the sender ledger, health samples, unit outcomes, consistent record images and UTC start/end of each load outside the checkout. Record the revision, filesystem, limits and whether the run used a worker or a deployment. Repeat the unchanged build before comparing rates or times.

## Start a worker fixture

Build `cargo build --release --locked -p tod --bin tod --examples`. The following setup needs Linux, an XFS scratch parent, a user manager with private mount namespaces, OpenSSL and jq. The fixture makes one-day test certificates in a private directory. `reference.sh` reads the three synthetic responses relative to the reference client's `HOME` (`root/var/tod/client`). The bind mount supplies this program at `CLIENT_PROGRAM` only inside the fixture unit.

```sh
work=$(mktemp -d "$TMPDIR/tod-stress.XXXXXX")
root=$(mktemp -d "$work/root.XXXXXX")
fixture=$work/fixture
endpoint=$work/endpoint
sh fixtures/stress/make-fixture.sh "$fixture"
unit=tod-stress-${root##*.}.service
systemd-run --user --wait --unit="$unit" --working-directory="$root" -p Type=exec \
  -p PrivateUsers=yes -p NoNewPrivileges=yes -p ProtectSystem=strict -p "ReadWritePaths=$root" \
  -p "BindReadOnlyPaths=$PWD/fixtures/stress/reference.sh:/usr/bin/aws" -p UMask=0077 \
  -p KillMode=mixed -p TimeoutStopSec=60s -p LimitCORE=1 -p LimitFSIZE=infinity \
  -p Nice=10 -p MemoryMax=512M -p LimitNOFILE=4096 --setenv=TOD_TLS_KEY=scratch-key \
  --setenv=TOD_TLS_CERT=scratch-chain --setenv=TOD_FRONT_CERT=scratch-front \
  "$PWD/target/release/tod" serve --mode shadow --bind 127.0.0.1 --port 0 --destination private --region test-1
```

The launcher waits for the unit's exit. Use a second shell for the sender and observer. Record the unit, PID and invocation on every start. Write the loopback address from that invocation's start line to `endpoint`; on restart replace the file atomically. Verify the authenticated `/v1/health` PID before starting the load or stopping that invocation. The start measurement ends at the healthy reply, independent of when the manager declared the process started.

```sh
bin=target/release/examples
"$bin/stress_feed" "$fixture" "$endpoint" mail 40 40 1 > "$receipts"
jq -r 'select(.status == 202) | .id' "$receipts" | LC_ALL=C sort -u > "$keys"
"$bin/recovered_intake" "$snapshot" "$keys"
"$bin/stress_state" "$snapshot" --finished-feed
```

`stress_feed` schedules up to 400 HTTP posts/s for up to 300 s over 16 lanes. The last argument is posts per key, 1 or 4. Use a distinct prefix for each phase on the same root. Every scheduled post has an ID, intended/issue/completion time in microseconds and one outcome: HTTP reply, unsent, unknown after connect, or late by at least one interval and skipped. Keep missed slots and non-202 replies in the denominator. Compute response latency from intended time. Sample health about twice a second during each feed: `passes`, `accepted`, `pending`, `unread`, `oldest_pending_age_ms`, `leases_held` and the document time. Read RSS and file count when accessible. An inaccessible sample is unread.

## Loads and bounds

| Load | Run and judge |
|---|---|
| Level from empty | Run `40 40 1` twice, `75 40 1`, and `200 40 4`. Verify actual issue and reply rates. Decision 418 calls the feed level when pending grew by at most 64 and unread by at most 256 between midpoint and end, and no sampled oldest age reached 35 s. |
| Backlog and restart | Pause via the authenticated operator route; preload unique keys at 200/s, record actual depth, resume, and continue at 75 new/s or 200 posts/s with one new key in four. Bracket where pending grows instead of falling. For manager recovery, start a fresh unit with `Restart=on-failure` and `RestartSec=5s`. Preload 1,400 keys, then send 75 new keys/s for 80 s. At 5 s request a restart, or kill the verified main process and observe the automatic restart. Keep the feed clock running across the endpoint switch. Record time to three fresh samples within one page of zero; distinguish ongoing-feed recovery from drain after input ends. |
| Stop with a backlog | Preload while paused; resume and send 100, 150 or 400 new keys/s for 15 s. At 7 s witness pending work and stop the unit. Read its exit status and spool WAL length before starting again. For an ordinary stop with no held connection the bound is 1,000 ms, status 0, log 0 B, each distinct 202 key handled once on the successor. Check the idle stop separately. |
| Page and resting tasks | On an unused root run `stress_root ROOT page 64` or `page 1024` before start. For the longer stream, subtract `at_ms` in successive paused health documents only when `passes` advances by one, pending increases by 64 and unread decreases by 64. This measures one full zero-subject page. Resume and drain. With `rest 64` or `rest 512`, the fixture binds deliveries and seeds expired claims at eight grants. Send 30 new keys/s for 40 s and compare pending to the seeded floor. These states exercise restart-bound claims; they do not simulate refused runner submissions. |
| Kept waits | `stress_root ROOT waits 64` or `waits 4096` seeds parked tasks, open tool waits, call notes and two spool positions per wait, all for one delivery key. Start the worker. When unread and pending reach zero, require all original waits still open at version 1 in a consistent image. Wake the loop via an operator resume. Observe the next pass publication, or stop on the first record WAL write in that pass. Check each wait cancelled at version 2 after exit, and compare elapsed stop time with the unit timeout. A request-to-observation interval is an upper bound on service time. |
| Retained record log | `stress_root ROOT unpinned 4096` and `pinned 4096` use a private root and 4,096 one-task commits. The second connection belongs to the fixture process. A held read transaction still sees the initial count after the writes. The fixture exits directly to preserve its WAL for the service open. Record WAL bytes before the next start, time to healthy, and the reopened row count. |
| Listener drain | With one authenticated connection open on loopback, leave a legitimate request incomplete in its head or body. Request a stop, check a clean exit within the unit timeout and replay prior 202s. The listener deadlines run from accept: `HEAD` 10 s, `BODY` 30 s. |

## Evidence limits

Copy the record main and WAL while the worker is stopped and the root locked. For a running sample, freeze only the verified private unit while copying; thaw before opening the copy. Use SQLite backup on the copy to produce one checkpointed `snapshot`. Never open an active service store in another process. `recovered_intake` reconciles independent 202 keys. `stress_state` reports decoded state counts; `--finished-feed` requires one distinct handled intake event at version 3 per done goal and no waits or operations. In this workload the three event writes are intake, binding and the finishing step. Use `recovered_lease` for a cut before `begin_run` stored the cut run's checkpoint. A later cut can yield two run checkpoints and one terminal task; grade its finished feed with `stress_state --finished-feed`. The final image does not observe every intermediate commit.

Grade waits by their versions and states, the cut lease by its task/holder/token on both sides, and intake health against the sender. Record which of I1 through I6 each load actually exercised. The fixed peer requests a wake context and finishes; these feeds exercise no model bills, refused submissions, held external runs or slow publication. Report store bytes and recovery rate for the actual mix separately from the fixed-mix bench measures. Several hours on the deployment are needed for a soak verdict. A short RSS or queue trace establishes no long-term retention rate.
