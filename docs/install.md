# Install, upgrade, and uninstall

Kamui supports macOS and Linux on ARM64 and AMD64. The machine running Kamui
needs OpenSSH. The dedicated-browser workflow also needs a supported native
browser. An SSH destination needs an SSH server with TCP forwarding. The
default mirroring workflow also needs `ss`, `lsof`, or `netstat` on the
destination.

| | macOS | Linux |
| --- | --- | --- |
| App and CLI | [Homebrew](#homebrew-installation) | [From source](#linux-app-and-cli) |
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

This installs [the Linux app](linux-app.md) and the `kamui` command together,
for your user. No release or package repository carries the app yet, so build
it from source.

### Prerequisites

To run Kamui, you need:

- a Wayland or X11 desktop and a Vulkan driver;
- OpenSSH 8.4 or later;
- `libxkbcommon-x11` and `xdg-utils`.

To build it, you also need Git, Make, a C compiler, `pkg-config`, the
`libxkbcommon` and `wayland-client` development files,
[Go](https://go.dev/dl/) 1.26.2 or later, and [rustup](https://rustup.rs),
which fetches the Rust toolchain the repository pins.

Install everything except Go, rustup, and your GPU's Vulkan driver with:

```sh
# Arch
sudo pacman -S --needed base-devel git openssh \
  libxkbcommon libxkbcommon-x11 wayland xdg-utils

# Debian or Ubuntu
sudo apt install build-essential git openssh-client pkg-config \
  libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev xdg-utils

# Fedora
sudo dnf install gcc make git openssh-clients pkgconf-pkg-config \
  libxkbcommon-devel libxkbcommon-x11 wayland-devel xdg-utils
```

Most desktops already have a Vulkan driver. If yours doesn't, Mesa's covers
AMD and Intel GPUs: `vulkan-radeon` or `vulkan-intel` on Arch,
`mesa-vulkan-drivers` on Debian, Ubuntu, and Fedora.

### Install

```sh
git clone https://github.com/narasaka/kamui
cd kamui
make install-linux-app
```

This installs into `~/.local`:

```text
~/.local/bin/kamui          the CLI
~/.local/bin/kamui-app      the app
~/.local/share/applications the launcher entry
~/.local/share/icons        the icon
```

`~/.local/bin` must be on your `PATH`. Check that your shell finds this
`kamui`, then open **Kamui** from your application launcher:

```sh
command -v kamui
kamui --version
```

To install somewhere else, pass a directory you can write to, such as
`make install-linux-app PREFIX="$HOME/apps/kamui"`. Its `bin` must then be on
your `PATH`, and its `share` in `XDG_DATA_DIRS` for the launcher to list
Kamui.

### Replacing another install

Keep one `kamui`. Two different builds replace each other's background
controller, which drops sessions. If you installed the CLI another way, remove
it before installing the app:

```sh
kamui stop --all
brew uninstall kamui-cli          # if you used Homebrew
rm "$(go env GOPATH)/bin/kamui"   # if you used go install
```

### From a release archive

A release that includes the Linux app has a
`Kamui_VERSION_linux_amd64.tar.gz` and a `Kamui_VERSION_linux_arm64.tar.gz` on
the [releases page](https://github.com/narasaka/kamui/releases). v0.1.1 and
earlier don't have one. The lowercase `kamui_VERSION_linux_ARCH` files are
[the CLI alone](#linux-cli-only).

The archive holds the same `bin` and `share` as the source install, so with
the runtime prerequisites in place, unpack it into `~/.local`:

```sh
mkdir -p ~/.local
tar -xzf Kamui_VERSION_linux_amd64.tar.gz -C ~/.local
```

### Update

The app doesn't update itself. In your clone, pull and install again:

```sh
git pull
make install-linux-app
```

If you used a release archive, unpack the new one over the old one. Then quit
Kamui and open it again. The next connection replaces the old background
controller, so start any other sessions again.

### Uninstall

Turn off **Open at login** in Kamui's Settings and quit the app. Then stop
your sessions and remove what was installed:

```sh
kamui stop --all
rm -f ~/.local/bin/kamui ~/.local/bin/kamui-app
rm -f ~/.local/share/applications/dev.narasaka.kamui.desktop
find ~/.local/share/icons -name 'dev.narasaka.kamui*' -delete
```

This keeps your configuration and state; see [user data](#user-data).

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
[releases page](https://github.com/narasaka/kamui/releases), checked against
the release's checksums. Set `version` to the release you want:

```sh
version=0.1.1
arch=amd64   # or arm64
base="https://github.com/narasaka/kamui/releases/download/v$version"
curl -fLO "$base/kamui_${version}_linux_$arch"
curl -fLO "$base/checksums.txt"
sha256sum --check --ignore-missing checksums.txt
install -Dm755 "kamui_${version}_linux_$arch" ~/.local/bin/kamui
```

Update a binary by repeating those steps with a newer version. To uninstall
it, run `kamui stop --all` and delete `~/.local/bin/kamui`. For the other two,
see [Homebrew](#homebrew-installation) and [Go](#go-installation).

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
remove the `kamui` executable from the Go binary directory.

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
Linux app preferences: under $XDG_CONFIG_HOME (default: ~/.config)
Linux state and profiles: $XDG_STATE_HOME/kamui (default: ~/.local/state/kamui)
Linux controller runtime: $XDG_RUNTIME_DIR/kamui
```

When `XDG_RUNTIME_DIR` is unavailable, Linux controller files use the
`runtime` directory beneath the Kamui state root. Stop active sessions with
`kamui stop --all` before removing these directories.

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
workflow never publishes an unsigned app.

After the release commit is on `main`, push an annotated semantic-version tag:

```sh
git tag -a v0.0.2 -m "Kamui v0.0.2"
git push origin v0.0.2
```

The workflow validates that the tag belongs to `main`, runs all checks, builds
Darwin and Linux binaries for ARM64 and AMD64, publishes them with
`checksums.txt`. It also builds the universal menu bar app with a `kamui` that
has the same release identity as the formula, signs both with the hardened
runtime, notarizes and staples it, and publishes `Kamui_VERSION_macos.zip`.
Finally, `scripts/update-homebrew-tap.rb` writes `kamui-cli.rb` and
`Casks/kamui.rb` to the tap from this repository's `Formula/kamui-cli.rb` and
`Casks/kamui.rb` templates. The cask records the archive's SHA-256;
`checksums.txt` covers only the CLI binaries. Do not update the published
formula or cask manually before the tag exists.

Maintainers can reproduce all release binaries with:

```sh
KAMUI_BUILD_COMMIT=$(git rev-parse HEAD) \
KAMUI_BUILD_DATE=2026-09-11T00:00:00Z \
make package VERSION=0.0.1
```

`make linux-app VERSION=0.0.1` builds the Linux app's archive,
`dist/Kamui_0.0.1_linux_amd64.tar.gz` or `_arm64.tar.gz` for the machine it
runs on. `packaging/arch/` holds a recipe for Arch Linux. Kamui isn't published
to the AUR.

The Go binaries use `-trimpath`, omit VCS stamping, and clear the Go build ID.
Identical source, Go toolchain, version, commit, and date inputs produce
identical binaries.
