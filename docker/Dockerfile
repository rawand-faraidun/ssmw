# syntax=docker/dockerfile:1
# SSMW production image: one static musl binary (web UI embedded) on `scratch`.
# Build: docker buildx build -f docker/Dockerfile --platform linux/amd64,linux/arm64 -t ssmw .
# `--target kerberos` builds the one that signs in to SQL Server with a Windows account of its own: the Kerberos library
# is loaded while it runs, which a static binary can't do, so that one is on Debian.
# Cross-compiles with cargo-zigbuild on the build platform — no QEMU emulation.

ARG RUST_VERSION=1.99.1

# ---------- toolchain ----------
FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-slim-trixie AS toolchain
ENV PATH=/opt/zig:$PATH
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates curl make perl xz-utils \
	&& rm -rf /var/lib/apt/lists/*
RUN rustup target add wasm32-unknown-unknown x86_64-unknown-linux-musl aarch64-unknown-linux-musl
# Zig and cargo-binstall: pinned versions, checksum-verified (the versions live in install-tool.sh, shared
# with the devcontainer and CI). The cargo tools are pinned to the versions the dev image builds with.
COPY .devcontainer/install-tool.sh /usr/local/bin/install-tool
RUN install-tool zig && install-tool cargo-binstall /usr/local/cargo/bin \
	&& cargo binstall -y --locked --disable-telemetry cargo-chef@0.1.78 cargo-zigbuild@0.24.1 trunk@0.22.1
WORKDIR /app

# ---------- dependency recipe ----------
FROM toolchain AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json --bin ssmw

# ---------- web UI (architecture independent) ----------
FROM toolchain AS web
# wasm-opt only here: bumping it doesn't invalidate the server stages.
COPY .devcontainer/install-wasm-opt.sh /tmp/
RUN /tmp/install-wasm-opt.sh && rm /tmp/install-wasm-opt.sh
COPY . .
ARG SSMW_BUILD=docker
ENV SSMW_BUILD=$SSMW_BUILD
# The pre-build hook (`cargo xtask wasm`) builds the editor island (its npm packages: downloaded and checked against
# package-lock.json, kept in target/) and the split wasm app.
RUN --mount=type=cache,id=ssmw-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
	--mount=type=cache,id=ssmw-ui-target,target=/app/target,sharing=locked \
	cd apps/ui && trunk build --release

# ---------- server binary (per target architecture) ----------
FROM toolchain AS server
ARG TARGETARCH
RUN case "$TARGETARCH" in \
		amd64) echo x86_64-unknown-linux-musl ;; \
		arm64) echo aarch64-unknown-linux-musl ;; \
		*) echo "unsupported TARGETARCH=$TARGETARCH" >&2; exit 1 ;; \
	esac > /target-triple
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --zigbuild --target "$(cat /target-triple)" --recipe-path recipe.json --bin ssmw
COPY . .
COPY --from=web /app/apps/ui/dist /app/apps/ui/dist
ARG SSMW_BUILD=docker
ENV SSMW_BUILD=$SSMW_BUILD SSMW_UI_DIST=/app/apps/ui/dist
RUN cargo zigbuild --release --locked -p ssmw --target "$(cat /target-triple)" \
	&& cp "target/$(cat /target-triple)/release/ssmw" /ssmw \
	&& mkdir -p /rootfs/data /rootfs/etc/ssl/certs \
	&& echo "ssmw:x:65532:65532:ssmw:/data:/sbin/nologin" > /rootfs/etc/passwd \
	&& echo "ssmw:x:65532:" > /rootfs/etc/group \
	&& cp /etc/ssl/certs/ca-certificates.crt /rootfs/etc/ssl/certs/

# ---------- server binary that can load the Kerberos library ----------
FROM toolchain AS server-kerberos
ARG TARGETARCH
RUN case "$TARGETARCH" in \
		amd64) echo x86_64-unknown-linux-gnu ;; \
		arm64) echo aarch64-unknown-linux-gnu ;; \
		*) echo "unsupported TARGETARCH=$TARGETARCH" >&2; exit 1 ;; \
	esac > /target-triple \
	&& rustup target add "$(cat /target-triple)"
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --zigbuild --target "$(cat /target-triple)" --recipe-path recipe.json --bin ssmw
COPY . .
COPY --from=web /app/apps/ui/dist /app/apps/ui/dist
ARG SSMW_BUILD=docker
ENV SSMW_BUILD=$SSMW_BUILD SSMW_UI_DIST=/app/apps/ui/dist
RUN cargo zigbuild --release --locked -p ssmw --target "$(cat /target-triple)" \
	&& cp "target/$(cat /target-triple)/release/ssmw" /ssmw

# ---------- runtime with Kerberos ----------
FROM debian:trixie-slim AS kerberos
ARG SSMW_VERSION=0.0.0
ARG SSMW_BUILD=docker
LABEL org.opencontainers.image.title="SSMW with Kerberos" \
	org.opencontainers.image.description="SQL Server Management Workbench, signing in to SQL Server with a Windows account of its own" \
	org.opencontainers.image.source="https://github.com/rawand-faraidun/ssmw" \
	org.opencontainers.image.licenses="AGPL-3.0-only" \
	org.opencontainers.image.version="$SSMW_VERSION" \
	org.opencontainers.image.revision="$SSMW_BUILD"
RUN apt-get update \
	&& apt-get upgrade -y \
	&& apt-get install -y --no-install-recommends ca-certificates libgssapi-krb5-2 \
	&& rm -rf /var/lib/apt/lists/* /var/log/apt /var/log/dpkg.log \
	&& groupadd --gid 65532 ssmw \
	&& useradd --uid 65532 --gid 65532 --home-dir /data --no-create-home --shell /usr/sbin/nologin ssmw \
	&& install -d -o 65532 -g 65532 /data
COPY --from=server-kerberos /ssmw /ssmw
# The library takes the account's tickets with the keytab and renews them; they stay in memory.
ENV SSMW_BIND=0.0.0.0:8080 \
	SSMW_DATA_DIR=/data \
	SSMW_LOG_FORMAT=json \
	SSMW_HEALTHCHECK_URL=http://127.0.0.1:8080/healthz \
	SSMW_KERBEROS=true \
	KRB5_CLIENT_KTNAME=/run/secrets/ssmw.keytab \
	KRB5CCNAME=MEMORY:ssmw
USER 65532:65532
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 CMD ["/ssmw", "healthcheck"]
ENTRYPOINT ["/ssmw"]
CMD ["serve"]

# ---------- runtime ----------
FROM scratch AS ssmw
ARG SSMW_VERSION=0.0.0
ARG SSMW_BUILD=docker
LABEL org.opencontainers.image.title="SSMW" \
	org.opencontainers.image.description="SQL Server Management Workbench: manage Microsoft SQL Server and Azure SQL from your browser" \
	org.opencontainers.image.source="https://github.com/rawand-faraidun/ssmw" \
	org.opencontainers.image.licenses="AGPL-3.0-only" \
	org.opencontainers.image.version="$SSMW_VERSION" \
	org.opencontainers.image.revision="$SSMW_BUILD"
COPY --from=server /rootfs/etc /etc
COPY --from=server --chown=65532:65532 /rootfs/data /data
COPY --from=server /ssmw /ssmw
ENV SSMW_BIND=0.0.0.0:8080 \
	SSMW_DATA_DIR=/data \
	SSMW_LOG_FORMAT=json \
	SSMW_HEALTHCHECK_URL=http://127.0.0.1:8080/healthz
USER 65532:65532
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 CMD ["/ssmw", "healthcheck"]
ENTRYPOINT ["/ssmw"]
CMD ["serve"]
