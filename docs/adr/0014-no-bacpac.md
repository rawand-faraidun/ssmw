# ADR-0014: No BACPAC and DACPAC files

- Status: accepted · 2026-12-28

## Context
SSMS exports and imports *data-tier applications*: a DACPAC holds a database's schema, a BACPAC its schema and data.
People use them mostly to move a database into or out of Azure SQL Database, which has no `BACKUP` and `RESTORE` to a file.

Both are ZIP files. The data in a BACPAC is in `bcp`'s native format, which could be read and written. The schema is a
model in XML with an element type for each kind of object and property, and each T-SQL body taken apart into the objects it
names. What writes and reads it is Microsoft's DacFx library, a .NET library with its own license, and an import compares
two such models to find out what to run.

## Decision
SSMW neither reads nor writes these files. There were two ways to do it, and neither is good enough:

- **Writing the model ourselves.** A file that leaves out one property, or gets one dependency wrong, looks fine until it is
  restored months later somewhere else. There is no way to be sure except to run SqlPackage on every file.
- **Running SqlPackage.** It would need .NET next to a server that is one static file in an empty image, or a download at
  run time from a program that otherwise fetches nothing.

What people do with these files, SSMW does in other ways: backup and restore, Generate Scripts with data, Compare Schemas,
Compare Data, and import and export of tables. The user guide names them, and SqlPackage for the file itself.

## Consequences
- A BACPAC that somebody hands over has to be imported with SqlPackage or in the Azure portal first.
- Azure SQL Database keeps its own automatic backups; SSMW doesn't make a file of such a database in one step.
