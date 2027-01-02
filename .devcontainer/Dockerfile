# SSMW development image: Rust + WASM + musl cross toolchain, go-sqlcmd.
# Also used by CI and by `cargo xtask` helpers that run builds in a container.
FROM rust:1.101.0-slim-trixie

ARG USERNAME=vscode
ARG USER_UID=1000
ARG USER_GID=$USER_UID

ENV DEBIAN_FRONTEND=noninteractive \
	CARGO_HOME=/usr/local/cargo \
	RUSTUP_HOME=/usr/local/rustup \
	PATH=/usr/local/cargo/bin:/opt/zig:$PATH

RUN apt-get update \
	&& apt-get install -y --no-install-recommends \
		bash-completion bzip2 ca-certificates clang curl git gnupg jq less lld make openssh-client perl \
		pkg-config procps sudo unzip xz-utils \
	&& rm -rf /var/lib/apt/lists/*

# Non-root user for the devcontainer
RUN groupadd --gid $USER_GID $USERNAME \
	&& useradd --uid $USER_UID --gid $USER_GID -m -s /bin/bash $USERNAME \
	&& echo "$USERNAME ALL=(root) NOPASSWD:ALL" > /etc/sudoers.d/$USERNAME && chmod 0440 /etc/sudoers.d/$USERNAME

# Rust targets & components (versions pinned by rust-toolchain.toml in the repo)
RUN rustup component add rustfmt clippy rust-src llvm-tools-preview \
	&& rustup target add wasm32-unknown-unknown wasm32-wasip1 x86_64-unknown-linux-musl aarch64-unknown-linux-musl

# Zig (linker for cargo-zigbuild cross builds), go-sqlcmd and cargo-binstall: pinned versions, checksum-verified.
# The versions live in install-tool.sh, shared with docker/Dockerfile and CI.
COPY install-tool.sh /usr/local/bin/install-tool
RUN install-tool zig && install-tool sqlcmd && install-tool cargo-binstall \
	&& install-tool wasmtime

# wasm-opt (binaryen) for release wasm builds (`cargo xtask ui`)
COPY install-wasm-opt.sh /tmp/
RUN /tmp/install-wasm-opt.sh && rm /tmp/install-wasm-opt.sh

# Cargo tools (prebuilt binaries via cargo-binstall), at pinned versions: a build today and a build next month
# check and format the same way.
RUN cargo binstall -y --locked --disable-telemetry \
		trunk@0.22.1 cargo-nextest@0.9.151 cargo-deny@0.20.2 cargo-machete@0.9.2 cargo-zigbuild@0.24.1 \
		cargo-chef@0.1.78 cargo-llvm-cov@0.9.1 cargo-insta@1.49.0 bacon@3.26.0 leptosfmt@0.1.33 taplo-cli@0.10.0 \
		typos-cli@1.52.0 twiggy@0.8.0 \
	&& rm -rf $CARGO_HOME/registry $CARGO_HOME/git \
	&& chown -R $USER_UID:$USER_GID $CARGO_HOME $RUSTUP_HOME

# The desktop app: the system's web view to build against, and a display and driver to try it on
RUN apt-get update \
	&& apt-get install -y --no-install-recommends \
		dbus dpkg-dev file fonts-dejavu-core librsvg2-dev libwebkit2gtk-4.1-dev libxdo-dev patchelf webkit2gtk-driver xauth xdg-utils xdotool xvfb \
	&& rm -rf /var/lib/apt/lists/*

USER $USERNAME
WORKDIR /workspace
