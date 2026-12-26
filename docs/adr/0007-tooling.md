# ADR-0007: Tooling and conventions

- Status: accepted · 2026-11-05 · git hooks amended by ADR-0010

## Decision
- Formatting: rustfmt + leptosfmt (Rust), Biome (TS/JS/JSON/CSS/YAML), Taplo (TOML); tabs, 120 columns.
- Lint: Clippy with pedantic warnings denied in CI, Biome lint, typos, cargo-deny, cargo-machete, arch-check.
- Size-heavy crates are banned as *direct* dependencies of wasm crates by `arch-check` rather than graph-wide in
  `deny.toml`, because Leptos pulls `regex` transitively into code that LTO strips; the size budget is the real gate.
- Tasks: `cargo xtask` (pure Rust, works on every OS); git hooks (since ADR-0010 plain scripts in `.githooks`).
- Releases: release-plz with `GITHUB_TOKEN`, publishing in the same workflow run.
