# Builds the Last1 Panel AppImage, same setup as SoundFence: identical on
# GitHub Actions and on a PC (packaging/appimage/build.sh).
#
# An AppImage runs on systems at least as new as the one it's built on:
# Debian 12 (glibc 2.36) covers Arch, CachyOS and every current gaming distro.
FROM debian:12

ARG RUST_VERSION=1.97.1
ARG BUN_VERSION=1.4.2

RUN apt-get update \
    && apt-get install --yes --no-install-recommends \
        build-essential ca-certificates curl file librsvg2-dev libssl-dev \
        libwebkit2gtk-4.1-dev pkg-config rsync unzip \
        glslang-tools libvulkan-dev libx11-dev meson ninja-build spirv-headers \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    BUN_INSTALL=/opt/bun \
    PATH=/opt/cargo/bin:/opt/bun/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --no-modify-path --profile minimal --default-toolchain "$RUST_VERSION" \
    && curl -fsSL https://bun.sh/install | bash -s "bun-v$BUN_VERSION"

# the bundler's AppImage tools are AppImages too, and there's no FUSE in a
# container, so let them extract themselves
ENV APPIMAGE_EXTRACT_AND_RUN=1

COPY build.sh /usr/local/bin/build-last1-panel
ENTRYPOINT ["build-last1-panel"]
