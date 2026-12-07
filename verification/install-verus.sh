#!/usr/bin/env bash
# Installs the Verus release pinned in verification/verus-version, and the
# Rust toolchain pinned in rust-toolchain.toml, then prints the PATH line to
# use them. Linux and macOS, x86_64 and aarch64.
#
#   eval "$(verification/install-verus.sh)"
#
# Installs into $VERUS_HOME (default ~/.cache/verus/<version>) and skips the
# download when it is already there. In GitHub Actions it also adds the
# directory to $GITHUB_PATH.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=/dev/null
. "$root/verification/verus-version"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=x86-linux ;;
  Linux-aarch64 | Linux-arm64) platform=arm64-linux ;;
  Darwin-x86_64) platform=x86-macos ;;
  Darwin-arm64) platform=arm64-macos ;;
  *) echo "install-verus.sh: no Verus release for $(uname -s) $(uname -m)" >&2; exit 1 ;;
esac

dest="${VERUS_HOME:-$HOME/.cache/verus/$VERUS_VERSION}"
bin="$dest/verus-$platform"
if [ ! -x "$bin/cargo-verus" ]; then
  tag="${VERUS_RELEASE//\//%2F}"
  url="https://github.com/verus-lang/verus/releases/download/$tag/verus-$VERUS_VERSION-$platform.zip"
  echo "install-verus.sh: downloading $url" >&2
  mkdir -p "$dest"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL --retry 3 -o "$tmp/verus.zip" "$url"
  unzip -q -o "$tmp/verus.zip" -d "$dest"
fi
if ! grep -q "\"version\": \"$VERUS_VERSION\"" "$bin/version.json"; then
  echo "install-verus.sh: $bin is not Verus $VERUS_VERSION" >&2
  exit 1
fi

# The toolchain Verus was built for, which rust-toolchain.toml also pins.
toolchain="$(sed -n 's/^channel = "\(.*\)"/\1/p' "$root/rust-toolchain.toml")"
if ! rustup toolchain list | grep -q "^$toolchain"; then
  echo "install-verus.sh: installing Rust $toolchain" >&2
  rustup toolchain install "$toolchain" --profile minimal >&2
fi

if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$bin" >>"$GITHUB_PATH"
fi
echo "export PATH=\"$bin:\$PATH\""
