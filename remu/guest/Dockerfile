# Build environment for the Rust emulator guest kernel + initramfs.
#
# Usage (from rust-emulator/):
#   docker build -t remu-guest-builder guest
#   docker run --rm -v "D:\codes\rust-studio\rust-emulator:/work" -w /work \
#       remu-guest-builder bash guest/build.sh
# Pinned to the bookworm-slim manifest verified on 2026-12-21.
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bc \
        bison \
        build-essential \
        ca-certificates \
        cpio \
        curl \
        dwarves \
        e2fsprogs \
        file \
        flex \
        gzip \
        libelf-dev \
        libssl-dev \
        python3 \
        wget \
        xz-utils \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /work
CMD ["bash"]
