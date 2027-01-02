-- On a schema, EXECUTE lets the role run every procedure in it (also ones that change data).
CREATE ROLE [<role_name, sysname, reporting>];
GO
GRANT <permissions, , SELECT> ON SCHEMA::[<schema_name, sysname, dbo>] TO [<role_name, sysname, reporting>];
GO
ALTER ROLE [<role_name, sysname, reporting>] ADD MEMBER [<user_name, sysname, app_reader>];
GO
