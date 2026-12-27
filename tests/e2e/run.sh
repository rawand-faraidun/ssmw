#!/bin/sh
# Runs the browser tests against a running SSMW, in Playwright's own image: the one place Node is used, so nothing has
# to be installed for it. Arguments go to Playwright, e.g. `tests/e2e/run.sh -g languages`.
#
#   BASE_URL             the SSMW to test (default http://localhost:8080), signed in as admin / ssmw-dev-password
#   SSMW_E2E_SQL_SERVER  the SQL Server as that SSMW reaches it (default mssql,1433), with the fixtures
#   SSMW_E2E_ENTRA_PORT  the port where that SSMW looks for Microsoft Entra on the computer of these tests
#                        (SSMW_ENTRA_AUTHORITY); without it signing in there isn't tried
#   SSMW_TEST_KERBEROS_SERVER  a SQL Server that knows the Windows account of that SSMW (tests/kerberos/run.sh)
#   E2E_ALIAS            a name of these tests in that network
#   E2E_NETWORK          the Docker network to run in (default host: Linux only; on a Mac use `make e2e`)
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/.*"@playwright\/test": "\([0-9.]*\)".*/\1/p' package.json)
image=$(sed -n 's/^FROM //p' Dockerfile)
case "$image" in
*":v${version}-"*) ;;
*) echo "tests/e2e/Dockerfile ($image) isn't Playwright ${version} (package.json): update one of them" >&2; exit 1 ;;
esac
# As the caller, so that what the tests write here isn't root's.
# shellcheck disable=SC2086
exec docker run --rm --init --ipc=host --network "${E2E_NETWORK:-host}" ${E2E_ALIAS:+--network-alias "$E2E_ALIAS"} --user "$(id -u):$(id -g)" \
	-v "$PWD:/e2e" -w /e2e -e HOME=/tmp -e CI -e BASE_URL -e SSMW_E2E_SQL_SERVER -e SSMW_E2E_USER -e SSMW_E2E_PASSWORD \
	-e MSSQL_SA_PASSWORD -e SSMW_E2E_SETUP_URL -e SSMW_E2E_PROXIED -e SSMW_E2E_READ_ONLY_URL -e SSMW_E2E_OIDC_URL -e SSMW_E2E_ENTRA_PORT \
	-e SSMW_TEST_KERBEROS_SERVER "$image" \
	sh -c 'npm ci --ignore-scripts --no-audit --no-fund >/dev/null && exec npx playwright test "$@"' e2e "$@"
