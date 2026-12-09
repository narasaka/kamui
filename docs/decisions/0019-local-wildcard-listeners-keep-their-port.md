# ADR 0019: Local wildcard listeners keep their port on macOS

- Status: accepted
- Date: 2026-12-09
- Supersedes in part: ADR 0006

## Context

ADR 0006 lets an existing local listener keep its port and detects one by
binding `127.0.0.1` and `::1`. Linux refuses those binds when a local program
listens on `0.0.0.0` or `::`. macOS accepts them and then routes loopback
traffic to Kamui's newer socket. A local service on every address, such as a
Node server started without a host or T3 Code with network access on, kept
running but lost its loopback traffic to the remote host with no conflict in
status.

## Decision

On macOS, before binding loopback for a port, Kamui binds a probe socket to
`0.0.0.0` and to IPv6-only `::` on that port with `SO_REUSEADDR`, without
listening, and closes it at once. If either bind reports address in use, the
port is a conflict like any other and is retried on every reconciliation.
Other probe errors are left to the loopback binds. Other platforms skip the
probe because the loopback bind already reports the conflict.

## Consequences

A local wildcard listener keeps its port, and `kamui status` names the
wildcard address in the conflict. The probe never accepts a connection, so
Kamui still listens only on loopback.

A program that starts listening on every address after Kamui claimed the port
still starts on macOS, and its loopback traffic still reaches the remote host.
Kamui keeps the port in that case, as ADR 0006's first-listener rule says.
