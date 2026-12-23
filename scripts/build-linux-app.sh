#!/usr/bin/env bash
# Builds the Kamui desktop app and kamui CLI for the Linux machine it runs on.
#
# With only VERSION, it writes Kamui_VERSION_linux_ARCH.tar.gz to
# KAMUI_OUTPUT_ROOT (dist by default). With --install PREFIX, it installs the
# same files under PREFIX instead. The archive's paths are relative to a prefix,
# so `tar -xzf ARCHIVE -C ~/.local` and `--install ~/.local` give the same files.
# Only the menu entry differs: an installed one names PREFIX/bin/kamui-app, so
# packages, whose files move after the build, use the archive.
#
# Both programs go in PREFIX/bin. The CLI uses the same link-time version,
# KAMUI_BUILD_COMMIT, and KAMUI_BUILD_DATE as the release's other CLI binaries,
# so all of them share one controller build identity.
set -euo pipefail

usage() {
  echo "usage: scripts/build-linux-app.sh VERSION [--install PREFIX] (VERSION is MAJOR.MINOR.PATCH)" >&2
  exit 2
}

[[ $# -eq 1 || ( $# -eq 3 && "$2" == --install ) ]] || usage
[[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || usage
version="$1"
prefix=""
if [[ $# -eq 3 ]]; then
  prefix="$3"
  # zsh passes the tilde of `make install-linux-app PREFIX=~/.local` unexpanded.
  # shellcheck disable=SC2088
  [[ "$prefix" == "~/"* ]] && prefix="${HOME}/${prefix:2}"
  if [[ "$prefix" != /* ]]; then
    echo "PREFIX must be an absolute path: '$prefix'" >&2
    exit 2
  fi
  # The desktop entry specification forbids "=" in a program's path. GLib looks
  # for a program before it reads "%%" as "%", and a desktop entry holds only
  # UTF-8 without control characters.
  if [[ "$prefix" == *[%=[:cntrl:]]* ]] || ! iconv -f UTF-8 -t UTF-8 <<< "$prefix" > /dev/null 2>&1; then
    printf 'desktops cannot start an app from a PREFIX with "%%", "=", control characters, or invalid UTF-8: %q\n' "$prefix" >&2
    exit 2
  fi
  prefix="$(realpath --canonicalize-missing --no-symlinks -- "$prefix")"
fi

if [[ "$(uname -s)" != Linux ]]; then
  echo "scripts/build-linux-app.sh builds only on Linux" >&2
  exit 1
fi
case "$(uname -m)" in
  x86_64) architecture=amd64 target=x86_64-unknown-linux-gnu ;;
  aarch64) architecture=arm64 target=aarch64-unknown-linux-gnu ;;
  *)
    echo "unsupported architecture: $(uname -m)" >&2
    exit 1
    ;;
esac

repository_root="$(cd "$(dirname "$0")/.." && pwd)"
desktop_entry="${repository_root}/packaging/linux/dev.narasaka.kamui.desktop"
commit="${KAMUI_BUILD_COMMIT:-$(git -C "$repository_root" rev-parse HEAD)}"
build_date="${KAMUI_BUILD_DATE:-unknown}"
ldflags="-s -w -buildid= -X github.com/narasaka/kamui/internal/version.Version=${version} -X github.com/narasaka/kamui/internal/version.Commit=${commit} -X github.com/narasaka/kamui/internal/version.BuildDate=${build_date}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

(
  cd "$repository_root"
  CGO_ENABLED=0 GOOS=linux GOARCH="$architecture" \
    go build -trimpath -buildvcs=false -ldflags "$ldflags" -o "${work}/kamui" ./cmd/kamui
)
# From inside desktop/, so rustup follows its rust-toolchain.toml. The explicit
# target and target directory keep a user's cargo configuration from moving the
# binary.
target_dir="${repository_root}/desktop/target"
(
  cd "${repository_root}/desktop"
  KAMUI_APP_VERSION="$version" cargo build --locked --release \
    --target "$target" --target-dir "$target_dir" --bin kamui-app
)

install_files() {
  local root="$1" size
  # install replaces a running program's file instead of writing into it.
  install -Dm755 "${work}/kamui" "${root}/bin/kamui"
  install -Dm755 "${target_dir}/${target}/release/kamui-app" "${root}/bin/kamui-app"
  install -Dm644 "$desktop_entry" "${root}/share/applications/dev.narasaka.kamui.desktop"
  for size in 16 32 64 128 256 512; do
    install -Dm644 "${repository_root}/assets/brand/icon-${size}.png" \
      "${root}/share/icons/hicolor/${size}x${size}/apps/dev.narasaka.kamui.png"
  done
  install -Dm644 "${repository_root}/assets/brand/icon.svg" \
    "${root}/share/icons/hicolor/scalable/apps/dev.narasaka.kamui.svg"
  install -Dm644 "${repository_root}/LICENSE" "${root}/share/licenses/kamui/LICENSE"
}

if [[ -n "$prefix" ]]; then
  # Exec quotes its argument, then the file format escapes backslashes.
  program="$(sed 's/["`$\]/\\&/g; s/\\/\\\\/g' <<< "${prefix}/bin/kamui-app")"
  {
    grep -v -e '^#' -e '^Exec=' "$desktop_entry"
    printf 'Exec="%s"\n' "$program"
  } > "${work}/entry"
  desktop_entry="${work}/entry"
  install_files "$prefix"
  # Desktops reload their icon cache when the theme folder changes.
  touch "${prefix}/share/icons/hicolor"
  echo "Installed kamui and kamui-app in ${prefix}/bin"
  found="$(command -v kamui || true)"
  if [[ "$found" != "${prefix}/bin/kamui" ]]; then
    echo "note: kamui on your PATH is ${found:-missing}; put ${prefix}/bin first on PATH so the app and your terminal use this build" >&2
  fi
  exit 0
fi

umask 022
install_files "${work}/files"
output_root="${KAMUI_OUTPUT_ROOT:-dist}"
mkdir -p "$output_root"
archive="${output_root}/Kamui_${version}_linux_${architecture}.tar.gz"
# List only files: extracting a directory entry would reset the permissions of
# an existing ~/.local/share.
(cd "${work}/files" && find bin share -type f -print0 | LC_ALL=C sort -z) > "${work}/list"
tar --create --directory "${work}/files" --null --files-from "${work}/list" \
  --owner=0 --group=0 --numeric-owner \
  --mtime="@${SOURCE_DATE_EPOCH:-$(git -C "$repository_root" log -1 --format=%ct)}" |
  gzip -n > "${work}/archive"
install -m644 "${work}/archive" "$archive"
echo "$archive"
