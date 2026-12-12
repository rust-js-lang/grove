# ADR 0011 — Bind cleanup to the active delivery

Accepted · 2026-12-12

## Context

An attempt directory with a marker could previously be removed even if the
marker belonged to a different job. A digest alone also left no record of
which commands were expected after a crash.

## Alternatives

[RabbitMQ](https://www.rabbitmq.com/docs/confirms) scopes acknowledgements
to a channel. [SQS](https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-queue-message-identifiers.html)
assigns a receipt handle per delivery. A process-local channel loses identity
at restart. Neither queue would verify guest destruction for us.

## Decision

Persist the expanded plan, input pins and source and init digests alongside
the run in one transaction. Use the SQLite attempt ID as a fresh delivery
generation in this single coordinator. Dispatch returns a runner and lease
bound result with a separate teardown finding. Fence completion by active
state, run, runner and attempt. Under the exclusive slot, reconcile the VM
owner lock and exact journal against outstanding work before clearing state.
Qualification uses a reserved journal name outside normal runs.

## Consequences

Interrupted attempts cannot become passes. Unexpected resources block
admission for inspection. History includes trusted step bodies and diagnostic
output. Keep secrets out of workflows. Remote transport will need authenticated
identity, expiry and renewal in addition to this local delivery contract.

[Current design](../DESIGN.md#m1-implementation)
