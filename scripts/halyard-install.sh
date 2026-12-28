#!/bin/sh
# halyard-install.sh — install the prebuilt halyard binary from GitHub Releases.
#
# Usage:
#   curl -LsSf https://github.com/elcoosp/halyard/releases/latest/download/halyard-install.sh | sh
#
# Environment:
#   HALYARD_VERSION      Release tag to install (default: latest)
#   HALYARD_INSTALL_DIR  Destination directory (default: $HOME/.local/bin)
#   HALYARD_REPO         Release origin (default: elcoosp/halyard)
#
# The download is verified against the release's SHA256SUMS manifest
# before the binary is installed. No cargo, no compiler, no checkout.
set -eu

repo="${HALYARD_REPO:-elcoosp/halyard}"
version="${HALYARD_VERSION:-latest}"
install_dir="${HALYARD_INSTALL_DIR:-$HOME/.local/bin}"

os="$(uname -s)"
arch="$(uname -m)"
case "$os/$arch" in
Linux/x86_64 | Linux/amd64)
  asset="halyard-x86_64-unknown-linux-musl.tar.gz"
  ;;
Linux/aarch64 | Linux/arm64)
  asset="halyard-aarch64-unknown-linux-musl.tar.gz"
  ;;
Darwin/x86_64)
  asset="halyard-x86_64-apple-darwin.tar.gz"
  ;;
Darwin/arm64)
  asset="halyard-aarch64-apple-darwin.tar.gz"
  ;;
*)
  echo "halyard-install: unsupported platform $os/$arch (supported: Linux x86_64/aarch64, macOS x86_64/arm64)" >&2
  exit 1
  ;;
esac

if [ "$version" = "latest" ]; then
  base="https://github.com/$repo/releases/latest/download"
else
  base="https://github.com/$repo/releases/download/$version"
fi

tmp="$(mktemp -d 2>/dev/null || mktemp -d -t halyard)"
trap 'rm -rf "$tmp"' EXIT HUP INT TERM

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 3 -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$2" "$1"
  else
    echo "halyard-install: curl or wget is required" >&2
    exit 1
  fi
}

fetch "$base/$asset" "$tmp/$asset"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS"

expected="$(grep -E "^[0-9a-f]{64}  ${asset}\$" "$tmp/SHA256SUMS" | head -n 1 || true)"
if [ -z "$expected" ]; then
  echo "halyard-install: $base/SHA256SUMS carries no line for $asset" >&2
  exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$tmp" && printf '%s\n' "$expected" | sha256sum -c - >/dev/null)
elif command -v shasum >/dev/null 2>&1; then
  (cd "$tmp" && printf '%s\n' "$expected" | shasum -a 256 -c - >/dev/null)
else
  echo "halyard-install: sha256sum or shasum is required to verify the download" >&2
  exit 1
fi

tar -xzf "$tmp/$asset" -C "$tmp"
mkdir -p "$install_dir"
if command -v install >/dev/null 2>&1; then
  install -m 0755 "$tmp/halyard" "$install_dir/halyard"
else
  cp "$tmp/halyard" "$install_dir/halyard"
  chmod 0755 "$install_dir/halyard"
fi

if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$install_dir" >> "$GITHUB_PATH"
fi

echo "halyard-install: installed $install_dir/halyard"
"$install_dir/halyard" --version 2>/dev/null || true

case ":${PATH}:" in
*":$install_dir:"*) ;;
*) echo "halyard-install: add $install_dir to PATH to run halyard" >&2 ;;
esac
