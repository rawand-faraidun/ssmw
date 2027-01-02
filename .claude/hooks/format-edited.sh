#!/usr/bin/env bash
# PostToolUse hook: format the file Claude just edited. Never fails the tool call.
set -u
input="$(cat)"
file="$(printf '%s' "$input" | sed -n 's/.*"file_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n1)"
[ -n "$file" ] && [ -f "$file" ] || exit 0
case "$file" in
	*/build/*|*/target/*|*/node_modules/*|*/.claude/skills/*) exit 0 ;;
esac
have() { command -v "$1" >/dev/null 2>&1; }
case "$file" in
	*.rs)
		if have leptosfmt; then leptosfmt --quiet --rustfmt "$file" >/dev/null 2>&1
		elif have rustfmt; then rustfmt --edition 2024 "$file" >/dev/null 2>&1; fi ;;
	*.ts|*.tsx|*.js|*.mjs|*.json|*.jsonc|*.css)
		for biome in "${CLAUDE_PROJECT_DIR:-.}"/apps/ui/js/editor/node_modules/@biomejs/cli-*/biome; do
			"$biome" format --write "$file" >/dev/null 2>&1
		done ;;
	*.toml)
		if have taplo; then taplo fmt "$file" >/dev/null 2>&1; fi ;;
esac
exit 0
