# Containers of the Last1 Panel AppImage, identical on GitHub Actions and on a
# PC (packaging/appimage/make.sh runs them): "build" makes it, "test" opens it.
#
# An AppImage runs on systems at least as new as the one it's built on:
# Debian 12 (glibc 2.36) covers Arch, CachyOS and every current gaming distro.
#
# Nothing unchecked gets in, whatever ends up here ends up on players' PCs:
# Debian by its digest (its packages are signed), everything else by a fixed
# address and its SHA-256. A new version of a tool = its new SHA-256 here.
FROM debian:12@sha256:b67460dbc208490b4a9bc304fbf64bdbba683ac535343686e2fe5639eeffd9e6 AS base
# the image doesn't move anymore, so bring its own packages up to date
RUN apt-get update && apt-get upgrade --yes && rm -rf /var/lib/apt/lists/*

FROM base AS build
RUN apt-get update \
    && apt-get install --yes --no-install-recommends \
        build-essential ca-certificates curl file librsvg2-dev libssl-dev \
        libwebkit2gtk-4.1-dev pkg-config rsync squashfs-tools unzip xz-utils \
        glslang-tools libvulkan-dev libx11-dev meson ninja-build spirv-headers \
    && rm -rf /var/lib/apt/lists/*

# Rust 1.97.1 and Bun 1.4.2. rustc, cargo and rust-std are what rustup installs
# in its minimal profile
RUN set -eux; mkdir /tmp/tools; cd /tmp/tools; \
    get() { curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$1" "$2"; }; \
    rust=https://static.rust-lang.org/dist; \
    get rustc.tar.xz "$rust/rustc-1.97.1-x86_64-unknown-linux-gnu.tar.xz"; \
    get cargo.tar.xz "$rust/cargo-1.97.1-x86_64-unknown-linux-gnu.tar.xz"; \
    get rust-std.tar.xz "$rust/rust-std-1.97.1-x86_64-unknown-linux-gnu.tar.xz"; \
    get bun.zip https://github.com/oven-sh/bun/releases/download/bun-v1.4.2/bun-linux-x64.zip; \
    printf '%s  %s\n' \
        9819d0a32d56bd339585319c80260e332779f5541fd66838ab7e016d6c814819 rustc.tar.xz \
        e1be5f5ff7f7f80ca506fb65770b759edbdc6d303781ed71c5de8ec8a8394779 cargo.tar.xz \
        1c1e704ae80126b7de34f72ea2825f7fd01736dec20732faed47374b95282fba rust-std.tar.xz \
        36368faef7527875d5ffa52e53cd48021741f2a83eb6208a8dd64068d422a913 bun.zip \
        | sha256sum --check --strict; \
    for part in rustc cargo rust-std; do \
        mkdir "$part"; tar -xJf "$part.tar.xz" -C "$part" --strip-components=1; \
        "$part/install.sh" --prefix=/usr/local --disable-ldconfig; \
    done; \
    unzip -q bun.zip; install -m 0755 bun-linux-x64/bun /usr/local/bin/bun; \
    cd /; rm -rf /tmp/tools; rustc --version; cargo --version; bun --version

# What "tauri build" would download and run by itself, without checking
# anything: put here first, under the names it looks for, so it doesn't. AppRun
# goes into the AppImage. The last one, which makes the final file, changed
# without notice: linuxdeploy-plugin-appimage.sh replaces it
RUN set -eux; mkdir -p /root/.cache/tauri; cd /root/.cache/tauri; \
    get() { curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$1" "$2"; }; \
    tauri=https://github.com/tauri-apps/binary-releases/releases/download; \
    get AppRun-x86_64 "$tauri/apprun-old/AppRun-x86_64"; \
    get linuxdeploy-07333c6-x86_64.AppImage "$tauri/linuxdeploy-07333c6/linuxdeploy-x86_64.AppImage"; \
    printf '%s  %s\n' \
        f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f AppRun-x86_64 \
        36a2d7e274d12e1050d0e9ecfe11d339ed54720b2bec464c286d53f8b07f5c62 linuxdeploy-07333c6-x86_64.AppImage \
        | sha256sum --check --strict; \
    chmod 0755 AppRun-x86_64 linuxdeploy-07333c6-x86_64.AppImage
COPY --chmod=0755 linuxdeploy-plugin-appimage.sh /root/.cache/tauri/linuxdeploy-plugin-appimage.AppImage

# The launcher at the front of the AppImage, run every time a player opens it.
# From https://github.com/AppImage/type2-runtime (MIT, runtime-LICENSE), commit
# fedfad5, kept here because its address there changes content
COPY --chmod=0644 runtime-x86_64 /usr/local/share/appimage-runtime-x86_64
RUN echo '617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46  /usr/local/share/appimage-runtime-x86_64' \
    | sha256sum --check --strict

# linuxdeploy is an AppImage too, and there's no FUSE in a container, so let it
# extract itself
ENV APPIMAGE_EXTRACT_AND_RUN=1

COPY --chmod=0755 build.sh /usr/local/bin/build-last1-panel
ENTRYPOINT ["build-last1-panel"]

# A player's PC: a graphical session and the libraries every desktop has, none
# of the ones the AppImage must bring. No FUSE either
FROM base AS test
RUN apt-get update \
    && apt-get install --yes --no-install-recommends \
        dbus libasound2 libcom-err2 libdrm2 libegl1 libexpat1 libfontconfig1 \
        libfreetype6 libfribidi0 libgbm1 libgl1 libgles2 libgmp10 libgpg-error0 \
        libharfbuzz0b libwayland-client0 libx11-6 libx11-xcb1 libxcb1 \
        fonts-dejavu-core x11-apps xauth xvfb \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home player
COPY --chmod=0644 runtime-x86_64 /usr/local/share/appimage-runtime-x86_64
COPY --chmod=0755 test.sh /usr/local/bin/test-last1-panel
USER player
ENTRYPOINT ["test-last1-panel"]
