# Logins, users and permissions

## Logins

**New Login…** on the *Logins* folder and **Properties** on a login open the Login page (SSMS: Login - New / Login
Properties): the name (changing it renames the login), how it signs in (SQL Server authentication, Windows user or
group as `DOMAIN\name`, Microsoft Entra), for SQL logins the password with **Enforce password policy**, **Enforce
password expiration** and **Must change the password at the next sign-in**, the default database and language, a
mapped credential, and under *Status* whether it may connect (`GRANT` / `DENY CONNECT SQL`), is enabled, and —
when the policy locked it out — **Unlock**. **Create login** / **Save** run on the server, in one transaction when
there is more than one statement; the password goes only there, never into a query window, the history or a draft.
**Open as script** shows the same change without it: a new SQL login gets a random password SQL Server makes up
while the script runs, and a new password for an existing login is left out with a note. Without a new password a
lock is lifted by turning the policy off and on again, which also clears the login's password history. A new login
starts like SSMS's, with the policy, expiration and a password change at the first sign-in ticked. Windows logins
aren't offered on Azure SQL Managed Instance, Microsoft Entra logins only on Managed Instance and SQL Server 2022 or
later. If the login changed since the page loaded it, Save refuses: reload and make the change again. Only the
mapped credential (`CREDENTIAL =`) is shown, not extra EKM credentials. Looking needs nothing more than browsing; creating, changing
and **Delete…** (the login's database users stay, without a login) need an operator, and SQL Server's own
permission (`ALTER ANY LOGIN`). sa can't be deleted, and SQL Server's own `##…##` logins aren't changed.

*User Mapping* on the same page lists the online databases you can open, with the login's user in each (SSMS: Login
Properties → User Mapping); past eight databases it has a filter, and changed rows stay in sight while filtering.
Ticking a database creates a user for the login there (its name unless you type another, with an optional default
schema), unticking drops that user with its permissions and role memberships (Save then always asks, naming the
databases), and changing the name or schema alters it. Each runs in its database, in the same transaction as the rest
of the save — on databases in an availability group without DTC support SQL Server may refuse that, so change those
one at a time. Some rows are marked and can't be changed: databases the login owns (`dbo`; change the owner instead),
read-only ones (also snapshots and readable secondaries), single-user ones (not opened, so their user isn't shown),
ones where you lack `ALTER ANY USER`, and ones whose catalog couldn't be read. Dropping a user that owns a schema or
objects fails as in SSMS, and nothing of the save is applied.

*Server Roles* on the same page has a box per server role (fixed ones, SQL Server 2022's `##MS_…##` ones and your
own; everyone is in public). Ticking or clearing one adds the login to it or takes it out, in the same save; only the
boxes you changed are sent, so someone else's change to the others isn't undone. sa stays in sysadmin. Adding to a
fixed role needs membership in it (sysadmin: `CONTROL SERVER`), else `ALTER ANY SERVER ROLE`.

## Database users

**New User…** on a database's *Security → Users* folder and **Properties** on a user open the User page (SSMS:
Database User - New / User Properties): the user type — a user of a login, without login, with a password (only in
contained databases and on Azure SQL Database), or a Microsoft Entra user (Azure SQL, SQL Server 2022 or later) — the
user name (changing it renames the user), the login (picked or typed; a new user takes its name until you type
another), for users with a password the password, the default schema and, for contained users in a contained database,
the default language. An existing user keeps its type; a user of a login can be pointed at another login of the same
kind (SQL, Windows or Microsoft Entra). Certificate, key and contained
Windows users are shown, and only their name (and, for Windows users, default schema) change. A page whose user was
dropped or renamed elsewhere says so instead of offering to create it. **Create user** / **Save** run the `CREATE
USER` / `ALTER USER` in the database; a password goes only there, and **Open as script** shows the change without it
(a new user with a password gets a random one SQL Server makes up). *Membership* has a box per database role
(everyone is in public): the roles ticked or cleared are joined or left in the same save, in one transaction with the
rest. The page lists the schemas the user owns:
**Delete…** on a user drops it with its permissions and role memberships, and SQL Server refuses while it owns schemas
or objects. dbo, guest, sys and `INFORMATION_SCHEMA` aren't changed or deleted. Changing users needs an operator, and
SQL Server's `ALTER ANY USER` in the database.

## Server and database roles

**New Server Role…** on the server's *Security → Server Roles* folder, **New Database Role…** on a database's
*Security → Roles* folder and **Properties** on a role open the Role page (SSMS: Server Role / Database Role - New,
their Properties): the role name (changing it renames the role), its owner (picked or typed; empty for a new role:
you) and its members — logins and server roles, or users and roles of the database, added by name and removed with
×. Fixed roles (sysadmin, db_datareader and the others) change only their members; public has none to change.
**Create role** / **Save** run in one transaction; **Open as script** shows the same statements. A database role's page
lists the schemas it owns; which server roles a server role is itself in isn't shown here (a login's are, on the
Login page, and a user's on the User page). **Delete…** drops a role
that isn't fixed; SQL Server refuses while it has members or owns schemas. Changing roles needs an operator, and
SQL Server's own permission (`ALTER ANY SERVER ROLE` / `ALTER ANY ROLE`, or membership in a fixed role to add members
to it).

## Permissions

Permissions are shown and changed from either end:

- **Securables** on a database user, a database role, a login or a server role (its menu, or the button on its page):
  on the left what it has explicit permissions on. **Add** puts something else there: in a database the database, a
  schema, a table, view, procedure or function as `schema.name`, a type, an XML schema collection, a user, a role, an
  assembly, a certificate or a key; for a login or server role the server, a login, a server role, an endpoint or an
  availability group.
- **Permissions** on any of those in the tree, and on the server itself: on the left who has explicit permissions on
  it. **Add** puts another user, role, login or server role there.

On the right is a row per permission for the pair picked, set to **None**, **Grant**, **With Grant** (it may grant it
on) or **Deny**. Only the permissions that apply are offered (a procedure has EXECUTE, not SELECT); what is set comes
first, and a filter narrows the list. A permission granted by more than one principal has a row per grantor; an entry
another principal granted is changed `AS` that grantor, since a plain `REVOKE` would leave it. Changes wait for
**Save**, which runs them in one transaction and checks after each that SQL Server recorded it; **Open as script** shows
the same statements, and **Refresh** reads the entries again. Taking back a grant option (With Grant to anything else)
needs `CASCADE`, which also takes back what was granted on to others: Save says so first. If an entry changed since the
page loaded, Save refuses: refresh and make the change again.

**Columns.** For a table, view or table-valued function, the list above the rows switches from the whole object to one
of its columns: `SELECT`, `UPDATE`, `REFERENCES` and (SQL Server 2022 and later, tables) `UNMASK`. A column has what the
whole object has until it gets its own: **As the whole object** goes back to that, and **Revoke** leaves the column out
of what the whole object was granted. Columns with permissions of their own are listed below the rows. Changing a
permission on the whole object replaces its columns' (the page says so); the two are saved one after the other.

For a user or login (not a role or a group), **Effective** next to **Explicit** lists what it ends up with on the
securable, through its own permissions, its roles and ownership, columns included: SSMW asks SQL Server
(`fn_my_permissions` while acting as it, `EXECUTE AS`, ended before anything comes back), which needs `IMPERSONATE` on
the user or login (db_owner and sysadmin have it).

The owner of something already has every permission on it, so the page doesn't change those. Fixed roles, sa, dbo, sys,
`INFORMATION_SCHEMA` and your own user or login take no permissions. Without `VIEW DEFINITION` on the database (`VIEW
ANY DEFINITION` on the server) some entries may not show. Changing permissions needs an operator, and `CONTROL` on the
securable (or the grant option) on SQL Server's side. Azure SQL Database has no server permissions to change.

## Schemas

**New Schema…** on a database's *Security → Schemas* folder and **Properties** on a schema open the Schema page
(SSMS: Schema - New / Schema Properties): the schema name and its owner (a user, role or application role, picked or
typed; empty for a new schema: you). SQL Server has no rename for a schema, so an existing one changes only its owner
(`ALTER AUTHORIZATION`); to rename, create another and move everything there (below). A new owner drops the permissions
granted on the schema itself (the page warns with their number), and modules in it may stop
reaching the old owner's objects through ownership chaining; permissions on the objects inside stay. The page says
how many objects, types and XML schema collections the schema holds. **Delete…** drops a schema; SQL Server refuses
while it holds anything. dbo, guest, sys, `INFORMATION_SCHEMA` and the fixed roles' schemas aren't changed or deleted.
Changing schemas needs an operator, and SQL Server's `CREATE SCHEMA` (a new one) or `TAKE OWNERSHIP` on it (a new
owner); giving it to someone else also needs `IMPERSONATE` on that user, or membership in that role.

**Move to Another Schema…** on a table, view, procedure, function, synonym, sequence, type or queue, and **Move to
another schema…** on a schema's page, list what the schema holds: tick what goes, choose the schema, and
`ALTER SCHEMA … TRANSFER` moves all of it or, when one can't, nothing. Constraints, triggers and indexes go with their
table. Three things a move does not carry over, and the page counts them for what is ticked: the permissions on the
things moved are dropped; other modules that name them keep the old name; and a moved procedure, function or view keeps
the text it was created with. Something another object is schema-bound to can't move. It needs an operator, and SQL
Server's `CONTROL` on the things and `ALTER` on the schema they go to.

## Data masking and row-level security

A database's *Security* folder has **Data Masking…** and **Row-Level Security…** (SSMS has no page for either). Data
Masking lists the masked columns with their function — `default()`, `email()`, `partial()` with how many characters to
show first and last and the padding between, `random()` with a range for numbers, and `datetime()` showing one part of
a date or time (SQL Server 2022+) — lets a mask be added to any column, changed or taken off, and shows who sees
through masks (`UNMASK`, granted or revoked on the whole database, or from SQL Server 2022 on one schema or table). A
changed mask is dropped and added again, so the column keeps its type, nullability and collation; everything runs in
one transaction. A mask isn't access control: readers can still filter on a masked column and work values out.
Row-Level Security lists the security policies with their filter and block predicates, turns a policy on or off, drops
a predicate or a policy (its functions stay), and writes a new policy — or a predicate for an existing one — from an
inline table-valued function, a table and a column for each of the function's parameters. One change at a time,
opened as a script or run in a query window in the database.

## Credentials

**New Credential…** on the server's *Security → Credentials* folder and **Properties** on a credential open the
Credential page (SSMS: New Credential / Credential Properties): the name, the identity (an account, or for backups to
URL `SHARED ACCESS SIGNATURE`, `S3 Access Key` or `Managed Identity`, offered as you type), the secret twice, and for
a new one a cryptographic provider when the server has one enabled. SQL Server never gives a secret back: an existing
credential keeps its own unless **Give a new secret** is ticked. A new identity without a new secret erases the stored
one (that's how `ALTER CREDENTIAL` works), so the page asks to confirm that first. There is no rename. The page lists
the logins mapped to the credential and the SQL Server Agent proxies using it, and says when its name is a backup URL.
**Open as script** shows the statement with `<secret>` in place of the secret (not a literal, so it doesn't run until you type the secret in); Save sends the real one as a plain
batch, which SQL Server keeps out of traces, and never to the query history or the audit trail. **Delete…** drops a
credential; SQL Server refuses while logins are mapped to it, and Agent proxies and backups to URL that use it stop
working. SQL Server's own `##…##` credentials aren't changed or deleted. Changing credentials needs an operator, and
`ALTER ANY CREDENTIAL` on SQL Server's side.

A database's *Security → Database Scoped Credentials* folder has **New Database Scoped Credential…**, and the same page
works there: the identity for an external data source (`SHARED ACCESS SIGNATURE`, `Managed Identity`, an account), the
secret, and the external data sources (and on SQL Server 2025 the external models) using it, which keep it from
being deleted. SQL Server keeps these secrets under
the database's master key: without one the page says so and **Script a master key** opens a template to fill in
(in a query window, so its password is kept in the draft and the query history like any query). Backups
to URL sign in with server credentials, not database scoped ones. Changing them needs an operator, and `CONTROL` on the
database on SQL Server's side; without it the folder stays empty. The same *Security* folder lists the database's
certificates, asymmetric keys and symmetric keys, with an expired certificate marked. **Properties** on one opens a
read-only page: owner, algorithm and key length, thumbprint, how the private key is kept, a certificate's subject,
issuer, serial number and validity (UTC), when its private key was last backed up, and what encrypts a symmetric key.
It warns when a certificate has expired or expires within 30 days, and when no backup of a private key is recorded.
Nothing secret is read: no key material or certificate bodies. Without `VIEW DEFINITION` on the database, only keys you
own or may view show.

## Database encryption

**Database Encryption** on a database's menu shows its transparent data encryption (TDE) state, read-only: whether it
is encrypted, the encryption key's state and algorithm, the progress while SQL Server encrypts or decrypts it, and the
certificate in master that protects the key, with a warning when it has expired or expires within 30 days, and when no
backup of its private key was made on this server (without one, the database and its backups can't be restored on
another server; a certificate restored from a file may have one elsewhere). On Azure the protector may be managed by Azure and doesn't show. The key's details need `VIEW SERVER STATE`
(`VIEW SERVER SECURITY STATE` on SQL Server 2022 and later, `VIEW DATABASE STATE` on Azure SQL Database); without it
only whether the database is encrypted shows. Turning TDE on or off is left to a query window.
