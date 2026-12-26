# Releases

- Versions follow SemVer; all crates share one version (`workspace.package.version`); only the `ssmw` package is
  tagged (`vX.Y.Z`). Nothing is published to crates.io.
- **release-plz** (`.github/workflows/release.yml`, config `release-plz.toml`) keeps a release PR open with the
  version bump and `CHANGELOG.md` generated from Conventional Commits. Merging it tags the release and creates the
  GitHub Release; nothing else does (`release_always = false`). Without any tag yet, the first release takes the
  version written in `Cargo.toml`. The PR's changelog can be edited before merging.
- The same workflow run then publishes:
  - Docker images `rawandfaraidun/ssmw` and `ghcr.io/rawand-faraidun/ssmw` (`X.Y.Z`, `X.Y`, `X` from 1.0, `latest`),
    multi-arch (amd64, arm64), cosign-signed, with SBOM and provenance attestations;
  - standalone binaries for Linux (x86_64, aarch64, static musl), macOS (universal) and Windows (x86_64), with a
    `SHA256SUMS` file and build-provenance attestations (`gh attestation verify <file> --repo rawand-faraidun/ssmw`).
    Each binary is started once and must answer its own health check before it is published.
- **Dry run**: *Actions → Binaries → Run workflow* builds all four binaries from any branch and keeps them as workflow
  artifacts without publishing anything. Run it after touching the build (toolchain, `build.rs`, the workflows), so a
  release is never the first time the macOS and Windows builds run.
- Every push to `main` also publishes `edge` and `sha-<short>` images.
- Releases use only the built-in `GITHUB_TOKEN`. Because events it creates don't start other workflows, CI does not
  run automatically on the release PR; the `main` ruleset lets the `release-plz-*` branch merge without it (or run
  CI manually with *Run workflow*).
