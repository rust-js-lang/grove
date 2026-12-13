# Try a runner connection on one Mac

This experiment delegates one plan to a second Grove process. Both processes
stay in the foreground. Use a signed Grove binary on PATH, two terminals
in the Rust.js checkout, and a trusted revision. The worker needs no
checkout and no installed toolchains. Use separate private homes. These
examples keep both homes in a newly created directory so deleting the test
directory later leaves normal Grove state alone.

In the first terminal, create the coordinator and print the directory
to use in the second terminal.

```sh
pair=$(mktemp -d)
echo "$pair"
export GROVE_HOME="$pair/controller"
grove identity > "$pair/controller.der"
grove dev
```

In the second terminal, substitute the directory printed above.

```sh
pair=/path/printed/above
export GROVE_HOME="$pair/worker"
grove identity > "$pair/worker.der"
```

Each identity command writes a public certificate to stdout and prints its
SHA-256 fingerprint on stderr. Verify the peer's file against the fingerprint
with `shasum -a 256`. Keep each home's private `keys.db` on its original
host. Neither a public certificate nor a fingerprint contains the private key.

In the first terminal, start the one-shot listener.

```sh
grove run rust-js --listen 127.0.0.1:47731 "$pair/worker.der"
```

After the listener prints its address, connect from the second terminal
within 90 seconds.

```sh
grove worker 127.0.0.1:47731 "$pair/controller.der"
```

Read the verdict on the coordinator. Use `grove status ID` with the printed
run number to compare the receipt's runner with the worker fingerprint and
check for `cleanup=verified`. Each job starts a new guest even when the session stays open. The worker
exits at the end of the plan.
Start both commands again for the next plan. For a staged profile, run
`grove stage NAME` on the coordinator before starting the listener.

## If the link breaks

Use `grove cancel ID` in the coordinator home to stop an active job. If
either process crashes, wait for the other to exit. Run the following on
the coordinator and repeat the same worker command in the second terminal.

```sh
grove recover --listen 127.0.0.1:47731 "$pair/worker.der"
```

Recovery does not launch a job. Confirm verified cleanup before starting
a fresh run. A local recovery cannot clear a remote lease. Preserve both
homes if either end reports uncertain ownership. An unresolved lease blocks
that worker. A local run or a run on another worker can still proceed.

If the worker receives SIGTERM while running a guest, it stops the guest
and tries to deliver a verified cancellation. A cancelled receipt ends the
whole plan as cancelled, including when the coordinator did not request
the stop. An interrupted upload or a missing final receipt leaves the
attempt unverified until that worker reconnects. Acknowledging cleanup
during recovery marks the attempt interrupted. A new attempt is required
to pass.

Allow ten seconds for the TLS handshake and each heartbeat or final reply.
The worker permits up to a minute without progress between jobs and up
to five minutes for the boot inputs and each assignment transfer separately.
A slow connection can require repeating a transfer.

## Boundaries

Only use peers trusted to receive the full source snapshot and return
truthful results. The coordinator opens one TCP listener per invocation.
The first incoming connection consumes that listener, even if authentication
fails. The worker accepts no inbound connections. To test across two Macs,
install byte-identical copies of the signed executable, exchange only public certificates
through an authenticated channel and use the coordinator's reachable private
IP on both commands. Restrict access to that port to the expected worker.
Transfer time and memory use grow with the staged inputs. The worker allows
1 GiB of pinned boot and tool inputs and 512 MiB per assignment blob.

The loopback test cannot validate a Mini's virtualization entitlement,
capacity, firewall, sleep behavior or restart policy. SSH enrollment,
persistent service and automatic scheduling remain future work.

## Qualify and reuse a name

Use a fresh pair of homes for this trial. Qualification reserves a name
and key in the coordinator home, even if the proof fails. Check the
fingerprint first. Prepare the compiler inputs on the coordinator from a
trusted Rust.js commit, then request a proof.

```sh
grove stage rust-js-compiler
grove qualify mini-01 --listen 127.0.0.1:47731 "$pair/worker.der"
```

Run the same worker command in the other terminal. Qualification uses
the normal disposable compiler job, compares native and JavaScript output
and verifies teardown. Check the proof ID and the worker fingerprint.

```sh
grove runners
grove run rust-js --runner mini-01 127.0.0.1:47731
```

Start the worker again for the new run. This proof also authorizes
`rust-js-compiler`. To include `rust-js-types` and `rust-js-check`, use the
following on the coordinator, then start the worker once more.

```sh
grove stage rust-js-check
grove qualify mini-01 --workspace --listen 127.0.0.1:47731 "$pair/worker.der"
```

The same foreground connection must return two clean results on the same
revision, one compiler guest and one workspace guest. Check both proof IDs
in `grove runners`. Workspace jobs require the tested modules bundle.
Requalify after changing either signed binary or
the compiler dependency bundle. A listing shows the last proof. Connection
and input compatibility are checked again at dispatch. The manual link
continues to support other profiles with an unregistered peer.

Once the operator supplies the registered name and valid certificate,
Grove clears the previous grant before reading the checkout or bundles.
Missing inputs, an interrupted proof or a failed guest leave the worker
unqualified. A different certificate cannot clear the grant. Recover
uncertain work with its original certificate, then qualify the same name
again. One name cannot change keys, and a key cannot take a second name.
Use `grove retire mini-01` only when ready to permanently disable assignments
to this identity in this coordinator home. History remains readable.
Retirement does not remove any software, change the worker or revoke
its use with other coordinators.

## Pair a fresh worker

Start from the trusted Rust.js checkout on the controller with a signed
Grove binary. Use a private network and restrict the listening port to
the intended worker. Replace the example address with the controller's
reachable IPv4 address. On a single Mac use 127.0.0.1 and set a different
absolute GROVE_HOME in the worker terminal on the same volume as HOME.

```sh
grove stage rust-js-compiler
grove runner add mini-01 --listen 192.168.1.10:47731
```

Use a fresh worker home or one already paired with this controller.
Grove refuses to convert an identity used for manual connections. A
previous controller may still need to recover a lost result even when the
worker directory looks clean. Keep that home available for manual recovery.
Choose a separate private directory by setting GROVE_HOME on the worker.

For the combined profile, stage and request the workspace instead.

```sh
grove stage rust-js-check
grove runner add mini-01 --workspace --listen 192.168.1.10:47731
```

1. Copy the entire line printed by your trusted controller directly into
   Terminal on the intended Apple Silicon Mac. Use a private user account.
   The command uses system curl, shasum and codesign. No sudo, existing
   Grove install, repository or SSH access is required.
2. Check the candidate name, OS, CPU, memory and free space on the
   controller. The worker checks virtualization support, six available
   CPUs, 14 GiB RAM and 2 GiB free disk. Allow additional headroom for
   macOS and input buffers. Enter the ten hex digits displayed on the
   intended worker into the controller. Return alone rejects it. An
   invitation allows one download and one connection within ten minutes.
3. Keep both terminals open until qualification finishes. Save the
   installed executable path printed on the worker as the shell variable
   `worker`. On the controller run `grove runners` and check for a proof
   next to the expected name. Workspace eligibility requires both proofs.
   A successful installation alone grants no work.

For each subsequent plan, start the controller first.

```sh
grove run rust-js --runner mini-01 192.168.1.10:47731
```

On the worker use the saved path and the same home.

```sh
"$worker" worker 192.168.1.10:47731
```

For an unresolved attempt, start
`grove recover --runner mini-01 192.168.1.10:47731` on the controller
and repeat the worker command. Wait for verified cleanup before retrying
pairing with the same name and home. Repeat pairing to update the signed
build. If confirmation reserved a name but the worker lost its key before
saving it, retire the unused name and choose another. Protect keys.db
like a private key. Never copy it to clone a worker.

Normal rejection removes the private download. A power loss or killing
the entire shell during download can leave a .grove-download.* folder
under HOME. Inspect that invitation's folder after the process has exited.
Grove never sweeps matching names. After approval the executable and keys
persist, while job inputs and guests are disposable. See the
[pairing assumptions](research/runner-pairing.md).

Run the isolated loopback proof from Grove with staged workspace inputs.

```sh
python3 -B tests/pair.py ../rust-js "${GROVE_HOME:-$HOME/.grove-local}/inputs" --workspace
```

## Run the focused files in parallel

Use a trusted Rust.js checkout. Each worker must already have a compiler
proof from the current signed Grove build. Run `grove runners` on the
controller. Resolve outstanding leases with their matching binaries
before upgrading. A worker with pending work cannot be paired again until
it recovers. After an upgrade, pair and qualify each worker again.

Start the controller with a reachable private address and two worker
names. Replace the example IP on all machines.

```sh
grove run rust-js-shards --pool 192.168.1.10:47731 mini-01 mini-02
```

Within 40 seconds of the listening message, run the following on each
paired worker with the path printed during installation.

```sh
"$worker" worker 192.168.1.10:47731
```

For manual certificates, append the controller DER path as usual.
Leave all terminals open. The controller checks the selected public keys
and signed build digests before sending inputs. Repeated names, unknown
keys, retired workers and mismatched builds stop admission. The controller
does not substitute another runner.

To use the MacBook and a single Mini, run `grove dev` first on the
controller, then start the following command and connect the named Mini.

```sh
grove run rust-js-shards --local --pool 192.168.1.10:47731 mini-01
```

Choose two to four slots in total. Each slot owns one job per batch.
With two slots the plan runs in two batches. The local slot comes first
when requested. Remote slots follow command-line order regardless of
connection order. Each file runs in a separate offline guest. More
boots and transfers may cost more time than one focused invocation.

Use `grove status ID` to inspect every job and its owner. Cancellation and
uncertain cleanup stop new batches. A lost controller may leave several
outstanding leases. Run `grove recover` for local work and reconnect
each affected worker in turn with `grove recover --runner NAME IP:PORT`.
An intermediate recovery can report pending remote teardown even after
its own worker has cleaned up. Wait for the final verified result.
Interrupted plans require an explicit rerun.

While waiting for the other connections, a worker allows up to two minutes
for the first byte of the setup request. Between pooled jobs it allows
eight minutes for a sibling's upload, execution and result. The ordinary
transfer timeout starts on the first byte. An idle worker holds its slot
without running a guest. Ctrl-C stops the wait.

If the controller's output pipe closes or stalls, use `grove status ID`
to retrieve the recorded results. Console output is best effort. The
controller keeps at most 16 pending messages, then allows up to one
second to flush after releasing its slot. A failed read of the cancel
flag still stops scheduling as a precaution.

To run all four jobs sequentially on this Mac, omit the pool entirely.

```sh
grove run rust-js-shards
```

Use `grove run rust-js` for the same focused suite in a single guest.

## Divide the corpus

On the controller, stage `rust-js-cases` at the desired revision.
Qualify each remote with `--workspace` using the same Grove build,
Cargo environment and JavaScript bundle. Check `grove runners` and
repeat qualification if these inputs change. Choose one of the following
commands, then connect the named workers within the same 40-second window
as for focused files.

```sh
grove plan rust-js-cases --all --parts 2
grove run rust-js-cases --all --parts 2 --pool 192.168.1.10:47731 mini-01 mini-02
grove run rust-js-cases --all --parts 2 --local --pool 192.168.1.10:47731 mini-01
```

Use two to four parts with exactly one owner each. The optional local
owner goes first, followed by the listed names. Each part gets every
Nth sorted case starting at its position. Requested controls run once
on the first owner. You can also use a shard or a list of cases followed
by optional `--with-controls` before `--parts`.

Each owner builds in a fresh guest and returns its own receipt. A remote
worker exits after that receipt even if another part is still running.
The controller saves final receipts once all owners have returned.
If it crashes during that interval, even an owner that already exited
may need to reconnect for recovery. Keep each worker home and executable
available until the controller confirms cleanup. Inspect and recover
missing receipts as for the focused jobs above.
Omit the pool for a serial replay of the same plan.

Allow six virtual CPUs and 14 GiB per large guest. Use one owner per Mac.
Large helpers sharing a macOS account take turns across Grove homes.
The one-hour corpus deadline includes time waiting for this lock.
The empty `grove-large-guest.lock` in Darwin's user temporary directory
persists across runs. Leave it in place. Separate accounts on the same
machine do not share the lock. Loopback tests exercise the protocol
and serial execution on one Mac. Physical fleet performance is unmeasured.
