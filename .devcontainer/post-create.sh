#!/usr/bin/env bash
# Runs once after the devcontainer is created. Safe to re-run.
set -euo pipefail
cd /workspace

sudo chown -R "$(id -u):$(id -g)" /workspace/target /usr/local/cargo/registry 2>/dev/null || true

git config core.hooksPath .githooks
cargo fetch --locked
# Biome (for the Git hook) and `node_modules` for editors.
cargo xtask npm

echo "waiting for SQL Server..."
for _ in $(seq 1 60); do
	if sqlcmd -S "${SSMW_DEV_SQL_SERVER}" -U sa -C -Q "SELECT 1" >/dev/null 2>&1; then
		cargo xtask seed-db && break
	fi
	sleep 5
done

cargo xtask doctor
echo "ready: run \`cargo xtask dev\` and open http://localhost:8080"
