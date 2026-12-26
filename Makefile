# Host shortcuts that need only Docker: Rust and SQL Server all run in containers.
# Inside the devcontainer (or with the toolchain installed) use `cargo xtask …` directly.

COMPOSE := docker compose -f docker/compose.dev.yml
# One-off commands in the dev image, sharing the app's build caches (without the app's SSMW_* settings, which tests
# would otherwise pick up as CLI defaults).
RUN := $(COMPOSE) run --rm --no-deps app env -u SSMW_AUTH_MODE -u SSMW_ADMIN_USER -u SSMW_ADMIN_PASSWORD \
	-u SSMW_DATA_DIR -u SSMW_PUBLIC_URL bash -c

.PHONY: help start start-sql stop restart logs check fmt e2e shell

help: ## List the commands
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F ':.*## ' '{ printf "  make %-10s %s\n", $$1, $$2 }'

start: ## Run SSMW on http://localhost:8080 (first start compiles for several minutes)
	$(COMPOSE) up -d --wait app
	@echo "SSMW is running: http://localhost:8080"

start-sql: ## Same, plus the dev SQL Server 2025 (mssql,1433 from SSMW; localhost,14333 from this machine)
	$(COMPOSE) up -d --wait mssql app
	@echo "SSMW: http://localhost:8080 · dev SQL Server: mssql,1433 (sa / Ssmw-Dev-Passw0rd!)"

stop: ## Stop and remove the containers (data volumes are kept)
	$(COMPOSE) --profile app --profile e2e --profile compat down

restart: stop start ## Rebuild and restart after code changes

logs: ## Follow SSMW's log
	$(COMPOSE) logs -f app

check: ## Every CI gate (cargo xtask check)
	$(RUN) "cargo xtask check"

fmt: ## Format everything (cargo xtask fmt)
	$(RUN) "cargo xtask fmt"

e2e: ## Browser tests, against an SSMW of their own and the dev SQL Server (not while `cargo xtask dev` runs)
	@status=0; for browser in chromium webkit; do \
		$(COMPOSE) up -d --wait --force-recreate e2e || exit 1; \
		E2E_NETWORK=ssmw-dev_default BASE_URL=http://e2e:8080 tests/e2e/run.sh --project=$$browser || status=1; \
	done; $(COMPOSE) rm -sf e2e; exit $$status

shell: ## A shell in the dev image
	$(COMPOSE) run --rm --no-deps app bash
