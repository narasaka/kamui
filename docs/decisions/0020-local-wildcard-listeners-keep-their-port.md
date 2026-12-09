# ADR 0020: Local wildcard listeners keep their port on macOS

- Status: accepted
- Date: 2026-12-09
- Supersedes in part: ADR 0006

## Context

ADR 0006 lets an existing local listener keep its port and detects one by
binding `127.0.0.1` and `::1`. Linux refuses those binds when a local program
listens on `0.0.0.0` or `::`. macOS accepts them when that program runs as the
same user, and then routes loopback traffic to Kamui's more specific socket. A
local service on every address, such as a Node server started without a host
or T3 Code with network access on, kept running but lost its loopback traffic
to the remote host with no conflict in status.

## Decision

On macOS, before binding loopback for a port, Kamui binds a probe socket to
`0.0.0.0` and to IPv6-only `::` on that port with `SO_REUSEADDR`, without
listening, and closes it at once. If either bind reports address in use, the
port is a conflict like any other and is retried on every reconciliation.
Other probe errors are left to the loopback binds. Other platforms skip the
probe because the loopback bind already reports the conflict.

## Consequences

A local wildcard listener keeps its port and shows as a conflict in
`kamui status`. `kamui status --json` and the menu bar app give `0.0.0.0` or
`::` as the reason; a dual-stack listener shows as `0.0.0.0`. The probe never
accepts a connection, so Kamui still listens only on loopback.

macOS services count too. With AirPlay Receiver on, ControlCenter listens on
ports 5000 and 7000 on every address as the logged-in user, so a remote
service on either port, such as a Flask app on 5000, is now a conflict instead
of being mirrored. Turning off AirPlay Receiver frees both ports.

The probe detects bindings, not only listeners. A socket bound to the wildcard
address without listening also makes the port a conflict. For a non-root
user, macOS also refuses the wildcard bind while another user's socket uses
the port on any address, including as the source port of an outgoing
connection. This mostly affects ports in the ephemeral range, and the conflict
lasts until that socket is gone, including any `TIME_WAIT` period. Telling
these sockets apart from listeners would need the kernel's socket tables,
which this check avoids.

A program that starts listening on every address after Kamui claimed the port
can still start on macOS if it sets `SO_REUSEADDR`, as Node and Go do. Its
loopback traffic then still reaches the remote host. Kamui keeps the port in
that case, as ADR 0006's first-listener rule says.
