# Limits

- **SQL Server**: 2017, 2019, 2022 and 2025 are tested, on Linux. 2016 and Azure SQL (Database and Managed Instance) are
  written for, following Microsoft's documentation, but not tested. Older versions don't work.
- **Browsers**: Chromium (Chrome, Edge) and WebKit (Safari) are tested, in their current versions; Firefox isn't. On a
  phone the pages open, but they are made for a larger screen.
- **Early**: until version 1.0 settings and data may change. SSMW takes older data along; it can't go back.
- **Not in SSMW**: Policy-Based Management, Maintenance Plans, Data Collection, setting up replication and availability
  groups, Analysis, Integration and Reporting Services, database-scoped Extended Events of Azure SQL Database, debugging.
- **BACPAC and DACPAC files** are neither read nor written ([why](../adr/0014-no-bacpac.md)). Instead: back up and
  restore; **Generate Scripts…** with rows, also into or out of Azure SQL Database; **Compare…** to bring one database's
  structure or rows to another. For the file itself use Microsoft's `SqlPackage`.
- **A Windows password** can't be typed: SSMW uses the account you are signed in with, in the desktop app.
