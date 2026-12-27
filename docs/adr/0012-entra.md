# ADR-0012: SSMW asks Microsoft Entra itself

- Status: accepted · 2026-12-27

## Context
SQL Server takes a token of Microsoft Entra ID in place of a password. The driver (`mssql-tds`) wants the finished token.
Something has to get one: for a person with MFA, for a service principal, for a managed identity. A token lasts about an
hour, while windows stay open for days and every new connection needs one that still counts.

## Decision
- `ssmw-adapter-entra` speaks to the token service directly (OAuth 2.0 over `reqwest`): four forms and one page that
  comes back. The Azure SDK for Rust would bring many crates for the same few
  requests, and still leave the sign-in of a person to us.
- The browser is used only where SSMW runs on the user's own computer (the desktop app). The page comes back to
  `http://localhost:<port>`, so a shared SSMW can't use it: there the user types a code. The server decides, so the screens
  don't ask which product they are.
- People sign in to the application Microsoft's libraries use for tools without a registration. It works in every directory
  without setup. A company that wants its own sets the client ID.
- The use case `entra::Entra` keeps who is signed in, in memory. `entra::WithTokens` stands before the SQL Server factory and
  puts a token that still counts into every request, so pools and query windows need to know nothing about it.
- The managed identity is off by default: it is the computer's, and every user of a shared SSMW would get it.

## Consequences
- No registration, no secret and no redirect address to set up for the usual case; Microsoft's page names *Microsoft Azure
  CLI*.
- A directory may forbid device codes. Its people use the desktop app, or a service principal.
- Signing in with an Entra password (no MFA) is not offered: Microsoft is ending it.
