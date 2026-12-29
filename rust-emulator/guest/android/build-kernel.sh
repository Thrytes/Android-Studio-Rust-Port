#!/usr/bin/env bash
#
# Build an Android-compatible x86-64 Linux kernel for the REMU virtual
# platform. Runs inside the Debian bookworm container from guest/Dockerfile
# with the rust-emulator directory bind-mounted at /work:
#
#   docker run --rm -v "D:\codes\rust-studio\rust-emulator:/work" -w /work \
#       remu-guest-builder bash guest/android/build-kernel.sh
#
# The base configuration is guest/android/kernel-base.config, extracted from
# the kernel shipped with the locally installed Android SDK system image
# (Linux 6.12.81, Android common kernel). It carries everything Android
# userspace expects (binder, SELinux, EROFS, dm-verity, FUSE, cgroups, ...);
# this script only adapts it to REMU's devices and turns off machine-specific
# or debug options.
#
# Outputs (git-ignored):
#   guest/android/artifacts/bzImage
#   guest/android/kernel.config
set -euo pipefail

KVER="6.12.123"
KTARBALL="linux-${KVER}.tar.xz"
KSHA256="392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5"

ANDROID_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GUEST_DIR="$(dirname "${ANDROID_DIR}")"
CACHE_DIR="${GUEST_DIR}/cache"
ARTIFACTS_DIR="${ANDROID_DIR}/artifacts"
BUILD_DIR="/build"
KSRC="${BUILD_DIR}/linux-${KVER}"
JOBS="$(nproc)"

export ARCH=x86_64
export LC_ALL=C
export KBUILD_BUILD_USER=remu
export KBUILD_BUILD_HOST=guest
export KBUILD_BUILD_TIMESTAMP="2026-01-01 00:00:00 UTC"

mkdir -p "${ARTIFACTS_DIR}"

# ---------------------------------------------------------------------------
# 1. Kernel source (cached, verified - shared with the Linux fixture build).
# ---------------------------------------------------------------------------
if [ ! -f "${CACHE_DIR}/${KTARBALL}" ]; then
    echo "ERROR: ${CACHE_DIR}/${KTARBALL} is missing; run guest/build.sh first" >&2
    exit 1
fi
echo "==> verifying sha256 of ${KTARBALL}"
echo "${KSHA256}  ${CACHE_DIR}/${KTARBALL}" | sha256sum -c -

if [ "${KEEP_KSRC:-0}" != "1" ]; then
    rm -rf "${KSRC}"
    mkdir -p "${BUILD_DIR}"
    tar -C "${BUILD_DIR}" -xf "${CACHE_DIR}/${KTARBALL}"
fi
cd "${KSRC}"

# ---------------------------------------------------------------------------
# 1b. Android dm-default-key target.
#
# Upstream Linux has no dm-default-key; the Android common kernel carries it
# (GPL-2.0, Google). Metadata encryption (/data with keydirectory=) needs it.
# guest/android/patches/dm-default-key.c is the android16-6.12 implementation
# with one no-op adjustment: mainline has no bi_skip_dm_default_key bio flag,
# and nothing in this tree would set it.
# ---------------------------------------------------------------------------
echo "==> installing dm-default-key driver"
cp "${ANDROID_DIR}/patches/dm-default-key.c" drivers/md/dm-default-key.c
if ! grep -q 'config DM_DEFAULT_KEY' drivers/md/Kconfig; then
    cat >> drivers/md/Kconfig <<'EOF'

config DM_DEFAULT_KEY
	bool "Default-key target"
	depends on BLK_DEV_DM
	select CRYPTO_SKCIPHER
	help
	  Android default-key target, used for metadata encryption.
EOF
fi
if ! grep -q 'dm-default-key.o' drivers/md/Makefile; then
    echo 'obj-$(CONFIG_DM_DEFAULT_KEY) += dm-default-key.o' >> drivers/md/Makefile
fi

# ---------------------------------------------------------------------------
# 1c. Backport bpf_get_netns_cookie for sk_buff BPF programs (Android 17 netbpfload).
# ---------------------------------------------------------------------------
echo "==> patching net/core/filter.c for bpf_get_netns_cookie(skb)"
perl "${ANDROID_DIR}/patches/bpf-get-netns-cookie-skb.pl" net/core/filter.c

# ---------------------------------------------------------------------------
# 1d. Raise hvc_console port limit for Cuttlefish multiport /dev/hvc0..hvc19.
# ---------------------------------------------------------------------------
echo "==> patching drivers/tty/hvc/hvc_console.h for 32 hvc ports"
perl "${ANDROID_DIR}/patches/hvc-max-ports.pl" drivers/tty/hvc/hvc_console.h

# ---------------------------------------------------------------------------
# 1e. Allow DRM dumb buffer ioctls on render nodes (minigbm on renderD128).
# ---------------------------------------------------------------------------
echo "==> patching drivers/gpu/drm/drm_ioctl.c for DRM_RENDER_ALLOW on dumb ioctls"
perl "${ANDROID_DIR}/patches/drm-render-allow-dumb.pl" drivers/gpu/drm/drm_ioctl.c

# ---------------------------------------------------------------------------
# 1f. Expose all 8 REMU-supported 32-bit virtio-gpu 2D DRM formats.
# ---------------------------------------------------------------------------
echo "==> patching virtgpu_plane.c and virtgpu_display.c for 8 virtio-gpu 2D formats"
perl "${ANDROID_DIR}/patches/virtgpu-formats.pl" \
    drivers/gpu/drm/virtio/virtgpu_plane.c \
    drivers/gpu/drm/virtio/virtgpu_display.c

# ---------------------------------------------------------------------------
# 1g. Backport SELinux memfd_class policy capability (Android 17 FMQ/memfd).
# ---------------------------------------------------------------------------
echo "==> patching security/selinux for POLICYDB_CAP_MEMFD_CLASS / memfd_file"
perl "${ANDROID_DIR}/patches/selinux-memfd-class.pl" "${KSRC}"

# pahole 1.24 (Debian bookworm) hits a hardcoded 4096 per-CPU variable limit on
# Linux 6.12 full Android configs and omits .BTF; skip encoding per-CPU VARs so
# struct/function BTF generation succeeds cleanly.
if [ -f scripts/Makefile.btf ] && pahole --version | grep -q '^v1\.24'; then
    if ! grep -q '^pahole-flags-y := --skip_encoding_btf_vars' scripts/Makefile.btf; then
        echo "==> adding --skip_encoding_btf_vars for pahole 1.24"
        perl -pi -e 's/^pahole-flags-y :=/pahole-flags-y := --skip_encoding_btf_vars/' scripts/Makefile.btf
        grep -q '^pahole-flags-y := --skip_encoding_btf_vars' scripts/Makefile.btf
    fi
fi

# ---------------------------------------------------------------------------
# 2. Configure: Android base config adapted to the REMU platform.
# ---------------------------------------------------------------------------
echo "==> configuring Android kernel for REMU"
cp "${ANDROID_DIR}/kernel-base.config" .config

cfg() { scripts/config --file .config "$@"; }

cfg \
    -d CMDLINE_BOOL \
    -d CMDLINE_OVERRIDE \
    -d EFI \
    -d EFI_STUB \
    -d PCI \
    -e DEBUG_INFO \
    -e DEBUG_INFO_BTF \
    -d DEBUG_INFO_BTF_MODULES \
    -d DEBUG_INFO_DWARF4 \
    -e DEBUG_INFO_DWARF5 \
    -d DEBUG_INFO_COMPRESSED_ZSTD \
    -d DEBUG_INFO_REDUCED \
    -d GDB_SCRIPTS \
    -d KUNIT \
    -d KUNIT_TEST \
    -e KERNEL_GZIP \
    -d KERNEL_LZ4 \
    -e VIRTIO_MMIO \
    -e VIRTIO_MMIO_CMDLINE_DEVICES \
    -e VIRTIO_BLK \
    -e DRM_VIRTIO_GPU \
    -e DRM_VIRTIO_GPU_KMS \
    -e DMABUF_HEAPS \
    -e DMABUF_HEAPS_SYSTEM \
    -e DM_DEFAULT_KEY \
    -d VIRTIO_PCI \
    -e VIRTIO_NET \
    -e VIRTIO_CONSOLE \
    -e VIRTIO_VSOCKETS \
    -e INPUT -e INPUT_EVDEV -e VIRTIO_INPUT \
    -e SND_VIRTIO \
    -e VSOCKETS \
    -e VSOCKETS_LOOPBACK \
    -d VHOST_VSOCK \
    -e SERIAL_8250_CONSOLE \
    -e DEVTMPFS \
    -e DEVTMPFS_MOUNT \
    -e TMPFS_XATTR \
    -e SECURITY_SELINUX \
    -e ANDROID_BINDERFS \
    -e EFI_PARTITION \
    -e BOOT_CONFIG

make olddefconfig

# ---------------------------------------------------------------------------
# 3. Guard rails: the options Android userspace needs must be present.
# ---------------------------------------------------------------------------
echo "==> checking required options"
missing=0
for opt in \
    X86_64 ACPI ACPI_TABLE_UPGRADE SMP PRINTK TTY SERIAL_8250 \
    SERIAL_8250_CONSOLE DEVTMPFS DEVTMPFS_MOUNT BLK_DEV_INITRD TMPFS \
    TMPFS_XATTR PROC_FS SYSFS BLOCK VIRTIO VIRTIO_MMIO VIRTIO_BLK \
    DRM DRM_VIRTIO_GPU DRM_VIRTIO_GPU_KMS VIRTIO_DMA_SHARED_BUFFER \
    DMABUF_HEAPS DMABUF_HEAPS_SYSTEM INPUT INPUT_EVDEV VIRTIO_INPUT SND_VIRTIO VIRTIO_VSOCKETS \
    VIRTIO_NET \
    EXT4_FS EROFS_FS F2FS_FS DM_VERITY DM_CRYPT DM_DEFAULT_KEY \
    SECURITY SECURITY_SELINUX ANDROID_BINDER_IPC ANDROID_BINDERFS \
    BOOT_CONFIG EFI_PARTITION FUSE_FS CGROUPS BPF_SYSCALL DEBUG_INFO_BTF SECCOMP \
    NAMESPACES NET NETFILTER INET UNIX
do
    if ! grep -q "^CONFIG_${opt}=y$" .config; then
        echo "ERROR: required CONFIG_${opt} is not enabled" >&2
        missing=1
    fi
done
[ "${missing}" -eq 0 ] || exit 1

if grep -q '^CONFIG_PCI=y$' .config; then
    echo "ERROR: CONFIG_PCI must stay disabled (REMU has no PCI host bridge)" >&2
    exit 1
fi

echo "==> kernel release: $(make -s kernelrelease)"

# ---------------------------------------------------------------------------
# 4. Build.
# ---------------------------------------------------------------------------
echo "==> building bzImage with ${JOBS} job(s)"
make -j"${JOBS}" bzImage

install -m 0644 arch/x86/boot/bzImage "${ARTIFACTS_DIR}/bzImage"
install -m 0644 .config "${ANDROID_DIR}/kernel.config"

echo "==> artifacts"
ls -l "${ARTIFACTS_DIR}/bzImage"
sha256sum "${ARTIFACTS_DIR}/bzImage"
