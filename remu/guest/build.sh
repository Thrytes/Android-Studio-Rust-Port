#!/usr/bin/env bash
#
# Build a minimal x86-64 Linux kernel (bzImage) + initramfs for the Rust
# emulator guest. Runs inside the Debian bookworm container from
# guest/Dockerfile, with the rust-emulator directory bind-mounted at /work.
#
# Usage (from rust-emulator/):
#   docker build -t remu-guest-builder guest
#   docker run --rm -v "D:\codes\rust-studio\rust-emulator:/work" -w /work \
#       remu-guest-builder bash guest/build.sh
#
# Outputs (local, git-ignored):
#   guest/artifacts/bzImage
#   guest/artifacts/initramfs.cpio.gz
#   guest/kernel.config
set -euo pipefail

# ---------------------------------------------------------------------------
# Pinned kernel: latest 6.12.y LTS listed at
# https://cdn.kernel.org/pub/linux/kernel/v6.x/ when this file was written
# (directory listing checked 2026-12-21). sha256 from the same site's
# sha256sums.asc.
# ---------------------------------------------------------------------------
KVER="6.12.123"
KTARBALL="linux-${KVER}.tar.xz"
KSHA256="392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5"
KURL="https://cdn.kernel.org/pub/linux/kernel/v6.x/${KTARBALL}"

GUEST_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CACHE_DIR="${GUEST_DIR}/cache"
ARTIFACTS_DIR="${GUEST_DIR}/artifacts"
BUILD_DIR="/build"
KSRC="${BUILD_DIR}/linux-${KVER}"
JOBS="$(nproc)"

export ARCH=x86_64
export LC_ALL=C

# Fixed build identity so the kernel image does not embed the build date,
# user or container hostname.
export KBUILD_BUILD_USER=remu
export KBUILD_BUILD_HOST=guest
export KBUILD_BUILD_TIMESTAMP="2026-01-01 00:00:00 UTC"

mkdir -p "${CACHE_DIR}" "${ARTIFACTS_DIR}"

# ---------------------------------------------------------------------------
# 1. Download (cached on the bind mount) and verify the kernel tarball.
# ---------------------------------------------------------------------------
if [ ! -f "${CACHE_DIR}/${KTARBALL}" ]; then
    echo "==> downloading ${KURL}"
    curl -fL --retry 3 -o "${CACHE_DIR}/${KTARBALL}.part" "${KURL}"
    mv "${CACHE_DIR}/${KTARBALL}.part" "${CACHE_DIR}/${KTARBALL}"
else
    echo "==> using cached ${CACHE_DIR}/${KTARBALL}"
fi

echo "==> verifying sha256 of ${KTARBALL}"
echo "${KSHA256}  ${CACHE_DIR}/${KTARBALL}" | sha256sum -c -

# ---------------------------------------------------------------------------
# 2. Extract into the container filesystem (fast), not into the bind mount.
# ---------------------------------------------------------------------------
rm -rf "${KSRC}"
mkdir -p "${BUILD_DIR}"
tar -C "${BUILD_DIR}" -xf "${CACHE_DIR}/${KTARBALL}"
cd "${KSRC}"

# ---------------------------------------------------------------------------
# 3. Configure a minimal x86-64 guest kernel.
#
# Start from tinyconfig (allnoconfig + size opts), enable only what the
# virtual platform needs, then let olddefconfig resolve dependencies. A few
# passes handle options that only become visible once a dependency is on.
# ---------------------------------------------------------------------------
echo "==> configuring minimal x86-64 kernel"

enabled() {
    scripts/config --file .config "$@"
}

set_minimal_config() {
    enabled \
        -e PRINTK \
        -e TTY \
        -e MULTIUSER \
        -e BINFMT_ELF \
        -e BLK_DEV_INITRD \
        -e RD_GZIP \
        -e PROC_FS \
        -e SYSFS \
        -e SHMEM \
        -e TMPFS \
        -e DEVTMPFS \
        -e SERIAL_8250 \
        -e SERIAL_8250_CONSOLE \
        --set-val SERIAL_8250_NR_UARTS 4 \
        --set-val SERIAL_8250_RUNTIME_UARTS 4 \
        -e EARLY_PRINTK \
        -e X86_IOPL_IOPERM \
        -e X86_TSC \
        -e BLOCK \
        -e VIRTIO_MENU \
        -e VIRTIO_MMIO \
        -e VIRTIO_MMIO_CMDLINE_DEVICES \
        -e VIRTIO_BLK \
        -e EXT4_FS \
        -e DRM \
        -e DRM_VIRTIO_GPU \
        -e FB \
        -e DRM_FBDEV_EMULATION

    # Everything the guest must not carry.
    enabled \
        -d MODULES \
        -d SMP \
        -e ACPI \
        -d PCI \
        -d VT \
        -d VGA_CONSOLE \
        -d NET \
        -d USB \
        -d USB_SUPPORT \
        -d INPUT \
        -d EFI \
        -d EFI_STUB \
        -d RANDOMIZE_BASE \
        -d RELOCATABLE \
        -d HYPERVISOR_GUEST \
        -d KVM \
        -d KVM_GUEST \
        -d PARAVIRT \
        -d X86_X2APIC \
        -d X86_IO_APIC \
        -d X86_LOCAL_APIC \
        -d HPET_TIMER \
        -d MMC \
        -d SCSI \
        -d MTD
}

make tinyconfig
for _pass in 1 2 3; do
    set_minimal_config
    make olddefconfig
done

# 64-bit build is non-negotiable (ARCH=x86_64 makes kconfig default to it).
if ! grep -q '^CONFIG_64BIT=y$' .config; then
    echo "ERROR: kernel is not configured for 64-bit" >&2
    exit 1
fi

# Required options.
missing=0
for opt in \
    X86_64 PRINTK TTY MULTIUSER BINFMT_ELF BLK_DEV_INITRD RD_GZIP \
    PROC_FS SYSFS SHMEM TMPFS DEVTMPFS SERIAL_8250 SERIAL_8250_CONSOLE \
    EARLY_PRINTK X86_IOPL_IOPERM DRM DRM_VIRTIO_GPU
do
    if ! grep -q "^CONFIG_${opt}=y$" .config; then
        echo "ERROR: required CONFIG_${opt} is not enabled" >&2
        missing=1
    fi
done
[ "${missing}" -eq 0 ] || exit 1

# Forbidden options (must not be enabled).
for opt in \
    MODULES SMP PCI VT VGA_CONSOLE NET USB_SUPPORT INPUT EFI \
    EFI_STUB RANDOMIZE_BASE RELOCATABLE HYPERVISOR_GUEST KVM_GUEST PARAVIRT
do
    if grep -q "^CONFIG_${opt}=y$" .config; then
        echo "ERROR: CONFIG_${opt} must be disabled" >&2
        exit 1
    fi
done

# Report options the x86_64 kconfig may force on despite -d.
for opt in X86_LOCAL_APIC X86_IO_APIC; do
    if grep -q "^CONFIG_${opt}=y$" .config; then
        echo "NOTE: CONFIG_${opt}=y was forced by x86_64 kconfig"
    fi
done

echo "==> kernel release: $(make -s kernelrelease)"

echo "==> relevant kernel config"
for opt in \
    64BIT X86_64 SMP ACPI PCI VT VGA_CONSOLE NET USB_SUPPORT INPUT \
    EFI RANDOMIZE_BASE RELOCATABLE HYPERVISOR_GUEST KVM_GUEST PARAVIRT \
    X86_LOCAL_APIC X86_IO_APIC X86_X2APIC HPET_TIMER PIT X86_PIT \
    SERIAL_8250 SERIAL_8250_CONSOLE SERIAL_CORE SERIAL_CORE_CONSOLE \
    SERIAL_EARLYCON EARLY_PRINTK X86_IOPL_IOPERM X86_TSC \
    BLK_DEV_INITRD RD_GZIP BINFMT_ELF DEVTMPFS SHMEM TMPFS PROC_FS SYSFS \
    MULTIUSER PRINTK
do
    grep -E "^(CONFIG_${opt}=|# CONFIG_${opt} is not set)" .config \
        || echo "CONFIG_${opt}: absent"
done

# ---------------------------------------------------------------------------
# 4. Build the kernel.
# ---------------------------------------------------------------------------
echo "==> building bzImage with ${JOBS} job(s)"
make -j"${JOBS}" bzImage

install -m 0644 arch/x86/boot/bzImage "${ARTIFACTS_DIR}/bzImage"
install -m 0644 .config "${GUEST_DIR}/kernel.config"

# ---------------------------------------------------------------------------
# 5. Build the static init and package the newc cpio.gz initramfs.
# ---------------------------------------------------------------------------
echo "==> building init and initramfs"
KHEADERS="${BUILD_DIR}/kheaders"
rm -rf "${KHEADERS}"
mkdir -p "${KHEADERS}/include/drm"
# Copy DRM UAPI headers directly (the minimal container has no rsync for headers_install).
cp include/uapi/drm/drm.h include/uapi/drm/drm_mode.h include/uapi/drm/drm_fourcc.h \
    "${KHEADERS}/include/drm/"
gcc -static -Os -Wall -Wextra -I"${KHEADERS}/include" -DREMU_HAS_DRM \
    -o "${BUILD_DIR}/init" "${GUEST_DIR}/init/init.c"

INITRD_ROOT="${BUILD_DIR}/initramfs"
rm -rf "${INITRD_ROOT}"
mkdir -p \
    "${INITRD_ROOT}/dev" \
    "${INITRD_ROOT}/proc" \
    "${INITRD_ROOT}/sys" \
    "${INITRD_ROOT}/tmp"
install -m 0755 "${BUILD_DIR}/init" "${INITRD_ROOT}/init"
mknod "${INITRD_ROOT}/dev/console" c 5 1
mknod "${INITRD_ROOT}/dev/null" c 1 3

# Normalise timestamps so the archive does not depend on the build date
# (gzip from a pipe stores no mtime/name, so identical input -> identical
# output).
find "${INITRD_ROOT}" -exec touch -h -t 202601010000 {} +

(cd "${INITRD_ROOT}" && find . | cpio -o -H newc | gzip -9) \
    > "${ARTIFACTS_DIR}/initramfs.cpio.gz"

# ---------------------------------------------------------------------------
# 5b. Build the test disk image: a small ext4 filesystem with a known file.
# ---------------------------------------------------------------------------
echo "==> building test disk image"
DISK_ROOT="${BUILD_DIR}/disk-root"
rm -rf "${DISK_ROOT}"
mkdir -p "${DISK_ROOT}"
printf 'REMU-DISK-V1\n' > "${DISK_ROOT}/hello.txt"
find "${DISK_ROOT}" -exec touch -h -t 202601010000 {} +
rm -f "${ARTIFACTS_DIR}/disk.img"
truncate -s 8M "${ARTIFACTS_DIR}/disk.img"
mke2fs -q -t ext4 -F -L remudisk \
    -U 00000000-0000-4000-8000-000000000001 \
    -E root_owner=0:0 \
    -d "${DISK_ROOT}" "${ARTIFACTS_DIR}/disk.img"

# ---------------------------------------------------------------------------
# 6. Summarise.
# ---------------------------------------------------------------------------
echo "==> artifacts"
ls -l "${ARTIFACTS_DIR}/bzImage" "${ARTIFACTS_DIR}/initramfs.cpio.gz" "${ARTIFACTS_DIR}/disk.img"
sha256sum "${ARTIFACTS_DIR}/bzImage" "${ARTIFACTS_DIR}/initramfs.cpio.gz" "${ARTIFACTS_DIR}/disk.img"
