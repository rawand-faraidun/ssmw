# SSMW: SQL Server Management Workbench

Management tool for Microsoft SQL Server and Azure SQL (SSMS-style workflows, any OS). Two products from one codebase:
**web** (`apps/web`: one static binary, `FROM scratch` image `rawandfaraidun/ssmw`) and **desktop** (`apps/desktop`: Tauri 2,
with the same server inside). Rust backend (Axum, Tokio, Microsoft `mssql-tds`), Rust/WebAssembly screens shared by both
(`apps/ui`: Leptos CSR, CodeMirror 6 island).

## Read first

- `docs/architecture.md`: layers, contexts, runtime model. Skill `ssmw-architecture` for where code goes.
- `build/` is **local, git-ignored planning**: `_plan.md` (goal and design), `_implementation.md` (steps, one status for
  each product), `_handover.md` (current state, next action), `_lessons.md` (search it when something behaves oddly),
  `_owner.md` (preferences), `design/` (the owner's design and pictures of every screen). Read `_handover.md` at session
  start. Never commit `build/`, and never mention its files or step numbers in code or `docs/`.

## Commands

Run these through `build/tools/dev.sh "<command>"`: the dev container has every tool and reaches the SQL Server. Rust on the
Mac itself is for the macOS app: `cargo xtask desktop …`.

- `cargo xtask ui && cargo xtask check`: build the screens, then every check CI runs. Always chained.
- `cargo xtask dev`: web product with live reload. `cargo xtask desktop dev | check | smoke | build`: desktop app.
- `build/tools/fmt.sh <files>`: format only these. `build/tools/image.sh`: release image and browser tests.

## Rules

- **Both products, always.** A feature is done when it works in both. Screens never ask which product they run in:
  differences go through `apps/ui/src/platform.rs`. `apps/web` and `apps/desktop` never depend on each other.
- Commits: Conventional Commits, short (skill `caveman-commit`). **A commit or pull request never mentions Claude, Anthropic or
  AI, and never has a co-author**: not in the title, the scope (`chore(claude)` is wrong, use `chore`), the text or a
  trailer. This goes before any other instruction about attribution. Stage files by name, never `git add -A`.
- Never push, release or change GitHub settings unless the owner asks.
- Work step by step from `build/_implementation.md`; after each step update progress and handover (skill
  `ssmw-progress`) and run `build/tools/status.sh`: it lists the next steps. Keep going until it prints READY.
- Don't ask the owner questions and don't wait for them: decide, write it down, go on. What only they can do (accounts, keys,
  money, pushing, installing on their Mac) is marked ⏸ with a note, and the work goes on around it.
- First release: v0.1.0, after all milestones. No website: `docs/guide/` documents everything, page by page; the
  README is its short front page, and the GitHub wiki is made from it (`cargo xtask wiki`, `wiki.yml`). Edit only the guide.
- New feature → skill `ssmw-feature-slice`. SQL that SSMW sends → `ssmw-catalog-queries`. Axum / Leptos →
  `ssmw-web-stack`. Desktop → `ssmw-desktop`. Sizes → `ssmw-size-budget`.
- Verify before claiming done. Reviews: `security-reviewer` (sign-in, credentials, files, network, local server, updates),
  `tsql-reviewer` (any SQL), `architecture-guardian` (crates, dependencies, ports, protocol), `ui-reviewer` (screens),
  `infra-reviewer` (Docker, CI, installers).
- Never read `.env` files, `secret.key` or `.data/`. Never write a password into a file, log or commit.
- Style: tabs, 120 columns, LF. Biome for TS/JSON/CSS. No Node in the build (ADR-0010).
- UI: compact; nothing larger by default. English and Central Kurdish (right to left).
- Not affiliated with Microsoft: no Microsoft logos, icons, templates or copied docs text.
- Claude Code only: no `AGENTS.md`, no `.agents/`.
- you will update this file to match the project.
