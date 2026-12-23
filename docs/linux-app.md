# The Linux app

Kamui's Linux app is a window for your sessions and their ports, with an icon
in the system tray on desktops that have one. It does what
[the macOS menu bar app](menu-bar-app.md) does, from a window. To install it
together with the `kamui` command, see
[Linux app and CLI](install.md#linux-app-and-cli). To use Kamui only from a
terminal, install [the CLI alone](install.md#linux-cli-only).

You can use Kamui entirely from the app, entirely from a terminal, or both.
The app and the `kamui` command share one background controller, so they see
the same sessions: connect `foo` in the app and `kamui status` lists it; run
`kamui stop foo` and it leaves the app within a few seconds. Quitting the app
leaves sessions running.

## Opening Kamui

Open **Kamui** from your application launcher, or run `kamui-app`.

The first time it opens with no sessions running, Kamui walks you through
setup: it checks the `kamui` it found and the hosts in `~/.ssh/config`,
connects to a host you pick or type, and shows that host's ports as services
start. **Skip setup** leaves at any step, and **Run setup again** in Settings
replays it.

## The window

The window lists sessions in a sidebar. Each session's page shows its state,
its mirrored ports, ports held elsewhere on your computer, ports it doesn't
mirror, and its full errors. From there you can:

- **Open** a mirrored port, such as `http://localhost:3000`, in your default
  browser;
- **Stop** one port, or **Select** several, for this session or always, as
  described in [stopping a port](menu-bar-app.md#stopping-a-port);
- **Reconnect** a session that is unavailable or needs authentication;
- **Stop** the session.

**Connect** takes a host from `~/.ssh/config`, a recent destination, or any
destination you type. For a browser whose `localhost` is the host's, run
`kamui browser` in a terminal; see the
[CLI reference](cli.md#dedicated-browser-command).

When a host needs a key passphrase, a password, a host-key decision, or a
second factor, the app asks in a dialog that names the host. It passes the
answer to Kamui in memory and never stores or logs it. See
[when SSH needs to ask you something](menu-bar-app.md#when-ssh-needs-to-ask-you-something).

## The system tray

On a desktop with a system tray, Kamui adds an icon with a short menu for
opening the window and quitting. Closing the window then leaves Kamui in the
tray.

The tray uses the StatusNotifierItem protocol over D-Bus. KDE Plasma and most
bars, such as Waybar, support it. GNOME needs an extension, such as
[AppIndicator Support](https://extensions.gnome.org/extension/615/appindicator-support/).
Without a tray, Kamui is an ordinary window, and everything works from there.

## Settings

- **Open at login** starts Kamui when you log in to your desktop, through an
  XDG autostart entry in `$XDG_CONFIG_HOME/autostart` (default:
  `~/.config/autostart`). Some window managers, such as Sway, don't run
  autostart entries themselves; start `kamui-app` from their configuration
  instead.
- The `kamui` executable the app runs. It uses the one on your `PATH`, so the
  app and your terminal run the same build. **Choose…** picks another.
- **Run setup again**.

The app keeps its preferences, such as recent destinations, under
`$XDG_CONFIG_HOME` (default: `~/.config`). Port rules and other session
settings live in the [configuration file](configuration.md), which the CLI
shares.

## Updates

The Linux app doesn't update itself. Update it the way you installed it; see
[updating the Linux app](install.md#update). Quit Kamui and open it again
afterwards. The next connection from the app or a terminal replaces the old
background controller, which ends its other sessions.

## Troubleshooting

- **The app doesn't find `kamui`, or uses the wrong one.** Run
  `command -v kamui`. If you installed into `~/.local` and `~/.local/bin` isn't
  on your `PATH`, add it in your login shell's profile, then log out and back in.
- **The app reports a controller from another build.** Two `kamui` installs
  are taking turns. Keep one; see
  [replacing another install](install.md#replacing-another-install).
- **The window doesn't open.** Run `kamui-app` in a terminal to see why. A
  missing library or Vulkan driver is the usual cause; see
  [prerequisites](install.md#prerequisites).
- **Open does nothing.** The app opens links with `xdg-open`, from the
  `xdg-utils` package.
- **There is no tray icon.** See [the system tray](#the-system-tray).
