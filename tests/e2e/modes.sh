#!/bin/sh
# The browser tests about signing in (specs/modes.spec.ts), each against an SSMW started for it: without an
# administrator, behind a sign-in proxy, with a sign-in service (OIDC, played by the tests), and read-only. No SQL Server. Arguments go to Playwright.
#
#   BROWSERS     default chromium and webkit, each against SSMWs of its own
#   IMAGE        the SSMW image (default ssmw:rc)
#   SSMW_DOCKER  more options for its `docker run`
set -eu
cd "$(dirname "$0")"
net=ssmw-e2e-modes
clean() {
	docker rm -f ssmw-e2e-setup ssmw-e2e-proxied ssmw-e2e-oidc ssmw-e2e-readonly >/dev/null 2>&1 || true
	docker network rm "$net" >/dev/null 2>&1 || true
}
start() {
	name=$1
	shift
	# shellcheck disable=SC2086
	docker run -d --name "$name" --network "$net" --tmpfs /data:mode=0777 -e SSMW_BIND=0.0.0.0:8080 "$@" ${SSMW_DOCKER:-} \
		"${IMAGE:-ssmw:rc}" >/dev/null
}
# `ssmw admin`, as an administrator would type it.
ssmw() { docker exec -i ssmw-e2e-setup "${SSMW_PROGRAM:-/ssmw}" admin "$@" 2>/dev/null; }
trap clean EXIT INT TERM
for browser in ${BROWSERS:-chromium webkit}; do
	clean
	docker network create "$net" >/dev/null
	subnet=$(docker network inspect -f '{{(index .IPAM.Config 0).Subnet}}' "$net")
	start ssmw-e2e-setup -e SSMW_AUTH_MODE=local -e SSMW_PUBLIC_URL=http://ssmw-e2e-setup:8080
	# Trusting a whole network is for this test only: see "Behind a sign-in proxy" in docs/configuration.md.
	start ssmw-e2e-proxied -e SSMW_AUTH_MODE=proxy -e SSMW_PUBLIC_URL=http://localhost:8090 -e "SSMW_TRUSTED_PROXIES=$subnet" \
		-e SSMW_ADMIN_USER=ana@example.com
	start ssmw-e2e-oidc -e SSMW_AUTH_MODE=oidc -e SSMW_PUBLIC_URL=http://ssmw-e2e-oidc:8080 \
		-e SSMW_OIDC_ISSUER=http://id.test:9098 -e SSMW_OIDC_CLIENT_ID=ssmw -e SSMW_OIDC_CLIENT_SECRET=of-the-tests \
		-e SSMW_OIDC_NAME=Example -e SSMW_OIDC_ALLOWED=staff -e SSMW_OIDC_OPERATORS=ops \
		-e SSMW_ADMIN_USER=root -e SSMW_ADMIN_PASSWORD=ssmw-dev-password
	start ssmw-e2e-readonly -e SSMW_AUTH_MODE=none -e SSMW_READ_ONLY=true -e SSMW_PUBLIC_URL=http://ssmw-e2e-readonly:8080
	token=
	for _ in 1 2 3 4 5 6 7 8 9 10; do
		token=$(docker logs ssmw-e2e-setup 2>&1 | sed -n 's/.*setup?token=\([A-Za-z0-9_-]*\).*/\1/p' | head -n1)
		[ -z "$token" ] || break
		sleep 1
	done
	[ -n "$token" ] || { docker logs ssmw-e2e-setup; exit 1; }
	export SSMW_E2E_SETUP_URL="http://ssmw-e2e-setup:8080/setup?token=$token"
	export SSMW_E2E_PROXIED=ssmw-e2e-proxied:8080
	export SSMW_E2E_READ_ONLY_URL=http://ssmw-e2e-readonly:8080
	export SSMW_E2E_OIDC_URL=http://ssmw-e2e-oidc:8080
	E2E_ALIAS=id.test E2E_NETWORK=$net ./run.sh modes "--project=$browser" "$@"
	printf 'bea-first-pass\n' | ssmw create-user bea --role reader --password-stdin
	ssmw reset-password ana | grep -q .
done
