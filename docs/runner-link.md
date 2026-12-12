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
capacity, firewall, sleep behavior or restart policy. Automatic enrollment,
persistent service and scheduling across a pool remain future work.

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
