# Threat model

What SSMW protects, from whom, and what it leaves to you. [Security design](security.md) says how each defence works.

## What is worth protecting

| | Why |
|---|---|
| Saved logins to SQL Server | They open databases, often as `sysadmin`, and `sysadmin` can run programs on the server's computer. |
| What the databases hold | It goes through SSMW: results, exports, backups, scripts in the history. |
| The vault key | With it and a copy of the data folder, every saved login is readable. |
| Sign-ins, API tokens, Microsoft Entra tokens | Each acts as a person. |
| SSMW's place in the network | It reaches servers that the people who use it may not. |
| The audit trail | It says who did what. |

## Where trust changes

```
 browser ──(1)── SSMW ──(2)── SQL Server ──▶ linked servers, mail, S3
   app  ──(3)──┘  │ └──(4)── sign-in service, Microsoft Entra, GitHub (updates of the app)
                 (5)
             data folder, backup folders
```

1. **Browser to SSMW.** Everything that comes in is untrusted: the page can be another one, the person somebody else.
2. **SSMW to SQL Server.** SSMW decides which servers it calls. What comes back is untrusted too: names and texts of
   objects belong to whoever may create them there.
3. **The app's window to its own server.** Any program and any user of the computer can call `127.0.0.1`.
4. **SSMW to services.** Only the addresses that are set up, always with a checked certificate.
5. **Files.** Whoever can write there can change SSMW's data; whoever can read there and has the key can read it.

## Who could attack, and what stops them

| Somebody who… | could try to | What stops them | What is left |
|---|---|---|---|
| reaches the web version's port | use it without an account | `SSMW_AUTH_MODE=local`, `oidc` or `proxy`. With sign-in off, SSMW listens on `127.0.0.1` and answers to local names only | Sign-in is **off** at first: whoever publishes the port to a network must turn it on. The log warns at each start |
| | guess a password | Argon2id, and few attempts for one name and one address | A weak password that is guessed at once |
| | name themselves to a proxy's SSMW | The header counts only from `SSMW_TRUSTED_PROXIES` | A proxy that passes the header on from outside: it has to remove it |
| | open many connections | Limits on frames, calls, uploads, handshakes and sign-ins | No limit for connections in all: on the open internet, put a proxy in front |
| listens on the network | read passwords and results | HTTPS, by SSMW itself or a proxy; TLS to SQL Server with a checked certificate | `http://` between browser and SSMW, *Trust server certificate*, or no encryption, when somebody chooses them |
| runs a web page that a user visits | make the browser use SSMW | `Origin` is checked for the socket and every change; `SameSite` cookies; a strict content policy; no page may frame SSMW; names that suddenly mean `127.0.0.1` get no answer | – |
| names objects in a database | run script in the page of whoever looks at them | Texts go into the page as text, never as HTML, and the content policy allows no script but SSMW's own | – |
| | add statements to a script SSMW writes | Every name is quoted by one function, every value is a parameter or a quoted literal | Scripts show what they do before they run; read those for objects you don't know |
| has an account as reader | change data | A check of each script, `ApplicationIntent=ReadOnly`, a rollback after each | The check is advice: a function can have effects. Give readers a login that can only read |
| | read saved passwords | They stay on the server. Only the owner of a saved server can take them along, in an export sealed with a passphrase | – |
| has an account as operator | reach servers they shouldn't | `SSMW_ALLOWED_TARGETS`; addresses are checked after the name is looked up; cloud metadata is refused | It allows everything unless it is set. A linked server calls from SQL Server, not from SSMW |
| | do more than their login may | Nothing in SSMW gives more rights than the SQL Server login has | An operator with a `sysadmin` login is `sysadmin` |
| steals a session or token | act as its user | `HttpOnly` cookies, an end to every session, tokens that end; disabling a user counts within 30 s | What was done until then: it is in the audit trail |
| copies the data folder | read the saved logins | Each is sealed (XChaCha20-Poly1305) | The key file lies in the same folder unless `SSMW_SECRET_KEY` is set: do that, and keep the two apart |
| uses the same computer as the app | open the app's server | Each window needs an address that works once and a cookie; nothing else gets an answer, not even the page | Programs that run as the *same user* can read that user's memory and keychain: no app can stop that |
| | read the app's saved logins | The key is in the system's keychain (Linux without one: a file only the user can read; the app says so) | As above |
| controls a SQL Server that somebody opens | crash or fool SSMW | Sizes and counts are limited; plans and results are parsed without `unsafe` code of SSMW's own | A server can always lie about what it holds |
| controls the release page or a download | bring in another program | Updates of the app need a signature with a key that isn't on that page, for the very version that was announced; images are signed; binaries have sums and attestations | A first download that nobody checks. The installers aren't signed by Apple or Microsoft yet |
| controls a library SSMW uses | run code in SSMW | Exact versions with sums, checked for known problems on each change; new versions wait a week; nothing in an npm package runs; the image has no shell | A library that turns bad unnoticed |

## What SSMW doesn't try to do

- Protect SQL Server from somebody who has a powerful login: SSMW is a tool for such people.
- Hide what an administrator of SSMW does from the operator of its computer, or the other way round.
- Keep a record that can't be changed: whoever can write the data folder can change the audit trail. Send the log elsewhere.
- Serve companies that mustn't know of each other from one SSMW: accounts share the process and the place in the network.

## A safe installation

1. `SSMW_AUTH_MODE` is `local`, `oidc` or `proxy`, and the page comes over HTTPS.
2. `SSMW_SECRET_KEY` comes from a place for secrets, not from the data folder's backup.
3. `SSMW_ALLOWED_TARGETS` names your servers.
4. Servers have trusted certificates, and *Trust server certificate* is off.
5. Logins kept in SSMW may do what their users need, no more. Readers get one that can only read.
6. `SSMW_AUDIT=all`, and the log goes somewhere else too.
7. Updates are installed when they come out.
