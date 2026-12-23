# ADR 0021: Ship the desktop app on Linux as a window with an optional tray

- Status: accepted
- Date: 2026-12-22
- Supersedes in part: ADR 0012
- Amends: ADR 0008, ADR 0016

## Context

Linux runs Kamui's CLI (ADR 0008) but had no app: ADR 0012 ruled one out. The
app is now a Rust crate drawn with Rune (ADR 0016), and Rune runs on Wayland
and X11. AppKit stays in `mac/`. `core/` and `ui/` build on Linux too, though
`core/` also holds the macOS app's updater (ADR 0017), which Linux doesn't use.

Three things that the macOS app relies on don't carry over:

- A menu bar. Linux trays speak StatusNotifierItem over D-Bus. KDE Plasma and
  many bars show them, GNOME needs an extension, and some desktops have none.
- An app bundle. Linux separates executables, launcher entries, and icons into
  the directories of an install prefix.
- A signed archive the app can replace itself with (ADR 0017). On Linux, a
  package manager or the user owns the installed files.

## Decision

### One crate, two hosts

The crate moves from `macos/` to `desktop/`. The Linux app shares the window,
SSH prompts, port controls, onboarding, and settings with the macOS app, and
keeps ADR 0015's contract: it drives `kamui` through `status --json`, `mirror
--json-prompts`, and `stop`, never the controller socket. Its application ID is
`dev.narasaka.kamui`. The macOS bundle identifier doesn't change, because
ADR 0017 pins it.

### The window comes first

The window does everything. Where a tray exists, the app adds an icon with a
short menu, and closing the window leaves the app in the tray. Without a tray,
the app is an ordinary window, and closing it quits the app, so it never runs
where nobody can reach it. No feature may exist only in the tray.

Tray hosts report a click by the item's position, and the menu may have changed
since the user opened it. So every position always holds the same action: Open,
one status line for prompts, problems, and sessions, Connect, Stop All Sessions,
Settings, and Quit. Sessions don't get their own items.

Preferences follow XDG directories. They name the user's hosts, so the app keeps
them only in a directory that it can make private and that isn't a symbolic
link. Opening at login is an XDG autostart entry that starts the app in the
tray. If no tray appears within 15 seconds, or the tray goes away for that long
while the window is hidden, the app shows its window. As on macOS, quitting the
app leaves sessions to the controller (ADR 0003).

### Installing

The app and CLI install together under one prefix:

- `bin/kamui` and `bin/kamui-app`;
- `share/applications`, `share/icons`, and `share/licenses`.

The app runs the `kamui` on `PATH`, so the app and the terminal share one build
and one controller (ADR 0007). It falls back to the common install directories,
then to the `kamui` beside `kamui-app`. A `kamui` chosen in Settings replaces
that search and never falls back.

`make install-linux-app` builds from source into `PREFIX`, `~/.local` by
default, and needs no root. `make linux-app VERSION=X.Y.Z` builds
`Kamui_X.Y.Z_linux_ARCH.tar.gz` with the same layout; the release workflow
publishes one for each architecture and lists both in
`linux-app-checksums.txt`.
`packaging/arch/` holds a recipe that builds the `kamui-git` package from `main`
for `makepkg -si`. Nothing uploads it to the AUR.

The Linux CLI stays available alone through `kamui-cli`, `go install`, and the
release binaries, with no desktop dependencies.

### Updating

The Linux app never replaces its own files. Users update the way they
installed.

## Consequences

Linux users get the app without a terminal workflow, and one code base serves
both systems, so a change to the window needs checking on both.

The archives are built on Ubuntu 24.04, so they need glibc 2.39 or later. On an
older glibc system, or for a release without an archive, installing the app means
building it with Go and Rust. Systems without glibc get only the CLI. The
archives aren't signed; their checksums only show that a download matches its
release. Someone who already has a `kamui` from Homebrew or `go install` has to
remove it first, or the two builds replace each other's controller; the install
guide says so.

Linux users don't hear about new versions from the app.

Flatpak, AppImage, and Snap remain unsupported. The app runs the user's OpenSSH
and shares a controller with the terminal, which a sandbox would block.
