# Development

## Just run it (only Docker on your machine)

```sh
make start       # SSMW on http://localhost:8080 (returns once SSMW is ready)
make start-sql   # same, plus the dev SQL Server 2025 with the test fixtures
make stop        # stop and remove the containers (data volumes are kept)
make restart     # after changing code
make check       # every CI gate, in the dev image
make             # list all commands
```

Sign-in is off (the port is bound to `127.0.0.1`); `SSMW_AUTH_MODE=local make start` turns it on with `admin` /
`ssmw-dev-password`. The first start compiles everything (several minutes); later starts reuse the cached build.
With `make start-sql` the dev SQL Server is reachable from SSMW as `mssql,1433` (user `sa`, password
`Ssmw-Dev-Passw0rd!`, tick *Trust server certificate*); a SQL Server on your machine is `localhost`.

### The JavaScript in it

SSMW is Rust: the server, the browser app (WebAssembly) and the tools. Two things are not, and neither needs Node on
your machine ([ADR-0010](adr/0010-no-node.md)):

- **The query editor** is CodeMirror 6, a JavaScript library, with a little TypeScript around it
  (`apps/ui/js/editor`). `cargo xtask` downloads the packages its `package-lock.json` names, checks them, and bundles
  them with esbuild, a native program. Biome and TypeScript come the same way.
- **The browser tests** (`tests/e2e`) run in Playwright's Docker image.

`node_modules` beside the editor is a link to the packages of the machine that ran `cargo xtask` last (the Mac or
the dev container: they share the folder); `cargo xtask npm` points it at this machine's. Dependabot updates both locks
(and the Playwright image in `tests/e2e/Dockerfile`, which must match `@playwright/test`). To change one by hand, edit the `package.json` beside it and run npm in a container:

```sh
dir=apps/ui/js/editor   # or tests/e2e
docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -v "$PWD/$dir:/w" -w /w node:24-slim \
  npm install --package-lock-only --ignore-scripts
```

## Environment

**Devcontainer (recommended for development):** install the *Dev Containers* extension, then Command Palette →
*Dev Containers: Reopen in Container* (start) and *Dev Containers: Reopen Folder Locally* (leave; the containers
stop when the window closes). Inside, run `cargo xtask dev` and open <http://localhost:8080>. Don't run the `app`
service at the same time — both use port 8080. You get Rust (pinned by `rust-toolchain.toml`) with
the wasm and musl targets, trunk, binaryen's wasm-opt, wasmtime, cargo-nextest/deny/machete/zigbuild, leptosfmt, taplo, typos,
`sqlcmd`, and a SQL Server 2025 container seeded with fixtures (`tests/fixtures/sql`).

After pulling a change to `.devcontainer/` (e.g. the wasm-opt pin), rebuild the image: *Rebuild Container*, or
`docker compose -f docker/compose.dev.yml build app`.

**Without the devcontainer:** install what `cargo xtask doctor` lists, then
`docker compose -f docker/compose.dev.yml up -d mssql` and
`MSSQL_SA_PASSWORD='Ssmw-Dev-Passw0rd!' cargo xtask seed-db`.
SQL Server images are amd64-only; on Apple Silicon they run under Rosetta emulation (enable it in Docker Desktop).
Older versions for compatibility testing: `docker compose -f docker/compose.dev.yml --profile compat up -d`
(2017 on port 14330, 2019 on 14331, 2022 on 14332; the default 2025 instance is on 14333). Run one at a time on a
laptop. To run the SQL Server suites against one, seed it and point the tests at it:
`SSMW_DEV_SQL_SERVER=mssql2022,1433 cargo xtask seed-db`, then
`SSMW_TEST_SQL_SERVER=mssql2022,1433 cargo nextest run -p ssmw-adapter-mssql -p ssmw-adapter-http` (and
`SSMW_E2E_SQL_SERVER=mssql2022,1433` for Playwright). 2017's self-signed certificate has a negative serial number
that go-sqlcmd rejects: seed it with `SSMW_DEV_SQLCMD_ENCRYPT=disable cargo xtask seed-db` (SSMW itself connects
fine).

## The desktop app

It is built on the system it is for. Linux needs the libraries of its web view, which the dev image has; macOS needs
Xcode's command line tools, Windows the Visual Studio build tools.

| Command | What it does |
|---|---|
| `cargo xtask desktop dev` | Starts the app from this source (`-- --data-dir <folder>`: with its own data) |
| `cargo xtask desktop check` | Clippy and its tests; `cargo xtask check` runs it where the libraries are |
| `cargo xtask desktop smoke` | Starts the real app three times on an empty data folder and lets `apps/desktop/tests/*.js` drive it from inside the page: keys, files, a server, closing. With `SSMW_TEST_SQL_SERVER` and `MSSQL_SA_PASSWORD` also on that server |
| `cargo xtask desktop e2e` | Runs the browser tests (`tests/e2e/specs`) inside the real app: `apps/desktop/tests/e2e/playwright.js` stands in for Playwright there. `cargo xtask desktop e2e query -g history` runs one file, or titles that match. It needs the SQL Server of `smoke`; `SSMW_TEST_SHARE=/var/opt/mssql/backup=<the same folder here>` also moves backup files |
| `cargo xtask desktop build` | The app and its installers in `target/release/bundle`: `.dmg`, Windows installer, `.deb` and AppImage |

The screens are built first when their source changed; that needs trunk and wasm-opt (`cargo xtask doctor`). Without them
build the screens in the dev image (`cargo xtask ui`): the folder is the same. On Linux without a display, put
`xvfb-run -a dbus-run-session --` before the smoke test; `SSMW_SMOKE_CLIPBOARD=1` lets it use the clipboard.

An unsigned build is for the computer it was made on. How releases are signed is in [release.md](release.md).

## Snapshot tests

The script generators in `ssmw-scripting` keep whole-script snapshots next to their tests
(`crates/ssmw-scripting/src/snapshots/*.snap`), so any change to a generated script shows up in review, not only the
fragments a test checks. When a test fails because a script changed on purpose, run `cargo insta review` (in the
dev image) to look at each difference and accept it, and commit the updated `.snap` files with the change.

## Tool versions

Build tools are pinned so that a build today and a build next month behave the same, and so that nothing unverified
runs in a build:

- **Zig, cargo-binstall, go-sqlcmd, wasmtime** — `.devcontainer/install-tool.sh` (version + SHA-256 per architecture).
- **wasm-opt** — `.devcontainer/install-wasm-opt.sh`.
- **Cargo tools** (trunk, cargo-chef, cargo-zigbuild, nextest, …) — exact versions in `.devcontainer/Dockerfile`
  and `docker/Dockerfile`; keep the two lists in step.
- **Rust** — `rust-toolchain.toml`.
- **esbuild, TypeScript, Biome** (and CodeMirror) — `apps/ui/js/editor/package-lock.json`, with their SHA-512.
- **Playwright** — `tests/e2e/package.json`; its Docker image has the same version.

To update one: change its version and both checksums in the script (Zig publishes its own; for the others,
download the release file and run `sha256sum`), rebuild the dev image, and run `cargo xtask check`.

## Commands

| Command | What it does |
|---|---|
| `cargo xtask dev` | Server on :8081 + `trunk serve` on :8080 with live reload (proxying `/ws`) |
| `cargo xtask fmt` | rustfmt + leptosfmt, Biome, Taplo |
| `cargo xtask check [--fast]` | All CI gates: format, clippy (native + wasm), Biome, TypeScript, tests (native + wasm), machete, typos, arch-check, deny, size |
| `cargo xtask wasm-tests` | The unit tests of the crates the browser runs, as WebAssembly in wasmtime |
| `cargo bench -p ssmw-tsql` | Benchmarks: the lexer, batches, format and completion (`-p ssmw-protocol`: rows on their way to the grid; `-p ssmw-showplan`: the plan parser) |
| `cargo xtask ui` | Editor island + release wasm build into `apps/ui/dist` |
| `cargo xtask wasm [--release]` | Just the wasm app (cargo → wasm-split → wasm-bindgen → wasm-opt) into `apps/ui/pkg`; Trunk's pre-build hook. Screens not needed on first paint are `#[lazy]` chunks in `apps/ui/src/lazy.rs` (ADR-0008) |
| `cargo xtask locales` | Adds new texts to the language files and drops those that are gone ([languages.md](languages.md)) |
| `cargo xtask icons <dir>` | Writes `icons.css` from an unpacked `lucide-static` package (the list is in `xtask/src/icons.rs`) |
| `cargo xtask dist` | `web` + release server binary with the UI embedded |
| `cargo xtask docker` | Local image `ssmw:dev` |
| `cargo xtask seed-db` | (Re)create the test fixtures in the dev SQL Server |

Git hooks (`.githooks`; the devcontainer turns them on, elsewhere `git config core.hooksPath .githooks`) check the
staged files on commit and run clippy on push. A tool that isn't there is named and skipped; CI runs
everything.

The app's icon is `assets/app-icon.svg`, and `assets/app-icon-macos.svg` with the margin and the shadow macOS expects.
`cargo tauri icon <file> -o <folder>` turns them into `apps/desktop/icons`: `icon.icns` from the second, the rest from
the first.

## Documents

`README.md` is the front page, `docs/guide/` the user guide: a page for each area, listed in `docs/guide/README.md`. A change
that people see is written there too. `cargo xtask docs-check` (part of `check`) finds links that lead nowhere and pages
that the list doesn't name.

The wiki on GitHub is a copy of the guide. When the guide changes on `main`, `.github/workflows/wiki.yml` writes it again with
`cargo xtask wiki <dir>`; what somebody changes in the wiki itself is lost. A new repository needs a first page saved by
hand in its *Wiki* tab: before that there is nothing to write to, and the workflow says so.

## Tests

- Unit tests live next to the code; `cargo nextest run --workspace`. `cargo xtask wasm-tests` runs those of the crates
  the browser gets once more as WebAssembly: numbers have 32 bits there.
- `SSMW_TEST_MEMORY_OPTIMIZED=1` adds the test with memory-optimized tables. It is off because they can stop a SQL
  Server that runs emulated (its container on Apple silicon); CI has it on.
- Tests that need SQL Server read `SSMW_TEST_SQL_SERVER` (e.g. `localhost,1433`) and `MSSQL_SA_PASSWORD`, and skip
  themselves when unset.
- Browser tests: `make e2e` starts an SSMW for them, with sign-in on and the dev SQL Server, and runs Playwright in its
  image, in Chromium and in WebKit (a fresh SSMW for each: settings are kept on the server). `tests/e2e/run.sh` runs them against any SSMW; its first lines say what to set.
  `tests/e2e/modes.sh` tests what needs an SSMW started in another way, with an image that is there: the first
  administrator, a sign-in proxy, read-only.
- `tests/e2e/pictures/run.sh [image]` makes the pictures of the README and the user guide again, in light and dark, with a SQL Server of its own
  and the example databases in `shop.sql`.
- Sign-in with a Kerberos ticket: `tests/kerberos/run.sh` makes a small domain with a SQL Server in it, in Docker, and
  runs `crates/ssmw-adapter-mssql/tests/own_user.rs` there. With `SSMW_TEST_KERBEROS_SERVER` set (the script does), the
  browser tests in the app also sign in with it.
- CI runs SQL Server 2025 on PRs and 2017/2019/2022/2025 nightly.
