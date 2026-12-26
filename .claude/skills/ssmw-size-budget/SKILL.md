---
name: ssmw-size-budget
description: Measure and defend SSMW's size budgets — WASM bundle, JS island, CSS, Docker image, server binary, idle RAM. Use when `cargo xtask size-check` fails, before adding a dependency to a crate compiled to wasm, or when changing build profiles.
---

# Size budgets

Budgets live in `size-budget.toml` and are enforced by `cargo xtask size-check` (CI gate). Defaults (brotli-compressed):

| Asset | Budget |
|---|---|
| App wasm (initial) | 450 KB |
| JS (wasm-bindgen glue + CodeMirror island) | 160 KB |
| CSS + icon sprite | 40 KB |
| Total first load | 650 KB |
| Docker image (uncompressed, per arch) | 20 MB |
| Desktop installer | 30 MB |
| Desktop: start to a usable window | 2 s |

## Measure

- `cargo xtask dist` then `cargo xtask size-check --report` (prints raw/gzip/brotli per asset and the delta vs `main`).
- What's in the wasm: `twiggy top -n 30 apps/ui/dist/*.wasm`, `twiggy dominators`, `cargo bloat --target wasm32-unknown-unknown --profile wasm-release -p ssmw-ui --crates`.
- Server binary: `cargo bloat --release -p ssmw --crates`.
- Image: `docker image inspect --format '{{.Size}}' ssmw:dev`, `dive ssmw:dev`.

## Usual culprits & fixes

- `format!`/`Debug` derives pulled into wasm → avoid `{:?}` in release paths; gate debug code behind `cfg(debug_assertions)`.
- Generic monomorphisation explosion in UI components → take `&dyn`/`Callback` instead of generic closures at widget boundaries.
- `serde` derive on large enums used only server-side → keep them out of `ssmw-protocol`.
- Accidentally enabled default features → `default-features = false` in `[workspace.dependencies]`.
- `web-sys` features: enable only what is used.
- Panics/strings: wasm profile uses `panic = "abort"`; avoid `unwrap()` messages in hot UI code paths.
- Still too big / new feature area not on the first screen → put it behind a `#[lazy]` function in `apps/ui/src/lazy.rs` (own wasm chunk, `lazy` budget; ADR-0008). A reply that only such a page reads goes `Packed<T>` (`ssmw-protocol`), so its decoder moves into the chunk too.

A budget increase needs a one-line justification in the PR and an update to `size-budget.toml` reviewed by `performance-reviewer`.
