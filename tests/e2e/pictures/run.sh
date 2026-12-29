#!/bin/sh
# Makes the pictures of the README and the user guide (docs/images) again: tests/e2e/pictures/run.sh [image of SSMW]
# It needs Docker, and starts a SQL Server and an SSMW of its own for it.
set -eu
cd "$(dirname "$0")"
image=${1:-rawandfaraidun/ssmw}
export MSSQL_SA_PASSWORD="Pictures-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')"
end() {
	docker rm -f ssmw-pictures ssmw-pictures-sql >/dev/null 2>&1 || true
	docker network rm ssmw-pictures >/dev/null 2>&1 || true
}
trap end EXIT
end
docker network create ssmw-pictures >/dev/null
docker run -d --name ssmw-pictures-sql --hostname shop --network ssmw-pictures --network-alias shop.example.com \
	--platform linux/amd64 -e ACCEPT_EULA=Y -e MSSQL_PID=Developer -e MSSQL_SA_PASSWORD \
	mcr.microsoft.com/mssql/server:2025-latest >/dev/null
sql() { docker exec -i ssmw-pictures-sql /opt/mssql-tools18/bin/sqlcmd -C -b -S localhost -U sa -P "$MSSQL_SA_PASSWORD" "$@"; }
tries=0
until sql -Q 'SELECT 1' >/dev/null 2>&1; do
	tries=$((tries + 1))
	[ "$tries" -lt 60 ] || { echo "SQL Server doesn't start" >&2; exit 1; }
	sleep 2
done
sql <shop.sql >/dev/null
docker run -d --name ssmw-pictures --network ssmw-pictures --network-alias ssmw --tmpfs /data:uid=65532,gid=65532 \
	-e SSMW_AUTH_MODE=local -e SSMW_ADMIN_USER=admin -e SSMW_ADMIN_PASSWORD=ssmw-dev-password \
	-e SSMW_PUBLIC_URL=http://ssmw:8080 "$image" >/dev/null
SSMW_E2E_SQL_SERVER=shop.example.com,1433 E2E_NETWORK=ssmw-pictures BASE_URL=http://ssmw:8080 \
	../run.sh -c pictures.config.ts
mkdir -p ../../../docs/images
cp out/*.webp ../../../docs/images/
ls -l ../../../docs/images
