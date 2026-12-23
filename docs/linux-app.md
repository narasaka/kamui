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

Open **Kamui** from your application launcher, or run `kamui-app`. Only one
Kamui runs at a time: opening it again shows the window of the one that runs.

`kamui-app --background` starts in the tray without a window. If the desktop
shows no tray within 15 seconds, Kamui opens its window instead. If Kamui
already runs, the command changes nothing. On a first run, setup waits until
the window opens.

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
answer to Kamui in memory and never stores or logs it. **Cancel** stops
connecting to that host. For Tailscale sign-in links and keys that need a touch,
see [when SSH needs to ask you something](menu-bar-app.md#when-ssh-needs-to-ask-you-something).

If a question is withdrawn before you answer it, the next one says so and takes
no typing until you click its field or a button, or reach one with Tab. That
keeps the rest of an answer from going to another question.

A question opens the window if it's hidden. On Wayland, a window that is already
open, such as on another workspace, stays there and requests attention. To bring
it to you, pick the prompt in [the tray menu](#the-system-tray) or open Kamui
again.

## The system tray

On a desktop with a system tray, Kamui adds an icon. Clicking it opens the
window, and its menu has:

- **Open Kamui…**;
- a status line, which opens the window on what it shows: an SSH prompt or a
  problem that needs you, or else your sessions. One session appears with its
  state and number of ports, several as a count;
- **Connect…**, which opens the Connect page;
- **Stop All Sessions**;
- **Settings…** and **Quit Kamui**.

Everything in the menu is also in the window, where each session has its own
page.

The tray uses the StatusNotifierItem protocol over D-Bus. KDE Plasma and most
bars with a tray, such as Waybar, support it. GNOME needs an extension, such as
[AppIndicator Support](https://extensions.gnome.org/extension/615/appindicator-support/).

## Closing and quitting

With a tray, closing the window leaves Kamui in the tray, and an SSH prompt you
haven't answered waits there. If the tray then goes away for 15 seconds, the
window opens again. Without a tray, closing the window quits Kamui.

**Quit Kamui** in the tray menu, or **Quit** in Settings, quits it either way.
Connected sessions keep running. A connection that is waiting for you to answer
an SSH prompt ends, so connect to that host again.

## Settings

- **Open at login** runs `kamui-app --background` when you log in to your
  desktop, through an XDG autostart entry. Some window managers, such as Sway,
  don't run autostart entries themselves; put that command in their
  configuration instead, with the full path to `kamui-app` if it isn't on their
  `PATH`.
- **Run setup again** replays the first-launch setup.
- **kamui command-line tool** shows [the `kamui` the app runs](#which-kamui-it-uses)
  and changes it.
- **Stop all** ends every session, and **Quit** quits the app.

The app keeps its chosen `kamui`, its recent destinations, and whether setup is
done in `$XDG_CONFIG_HOME/dev.narasaka.kamui/prefs.json` (default:
`~/.config/dev.narasaka.kamui/prefs.json`). It makes that folder readable only by
you. If it can't, or if the `dev.narasaka.kamui` folder itself is a symbolic
link, these settings last only until you quit.

Port rules and other session settings live in the
[configuration file](configuration.md), which the CLI shares.
[User data](install.md#user-data) lists every path.

## Which kamui it uses

The app runs the first `kamui` it finds:

1. on your login shell's `PATH`, so the app and your terminal run the same
   build;
2. in `/opt/homebrew/bin`, `/usr/local/bin`, `~/go/bin`, or `~/.local/bin`, in
   that order;
3. next to `kamui-app`, where the app's packages install it.

**Choose…** in Settings picks another, and **Use bundled kamui**, when shown,
picks the one next to `kamui-app`. The app then runs only that one: if it goes
missing, the app reports that it can't find `kamui` rather than trying another.
**Find automatically** goes back to the order above.

## Updates

The Linux app doesn't update itself. Update it the way you installed it; see
[updating the Linux app](install.md#update). [Quit Kamui](#closing-and-quitting)
and open it again afterwards. The next connection from the app or a terminal
replaces the old background controller, which ends its other sessions.

## Troubleshooting

- **Kamui isn't in the application launcher, or doesn't start from it.** Run
  the app by its full path: `/usr/bin/kamui-app` for the Arch package,
  `~/.local/bin/kamui-app` for a source install or a release archive, or
  `bin/kamui-app` inside the `PREFIX` you chose. If that works, see
  [check your `PATH`](install.md#check-your-path) for what the launcher needs.
  If you moved a source install, run the install again with its new `PREFIX`.
- **The app doesn't find `kamui`, or uses the wrong one.** Settings shows the
  one it runs. Press **Find automatically** if you chose one before, then
  [check your `PATH`](install.md#check-your-path).
- **The app reports a controller from another build.** Two `kamui` installs
  are taking turns. Keep one; see
  [replacing another install](install.md#replacing-another-install).
- **The window doesn't open.** Run `kamui-app` in a terminal to see why. A
  missing library or Vulkan driver is the usual cause; see
  [prerequisites](install.md#prerequisites).
- **Open does nothing.** The app opens links with `xdg-open`, from the
  `xdg-utils` package.
- **Choose… shows an error instead of a file picker.** Install
  `xdg-desktop-portal` and a backend with a file picker, such as
  `xdg-desktop-portal-gtk`.
- **There is no tray icon.** See [the system tray](#the-system-tray).
