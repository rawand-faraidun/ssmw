#!/bin/bash
# Inside the domain controller's container: a new Active Directory (Samba) with one person in it and the account
# SQL Server runs as. What others need goes to /krb: SQL Server's keytab, krb5.conf and that person's password.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq samba-ad-dc samba krb5-user winbind ldb-tools python3-setproctitle >/dev/null 2>&1
rm -f /etc/samba/smb.conf
samba-tool domain provision --realm=SSMW.TEST --domain=SSMW --adminpass="$ADMIN_PASSWORD" --server-role=dc \
	--dns-backend=SAMBA_INTERNAL --option="dns forwarder=127.0.0.11" >/dev/null 2>&1
cp /var/lib/samba/private/krb5.conf /etc/krb5.conf

samba-tool user create sqlsvc "$SERVICE_PASSWORD" >/dev/null
# AES keys, before the password that ends up in the keytab: OpenSSL 3 has no RC4.
printf 'dn: CN=sqlsvc,CN=Users,DC=ssmw,DC=test\nchangetype: modify\nreplace: %s\n%s: 24\n' \
	msDS-SupportedEncryptionTypes msDS-SupportedEncryptionTypes |
	ldbmodify -H /var/lib/samba/private/sam.ldb >/dev/null
samba-tool user setpassword sqlsvc --newpassword="$SERVICE_PASSWORD" >/dev/null
samba-tool spn add MSSQLSvc/sql.ssmw.test:1433 sqlsvc
samba-tool spn add MSSQLSvc/sql.ssmw.test sqlsvc
for name in MSSQLSvc/sql.ssmw.test:1433 MSSQLSvc/sql.ssmw.test sqlsvc; do
	samba-tool domain exportkeytab /krb/mssql.keytab --principal="$name" >/dev/null
done
chmod 644 /krb/mssql.keytab

samba-tool user create ana "$PERSON_PASSWORD" >/dev/null
(umask 077 && printf %s "$PERSON_PASSWORD" >/krb/ana)
# For an SSMW that signs in with an account of its own; uid 65532 reads it in the image.
samba-tool domain exportkeytab /krb/ana.keytab --principal=ana >/dev/null
chmod 644 /krb/ana.keytab
cat >/krb/krb5.conf <<'CONF'
[libdefaults]
default_realm = SSMW.TEST
dns_lookup_realm = false
dns_lookup_kdc = false
rdns = false
[realms]
SSMW.TEST = {
	kdc = dc.ssmw.test
	admin_server = dc.ssmw.test
	default_domain = ssmw.test
}
[domain_realm]
.ssmw.test = SSMW.TEST
ssmw.test = SSMW.TEST
CONF
touch /krb/ready
exec samba -i --debug-stdout -d1
