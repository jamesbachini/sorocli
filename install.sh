#!/usr/bin/env sh
set -euo pipefail

REPO="${GITHUB_REPO:-sorocli/sorocli}"
BIN_NAME="sorocli"

os="$(uname -s)"
arch="$(uname -m)"

case "$os" in
  Linux) target_os="unknown-linux-gnu" ;;
  Darwin) target_os="apple-darwin" ;;
  *) echo "Unsupported OS: $os"; exit 1 ;;
 esac

case "$arch" in
  x86_64|amd64) target_arch="x86_64" ;;
  arm64|aarch64) target_arch="aarch64" ;;
  *) echo "Unsupported arch: $arch"; exit 1 ;;
 esac

target="${target_arch}-${target_os}"

api="https://api.github.com/repos/$REPO/releases/latest"
json="$(curl -fsSL "$api")"
tag="$(printf "%s" "$json" | sed -n 's/.*"tag_name": "\([^"]*\)".*/\1/p' | head -n1)"
if [ -z "$tag" ]; then
  echo "Failed to determine latest release tag."; exit 1
fi

asset="${BIN_NAME}-${tag}-${target}.tar.gz"
url="https://github.com/$REPO/releases/download/$tag/$asset"

workdir="$(mktemp -d)"
trap 'rm -rf "$workdir"' EXIT

curl -fsSL "$url" -o "$workdir/$asset"

checksum_url="https://github.com/$REPO/releases/download/$tag/${asset}.sha256"
if curl -fsSL "$checksum_url" -o "$workdir/${asset}.sha256"; then
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$workdir" && sha256sum -c "${asset}.sha256")
  elif command -v shasum >/dev/null 2>&1; then
    (cd "$workdir" && shasum -a 256 -c "${asset}.sha256")
  else
    echo "sha256 tool not found; skipping checksum verification."
  fi
else
  echo "Checksum not found; continuing without verification."
fi

mkdir -p "$HOME/.local/bin"

tar -xzf "$workdir/$asset" -C "$workdir"
if [ ! -f "$workdir/$BIN_NAME" ]; then
  echo "Binary not found in archive."; exit 1
fi

install -m 0755 "$workdir/$BIN_NAME" "$HOME/.local/bin/$BIN_NAME"

if ! command -v stellar >/dev/null 2>&1; then
  echo "stellar-cli not found; attempting install..."
  if command -v brew >/dev/null 2>&1; then
    brew install stellar-cli || true
  fi
  if ! command -v stellar >/dev/null 2>&1; then
    if command -v cargo >/dev/null 2>&1; then
      cargo install stellar-cli || true
    fi
  fi
  if ! command -v stellar >/dev/null 2>&1; then
    echo "stellar-cli installation failed."
    echo "Install manually via:"
    echo "  1) Install Rust toolchain: https://rustup.rs"
    echo "  2) Run: cargo install stellar-cli"
    exit 1
  fi
fi

echo "Installed $BIN_NAME to $HOME/.local/bin"
if ! echo "$PATH" | grep -q "$HOME/.local/bin"; then
  echo "Add to PATH: export PATH=\"$HOME/.local/bin:$PATH\""
fi
