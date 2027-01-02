#!/bin/sh
# Installs binaryen's wasm-opt (static binary, checksum-verified) into $1 (default /usr/local/bin).
# The one place the version is pinned: CI (.github/actions/setup), the devcontainer and docker/Dockerfile run this.
set -eu
VERSION=version_131
case "$(uname -m)" in
	x86_64) arch=x86_64 sha=b5bf1f0eaf17c63ee588ff7a5954dc8f6ce2c26989051c66f24dfe9ece3e46db ;;
	aarch64 | arm64) arch=aarch64 sha=ba991f677edd9a21d2bc96c0144bc8ac5b112d4d98a3eb266e075e22e557df2a ;;
	*) echo "install-wasm-opt: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
dest="${1:-/usr/local/bin}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/binaryen.tar.gz" \
	"https://github.com/WebAssembly/binaryen/releases/download/${VERSION}/binaryen-${VERSION}-${arch}-linux.tar.gz"
echo "${sha}  $tmp/binaryen.tar.gz" | sha256sum -c - >/dev/null
tar -xzf "$tmp/binaryen.tar.gz" -C "$tmp" "binaryen-${VERSION}/bin/wasm-opt"
mkdir -p "$dest"
install -m 0755 "$tmp/binaryen-${VERSION}/bin/wasm-opt" "$dest/wasm-opt"
