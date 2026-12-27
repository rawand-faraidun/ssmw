# ADR-0013: Sign-in with a service, and API tokens

- Status: accepted · 2026-12-27

## Context
A team that shares an SSMW has accounts somewhere already (Entra ID, Google, Okta, Keycloak, Authentik), and wants groups
there to decide who may do what here. A sign-in proxy does that too, but it is one more program to run and to get wrong.
Teams also want to run a query from a script without storing a SQL Server password in it.

## Decision
- `ssmw-adapter-oidc` speaks OIDC itself: authorization code with PKCE, `state` and `nonce`. It is a few requests over
  the `reqwest` SSMW has anyway.
- The ID token's signature isn't checked, because the token comes straight from the service over TLS (OIDC Core 3.1.3.7
  allows that). So there are no keys to fetch, no algorithms to choose, and no way to get the choice wrong. Its issuer,
  audience, times and nonce are checked.
- A person is known by the service's issuer and subject, never by name or e-mail address, which can go to somebody else.
- What belongs to a sign-in while the person is away is sealed in a cookie of that browser. SSMW keeps nothing for people
  who never come back.
- Administrators may still have an SSMW password, so that a broken service doesn't lock everybody out.
- An API token belongs to the user who made it and never does more than that user may; it can do less (reads only). Only
  its hash is stored. The API takes nothing but a token: a cookie would let other web pages use it.
- Each script gets a connection of its own and a stream as an answer. There are no sessions, no paging and nothing to
  clean up.

## Consequences
- A group that changes at the service counts here from the next sign-in, 12 hours later at most. API tokens don't sign in
  again: whoever leaves has to be disabled in SSMW.
- The desktop app has none of this: it has one user, and its server answers only to its own window.
