#!/bin/sh
# Installs one build tool at a pinned version, checksum-verified: zig | cargo-binstall | sqlcmd | wasmtime.
# The one place these versions are pinned: the devcontainer, docker/Dockerfile and CI all run this (wasm-opt has
# its own script, install-wasm-opt.sh). To update a tool: change VERSION and both checksums (Zig publishes
# its own: ziglang.org/download/index.json).
#
#   install-tool.sh <tool> [destination]
set -eu
tool="${1:?usage: install-tool.sh zig|cargo-binstall|sqlcmd|wasmtime [destination]}"
case "$(uname -m)" in
	x86_64) machine=x86_64 ;;
	aarch64 | arm64) machine=aarch64 ;;
	*) echo "install-tool: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# fetch <url> <sha256>: downloads to $tmp/archive and refuses anything but the pinned bytes.
fetch() {
	curl -fsSL -o "$tmp/archive" "$1"
	echo "$2  $tmp/archive" | sha256sum -c - >/dev/null
}

case "$tool" in
	zig)
		VERSION=0.17.1
		case "$machine" in
			x86_64) sha=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a ;;
			aarch64) sha=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795 ;;
		esac
		dest="${2:-/opt/zig}"
		fetch "https://ziglang.org/download/${VERSION}/zig-${machine}-linux-${VERSION}.tar.xz" "$sha"
		mkdir -p "$dest"
		tar -xJf "$tmp/archive" -C "$dest" --strip-components=1
		;;
	cargo-binstall)
		VERSION=1.26.2
		case "$machine" in
			x86_64) sha=9e0e064f189a9abb9f8df5fb93c3c810ef5cc19e7212d998c7a64c9e4d3527d5 ;;
			aarch64) sha=a235250cd684af9bf1e3a1e4c216b1d36e6c553553d5d789744f27689d81c2d6 ;;
		esac
		dest="${2:-${CARGO_HOME:-$HOME/.cargo}/bin}"
		fetch "https://github.com/cargo-bins/cargo-binstall/releases/download/v${VERSION}/cargo-binstall-${machine}-unknown-linux-musl.tgz" "$sha"
		tar -xzf "$tmp/archive" -C "$tmp" cargo-binstall
		mkdir -p "$dest"
		install -m 0755 "$tmp/cargo-binstall" "$dest/cargo-binstall"
		;;
	sqlcmd)
		VERSION=1.10.0
		case "$machine" in
			x86_64) arch=amd64 sha=92516d98c63d99b0994de5b61350c91f6915f9b76f139a59039fbcb225c2e987 ;;
			aarch64) arch=arm64 sha=9faaa981f9c374f319ac796dedb4678499b8596c87d5b6c512e9b0e7a3b74f8e ;;
		esac
		dest="${2:-/usr/local/bin}"
		fetch "https://github.com/microsoft/go-sqlcmd/releases/download/v${VERSION}/sqlcmd-linux-${arch}.tar.bz2" "$sha"
		tar -xjf "$tmp/archive" -C "$tmp" sqlcmd
		mkdir -p "$dest"
		install -m 0755 "$tmp/sqlcmd" "$dest/sqlcmd"
		;;
	wasmtime)
		VERSION=52.0.1
		case "$machine" in
			x86_64) sha=d9ba28a44c5eef07c6ca9290264433087895a601aef48ba7ea37d92922fdca9b ;;
			aarch64) sha=58149ae79333e859908004dfeeac34648bf47b69a82e255a7971693365f829ca ;;
		esac
		dest="${2:-/usr/local/bin}"
		fetch "https://github.com/bytecodealliance/wasmtime/releases/download/v${VERSION}/wasmtime-v${VERSION}-${machine}-linux.tar.xz" "$sha"
		tar -xJf "$tmp/archive" -C "$tmp" --strip-components=1
		mkdir -p "$dest"
		install -m 0755 "$tmp/wasmtime" "$dest/wasmtime"
		;;
	*)
		echo "install-tool: unknown tool $tool" >&2
		exit 1
		;;
esac
