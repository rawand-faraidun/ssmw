# Contributing

Thanks for helping! A few conventions keep the codebase easy to work in.

## Setup

Use the devcontainer (recommended) or install the tools listed by `cargo xtask doctor`. SQL Server for tests:
`docker compose -f docker/compose.dev.yml up -d mssql && cargo xtask seed-db`.

## Workflow

1. Branch from `main`; keep PRs small and focused.
2. Follow the architecture rules in [docs/architecture.md](docs/architecture.md) (enforced by `cargo xtask arch-check`).
3. Add tests: unit tests next to code, SQL Server tests that read `SSMW_TEST_SQL_SERVER`, snapshot tests for
   generated T-SQL.
4. Run `cargo xtask check` before pushing.
5. Commit messages follow [Conventional Commits](https://www.conventionalcommits.org) (`feat(explorer): …`,
   `fix(query): …`) — they drive the changelog.

## Style

Tabs, 120 columns, LF (`.editorconfig`). `cargo xtask fmt` formats Rust (rustfmt + leptosfmt), TypeScript/JSON/CSS
(Biome) and TOML (Taplo). Clippy runs with pedantic lints.

## SQL

SQL that SSMW sends lives in `.sql` files with a header describing versions, engines and permissions; identifiers
are quoted only through `ssmw_tsql::quote_ident`; values are parameters. Every dialog that changes a server must
offer **Script** as well as **Run**.

## Licensing

By contributing you agree that your contribution is licensed under the AGPL-3.0. Don't copy Microsoft UI assets,
icons, templates or documentation text.
