# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org).
After 0.1.0 the entries are made from the commit messages by release-plz.

## [Unreleased]
## [0.1.0](https://github.com/rawand-faraidun/ssmw/releases/tag/v0.1.0) - 2027-01-02

The first release: SQL Server Management Workbench, to manage Microsoft SQL Server and Azure SQL on any system. It comes
as a **web version** (a container image of about 20 MB, or one program file) and as a **desktop app** (macOS, Windows,
Linux). Both have the same screens. The
[user guide](https://github.com/rawand-faraidun/ssmw/blob/v0.1.0/docs/guide/README.md) documents all of it.

- **Servers**: saved servers with several logins each, folders, export and import; SQL Server logins, Microsoft Entra, and
  in the app your Windows account
- **Queries**: completion that knows the database, large results in a grid, execution plans, client statistics, SQLCMD
  mode, results changed in place, history, templates, one script on several servers
- **Backup and restore**: full, differential, log, files and pages, to a point in time, scheduled, with a health report
- **Objects**: Object Explorer, table designer, diagrams, scripts, import, export, compare
- **Administration**: properties of servers and databases, logins, users, roles, permissions, masking, encryption, Agent
  jobs and alerts, Database Mail, linked servers, Resource Governor
- **Monitoring**: Activity Monitor, Query Store, reports, Extended Events, logs
- **Teams** (web version): accounts with roles, sign-in with an OIDC service or a proxy, shared servers, an audit trail, an
  API for programs, HTTPS, metrics
- English and Central Kurdish, light, dark and high contrast, all of it with the keyboard

Good to know:

- This is a beta: until version 1.0 settings and data may change. The Windows app has been tried the least so far
- Tested with SQL Server 2017, 2019, 2022 and 2025. SQL Server 2016 and Azure SQL are written for, but not tested yet
- The installers of the app aren't signed by Apple or Microsoft: the guide says what to do about the warning
- What SSMW doesn't do is listed in the guide under *Limits*
