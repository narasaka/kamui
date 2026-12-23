# AGENTS.md

Kamui is a Go CLI for accessing a remote SSH host’s loopback services from macOS. It uses the system OpenSSH client, a local smart proxy, and isolated browser profiles.

## Source of truth

- Treat `PLAN.md` as historical context; the original implementation plan is complete.
- Use `README.md`, `docs/how-it-works.md`, `docs/cli.md`, `docs/configuration.md`, `docs/menu-bar-app.md`, and `docs/linux-app.md` for current behavior.
- Consult `docs/decisions/` before changing established architecture or lifecycle behavior.

## Development

- Keep the networking core testable without real browsers or SSH hosts.
- Prefer the Go standard library and small interfaces for external processes, clocks, dialers, and filesystem access.
- Preserve existing security boundaries: loopback-only listeners, isolated browser profiles, normal SSH host-key verification, and redacted logs.
- Pass SSH destinations as one positional argument, reject values beginning with `-`, and keep `PermitLocalCommand=no` on Kamui-managed SSH processes.
- Add or update tests with every behavioral change.

Run before handing off changes:

```sh
gofmt -w .
go vet ./...
go test -race ./...
```

`make check` runs the equivalent repository checks. When changing `desktop/`,
`kamui status --json`, `--non-interactive`, or `--json-prompts`, also run
`make check-macos-app`. The menu bar app depends only on the CLI's public
contract, never on the controller socket. On macOS it bundles a `kamui` built by
`scripts/build-macos-app.sh`, so Go changes also ship in the app.

The same crate is the Linux desktop app. `make check-linux-app` checks it on
Linux, `make linux-app VERSION=X.Y.Z` writes the release archive to `dist/`, and
`make install-linux-app PREFIX=...` installs a source build with its `kamui`
(default `~/.local`). When changing `packaging/arch/PKGBUILD`, run
`makepkg --printsrcinfo > .SRCINFO` in that folder.

The menu bar app is Rust, drawn with Rune (ADR 0016). Look at any window
change before handing it off: `cd desktop && cargo run -- --snap out.png --scene
ports --theme dark` renders a scene headless, and `--list-scenes` lists them.
Add a scene in `desktop/src/ui/scenes.rs` for a new state.

`site/` builds kamui.narasaka.dev from the docs listed in `site/src/lib/docs.ts`.
When changing `docs/` or `site/`, also run `pnpm install && pnpm build` in
`site/`; a broken link between docs fails that build.

Use `scope: description` for commit subjects.
