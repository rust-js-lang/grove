# Pairing a fresh Mac

A fresh user account has Apple command-line utilities but may have no
developer tools, SSH setup or trusted Grove installation. The
[onboarding comparison](runner-onboarding.md) suggests one command copied
from a trusted controller. That copy is the trust anchor. Anyone who can
replace it can substitute a program and its verification values.

## Download

The controller has a self-signed certificate for the Grove protocol.
Public CA validation against an IP literal cannot establish that identity.
[curl's pinned public key option](https://curl.se/libcurl/c/CURLOPT_PINNEDPUBLICKEY.html)
checks the SHA-256 of the public key independently of CA verification.
Use that check for this single origin with redirects off, ignore curl
configuration and proxies, and limit both size and elapsed time.
Never reuse the insecure flag by itself. On the development Mac, system
curl 8.7.1 rejected a changed pin with exit 90. A changed executable
digest separately failed shasum. The ad hoc code signature checks the
installed bytes and entitlements but provides no publisher identity.

## Confirmation

A code copied from the command would let anyone with the command
replay it. Instead use the [rustls exporter](https://docs.rs/rustls/latest/rustls/struct.ConnectionCommon.html#method.export_keying_material)
after mutual TLS. The worker displays 40 bits in hex. The controller
independently computes the same value for this connection, both DER
fingerprints, build, invitation, name and reported capacity. It allows
one attempt. The operator must read the code from the intended Mac.
This verifies the session selected by the operator. Hardware reports
remain self-reported and the operator must trust the worker with source.

## Remaining validation

The loopback harness runs the command in zsh with a separate HOME and
system PATH. It exercises the host utilities and virtualization on the
development Mac. A real second Mac still needs checks for OS compatibility,
LAN reachability, firewall prompts, memory pressure and sleep.
