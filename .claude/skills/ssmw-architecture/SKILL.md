---
name: ssmw-architecture
description: SSMW layering rules — which crate new code belongs in, the hexagonal dependency rule, port/adapter recipe, WASM-safe constraints and banned dependencies. Use before adding a crate, a dependency, a trait/port, or when unsure where code goes.
---

# SSMW architecture rules

Read `docs/architecture.md` for the full picture. These rules are enforced by `cargo xtask arch-check` and `cargo deny`.

## Layers (inner → outer)

| Layer | Crates | May depend on |
|---|---|---|
| Core (WASM-safe) | `ssmw-domain`, `ssmw-protocol`, `ssmw-tsql`, `ssmw-showplan`, `ssmw-scripting`, `ssmw-tabular` | each other (domain is the root), `serde`, small pure crates |
| Application | `ssmw-application` | core crates only |
| Adapters | `ssmw-adapter-{mssql,sqlite,crypto,entra,http}` | application + core + their I/O crates |
| UI kit | `ssmw-ui-kit` | core crates, `leptos`, `web-sys` |
| Screens | `apps/ui` (crate `ssmw-ui`, wasm) | core, `ssmw-ui-kit` |
| Host | `ssmw-host`: starts SSMW (wiring, vault key, audit, embedded screens, router) | adapters, application, core |
| Products | `apps/web` (bin `ssmw`), `apps/desktop` (Tauri 2) | `ssmw-host` and below, never each other |

Never: core → application/adapters, application → adapters, adapter → another adapter (share through ports), `apps/ui` → server-only crates, `apps/web` ↔ `apps/desktop`.

**Two products, one implementation**: screens never ask which product they run in. What differs goes through
`apps/ui/src/platform.rs`; native code lives only in `apps/desktop` (skill `ssmw-desktop`).

## WASM-safe core crates

- No `tokio`, `std::fs`, `std::net`, `std::time::Instant::now` (use a `Clock` port), threads, `rand` without `getrandom` js feature.
- Banned in anything compiled to wasm: `regex`, `chrono`, `serde_json`, `reqwest`, `tokio`, big `unicode-*` tables. Hand-write lexers; use `time` only server-side.
- Every core crate must build with `cargo check -p <crate> --target wasm32-unknown-unknown`.

## Where does it go?

- A *concept* (Server, LoginProfile, ObjectRef, BackupPlan) → `ssmw-domain`.
- A message between browser and server → `ssmw-protocol` (see `ssmw-feature-slice`).
- Pure T-SQL text logic (lexing, splitting, quoting, completion, formatting) → `ssmw-tsql`.
- Turning an intent or metadata into T-SQL text → `ssmw-scripting` (pure function, snapshot-tested).
- Orchestration that needs I/O → a use case in `ssmw-application`, calling **ports** (traits) it defines.
- Talking to SQL Server / SQLite / crypto / Entra / HTTP → the matching adapter, implementing a port.
- Reusable Leptos widget → `ssmw-ui-kit`; feature screen → `apps/ui/src/features/<feature>/`.
- Starting, stopping, configuring SSMW for both products → `ssmw-host`; options and environment → `apps/web`; window, menus, dialogs, keychain → `apps/desktop`.

## Port recipe

1. Define the trait in `ssmw-application/src/ports/<name>.rs`, returning domain types and `ssmw_application::Error`.
2. Write an in-memory fake in `ssmw-application/src/testing/` for use-case tests.
3. Implement it in the adapter; map driver errors to domain/application errors at the boundary (no driver types leak inward).
4. Wire it in `ssmw-host` only.
5. Add conformance tests in the adapter (real SQL Server via testcontainers for mssql).

## Dependencies

- Add versions only in root `[workspace.dependencies]`; crates use `dep = { workspace = true }`.
- New dependency checklist: license AGPL-compatible (MIT/Apache-2.0/BSD/ISC/Zlib/MPL-2.0/Unicode), maintained, no build scripts that download, size impact for wasm checked (`ssmw-size-budget`), `cargo deny check` passes.
- Generated SQL never uses `format!` with user input outside `ssmw-scripting`/`ssmw-tsql` quoting helpers.
