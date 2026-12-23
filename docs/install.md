# Install, upgrade, and uninstall

Kamui supports macOS and Linux on ARM64 and AMD64. The machine running Kamui
needs OpenSSH. The dedicated-browser workflow also needs a supported native
browser. An SSH destination needs an SSH server with TCP forwarding. The
default mirroring workflow also needs `ss`, `lsof`, or `netstat` on the
destination.

| | macOS | Linux |
| --- | --- | --- |
| App and CLI | [Homebrew](#homebrew-installation) | [Arch package, source, or a release archive](#linux-app-and-cli) |
| CLI only | [Homebrew](#homebrew-installation) or [Go](#go-installation) | [Homebrew, Go, or a binary](#linux-cli-only) |

The app and the CLI control the same sessions. Install the app if you want a
window for them; everything also works from the CLI alone.

## Homebrew installation

On macOS 13 or later, install the signed and notarized menu bar app together
with the `kamui` command:

```sh
brew install narasaka/tap/kamui
```

The cask puts `kamui` on your `PATH` as a link to the copy inside
`Kamui.app`, so the app and your terminal always run the same build. The app
works without the terminal, and the terminal works without opening the app.

The app tells you when a new version is out and updates itself from its
window; see [updates](menu-bar-app.md#updates). Because the terminal's
`kamui` is the app's own copy, that updates both.

On Linux, or to install only the CLI on macOS, Homebrew can build the current
tagged release from source:

```sh
brew install narasaka/tap/kamui-cli
```

Install one or the other. If both are installed, the formula's `kamui` stays
on `PATH` and the cask skips its link.

Upgrade or uninstall with:

```sh
brew update
brew upgrade narasaka/tap/kamui      # or narasaka/tap/kamui-cli
brew uninstall --cask kamui          # or: brew uninstall kamui-cli
```

Homebrew may ask you to trust the tap first with `brew trust narasaka/tap`.
Uninstalling does not stop sessions, and uninstalling the cask removes
`kamui` too, so run `kamui stop --all` first if you want them stopped.

The next controller-backed invocation after an upgrade authenticates the
resident controller, compares its protocol/build identity with the new
executable, gracefully replaces a stale controller, and retries the command.
The requested destination is recreated automatically; other in-memory sessions
must be started again.

### Upgrading from v0.0.16 or earlier

Through v0.0.16, `kamui` was the CLI formula, and the menu bar app was the
`kamui-app` cask, which installed that formula too. From v0.1.0, `kamui` is the
cask with the app and the CLI, and the CLI-only formula is `kamui-cli`. The old
formula never receives another upgrade, and it keeps the `kamui` command on
your `PATH` until you remove it.

If you had the menu bar app, `brew update` moves `kamui-app` to the `kamui`
cask. Then replace the old formula with the cask's own `kamui`:

```sh
brew update
brew uninstall --formula --ignore-dependencies kamui
brew reinstall --cask narasaka/tap/kamui
```

If you had only the CLI, remove the old formula and install the new name you
want. On macOS, `kamui` adds the app; `kamui-cli` is the CLI alone and the only
choice on Linux:

```sh
brew update
brew uninstall --formula kamui
brew install narasaka/tap/kamui       # or: brew install narasaka/tap/kamui-cli
```

Afterwards, `kamui --version` reports the new release. With the cask,
`readlink "$(command -v kamui)"` points inside `Kamui.app`.

## Linux app and CLI

This installs [the Linux app](linux-app.md) and the `kamui` command together.
Pick one way:

- [Arch Linux and Omarchy](#arch-linux-and-omarchy): build a package that
  pacman installs and removes.
- [From source](#from-source): build and install into `~/.local` without root.
- [From a release archive](#from-a-release-archive): unpack a build from a
  release that includes the Linux app, without Go or Rust.

All three need a glibc-based distribution on AMD64 or ARM64. On one that uses
musl, such as Alpine, install [the CLI alone](#linux-cli-only).

If you already have a `kamui` command, read
[replacing another install](#replacing-another-install) first.

### Arch Linux and Omarchy

```sh
sudo pacman -S --needed base-devel git
git clone https://github.com/narasaka/kamui
cd kamui/packaging/arch
makepkg -si
```

`makepkg` builds the current `main` branch as the package `kamui-git`, and
installs it and any missing dependencies with pacman. If pacman asks you to
choose:

- for `cargo`, pick `rust`, unless you already use rustup;
- for `vulkan-driver`, pick the one for your GPU, such as `vulkan-radeon`,
  `vulkan-intel`, or `nvidia-utils`.

The build uses the stable Rust toolchain. If you have rustup, run
`rustup update stable` first.

The recipe is in this repository, not the AUR, so AUR helpers don't update it.

### From source

Install the [prerequisites](#prerequisites), then run:

```sh
git clone https://github.com/narasaka/kamui
cd kamui
make install-linux-app
```

This installs into `~/.local`:

```text
~/.local/bin/kamui              the CLI
~/.local/bin/kamui-app          the app
~/.local/share/applications     the launcher entry
~/.local/share/icons/hicolor    the icon
~/.local/share/licenses/kamui   the license
```

[Check your `PATH`](#check-your-path), then open **Kamui** from your
application launcher.

Run only one build at a time in a clone, because builds share its Cargo output.
If an install is interrupted, run the same command again.

`kamui --version` reports `v0.0.0` for a build from source, including the Arch
package.

To install somewhere else, pass the absolute path of a directory you can write
to, such as `make install-linux-app PREFIX="$HOME/apps/kamui"`, then add its
`bin` and `share` to [your environment](#check-your-path). The install stops
before building anything if the path contains `=`, `%`, control characters, or
invalid UTF-8, because a launcher entry can't start a program from such a path.
The entry names the app by this path, so if you move the directory, run the
install again with the new `PREFIX`.

### Prerequisites

The Arch package installs these itself.

To run the app, you need a Wayland or X11 desktop, a Vulkan driver, OpenSSH 8.4
or later, and these libraries, most of which a desktop already has:

```sh
# Debian or Ubuntu
sudo apt install openssh-client xdg-utils libvulkan1 libwayland-client0 \
  libx11-6 libx11-xcb1 libxcb1 libxcursor1 libxi6 \
  libxkbcommon0 libxkbcommon-x11-0

# Fedora
sudo dnf install openssh-clients xdg-utils vulkan-loader libwayland-client \
  libX11 libX11-xcb libxcb libXcursor libXi \
  libxkbcommon libxkbcommon-x11
```

If you don't have a Vulkan driver, `mesa-vulkan-drivers` covers AMD and Intel
GPUs on Debian, Ubuntu, and Fedora.

Two parts of the app need something more from your desktop:

- **Choose…** in Settings opens a file picker through `xdg-desktop-portal`. It
  needs a portal backend with a file picker, such as `xdg-desktop-portal-gtk`.
- The tray icon needs a session D-Bus and
  [a desktop that shows tray icons](linux-app.md#the-system-tray).

To build it, you also need [Go](https://go.dev/dl/) 1.26.2 or later,
[rustup](https://rustup.rs), which fetches the Rust toolchain the repository
pins, and:

```sh
# Debian or Ubuntu
sudo apt install build-essential git pkg-config libwayland-dev libxkbcommon-dev

# Fedora
sudo dnf install gcc make git pkgconf-pkg-config wayland-devel libxkbcommon-devel
```

### From a release archive

Releases that include the Linux app have a `Kamui_VERSION_linux_amd64.tar.gz`
and a `Kamui_VERSION_linux_arm64.tar.gz` on the
[releases page](https://github.com/narasaka/kamui/releases). If the release you
want has neither, use one of the ways above. The lowercase
`kamui_VERSION_linux_ARCH` files are [the CLI alone](#linux-cli-only).

The archive needs glibc 2.39 or later, as in Ubuntu 24.04, Debian 13, and
Fedora 40; `ldd --version` prints yours. It also needs the libraries for
running the app from the [prerequisites](#prerequisites). The commands below
need `curl` and GNU coreutils.

Set `version` to the release, without the `v`, and `arch` to `amd64` or
`arm64`. This downloads the archive into a temporary folder, checks it against
the release's checksums, and unpacks it into `~/.local` only if it matches. Run
it in Bash or Zsh:

```sh
(
  version=X.Y.Z
  arch=amd64
  file="Kamui_${version}_linux_$arch.tar.gz"
  base="https://github.com/narasaka/kamui/releases/download/v$version"
  dir=$(mktemp -d) &&
    trap 'rm -rf "$dir"' EXIT &&
    cd "$dir" &&
    curl -fLO "$base/$file" &&
    curl -fLO "$base/linux-app-checksums.txt" &&
    sha256sum --check --ignore-missing linux-app-checksums.txt &&
    mkdir -p ~/.local &&
    tar -xzf "$file" -C ~/.local &&
    touch ~/.local/share/icons/hicolor
)
```

It installs the same files as [a source install](#from-source), but its launcher
entry finds the app from its own location. If you unpack the archive somewhere
else, keep `bin/` and `share/` together in one directory.
[Check your `PATH`](#check-your-path), then open **Kamui** from your
application launcher.

### Check your PATH

A source install, a release archive, and the CLI binary put `kamui` in
`~/.local/bin`, or in the `bin` of the `PREFIX` you chose for a source install.
See which one your shell finds:

```sh
command -v kamui
```

This should print that copy's full path, such as `/home/you/.local/bin/kamui` or
`/home/you/apps/kamui/bin/kamui`. If it prints nothing, add this line to your
login shell's profile, such as `~/.profile`, or `~/.zprofile` for zsh. If you
chose a `PREFIX`, use it in place of `$HOME/.local`:

```sh
export PATH="$HOME/.local/bin:$PATH"
```

Then log out and back in. If it prints another path,
[replace that install](#replacing-another-install).

The launcher entry doesn't need this `PATH`. A source install's entry names the
app by its full path, and the Arch package's and the archive's find it from
their own location. If your launcher doesn't give those two the absolute local
path of their desktop file, they use your desktop session's `PATH` instead,
which can differ from your login shell's.

If **Kamui** isn't in the launcher or doesn't start from it, run the app by its
full path:

- the Arch package: `/usr/bin/kamui-app`;
- a source install or a release archive: `~/.local/bin/kamui-app`;
- a source install with your own `PREFIX`: `bin/kamui-app` inside it, such as
  `~/apps/kamui/bin/kamui-app`.

If a release archive's entry is listed but doesn't start, add `~/.local/bin` to
your desktop session's `PATH`. With your own `PREFIX`, add its `share` to
`XDG_DATA_DIRS`, so the launcher lists Kamui. Keep the entries already there, or
the default `/usr/local/share:/usr/share` if it's unset, so your other apps stay
listed:

```sh
export XDG_DATA_DIRS="$HOME/apps/kamui/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
```

Then log out and back in. Where to set them depends on your desktop.

### Replacing another install

Keep one `kamui`. Two different builds replace each other's background
controller, which ends its sessions. List the ones your shell finds:

```sh
type -a kamui
```

Remove the others the way you installed them:

- Homebrew: `brew uninstall kamui-cli`.
- `go install`: delete `kamui` from [the Go binary directory](#go-installation).
- A release binary, archive, or source install in `~/.local`: installing there
  again replaces it. Before installing the Arch package,
  [remove it](#uninstall).

### Update

The app doesn't update itself. Update it the way you installed it, then
[quit Kamui](linux-app.md#closing-and-quitting) and open it again. The next
connection replaces the old background controller, so start any other sessions
again.

For the Arch package, build from a new temporary clone, in Bash or Zsh:

```sh
(
  dir=$(mktemp -d /var/tmp/kamui.XXXXXX) &&
    trap 'rm -rf "$dir"' EXIT &&
    git clone --depth 1 https://github.com/narasaka/kamui "$dir/kamui" &&
    cd "$dir/kamui/packaging/arch" &&
    makepkg -si
)
```

This doesn't touch the clone you installed from, so changes you made to its
`PKGBUILD` stay there and aren't in this build.

For a source install, run this at the top of your clone, with the same `PREFIX`
if you set one:

```sh
git pull --ff-only && make install-linux-app
```

For a release archive, repeat [the install](#from-a-release-archive) with the
new version.

### Uninstall

Turn off **Open at login** in Kamui's Settings and quit the app. Uninstalling
leaves sessions running; to end them all, run `kamui stop --all` first.

For the Arch package:

```sh
sudo pacman -Rs kamui-git
```

For a source install or a release archive in `~/.local`, in Bash or Zsh:

```sh
rm -f ~/.local/bin/kamui ~/.local/bin/kamui-app
rm -f ~/.local/share/applications/dev.narasaka.kamui.desktop
rm -f ~/.local/share/icons/hicolor/{16x16,32x32,64x64,128x128,256x256,512x512}/apps/dev.narasaka.kamui.png
rm -f ~/.local/share/icons/hicolor/scalable/apps/dev.narasaka.kamui.svg
rm -f ~/.local/share/licenses/kamui/LICENSE
rmdir ~/.local/share/licenses/kamui
```

If you set `PREFIX`, use it in place of `~/.local`. Either way, your
configuration and state stay; see [user data](#user-data).

## Linux CLI only

The CLI has no desktop requirements, so it also suits a server or a machine
you only reach over SSH. Pick one of these.

With [Homebrew](https://brew.sh), which builds the latest release and upgrades
it with `brew upgrade`:

```sh
brew install narasaka/tap/kamui-cli
```

With Go:

```sh
go install github.com/narasaka/kamui/cmd/kamui@latest
```

Or with a binary from the
[releases page](https://github.com/narasaka/kamui/releases). Set `version` to
the release, without the `v`, and `arch` to `amd64` or `arm64`. This downloads
the binary into a temporary folder and installs it only if it matches the
release's checksums. It needs `curl` and GNU coreutils, which Alpine doesn't
include; add them there with `apk add curl coreutils`. Run it in Bash or Zsh, or
in Alpine's own shell:

```sh
(
  version=X.Y.Z
  arch=amd64
  file="kamui_${version}_linux_$arch"
  base="https://github.com/narasaka/kamui/releases/download/v$version"
  dir=$(mktemp -d) &&
    trap 'rm -rf "$dir"' EXIT &&
    cd "$dir" &&
    curl -fLO "$base/$file" &&
    curl -fLO "$base/checksums.txt" &&
    sha256sum --check --ignore-missing checksums.txt &&
    install -Dm755 "$file" ~/.local/bin/kamui
)
```

Then run `command -v kamui`. If it doesn't print `.local/bin/kamui` in your home
directory, [check your `PATH`](#check-your-path).

Update a binary by repeating those steps with a newer version, and uninstall it
by deleting `~/.local/bin/kamui`. For the other two, see
[Homebrew](#homebrew-installation) and [Go](#go-installation). Uninstalling
leaves sessions running; to end them all, run `kamui stop --all` first.

## Go installation

With the Go toolchain installed, this is the platform-neutral installation
path:

```sh
go install github.com/narasaka/kamui/cmd/kamui@latest
```

The command installs `kamui` into `$GOBIN`, or into `$(go env GOPATH)/bin` when
`GOBIN` is unset. Ensure that directory is on `PATH`, then verify the install:

```sh
kamui --version
```

Run the same `go install` command to upgrade. To uninstall this installation,
remove the `kamui` executable from that directory. `go env GOBIN` prints it when
`GOBIN` is set.

## Building the menu bar app

To build the macOS app from source, run `make macos-app` with Go and
[rustup](https://rustup.rs) installed; `desktop/rust-toolchain.toml` picks the
Rust toolchain. It writes an ad-hoc-signed universal `dist/Kamui.app` with
`kamui` in `Contents/Helpers`. Set `KAMUI_APP_ARCHS=arm64` to build the app for
Apple silicon only.

## User data

Kamui uses these default paths:

```text
macOS: ~/Library/Application Support/kamui
Linux configuration: $XDG_CONFIG_HOME/kamui (default: ~/.config/kamui)
Linux state and profiles: $XDG_STATE_HOME/kamui (default: ~/.local/state/kamui)
Linux controller runtime: $XDG_RUNTIME_DIR/kamui
```

When `XDG_RUNTIME_DIR` is unavailable, Linux controller files use the
`runtime` directory beneath the Kamui state root.

The Linux app adds its own:

```text
Preferences: $XDG_CONFIG_HOME/dev.narasaka.kamui/prefs.json
Open at login: $XDG_CONFIG_HOME/autostart/dev.narasaka.kamui.desktop
Lock and socket: $XDG_RUNTIME_DIR/dev.narasaka.kamui
```

Here too, `XDG_CONFIG_HOME` defaults to `~/.config`. Without `XDG_RUNTIME_DIR`,
the lock and socket are in `$XDG_STATE_HOME/dev.narasaka.kamui` (default:
`~/.local/state/dev.narasaka.kamui`).

Quit the app and stop active sessions with `kamui stop --all` before removing
these directories.

## Publishing a release

The tag-driven release workflow requires a `HOMEBREW_TAP_TOKEN` repository
secret with contents write access only to `narasaka/homebrew-tap`.

The menu bar app needs a Developer ID Application certificate and an App Store
Connect API key for notarization. Add these repository secrets:

| Secret | Value |
| --- | --- |
| `MACOS_DEVELOPER_ID_P12` | Base64 of the exported Developer ID Application certificate and private key (`base64 -i developer-id.p12`) |
| `MACOS_DEVELOPER_ID_P12_PASSWORD` | Password of that `.p12` export |
| `APPLE_NOTARY_KEY_P8` | Contents of the App Store Connect API key file (`AuthKey_XXXXXXXXXX.p8`) |
| `APPLE_NOTARY_KEY_ID` | That key's ID |
| `APPLE_NOTARY_ISSUER_ID` | The App Store Connect issuer ID |

macOS's `security` tool, which imports the certificate on the release runner,
rejects PKCS#12 files that use OpenSSL 3's default AES and SHA-256 encryption.
The file must also include Apple's Developer ID G2 intermediate certificate, or
the identity is not trusted for code signing. Keychain Access exports a
compatible file. To convert an OpenSSL-created one, run these commands in a
private directory and delete `identity.pem` afterwards:

```sh
curl -fsSLO https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer
openssl x509 -inform DER -in DeveloperIDG2CA.cer -out DeveloperIDG2CA.pem
openssl pkcs12 -in developer-id.p12 -nodes -out identity.pem
openssl pkcs12 -export -in identity.pem -certfile DeveloperIDG2CA.pem \
  -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1 \
  -out developer-id-macos.p12
base64 -i developer-id-macos.p12 | tr -d '\n'
```

The release fails before building anything when any of these secrets is
missing, because `brew install narasaka/tap/kamui` installs the app. The
workflow never publishes an unsigned macOS app. The Linux archives aren't
signed; `linux-app-checksums.txt` is their only integrity check.

After the release commit is on `main`, push an annotated semantic-version tag:

```sh
git tag -a v0.0.2 -m "Kamui v0.0.2"
git push origin v0.0.2
```

The workflow validates that the tag belongs to `main`, runs all checks, and
builds the CLI for Darwin and Linux on ARM64 and AMD64. It builds the Linux
app's archives, `Kamui_VERSION_linux_amd64.tar.gz` and `_arm64.tar.gz`, on
Ubuntu 24.04, which is why they need glibc 2.39. It also builds the universal
menu bar app with a `kamui` that has the same release identity as the formula,
signs both with the hardened runtime, and notarizes and staples it as
`Kamui_VERSION_macos.zip`. It publishes all of these with `checksums.txt`, which
covers only the CLI binaries, and `linux-app-checksums.txt`, which covers both
Linux archives. Finally, `scripts/update-homebrew-tap.rb` writes `kamui-cli.rb`
and `Casks/kamui.rb` to the tap from this repository's `Formula/kamui-cli.rb`
and `Casks/kamui.rb` templates. The cask records the macOS archive's SHA-256,
which neither file lists. Do not update the published formula or cask manually
before the tag exists.

Nothing is published unless both Linux archives build. The release notes start
with the archives' glibc requirement; if the release already exists, the workflow
adds that notice above its notes unless they have it.

Maintainers can reproduce the release's CLI binaries with:

```sh
KAMUI_BUILD_COMMIT=$(git rev-parse HEAD) \
KAMUI_BUILD_DATE=2026-09-11T00:00:00Z \
make package VERSION=0.0.1
```

`make linux-app VERSION=0.0.1` builds the Linux app's archive,
`dist/Kamui_0.0.1_linux_amd64.tar.gz` or `_arm64.tar.gz` for the machine it
runs on. `packaging/arch/` holds the recipe for
[the Arch package](#arch-linux-and-omarchy), which no workflow publishes.

The Go binaries use `-trimpath`, omit VCS stamping, and clear the Go build ID.
Identical source, Go toolchain, version, commit, and date inputs produce
identical binaries.
