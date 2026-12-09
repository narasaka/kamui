# ADR 0019: Stop mirroring single ports, for a session or saved in configuration

- Status: accepted
- Date: 2026-12-09

## Context

A session mirrors every remote listener its port policy allows (ADR 0010). The
only ways to drop one port were to rerun `kamui SSH_DESTINATION` with
`--exclude-port`, which replaces the session's whole command-line policy, or
to edit the configuration file by hand. The menu bar app can do neither: it
doesn't know which flags started a session, and it never wrote Kamui's
configuration. A host with dozens of listeners left the app's users no way to
stop one.

## Decision

`kamui stop --port PORT SSH_DESTINATION` asks the controller to add the ports
to the running mirror's current policy. It keeps the policy's existing rules,
so it works the same whichever command, flags, or configuration started the
session. The ports stay stopped until the session stops or a later mirror
request for the destination resolves and replaces the policy, as command-line
port rules already do. Like `stop SSH_DESTINATION`, it never starts or
replaces a controller.

`--save` also adds the ports to `hosts.SSH_DESTINATION.ports.exclude`. The
configuration is no longer read-only: Kamui decodes it with the same strict
rules it reads with, adds the exclusions, and replaces the file atomically,
keeping its permissions and writing through a symbolic link to its target.
Saves hold a lock file beside the configuration across the read and the
replace, so concurrent saves keep each other's ports. It writes nothing when
the destination already excludes the ports, and refuses
when the host's own `include` list would keep one mirrored, since inclusion
wins at the same scope. Formatting and key order change to Kamui's; settings
don't.

The menu bar app runs this command and asks once per stop whether it applies
to this session or always. It still depends only on the CLI (ADR 0016).

## Consequences

Stopping a port for a session survives Kamui's own reconnects, but not
another `kamui SSH_DESTINATION`, an SSH hook request, or the app's Reconnect.
Undoing a saved stop means editing the configuration; neither the CLI nor the
app removes saved exclusions.

The controller protocol gains an operation without a version change: the CLI
sends it only to a controller from its own build.
