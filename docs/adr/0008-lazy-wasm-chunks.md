# ADR-0008: Lazy-loaded wasm chunks

- Status: accepted · 2026-11-08
- Amends: ADR-0003 (how the wasm app is built)

## Context
The whole UI was one wasm module, and its first-load size had filled the 480 KiB brotli budget. Measurement showed
that the cost scales with view code (about 1.4 KB raw per reactive binding), not with dependencies. The largest areas
are dialogs that are never on the first screen: the backup and restore family alone is about 129 KB brotli. Further
M5–M7 screens (Activity Monitor, Query Store, reports, Agent, designers) would keep growing the module.

## Decision
- Feature areas that are not needed on first paint are `#[lazy]` functions (Leptos 0.8, built on `wasm_split_helpers`),
  kept in `apps/ui/src/lazy.rs`. Each one becomes a wasm chunk that is fetched on first use and shares the main
  module's memory, contexts and reactive runtime.
- `cargo xtask wasm` builds the app:
  1. `cargo build` with `-Clink-args=--emit-relocs` (set in `.cargo/config.toml`).
  2. `wasm_split_cli_support` splits the module.
  3. `wasm-bindgen-cli-support` runs with `--keep-lld-exports` and no demangling.
  4. Binaryen `wasm-opt -Oz --converge` runs on each module.

  The wasm-bindgen library is pinned to the exact `wasm-bindgen` version.
- Trunk still builds the page (CSS hashing, minification, `trunk serve` with live reload and proxying). It runs
  `cargo xtask wasm` as its pre-build hook and copies `apps/ui/pkg` into `dist/pkg`. The page lives in
  `apps/ui/www/index.html` so that Trunk does not add its own Rust build. The boot script is inline, and its CSP hash
  is computed by `crates/ssmw-host/build.rs` as before.
- Size budgets: `wasm` is the first-load module, now 400 KiB. `lazy` caps the largest chunk at 192 KiB, because
  chunks load one at a time. Chunks are not counted in `total`.

## Consequences
- The first-load wasm went from about 484 KB to about 366 KB brotli. The chunk is about 158 KB, including about 40 KB
  that the split duplicates.
- Trunk's post-build hook (`cargo xtask stamp`) renames the copied `pkg` to `pkg-<content hash>` and rewrites
  `index.html`. A page loaded before an upgrade therefore cannot fetch a chunk of the new build into its old module
  (it gets a 404), and everything under `/pkg-<hash>/` is served as immutable.
- `wasm-opt` (binaryen, release builds only) is installed by `.devcontainer/install-wasm-opt.sh`. That script is the
  one place the version and sha256 are pinned, and CI, the devcontainer and the image's web stage all run it. Existing
  dev images need a rebuild (`docker compose -f docker/compose.dev.yml build app`, or "Rebuild Container").
- `xtask` is a default member, so a workspace build also compiles wasm-bindgen-cli-support, walrus and rayon.
- A lazy function's arguments must be concrete, non-generic types, and a panic must not cross the call (wasm aborts).
- Alternative rejected: separate cdylib islands. Each would carry its own Leptos runtime (about 35 KB brotli) and would
  need a bridge for the shared contexts.
- The protocol's decoder for every reply sits in the first-load wasm. Replies that only a lazy page reads (its form)
  carry `Packed<T>`, the value encoded on its own, and the page opens it: that decoder is in the page's chunk.
