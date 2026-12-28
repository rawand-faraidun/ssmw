# Releases

- Versions follow SemVer; all crates share one version (`workspace.package.version`); only the `ssmw` package is
  tagged (`vX.Y.Z`). Nothing is published to crates.io.
- **release-plz** (`.github/workflows/release.yml`, config `release-plz.toml`) keeps a release PR open with the
  version bump and `CHANGELOG.md` generated from Conventional Commits. Merging it tags the release and creates the
  GitHub Release; nothing else does (`release_always = false`). Without any tag yet, the first release takes the
  version written in `Cargo.toml`. The text
  of 0.1.0 is written by hand in `CHANGELOG.md`; the PR puts its heading above it. The PR's changelog can be edited
  before merging. A change in any crate counts, because all of them share the version and the tag.
- The same workflow run then publishes:
  - Docker images `rawandfaraidun/ssmw` and `ghcr.io/rawand-faraidun/ssmw` (`X.Y.Z`, `X.Y`, `X` from 1.0, `latest`),
    multi-arch (amd64, arm64), cosign-signed, with SBOM and provenance attestations;
  - standalone binaries for Linux (x86_64, aarch64, static musl), macOS (universal) and Windows (x86_64), with a
    `SHA256SUMS` file and build-provenance attestations (`gh attestation verify <file> --repo rawand-faraidun/ssmw`).
    Each binary is started once and must answer its own health check before it is published.
  - the desktop app's installers (`desktop.yml`): macOS (`.dmg`, universal), Windows (installer), Linux (`.deb` and
    AppImage, x86_64 and aarch64), with `SHA256SUMS-desktop` and attestations. Before that the real app is driven on
    each system.
- **Dry run**: *Actions → Binaries → Run workflow* and *Actions → Desktop → Run workflow* build everything from any
  branch and keep it as workflow artifacts without publishing anything. Run them after touching the build (toolchain,
  `build.rs`, the workflows), so a release is never the first time the macOS and Windows builds run.
- Every push to `main` also publishes `edge` and `sha-<short>` images.
- Releases use only the built-in `GITHUB_TOKEN`. Because events it creates don't start other workflows, CI does not
  run automatically on the release PR; the `main` ruleset lets the `release-plz-*` branch merge without it (or run
  CI manually with *Run workflow*).

## Signing the desktop app

Without these the installers are built all the same; macOS and Windows then warn when somebody opens them. They live in
the GitHub environment `release`, which only the release job uses.

| Secret | For |
|---|---|
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` | The Developer ID certificate (`.p12`, base64), its password, and its name |
| `APPLE_API_ISSUER`, `APPLE_API_KEY`, `APPLE_API_KEY_FILE` | Notarization: an App Store Connect key, its id, and the text of its `.p8` file |
| `WINDOWS_SIGN_COMMAND` | The command that signs one file, with `%1` in the place of its name |

## Updates of the desktop app

The app asks `releases/latest/download/ssmw-desktop.json` for a newer version when it starts (Settings › About switches
that off) and when somebody asks in the Help menu. It never installs one by itself. It takes a file only when its
signature fits the public key inside the app and was made for the version that was announced, so nobody who can change
the files of a release can put another program, or an old version, in its place.

- The key pair is made once: `cargo tauri signer generate --write-keys ssmw-update.key`. The private key and its
  password are the secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` in the environment
  `release`; the text of `ssmw-update.key.pub` is the variable `UPDATE_PUBLIC_KEY`. **Keep a copy of the private key:
  without it the apps that are installed never update again.**
- Without them the app is built without a public key: it doesn't look for updates and doesn't offer to.
- `cargo xtask desktop update` tries it all with a key made for the run: an older app finds a newer one, refuses it with
  one byte changed, takes the right one and starts as the newer version (macOS and Linux).
