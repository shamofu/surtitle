# syntax=docker/dockerfile:1
FROM ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b AS ubuntu-base

FROM ubuntu-base AS ffmpeg-build

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential ca-certificates libmp3lame-dev nasm pkg-config python3 zlib1g-dev \
    && rm -rf /var/lib/apt/lists/*

COPY native/build/sources.json native/build/native_source_manifest.py /tmp/workspace/native/build/
RUN python3 - <<'PY'
import hashlib, pathlib, sys, tarfile, urllib.request
sys.path.insert(0, '/tmp/workspace/native/build')
from native_source_manifest import read_sources

source = next(s for s in read_sources(pathlib.Path('/tmp/workspace'))['sources'] if s['id'] == 'ffmpeg')
archive = pathlib.Path('/tmp/ffmpeg.tar.gz')
with urllib.request.urlopen(source['url'], timeout=120) as resp, archive.open('wb') as out:
    while chunk := resp.read(1024 * 1024):
        out.write(chunk)
actual = hashlib.file_digest(archive.open('rb'), 'sha256').hexdigest()
if actual != source['sha256']:
    raise SystemExit(f"FFmpeg checksum mismatch: expected {source['sha256']}, got {actual}")
dest = pathlib.Path('/tmp/ffmpeg-src')
dest.mkdir(parents=True, exist_ok=True)
with tarfile.open(archive, 'r:gz') as bundle:
    members = bundle.getmembers()
    top = members[0].name.split('/')[0]
    for member in members:
        parts = member.name.split('/', 1)
        if parts[0] != top:
            raise SystemExit('Unexpected FFmpeg archive root')
        if len(parts) == 1 or not parts[1]:
            continue
        member.name = parts[1]
        bundle.extract(member, dest, filter='data')
print(f"Verified FFmpeg {source['ref']} ({source['commit']})")
PY
RUN cd /tmp/ffmpeg-src \
    && ./configure \
        --prefix=/usr/local/ffmpeg \
        --enable-gpl --enable-version3 \
        --enable-static --disable-shared \
        --disable-autodetect \
        --disable-doc --disable-debug --disable-ffplay --disable-network \
        --enable-zlib --enable-libmp3lame --enable-indev=lavfi \
    && make -j"$(nproc)" \
    && make install \
    && rm -rf /tmp/ffmpeg-src /tmp/ffmpeg.tar.gz /tmp/workspace

FROM scratch AS ffmpeg-export
COPY --from=ffmpeg-build /usr/local/ffmpeg/bin/ffmpeg /usr/local/ffmpeg/bin/ffprobe /

FROM ubuntu-base AS devcontainer

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential ca-certificates clang cmake curl dbus-x11 fonts-noto-cjk \
    git jq libfontconfig1-dev libfreetype6-dev libmp3lame0 libmpv-dev libssl-dev libvulkan-dev \
    libwayland-dev libx11-xcb-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-x11-dev \
    mesa-vulkan-drivers perl pkg-config python3 ripgrep rustup sudo unzip xvfb zip \
    && rm -rf /var/lib/apt/lists/*

COPY --from=ffmpeg-build /usr/local/ffmpeg/bin/ffmpeg /usr/local/ffmpeg/bin/ffprobe /usr/local/bin/
RUN chown root:root /usr/local/bin/ffmpeg /usr/local/bin/ffprobe \
    && chmod 0755 /usr/local/bin/ffmpeg /usr/local/bin/ffprobe \
    && /usr/local/bin/ffmpeg -version \
    && /usr/local/bin/ffprobe -version

# Reuse Ubuntu 24.04's UID/GID 1000 account as `vscode` with passwordless sudo for in-container package management.
RUN usermod -l vscode -d /home/vscode -m -s /bin/bash ubuntu \
    && groupmod -n vscode ubuntu \
    && usermod -G "" vscode \
    && passwd -l root \
    && printf 'vscode ALL=(ALL) NOPASSWD:ALL\n' > /etc/sudoers.d/vscode \
    && chmod 0440 /etc/sudoers.d/vscode \
    && visudo -cf /etc/sudoers

# Install the pinned Rust toolchain and CLI tools system-wide as root (read-only for `vscode`).
ENV LANG="C.UTF-8" \
    RUSTUP_HOME="/usr/local/rustup" \
    PATH="/usr/local/cargo/bin:${PATH}"

COPY rust-toolchain.toml /tmp/surtitle-rust-toolchain.toml
COPY .config/nextest.toml /tmp/surtitle-nextest.toml
RUN export CARGO_HOME=/usr/local/cargo \
    && RUST_TOOLCHAIN="$(python3 -c 'import tomllib; print(tomllib.load(open("/tmp/surtitle-rust-toolchain.toml", "rb"))["toolchain"]["channel"])')" \
    && NEXTEST_VERSION="$(python3 -c 'import tomllib; print(tomllib.load(open("/tmp/surtitle-nextest.toml", "rb"))["nextest-version"]["required"])')" \
    && rustup set auto-self-update disable \
    && rustup toolchain install "${RUST_TOOLCHAIN}" --profile minimal --component rustfmt --component clippy \
    && rustup default "${RUST_TOOLCHAIN}" \
    && cargo install cargo-deny --version 0.20.2 --locked \
    && cargo install cargo-nextest --version "${NEXTEST_VERSION}" --locked \
    && rm -rf /usr/local/cargo/registry /usr/local/cargo/git /tmp/surtitle-rust-toolchain.toml /tmp/surtitle-nextest.toml \
    && chown -R root:root /usr/local/rustup /usr/local/cargo \
    && chmod -R a+rX,go-w /usr/local/rustup /usr/local/cargo

# Trust the workspace mount and disable system-level Git credential helpers.
RUN printf '[safe]\n\tdirectory = /workspaces/surtitle\n[credential]\n\thelper =\n' > /etc/gitconfig \
    && chmod 0644 /etc/gitconfig

# Keep /workspaces/surtitle/work empty and owned by `vscode` so new volumes inherit ownership without sudo.
RUN mkdir -p /workspaces/surtitle/work \
    && chown -R vscode:vscode /workspaces/surtitle /home/vscode

# Strip unnecessary setuid/setgid bits while preserving /usr/bin/sudo for apt-get.
RUN find / -xdev \( -perm -4000 -o -perm -2000 \) -type f ! -path /usr/bin/sudo -exec chmod a-s {} + \
    && test -u /usr/bin/sudo

ENV CARGO_HOME="/workspaces/surtitle/work/cargo-home" \
    CARGO_TARGET_DIR="/workspaces/surtitle/work/target" \
    SURTITLE_RESOURCE_DIR="/workspaces/surtitle/work/resources" \
    SURTITLE_TEST_FFMPEG="/usr/local/bin/ffmpeg"

USER vscode
WORKDIR /workspaces/surtitle

FROM ubuntu-base AS toolchain
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    ca-certificates build-essential cmake meson ninja-build pkg-config python3 \
    python3-jinja2 nasm git xz-utils patch \
    gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /workspace

FROM toolchain AS libmpv-sources
ARG MPV_VARIANT
ENV PYTHONDONTWRITEBYTECODE=1
COPY native/build/sources.json native/build/selected-variant /workspace/native/build/
COPY native/build/native-source-inputs.py native/build/native_source_manifest.py /workspace/native/build/
RUN if [ -n "$MPV_VARIANT" ]; then printf '%s\n' "$MPV_VARIANT" > native/build/selected-variant; fi \
    && python3 native/build/native-source-inputs.py /workspace /build/sources /build/source-cache --download --download-only

FROM libmpv-sources AS libmpv-build
ARG SURTITLE_NATIVE_JOBS=4
COPY native/build/cross-win64.ini native/build/toolchain-win64.cmake native/build/Dockerfile native/build/native-build.sh /workspace/native/build/
COPY native/build/patches/ /workspace/native/build/patches/
RUN --network=none bash native/build/native-build.sh /workspace /build \
    && rm -rf /build

FROM scratch AS export
COPY --from=libmpv-build /out/ /
