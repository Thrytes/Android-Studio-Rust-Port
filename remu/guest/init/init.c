/*
 * Minimal PID 1 for the Rust emulator guest.
 *
 * Always prints the deterministic boot marker and asks the emulator to shut
 * down by writing to I/O port 0xF4. When the kernel command line selects a
 * disk test (remu.test=write|persist|ro) and a virtio disk is present, it also
 * exercises the virtual block device:
 *
 *   write   - mount /dev/vda rw, verify hello.txt, create written.txt, sync, umount
 *   persist - mount /dev/vda rw, verify written.txt from an earlier session
 *   ro      - mount /dev/vda read-only and verify a write fails with EROFS
 *
 * The exit code written to port 0xF4 is 0 on success and 1 on failure, and the
 * serial console gets structured REMU_DISK_* markers.
 *
 * Build: gcc -static -Os -o init init.c
 * License: MIT, like the rest of this project.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef REMU_HAS_DRM
#ifndef __user
#define __user
#endif
#include <drm/drm.h>
#include <drm/drm_fourcc.h>
#include <drm/drm_mode.h>
#ifndef DRM_PLANE_TYPE_PRIMARY
#define DRM_PLANE_TYPE_PRIMARY 1
#endif
#endif
#include <dirent.h>
#include <sys/io.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <termios.h>
#include <unistd.h>

#define MARKER "REMU_BOOT_OK\n"
#define SHUTDOWN_PORT 0xF4

#define DISK_DEV "/dev/vda"
#define DISK_MNT "/mnt"
#define HELLO_PATH DISK_MNT "/hello.txt"
#define WRITTEN_PATH DISK_MNT "/written.txt"
#define HELLO_CONTENT "REMU-DISK-V1\n"
#define WRITTEN_CONTENT "REMU-DISK-WRITTEN-V1\n"

static int console_fd = STDOUT_FILENO;

/* Write the whole buffer, retrying on short writes and EINTR. */
static void write_all(int fd, const char *buf, size_t len)
{
    while (len > 0) {
        ssize_t n = write(fd, buf, len);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return;
        }
        buf += n;
        len -= (size_t)n;
    }
}

static void message(const char *text)
{
    write_all(console_fd, text, strlen(text));
}

/* outb value, port - the emulator watches port 0xF4 for shutdown. */
static void outb_port(unsigned short port, unsigned char value)
{
    __asm__ volatile("outb %0, %1" : : "a"(value), "Nd"(port));
}

/* Returns the value of remu.test= from /proc/cmdline, or NULL. */
static const char *test_mode(char *buffer, size_t capacity)
{
    int fd = open("/proc/cmdline", O_RDONLY);
    if (fd < 0)
        return NULL;
    ssize_t n = read(fd, buffer, capacity - 1);
    close(fd);
    if (n <= 0)
        return NULL;
    buffer[n] = 0;

    const char *key = "remu.test=";
    char *value = strstr(buffer, key);
    if (!value)
        return NULL;
    value += strlen(key);
    for (char *p = value; *p; p++) {
        if (*p == ' ' || *p == '\n' || *p == '\t') {
            *p = 0;
            break;
        }
    }
    return value;
}

/* Reads a file and compares it with the expected content (0 = match). */
static int read_expect(const char *path, const char *expected, char *out, size_t capacity)
{
    int fd = open(path, O_RDONLY);
    if (fd < 0)
        return -1;
    ssize_t n = read(fd, out, capacity - 1);
    close(fd);
    if (n < 0)
        return -1;
    out[n] = 0;
    return strcmp(out, expected) == 0 ? 0 : -2;
}

static int write_file(const char *path, const char *content)
{
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0)
        return -1;
    write_all(fd, content, strlen(content));
    if (fsync(fd) != 0) {
        close(fd);
        return -1;
    }
    return close(fd);
}

static void fail(const char *stage, int error)
{
    char text[96];
    snprintf(text, sizeof(text), "REMU_DISK_FAIL:%s:%d\n", stage, error);
    message(text);
}

/* Runs the requested disk test; returns 0 on success. */
/* ------------------------------------------------------------------------- */
/* virtio-gpu test: framebuffer through the DRM fbdev emulation.              */
/* ------------------------------------------------------------------------- */

#define FB_DEV "/dev/fb0"
#define FBIOGET_VSCREENINFO 0x4600
#define FBIOPUT_VSCREENINFO 0x4601
#define FBIOGET_FSCREENINFO 0x4602
#define FB_ACTIVATE_NOW 0

struct fb_bitfield {
    unsigned int offset;
    unsigned int length;
    unsigned int msb_right;
};

struct fb_var_screeninfo {
    unsigned int xres, yres, xres_virtual, yres_virtual, xoffset, yoffset;
    unsigned int bits_per_pixel, grayscale;
    struct fb_bitfield red, green, blue, transp;
    unsigned int nonstd, activate, height, width, accel_flags;
    unsigned int pixclock, left_margin, right_margin, upper_margin, lower_margin;
    unsigned int hsync_len, vsync_len, sync, vmode, rotate, colorspace;
    unsigned int reserved[4];
};

struct fb_fix_screeninfo {
    char id[16];
    unsigned long smem_start;
    unsigned int smem_len, type, type_aux, visual;
    unsigned short xpanstep, ypanstep, ywrapstep;
    unsigned int line_length;
    unsigned long mmio_start;
    unsigned int mmio_len, accel;
    unsigned short capabilities;
    unsigned short reserved[2];
};

static void gpu_line(const char *fmt, unsigned a, unsigned b, unsigned c)
{
    char line[128];
    int length = snprintf(line, sizeof(line), fmt, a, b, c);
    if (length > 0)
        write_all(console_fd, line, (size_t)length);
}

static void dump_text(const char *label, const char *path)
{
    char buffer[512];
    int fd = open(path, O_RDONLY);
    int count;

    if (fd < 0) {
        dprintf(console_fd, "REMU_GPU_%s open_failed %d\n", label, errno);
        return;
    }
    count = read(fd, buffer, sizeof(buffer) - 1);
    close(fd);
    if (count < 0)
        count = 0;
    buffer[count] = 0;
    dprintf(console_fd, "REMU_GPU_%s [%s]\n", label, buffer);
}

static void dump_drm(void)
{
    DIR *dir = opendir("/sys/class/drm");
    struct dirent *entry;

    if (!dir) {
        dprintf(console_fd, "REMU_GPU_DRM opendir_failed %d\n", errno);
        return;
    }
    while ((entry = readdir(dir)) != NULL) {
        char path[256];

        if (entry->d_name[0] == '.')
            continue;
        dprintf(console_fd, "REMU_GPU_DRM entry %s\n", entry->d_name);
        snprintf(path, sizeof(path), "/sys/class/drm/%s/status", entry->d_name);
        dump_text("STATUS", path);
        snprintf(path, sizeof(path), "/sys/class/drm/%s/modes", entry->d_name);
        dump_text("MODES", path);
    }
    closedir(dir);
}

/* Write the whole buffer at offset, retrying on short writes and EINTR. */
static int pwrite_all(int fd, const void *buf, size_t len, off_t offset)
{
    const unsigned char *p = buf;

    while (len > 0) {
        ssize_t n = pwrite(fd, p, len, offset);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return -1;
        }
        if (n == 0)
            return -1;
        p += n;
        offset += n;
        len -= (size_t)n;
    }
    return 0;
}

/* Opening and closing the DRM card node makes the kernel restore the fbdev
 * mode.  Without fbcon nothing else commits the initial CRTC mode set. */
static int drm_restore_fbdev(void)
{
    int fd = open("/dev/dri/card0", O_RDWR);

    if (fd < 0)
        return -errno;
    close(fd);
    return 0;
}

static int gpu_test(void)
{
    static struct fb_fix_screeninfo fix;
    static struct fb_var_screeninfo var;
    unsigned char *map;
    size_t length;
    unsigned bytes_per_pixel;
    int fd, drm_ret;

    dump_drm();
    fd = open(FB_DEV, O_RDWR);
    if (fd < 0) {
        fail("gpu_open", errno);
        return 1;
    }
    if (ioctl(fd, FBIOGET_FSCREENINFO, &fix) != 0 ||
        ioctl(fd, FBIOGET_VSCREENINFO, &var) != 0) {
        fail("gpu_info", errno);
        close(fd);
        return 1;
    }
    gpu_line("REMU_GPU_INFO %ux%u bpp=%u\n", var.xres, var.yres, var.bits_per_pixel);
    gpu_line("REMU_GPU_PITCH %u %u %u\n", fix.line_length, fix.smem_len, 0);
    if (var.bits_per_pixel < 16) {
        fail("gpu_bpp", 0);
        close(fd);
        return 1;
    }
    /* Generic fbdev has no fbcon to run the first modeset. Setting the
     * current mode explicitly lets KMS enable the CRTC and the scanout. */
    var.activate = FB_ACTIVATE_NOW;
    if (ioctl(fd, FBIOPUT_VSCREENINFO, &var) != 0) {
        fail("gpu_modeset", errno);
        close(fd);
        return 1;
    }
    gpu_line("REMU_GPU_MODESET %ux%u %u\n", var.xres, var.yres, var.bits_per_pixel);
    drm_ret = drm_restore_fbdev();
    gpu_line("REMU_GPU_KMS %u %u %u\n", (unsigned)drm_ret, 0, 0);
    if (drm_ret != 0) {
        fail("gpu_kms", (unsigned)(-drm_ret));
        close(fd);
        return 1;
    }
    bytes_per_pixel = var.bits_per_pixel / 8;
    length = fix.smem_len ? fix.smem_len : (size_t)fix.line_length * var.yres;
    map = mmap(NULL, length, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (map == MAP_FAILED) {
        fail("gpu_mmap", errno);
        close(fd);
        return 1;
    }
    for (int pass = 0; pass < 2; pass++) {
        for (unsigned y = 0; y < var.yres; y++) {
            for (unsigned x = 0; x < var.xres; x++) {
                unsigned char *pixel = map + (size_t)y * fix.line_length + (size_t)x * bytes_per_pixel;
                /* BGRA: blue = x, green = pass marker, red = y, alpha = 255. */
                pixel[0] = (unsigned char)(x & 0xff);
                pixel[1] = pass ? 0xff : 0x00;
                pixel[2] = (unsigned char)(y & 0xff);
                pixel[3] = 0xff;
            }
        }
        if (msync(map, length, MS_SYNC) != 0) {
            fail("gpu_msync", errno);
            munmap(map, length);
            close(fd);
            return 1;
        }
        gpu_line("REMU_GPU_WRITE pass=%u %u %u\n", (unsigned)pass, 0, 0);
        /* A full write through the framebuffer file descriptor tells the DRM
         * fbdev helper that the whole range is dirty. Mapped writes alone use
         * deferred I/O and do not schedule damage before shutdown. */
        if (pwrite_all(fd, map, length, 0) != 0) {
            fail("gpu_commit", errno);
            munmap(map, length);
            close(fd);
            return 1;
        }
        gpu_line("REMU_GPU_COMMIT pass=%u %u %u\n", (unsigned)pass, (unsigned)length, 0);
        sleep(1);
    }
    munmap(map, length);
    close(fd);
    message("REMU_GPU_DONE\n");
    return 0;
}

/* ------------------------------------------------------------------------- */
/* Direct DRM/KMS atomic multi-buffer test (no fbdev).                       */
/* ------------------------------------------------------------------------- */

#ifdef REMU_HAS_DRM

struct drm_dumb_fb {
    uint32_t handle;
    uint32_t fb_id;
    uint32_t width;
    uint32_t height;
    uint32_t pitch;
    uint32_t format;
    uint64_t size;
    unsigned char *map;
};

static int drm_ioctl_retry(int fd, unsigned long req, void *arg)
{
    int ret;
    do {
        ret = ioctl(fd, req, arg);
    } while (ret != 0 && (errno == EINTR || errno == EAGAIN));
    return ret;
}

static uint32_t drm_find_prop(int fd, uint32_t obj_id, uint32_t obj_type, const char *name,
                              uint64_t *out_value)
{
    struct drm_mode_obj_get_properties getp;
    uint32_t props[64];
    uint64_t vals[64];

    memset(&getp, 0, sizeof(getp));
    getp.obj_id = obj_id;
    getp.obj_type = obj_type;
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_OBJ_GETPROPERTIES, &getp) != 0)
        return 0;
    if (getp.count_props > 64)
        getp.count_props = 64;
    getp.props_ptr = (uint64_t)(uintptr_t)props;
    getp.prop_values_ptr = (uint64_t)(uintptr_t)vals;
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_OBJ_GETPROPERTIES, &getp) != 0)
        return 0;
    for (uint32_t i = 0; i < getp.count_props; i++) {
        struct drm_mode_get_property p;
        memset(&p, 0, sizeof(p));
        p.prop_id = props[i];
        if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_GETPROPERTY, &p) == 0 &&
            strcmp(p.name, name) == 0) {
            if (out_value)
                *out_value = vals[i];
            return p.prop_id;
        }
    }
    return 0;
}

static int drm_create_fb(int fd, uint32_t width, uint32_t height, uint32_t format,
                         struct drm_dumb_fb *fb)
{
    struct drm_mode_create_dumb creq;
    struct drm_mode_map_dumb mreq;
    struct drm_mode_fb_cmd2 fbreq;

    memset(fb, 0, sizeof(*fb));
    memset(&creq, 0, sizeof(creq));
    creq.width = width;
    creq.height = height;
    creq.bpp = 32;
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_CREATE_DUMB, &creq) != 0)
        return -errno;

    memset(&mreq, 0, sizeof(mreq));
    mreq.handle = creq.handle;
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_MAP_DUMB, &mreq) != 0) {
        int err = -errno;
        struct drm_mode_destroy_dumb dreq = { .handle = creq.handle };
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &dreq);
        return err;
    }

    unsigned char *map = mmap(NULL, (size_t)creq.size, PROT_READ | PROT_WRITE,
                              MAP_SHARED, fd, (off_t)mreq.offset);
    if (map == MAP_FAILED) {
        int err = -errno;
        struct drm_mode_destroy_dumb dreq = { .handle = creq.handle };
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &dreq);
        return err;
    }

    memset(&fbreq, 0, sizeof(fbreq));
    fbreq.width = width;
    fbreq.height = height;
    fbreq.pixel_format = format;
    fbreq.handles[0] = creq.handle;
    fbreq.pitches[0] = creq.pitch;
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_ADDFB2, &fbreq) != 0) {
        int err = -errno;
        munmap(map, (size_t)creq.size);
        struct drm_mode_destroy_dumb dreq = { .handle = creq.handle };
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &dreq);
        return err;
    }

    fb->handle = creq.handle;
    fb->fb_id = fbreq.fb_id;
    fb->width = width;
    fb->height = height;
    fb->pitch = creq.pitch;
    fb->format = format;
    fb->size = creq.size;
    fb->map = map;
    return 0;
}

static void drm_destroy_fb(int fd, struct drm_dumb_fb *fb)
{
    if (fb->fb_id) {
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_RMFB, &fb->fb_id);
        fb->fb_id = 0;
    }
    if (fb->map && fb->size) {
        munmap(fb->map, (size_t)fb->size);
        fb->map = NULL;
    }
    if (fb->handle) {
        struct drm_mode_destroy_dumb dreq = { .handle = fb->handle };
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &dreq);
        fb->handle = 0;
    }
}

static void drm_fill_rect(struct drm_dumb_fb *fb, unsigned x0, unsigned y0,
                          unsigned w, unsigned h, unsigned char b0,
                          unsigned char b1, unsigned char b2, unsigned char b3)
{
    for (unsigned y = y0; y < y0 + h; y++) {
        unsigned char *row = fb->map + (size_t)y * fb->pitch + (size_t)x0 * 4;
        for (unsigned x = 0; x < w; x++) {
            row[x * 4 + 0] = b0;
            row[x * 4 + 1] = b1;
            row[x * 4 + 2] = b2;
            row[x * 4 + 3] = b3;
        }
    }
}

static void drm_fill_gradient(struct drm_dumb_fb *fb, uint32_t format)
{
    for (unsigned y = 0; y < fb->height; y++) {
        unsigned char *row = fb->map + (size_t)y * fb->pitch;
        for (unsigned x = 0; x < fb->width; x++) {
            if (format == DRM_FORMAT_ABGR8888) {
                /* Memory [R, G, B, A]: R=x, G=y, B=0xAA, A=0xFF. */
                row[x * 4 + 0] = (unsigned char)(x & 0xff);
                row[x * 4 + 1] = (unsigned char)(y & 0xff);
                row[x * 4 + 2] = 0xAA;
                row[x * 4 + 3] = 0xFF;
            } else {
                /* Memory [B, G, R, X]: B=0xAA, G=y, R=x, X=0x00 (host forces FF). */
                row[x * 4 + 0] = 0xAA;
                row[x * 4 + 1] = (unsigned char)(y & 0xff);
                row[x * 4 + 2] = (unsigned char)(x & 0xff);
                row[x * 4 + 3] = 0x00;
            }
        }
    }
}

static int drm_atomic_commit(int fd, uint32_t flags,
                             const uint32_t *objs, const uint32_t *counts,
                             uint32_t count_objs,
                             const uint32_t *props, const uint64_t *values)
{
    struct drm_mode_atomic req;
    memset(&req, 0, sizeof(req));
    req.flags = flags;
    req.objs_ptr = (uint64_t)(uintptr_t)objs;
    req.count_props_ptr = (uint64_t)(uintptr_t)counts;
    req.count_objs = count_objs;
    req.props_ptr = (uint64_t)(uintptr_t)props;
    req.prop_values_ptr = (uint64_t)(uintptr_t)values;
    return drm_ioctl_retry(fd, DRM_IOCTL_MODE_ATOMIC, &req) == 0 ? 0 : -errno;
}

static int drm_test(void)
{
    int fd = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    if (fd < 0) {
        fail("drm_open", errno);
        return 1;
    }

    struct drm_set_client_cap cap = { .capability = DRM_CLIENT_CAP_UNIVERSAL_PLANES, .value = 1 };
    if (drm_ioctl_retry(fd, DRM_IOCTL_SET_CLIENT_CAP, &cap) != 0) {
        fail("drm_cap_planes", errno);
        close(fd);
        return 1;
    }
    cap.capability = DRM_CLIENT_CAP_ATOMIC;
    cap.value = 1;
    if (drm_ioctl_retry(fd, DRM_IOCTL_SET_CLIENT_CAP, &cap) != 0) {
        fail("drm_cap_atomic", errno);
        close(fd);
        return 1;
    }

    struct drm_mode_card_res res;
    uint32_t conn_ids[16], crtc_ids[16], enc_ids[16], fb_ids[16];
    memset(&res, 0, sizeof(res));
    res.connector_id_ptr = (uint64_t)(uintptr_t)conn_ids;
    res.count_connectors = 16;
    res.crtc_id_ptr = (uint64_t)(uintptr_t)crtc_ids;
    res.count_crtcs = 16;
    res.encoder_id_ptr = (uint64_t)(uintptr_t)enc_ids;
    res.count_encoders = 16;
    res.fb_id_ptr = (uint64_t)(uintptr_t)fb_ids;
    res.count_fbs = 16;
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_GETRESOURCES, &res) != 0 ||
        res.count_connectors == 0 || res.count_crtcs == 0) {
        fail("drm_res", errno);
        close(fd);
        return 1;
    }

    uint32_t conn_id = 0;
    struct drm_mode_modeinfo mode;
    memset(&mode, 0, sizeof(mode));
    for (uint32_t i = 0; i < res.count_connectors; i++) {
        struct drm_mode_get_connector conn;
        struct drm_mode_modeinfo modes[64];
        uint32_t encs[16], cprops[32];
        uint64_t cvals[32];
        memset(&conn, 0, sizeof(conn));
        memset(modes, 0, sizeof(modes));
        conn.connector_id = conn_ids[i];
        /* Pass 1: count_modes == 0 probes/populates the connector's mode list. */
        if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_GETCONNECTOR, &conn) != 0)
            continue;
        if (conn.connection != 1 || conn.count_modes == 0)
            continue;
        if (conn.count_modes > 64) {
            fail("drm_too_many_modes", (int)conn.count_modes);
            continue;
        }
        if (conn.count_encoders > 16)
            conn.count_encoders = 16;
        if (conn.count_props > 32)
            conn.count_props = 32;
        conn.modes_ptr = (uint64_t)(uintptr_t)modes;
        conn.encoders_ptr = (uint64_t)(uintptr_t)encs;
        conn.props_ptr = (uint64_t)(uintptr_t)cprops;
        conn.prop_values_ptr = (uint64_t)(uintptr_t)cvals;
        if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_GETCONNECTOR, &conn) == 0 &&
            conn.connection == 1 && conn.count_modes > 0) {
            /* Pick the preferred 1024x768 mode (fallback to modes[0]). */
            uint32_t pick = 0;
            for (uint32_t m = 0; m < conn.count_modes && m < 64; m++) {
                if (modes[m].hdisplay == 1024 && modes[m].vdisplay == 768) {
                    pick = m;
                    break;
                }
            }
            if (modes[pick].hdisplay > 0) {
                conn_id = conn.connector_id;
                mode = modes[pick];
                break;
            }
        }
    }
    if (!conn_id) {
        fail("drm_no_conn", ENODEV);
        close(fd);
        return 1;
    }

    uint32_t crtc_id = crtc_ids[0];
    uint32_t plane_ids[16];
    struct drm_mode_get_plane_res pres;
    memset(&pres, 0, sizeof(pres));
    pres.plane_id_ptr = (uint64_t)(uintptr_t)plane_ids;
    pres.count_planes = 16;
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_GETPLANERESOURCES, &pres) != 0 ||
        pres.count_planes == 0) {
        fail("drm_planes", errno);
        close(fd);
        return 1;
    }

    uint32_t plane_id = 0;
    uint32_t fb_b_format = DRM_FORMAT_XRGB8888;
    for (uint32_t i = 0; i < pres.count_planes; i++) {
        uint64_t ptype = 0;
        if (!drm_find_prop(fd, plane_ids[i], DRM_MODE_OBJECT_PLANE, "type", &ptype))
            continue;
        if (ptype != DRM_PLANE_TYPE_PRIMARY)
            continue;
        struct drm_mode_get_plane pl;
        uint32_t fmts[32];
        memset(&pl, 0, sizeof(pl));
        pl.plane_id = plane_ids[i];
        pl.format_type_ptr = (uint64_t)(uintptr_t)fmts;
        pl.count_format_types = 32;
        if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_GETPLANE, &pl) == 0) {
            plane_id = plane_ids[i];
            dprintf(console_fd, "REMU_DRM_FORMATS count=%u", pl.count_format_types);
            for (uint32_t f = 0; f < pl.count_format_types && f < 32; f++) {
                dprintf(console_fd, " %c%c%c%c",
                        (int)(fmts[f] & 0xff), (int)((fmts[f] >> 8) & 0xff),
                        (int)((fmts[f] >> 16) & 0xff), (int)((fmts[f] >> 24) & 0xff));
                if (fmts[f] == DRM_FORMAT_ABGR8888)
                    fb_b_format = DRM_FORMAT_ABGR8888;
            }
            dprintf(console_fd, "\n");
            break;
        }
    }
    if (!plane_id) {
        fail("drm_no_primary", ENODEV);
        close(fd);
        return 1;
    }

    dprintf(console_fd, "REMU_DRM_INFO %ux%u conn=%u crtc=%u plane=%u\n",
            mode.hdisplay, mode.vdisplay, conn_id, crtc_id, plane_id);

    uint32_t p_conn_crtc = drm_find_prop(fd, conn_id, DRM_MODE_OBJECT_CONNECTOR, "CRTC_ID", NULL);
    uint32_t p_crtc_mode = drm_find_prop(fd, crtc_id, DRM_MODE_OBJECT_CRTC, "MODE_ID", NULL);
    uint32_t p_crtc_active = drm_find_prop(fd, crtc_id, DRM_MODE_OBJECT_CRTC, "ACTIVE", NULL);
    uint32_t p_pl_fb = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "FB_ID", NULL);
    uint32_t p_pl_crtc = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "CRTC_ID", NULL);
    uint32_t p_pl_cx = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "CRTC_X", NULL);
    uint32_t p_pl_cy = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "CRTC_Y", NULL);
    uint32_t p_pl_cw = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "CRTC_W", NULL);
    uint32_t p_pl_ch = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "CRTC_H", NULL);
    uint32_t p_pl_sx = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "SRC_X", NULL);
    uint32_t p_pl_sy = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "SRC_Y", NULL);
    uint32_t p_pl_sw = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "SRC_W", NULL);
    uint32_t p_pl_sh = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "SRC_H", NULL);
    uint32_t p_pl_dmg = drm_find_prop(fd, plane_id, DRM_MODE_OBJECT_PLANE, "FB_DAMAGE_CLIPS", NULL);
    if (!p_conn_crtc || !p_crtc_mode || !p_crtc_active || !p_pl_fb || !p_pl_crtc ||
        !p_pl_cx || !p_pl_cy || !p_pl_cw || !p_pl_ch ||
        !p_pl_sx || !p_pl_sy || !p_pl_sw || !p_pl_sh) {
        fail("drm_props", EINVAL);
        close(fd);
        return 1;
    }

    struct drm_dumb_fb fb_a, fb_b;
    int ret = drm_create_fb(fd, mode.hdisplay, mode.vdisplay, DRM_FORMAT_XRGB8888, &fb_a);
    if (ret != 0) {
        fail("drm_fb_a", (unsigned)(-ret));
        close(fd);
        return 1;
    }
    ret = drm_create_fb(fd, mode.hdisplay, mode.vdisplay, fb_b_format, &fb_b);
    if (ret != 0) {
        fail("drm_fb_b", (unsigned)(-ret));
        drm_destroy_fb(fd, &fb_a);
        close(fd);
        return 1;
    }

    /* fb_a: XRGB8888 solid [B=0x20, G=0x40, R=0x60, X=0x00] -> host 0xFF604020. */
    drm_fill_rect(&fb_a, 0, 0, mode.hdisplay, mode.vdisplay, 0x20, 0x40, 0x60, 0x00);
    /* fb_b: ABGR8888 (if supported) gradient [R=x, G=y, B=0xAA, A=0xFF]. */
    drm_fill_gradient(&fb_b, fb_b_format);

    struct drm_mode_create_blob mblob;
    memset(&mblob, 0, sizeof(mblob));
    mblob.data = (uint64_t)(uintptr_t)&mode;
    mblob.length = sizeof(mode);
    if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_CREATEPROPBLOB, &mblob) != 0) {
        fail("drm_mode_blob", errno);
        drm_destroy_fb(fd, &fb_b);
        drm_destroy_fb(fd, &fb_a);
        close(fd);
        return 1;
    }

    /* 1. Atomic modeset onto fb_a. */
    uint32_t ms_objs[3] = { conn_id, crtc_id, plane_id };
    uint32_t ms_cnts[3] = { 1, 2, 10 };
    uint32_t ms_props[13] = {
        p_conn_crtc,
        p_crtc_mode, p_crtc_active,
        p_pl_fb, p_pl_crtc, p_pl_cx, p_pl_cy, p_pl_cw, p_pl_ch,
        p_pl_sx, p_pl_sy, p_pl_sw, p_pl_sh,
    };
    uint64_t ms_vals[13] = {
        crtc_id,
        mblob.blob_id, 1,
        fb_a.fb_id, crtc_id, 0, 0, mode.hdisplay, mode.vdisplay,
        0, 0, (uint64_t)mode.hdisplay << 16, (uint64_t)mode.vdisplay << 16,
    };
    ret = drm_atomic_commit(fd, DRM_MODE_ATOMIC_ALLOW_MODESET, ms_objs, ms_cnts, 3, ms_props, ms_vals);
    if (ret != 0) {
        fail("drm_modeset_a", (unsigned)(-ret));
        goto fail_cleanup;
    }
    dprintf(console_fd, "REMU_DRM_MODESET fb_a=%u\n", fb_a.fb_id);

    /* 2. Atomic page-flip to fb_b (multi-buffer scanout switch). */
    uint32_t fl_objs[1] = { plane_id };
    uint32_t fl_cnts[1] = { 1 };
    uint32_t fl_props[1] = { p_pl_fb };
    uint64_t fl_vals[1] = { fb_b.fb_id };
    ret = drm_atomic_commit(fd, 0, fl_objs, fl_cnts, 1, fl_props, fl_vals);
    if (ret != 0) {
        fail("drm_flip_b", (unsigned)(-ret));
        goto fail_cleanup;
    }
    dprintf(console_fd, "REMU_DRM_FLIP fb_b=%u format=%c%c%c%c\n", fb_b.fb_id,
            (int)(fb_b_format & 0xff), (int)((fb_b_format >> 8) & 0xff),
            (int)((fb_b_format >> 16) & 0xff), (int)((fb_b_format >> 24) & 0xff));

    /* 3. Partial damage rect on active fb_b at (100, 80, 200, 120).
     *    For ABGR8888: [R=0xF0, G=0x55, B=0x11, A=0xFF] -> host 0xFFF05511.
     *    For XRGB8888: [B=0x11, G=0x55, R=0xF0, X=0x00] -> host 0xFFF05511. */
    if (fb_b_format == DRM_FORMAT_ABGR8888) {
        drm_fill_rect(&fb_b, 100, 80, 200, 120, 0xF0, 0x55, 0x11, 0xFF);
    } else {
        drm_fill_rect(&fb_b, 100, 80, 200, 120, 0x11, 0x55, 0xF0, 0x00);
    }
    if (p_pl_dmg) {
        struct drm_mode_rect clip = { .x1 = 100, .y1 = 80, .x2 = 300, .y2 = 200 };
        struct drm_mode_create_blob dblob;
        memset(&dblob, 0, sizeof(dblob));
        dblob.data = (uint64_t)(uintptr_t)&clip;
        dblob.length = sizeof(clip);
        if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_CREATEPROPBLOB, &dblob) != 0) {
            fail("drm_dmg_blob", errno);
            goto fail_cleanup;
        }
        uint32_t d_props[2] = { p_pl_fb, p_pl_dmg };
        uint64_t d_vals[2] = { fb_b.fb_id, dblob.blob_id };
        uint32_t d_cnts[1] = { 2 };
        ret = drm_atomic_commit(fd, 0, fl_objs, d_cnts, 1, d_props, d_vals);
        struct drm_mode_destroy_blob dd = { .blob_id = dblob.blob_id };
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_DESTROYPROPBLOB, &dd);
        if (ret != 0) {
            fail("drm_dmg_atomic", (unsigned)(-ret));
            goto fail_cleanup;
        }
        dprintf(console_fd, "REMU_DRM_DAMAGE method=atomic 100,80 200x120\n");
    } else {
        struct drm_clip_rect clip = { .x1 = 100, .y1 = 80, .x2 = 300, .y2 = 200 };
        struct drm_mode_fb_dirty_cmd dirty;
        memset(&dirty, 0, sizeof(dirty));
        dirty.fb_id = fb_b.fb_id;
        dirty.num_clips = 1;
        dirty.clips_ptr = (uint64_t)(uintptr_t)&clip;
        if (drm_ioctl_retry(fd, DRM_IOCTL_MODE_DIRTYFB, &dirty) != 0) {
            fail("drm_dmg_dirtyfb", errno);
            goto fail_cleanup;
        }
        dprintf(console_fd, "REMU_DRM_DAMAGE method=dirtyfb 100,80 200x120\n");
    }

    /* 4. Offscreen isolation: paint inactive fb_a magenta and call DIRTYFB.
     *    Host framebuffer must remain fb_b untouched. */
    drm_fill_rect(&fb_a, 0, 0, mode.hdisplay, mode.vdisplay, 0xFF, 0x00, 0xFF, 0xFF);
    {
        struct drm_clip_rect clip = { .x1 = 0, .y1 = 0, .x2 = mode.hdisplay, .y2 = mode.vdisplay };
        struct drm_mode_fb_dirty_cmd dirty;
        memset(&dirty, 0, sizeof(dirty));
        dirty.fb_id = fb_a.fb_id;
        dirty.num_clips = 1;
        dirty.clips_ptr = (uint64_t)(uintptr_t)&clip;
        (void)drm_ioctl_retry(fd, DRM_IOCTL_MODE_DIRTYFB, &dirty);
    }
    dprintf(console_fd, "REMU_DRM_OFFSCREEN fb_a=%u\n", fb_a.fb_id);

    /* 5. Destroy inactive fb_a and mode blob while keeping active fb_b on
     *    scanout so the host verifies exact final pixels (calling close(fd)
     *    would trigger fbdev lastclose restore and overwrite fb_b with black). */
    {
        struct drm_mode_destroy_blob dm = { .blob_id = mblob.blob_id };
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_DESTROYPROPBLOB, &dm);
    }
    drm_destroy_fb(fd, &fb_a);
    dprintf(console_fd, "REMU_DRM_CLEANUP fb_a=ok\n");
    message("REMU_DRM_DONE\n");
    return 0;

fail_cleanup:
    {
        struct drm_mode_destroy_blob dm = { .blob_id = mblob.blob_id };
        drm_ioctl_retry(fd, DRM_IOCTL_MODE_DESTROYPROPBLOB, &dm);
    }
    drm_destroy_fb(fd, &fb_b);
    drm_destroy_fb(fd, &fb_a);
    close(fd);
    return 1;
}

#else

static int drm_test(void)
{
    fail("drm_not_built", ENOSYS);
    return 1;
}

#endif

static int bootconfig_test(void)
{
    int fd = open("/proc/bootconfig", O_RDONLY);
    if (fd < 0) {
        fail("bootconfig_open", errno);
        return 1;
    }
    char buf[4096];
    message("REMU_BOOTCONFIG_BEGIN\n");
    for (;;) {
        ssize_t n = read(fd, buf, sizeof(buf));
        if (n < 0) {
            if (errno == EINTR)
                continue;
            fail("bootconfig_read", errno);
            close(fd);
            return 1;
        }
        if (n == 0)
            break;
        write_all(console_fd, buf, (size_t)n);
    }
    close(fd);
    message("REMU_BOOTCONFIG_END\n");
    return 0;
}

static int highmem_test(void)
{
    /* Report total RAM from /proc/meminfo and System RAM ranges from /proc/iomem. */
    FILE *mi = fopen("/proc/meminfo", "r");
    if (!mi) {
        fail("meminfo_open", errno);
        return 1;
    }
    char line[256];
    unsigned long long total_kb = 0;
    while (fgets(line, sizeof(line), mi)) {
        if (sscanf(line, "MemTotal: %llu kB", &total_kb) == 1)
            break;
    }
    fclose(mi);
    dprintf(console_fd, "REMU_MEM_TOTAL_KB %llu\n", total_kb);

    FILE *io = fopen("/proc/iomem", "r");
    if (!io) {
        fail("iomem_open", errno);
        return 1;
    }
    int saw_high = 0;
    while (fgets(line, sizeof(line), io)) {
        unsigned long long start = 0, end = 0;
        if (strstr(line, "System RAM") && sscanf(line, " %llx-%llx", &start, &end) == 2) {
            dprintf(console_fd, "REMU_RAM_RANGE %016llx-%016llx\n", start, end);
            if (start >= 0x100000000ULL)
                saw_high = 1;
        }
    }
    fclose(io);

    /* Allocate and touch a 16 MiB anonymous mapping to verify real page access. */
    size_t test_len = 16 * 1024 * 1024;
    unsigned char *p = mmap(NULL, test_len, PROT_READ | PROT_WRITE,
                            MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (p == MAP_FAILED) {
        fail("highmem_mmap", errno);
        return 1;
    }
    for (size_t off = 0; off < test_len; off += 4096)
        p[off] = (unsigned char)((off >> 12) ^ 0xA5);
    for (size_t off = 0; off < test_len; off += 4096) {
        if (p[off] != (unsigned char)((off >> 12) ^ 0xA5)) {
            munmap(p, test_len);
            fail("highmem_verify", EIO);
            return 1;
        }
    }
    munmap(p, test_len);
    dprintf(console_fd, "REMU_HIGHMEM_SAW_ABOVE_4G %d\n", saw_high);
    message("REMU_HIGHMEM_DONE\n");
    return 0;
}

static int disk_test(const char *mode)
{
    int flags = strcmp(mode, "ro") == 0 ? MS_RDONLY : 0;
    if (mount(DISK_DEV, DISK_MNT, "ext4", flags, NULL) != 0) {
        fail("mount", errno);
        return 1;
    }
    message("REMU_DISK_MOUNT_OK\n");

    int result = 0;
    char buffer[128];

    if (read_expect(HELLO_PATH, HELLO_CONTENT, buffer, sizeof(buffer)) != 0) {
        fail("read_hello", errno);
        result = 1;
    } else {
        message("REMU_DISK_READ_OK\n");
    }

    if (result == 0 && strcmp(mode, "write") == 0) {
        if (write_file(WRITTEN_PATH, WRITTEN_CONTENT) != 0) {
            fail("write", errno);
            result = 1;
        } else {
            message("REMU_DISK_WRITE_OK\n");
        }
    }

    if (result == 0 && strcmp(mode, "persist") == 0) {
        if (read_expect(WRITTEN_PATH, WRITTEN_CONTENT, buffer, sizeof(buffer)) != 0) {
            fail("read_written", errno);
            result = 1;
        } else {
            message("REMU_DISK_PERSIST_OK\n");
        }
    }

    if (result == 0 && strcmp(mode, "ro") == 0) {
        int fd = open(DISK_MNT "/should-not-exist", O_WRONLY | O_CREAT, 0644);
        if (fd >= 0) {
            close(fd);
            fail("ro_write_succeeded", 0);
            result = 1;
        } else if (errno != EROFS) {
            fail("ro_errno", errno);
            result = 1;
        } else {
            message("REMU_DISK_RO_OK\n");
        }
    }

    if (umount(DISK_MNT) != 0) {
        fail("umount", errno);
        result = 1;
    }
    return result;
}

int main(void)
{
    int fd;

    /* Best effort: give userspace the usual pseudo filesystems. */
    mount("proc", "/proc", "proc", 0, NULL);
    mount("sysfs", "/sys", "sysfs", 0, NULL);
    mount("devtmpfs", "/dev", "devtmpfs", 0, NULL);
    mkdir(DISK_MNT, 0755);

    fd = open("/dev/console", O_WRONLY);
    if (fd < 0)
        fd = open("/dev/ttyS0", O_WRONLY);
    if (fd < 0)
        fd = STDOUT_FILENO;
    console_fd = fd;

    write_all(console_fd, MARKER, sizeof(MARKER) - 1);
    /* Push the marker out of the tty before the machine goes away. */
    tcdrain(console_fd);

    int code = 0;
    char cmdline[512];
    const char *mode = test_mode(cmdline, sizeof(cmdline));
    if (mode) {
        if (strcmp(mode, "gpu") == 0) {
            code = gpu_test();
        } else if (strcmp(mode, "drm") == 0) {
            code = drm_test();
        } else if (strcmp(mode, "bootconfig") == 0) {
            code = bootconfig_test();
        } else if (strcmp(mode, "highmem") == 0) {
            code = highmem_test();
        } else if (access(DISK_DEV, F_OK) != 0) {
            fail("no_device", errno);
            code = 1;
        } else {
            code = disk_test(mode);
        }
    }

    sync();
    if (ioperm(SHUTDOWN_PORT, 1, 1) == 0) {
        outb_port(SHUTDOWN_PORT, (unsigned char)code);
        /* If the emulator did not stop, fall through and try power-off. */
    }

    reboot(RB_POWER_OFF); /* LINUX_REBOOT_CMD_POWER_OFF */

    for (;;)
        pause();
}
