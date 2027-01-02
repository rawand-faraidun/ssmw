#!/bin/bash
# Signs in to a SQL Server with a Kerberos ticket: makes a small domain (Samba) with a SQL Server in it, gets a ticket
# for one of its people and runs the tests of crates/ssmw-adapter-mssql/tests/own_user.rs. Everything is deleted at the
# end; the passwords are new each time.
#
#   tests/kerberos/run.sh            the test
#   tests/kerberos/run.sh COMMAND    this command instead, in the development image with a ticket
#   IMAGE=ssmw:kerberos tests/kerberos/run.sh   the web product: that image with the person's keytab, in the browser
#   DOCKER_OPTIONS                   more options for its `docker run`
#   KEEP=1                           leaves the domain running: `NEW=0` uses it again (not after a restart of it)
set -euo pipefail
cd "$(dirname "$0")/../.."
# Docker answers "who has this address?" with <container>.<network>: Kerberos needs the real names there.
net=ssmw.test
clean() {
	docker ps -aq --filter "network=$net" | xargs docker rm -f >/dev/null 2>&1 || true
	docker volume rm ssmw-kerberos >/dev/null 2>&1 || true
	docker network rm $net >/dev/null 2>&1 || true
}
password() { printf 'Aa1-%s' "$(openssl rand -hex 12)"; }
start() {
	clean
	docker network create --subnet 172.31.77.0/24 $net >/dev/null
	docker volume create ssmw-kerberos >/dev/null
	ADMIN_PASSWORD=$(password) SERVICE_PASSWORD=$(password) PERSON_PASSWORD=$(password) MSSQL_SA_PASSWORD=$(password)
	export ADMIN_PASSWORD SERVICE_PASSWORD PERSON_PASSWORD MSSQL_SA_PASSWORD
	# Samba sets attributes on files that a container may only set when it is privileged.
	docker run -d --name dc --privileged --hostname dc.ssmw.test --network $net --ip 172.31.77.2 -v ssmw-kerberos:/krb \
		-v "$PWD/tests/kerberos/domain.sh:/domain.sh:ro" -e ADMIN_PASSWORD -e SERVICE_PASSWORD -e PERSON_PASSWORD \
		debian:trixie-slim bash /domain.sh >/dev/null
	for _ in $(seq 150); do
		docker exec dc test -f /krb/ready 2>/dev/null && break
		sleep 2
	done
	docker exec dc test -f /krb/ready || { docker logs --tail 30 dc >&2; exit 1; }
	sleep 3
	docker run -d --name sql --platform linux/amd64 --hostname sql --domainname ssmw.test --network $net --ip 172.31.77.3 \
		--dns 172.31.77.2 --dns-search test --dns-search ssmw.test -v ssmw-kerberos:/krb -u root -e ACCEPT_EULA=Y \
		-e MSSQL_SA_PASSWORD -e MSSQL_MEMORY_LIMIT_MB=1500 --entrypoint bash \
		"${SQL_IMAGE:-mcr.microsoft.com/mssql/server:2022-latest}" -c '
			cp /krb/krb5.conf /etc/krb5.conf
			printf "[network]\nkerberoskeytabfile = /krb/mssql.keytab\nprivilegedadaccount = sqlsvc\ndisablesssd = true\nenablekdcfromkrb5conf = true\n" >/var/opt/mssql/mssql.conf
			exec /opt/mssql/bin/sqlservr' >/dev/null
	ask() { docker exec sql bash -c '/opt/mssql-tools18/bin/sqlcmd -C -b -S localhost -U sa -P "$MSSQL_SA_PASSWORD" -Q "$1"' - "$1"; }
	for _ in $(seq 60); do
		ask 'SELECT 1' >/dev/null 2>&1 && break
		sleep 2
	done
	ask 'CREATE LOGIN [SSMW\ana] FROM WINDOWS; GRANT VIEW SERVER STATE TO [SSMW\ana]' ||
		{ docker logs --tail 30 sql >&2; exit 1; }
}
[ -n "${KEEP:-}" ] || trap clean EXIT INT TERM
[ "${NEW:-1}" = 0 ] || start
if [ -n "${IMAGE:-}" ]; then
	docker run -d --name ssmw-kerberos --network $net --dns-search ssmw.test --read-only --tmpfs /data:uid=65532,gid=65532 \
		-v ssmw-kerberos:/krb:ro -e KRB5_CONFIG=/krb/krb5.conf -e KRB5_CLIENT_KTNAME=/krb/ana.keytab \
		-e SSMW_AUTH_MODE=local -e SSMW_ADMIN_USER=admin -e SSMW_ADMIN_PASSWORD=ssmw-dev-password \
		-e SSMW_PUBLIC_URL=http://ssmw-kerberos:8080 "$IMAGE" >/dev/null
	sleep 3
	E2E_NETWORK=$net BASE_URL=http://ssmw-kerberos:8080 SSMW_TEST_KERBEROS_SERVER=sql.ssmw.test \
		tests/e2e/run.sh kerberos || { docker logs --tail 30 ssmw-kerberos >&2; exit 1; }
	exit
fi
command=${1:-cargo test -p ssmw-adapter-mssql --test own_user}
# shellcheck disable=SC2086
docker run --rm -i -u root --network $net --dns-search ssmw.test -e SSMW_TEST_KERBEROS_SERVER=sql.ssmw.test \
	-v ssmw-kerberos:/krb:ro -v "$PWD:/workspace" -v ssmw-cargo-registry:/usr/local/cargo/registry \
	-v ssmw-cargo-git:/usr/local/cargo/git -v "${TARGET_VOLUME:-ssmw-target-2}:/workspace/target" -w /workspace ${DOCKER_OPTIONS:-} \
	"${DEV_IMAGE:-ssmw-dev:local}" bash -c '
		export DEBIAN_FRONTEND=noninteractive
		{ apt-get update -qq && apt-get install -y -qq krb5-user; } >/dev/null 2>&1
		cp /krb/krb5.conf /etc/krb5.conf
		kinit ana </krb/ana >/dev/null
		eval "$1"' - "$command"
