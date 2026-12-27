/*
 * first_stage_trace - trace first-stage init during Android bring-up on REMU.
 *
 * Two modes, selected at run time:
 *
 * wrapper mode: installed as /init in the bring-up ramdisk with the original
 *   init stored as /init.real. It mounts devtmpfs, opens /dev/kmsg for its own
 *   logging, forks /init.real under ptrace and logs every syscall - decoded
 *   arguments, return values and write()/writev() payloads. init's stderr is
 *   /dev/null in first stage, so the payload log is what makes a silent abort
 *   (exit_group(127) after a failed assertion) visible. When init exits the
 *   wrapper dumps mounts and block devices and powers off.
 *
 * console mode: installed as /first_stage.sh and started from init's
 *   first_stage_console (androidboot.first_stage_console=1). It attaches to
 *   PID 1, logs the same information and exits so init can continue.
 *
 * Build: gcc -static -O2 -o first_stage_trace first_stage_trace.c
 * License: MIT, like the rest of this project.
 */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/io.h>
#include <sys/mount.h>
#include <sys/ptrace.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/types.h>
#include <sys/uio.h>
#include <sys/user.h>
#include <sys/wait.h>
#include <unistd.h>

#ifndef SYS_openat
#define SYS_openat 257
#endif
#ifndef SYS_newfstatat
#define SYS_newfstatat 262
#endif
#ifndef SYS_readlinkat
#define SYS_readlinkat 267
#endif
#ifndef SYS_writev
#define SYS_writev 20
#endif

#define MAX_LINES 50000
#define STR_MAX 160

static void dump_dir(const char *path);
static void dump_file(const char *path);
static void scan_grep(const char *dir_path, const char *needle, int depth);

static long lines;
static pid_t tracee = 1;
static int console_fd = STDOUT_FILENO;
static bool uart_ready;

/* Write straight to the 8250 UART data port, bypassing printk. */
static bool uart_init(void)
{
    if (ioperm(0x3f8, 8, 1) < 0)
        return false;
    uart_ready = true;
    return true;
}

static void uart_write(const char *s, size_t len)
{
    size_t i;

    for (i = 0; i < len; i++) {
        int spins = 0;
        while (!(inb(0x3fd) & 0x20) && spins++ < 1000000)
            ;
        outb((unsigned char)s[i], 0x3f8);
    }
}

static void msg(const char *fmt, ...)
{
    char buf[1200];
    va_list ap;
    int n;

    if (lines > MAX_LINES)
        return;
    lines++;
    va_start(ap, fmt);
    n = vsnprintf(buf, sizeof(buf), fmt, ap);
    va_end(ap);
    if (n <= 0)
        return;
    if (uart_ready) {
        uart_write(buf, (size_t)n);
        return;
    }
    /* "<2>": KERN_CRIT, so the line is printed even with a quiet console. */
    memmove(buf + 3, buf, (size_t)n < sizeof(buf) - 4 ? (size_t)n : sizeof(buf) - 4);
    memcpy(buf, "<2>", 3);
    write(console_fd, buf, (size_t)n + 3);
}

/* Read memory from the tracee. */
static bool read_mem(pid_t pid, unsigned long addr, void *dst, size_t len)
{
    struct iovec local = { dst, len };
    struct iovec remote = { (void *)addr, len };
    size_t off = 0;
    ssize_t n;

    if (!addr || !len)
        return false;
    n = process_vm_readv(pid, &local, 1, &remote, 1, 0);
    if (n == (ssize_t)len)
        return true;
    while (off < len) {
        long word;
        size_t chunk = len - off < sizeof(word) ? len - off : sizeof(word);

        errno = 0;
        word = ptrace(PTRACE_PEEKDATA, pid, (void *)(addr + off), NULL);
        if (word == -1 && errno)
            return false;
        memcpy((char *)dst + off, &word, chunk);
        off += chunk;
    }
    return true;
}

/* Read a NUL-terminated string from the tracee. */
static void read_str(pid_t pid, unsigned long addr, char *buf, size_t len)
{
    size_t i;

    buf[0] = 0;
    if (!addr || len < 2)
        return;
    if (!read_mem(pid, addr, buf, len - 1))
        return;
    buf[len - 1] = 0;
    for (i = 0; i + 1 < len; i++)
        if (buf[i] == 0)
            break;
    buf[i] = 0;
}

/* Print a byte buffer with C escapes, truncated. */
static void format_bytes(const char *data, size_t len, size_t max, char *out, size_t out_len)
{
    size_t i, used = 0;

    if (len > max)
        len = max;
    for (i = 0; i < len && used + 5 < out_len; i++) {
        unsigned char c = (unsigned char)data[i];
        if (c == '\n') {
            out[used++] = '\\';
            out[used++] = 'n';
        } else if (c == '\\' || c == '"') {
            out[used++] = '\\';
            out[used++] = (char)c;
        } else if (c >= 0x20 && c < 0x7f) {
            out[used++] = (char)c;
        } else {
            used += (size_t)snprintf(out + used, out_len - used, "\\x%02x", c);
        }
    }
    out[used] = 0;
}

static void format_ret(long ret, char *out, size_t out_len)
{
    if (ret < 0 && ret > -4096)
        snprintf(out, out_len, "-1 %s", strerror((int)-ret));
    else
        snprintf(out, out_len, "%ld", ret);
}

/*
 * High-frequency syscalls that carry no bring-up information. Everything
 * else is logged so the serial console keeps up with the trace.
 */
static bool noisy_syscall(long nr)
{
    switch (nr) {
    case 3:   /* close */
    case 9:   /* mmap */
    case 10:  /* mprotect */
    case 11:  /* munmap */
    case 12:  /* brk */
    case 13:  /* rt_sigaction */
    case 14:  /* rt_sigprocmask */
    case 15:  /* rt_sigreturn */
    case 17:  /* pread64 */
    case 21:  /* access */
    case 28:  /* madvise */
    case 39:  /* getpid */
    case 79:  /* getcwd */
    case 89:  /* readlink */
    case 102: /* getuid */
    case 107: /* geteuid */
    case 131: /* sigaltstack */
    case 157: /* prctl */
    case 158: /* arch_prctl */
    case 186: /* gettid */
    case 202: /* futex */
    case 204: /* sched_getaffinity */
    case 218: /* set_tid_address */
    case 228: /* clock_gettime */
    case 271: /* ppoll */
    case 273: /* set_robust_list */
    case 302: /* prlimit64 */
    case 318: /* getrandom */
    case 334: /* rseq */
        return true;
    default:
        return false;
    }
}

static void log_write(pid_t pid, long nr, const unsigned long *a)
{
    char data[512], escaped[4 * 512 + 8];
    long len = (long)a[2];

    if (nr == SYS_writev) {
        struct iovec iov;
        size_t n = 0;

        if (read_mem(pid, a[1], &iov, sizeof(iov)) && iov.iov_len <= sizeof(data) &&
            read_mem(pid, (unsigned long)iov.iov_base, data, iov.iov_len))
            n = iov.iov_len;
        format_bytes(data, n, 200, escaped, sizeof(escaped));
        msg("[%d] writev(%lu, %zu bytes) \"%s\"\n", pid, a[0], n, escaped);
        return;
    }
    if (len <= 0 || len > (long)sizeof(data))
        len = (long)sizeof(data);
    if (!read_mem(pid, a[1], data, (size_t)len))
        len = 0;
    format_bytes(data, (size_t)len, 200, escaped, sizeof(escaped));
    msg("[%d] write(%lu, %ld bytes) \"%s\"\n", pid, a[0], len, escaped);
}

/* One line per completed syscall: name(decoded args) stderr. */
static void log_syscall(pid_t pid, long nr, const unsigned long *a, long ret)
{
    char s1[STR_MAX], s2[STR_MAX], s3[STR_MAX], rs[64];

    format_ret(ret, rs, sizeof(rs));
    switch (nr) {
    case SYS_openat:
        read_str(pid, a[1], s1, sizeof(s1));
        msg("[%d] openat(%ld, \"%s\", 0x%lx, 0x%lx) = %s\n", pid, (long)a[0], s1, a[2],
            a[3], rs);
        break;
    case SYS_newfstatat:
        read_str(pid, a[1], s1, sizeof(s1));
        msg("[%d] newfstatat(%ld, \"%s\", 0x%lx, 0x%lx) = %s\n", pid, (long)a[0], s1, a[2],
            a[3], rs);
        break;
    case SYS_readlinkat:
        read_str(pid, a[1], s1, sizeof(s1));
        msg("[%d] readlinkat(%ld, \"%s\") = %s\n", pid, (long)a[0], s1, rs);
        break;
    case SYS_mount:
        read_str(pid, a[0], s1, sizeof(s1));
        read_str(pid, a[1], s2, sizeof(s2));
        read_str(pid, a[2], s3, sizeof(s3));
        msg("[%d] mount(\"%s\", \"%s\", \"%s\", 0x%lx) = %s\n", pid, s1, s2, s3, a[3], rs);
        break;
    case SYS_ioctl:
        msg("[%d] ioctl(%ld, 0x%lx, 0x%lx) = %s\n", pid, (long)a[0], a[1], a[2], rs);
        break;
    case SYS_execve:
        read_str(pid, a[0], s1, sizeof(s1));
        msg("[%d] execve(\"%s\", ...) = %s\n", pid, s1, rs);
        break;
    case SYS_write:
    case SYS_writev:
        log_write(pid, nr, a);
        break;
    case SYS_read:
        msg("[%d] read(%ld, %ld) = %s\n", pid, (long)a[0], (long)a[2], rs);
        break;
    case SYS_exit_group:
    case SYS_exit:
        msg("[%d] exit_group(%ld)\n", pid, (long)a[0]);
        break;
    default:
        msg("[%d] syscall %ld(0x%lx, 0x%lx, 0x%lx, 0x%lx, 0x%lx, 0x%lx) = %s\n", pid, nr,
            a[0], a[1], a[2], a[3], a[4], a[5], rs);
        break;
    }
}

static void resume_tracee(int sig)
{
    if (ptrace(PTRACE_SYSCALL, tracee, NULL, (void *)(long)sig) < 0)
        msg("[trace] PTRACE_SYSCALL(%d) failed: %s\n", sig, strerror(errno));
}

/* Follow the kernel ring buffer and print new records until the machine
 * resets. The backlog is drained first. */
/* Print matching lines of a file (small grep). */
static void dump_dir(const char *path);
static void dump_file(const char *path);

static __attribute__((unused)) void grep_file(const char *path, const char *needle)
{
    char line[512];
    FILE *f = fopen(path, "re");

    if (!f) {
        msg("[grep] %s: %s\n", path, strerror(errno));
        return;
    }
    msg("[grep] %s /%s/:\n", path, needle);
    while (fgets(line, sizeof(line), f)) {
        if (strstr(line, needle)) {
            size_t n = strlen(line);
            while (n && (line[n - 1] == '\n' || line[n - 1] == '\r'))
                line[--n] = 0;
            msg("[grep]   %s\n", line);
        }
    }
    fclose(f);
}

static void inspect_root(void)
{
    char path[64];
    int rl;

    /*
     * The tracee switched its root; the wrapper still sits in the old
     * ramdisk rootfs. Adopt the tracee's root via /proc/<pid>/root so the
     * checks below look at what Android actually sees. Runs while the
     * tracee is stopped at the execve entry, so there is no time pressure.
     */
    mkdir("/remu-proc", 0755);
    if (mount("proc", "/remu-proc", "proc", 0, NULL) < 0 && errno != EBUSY)
        msg("[inspect] mount proc: %s\n", strerror(errno));

    /*
     * Turn off printk ratelimiting: the console drops init's lines in a
     * burst, and those are exactly the ones that explain a reboot.
     */
    rl = open("/remu-proc/sys/kernel/printk_ratelimit", O_WRONLY);
    if (rl >= 0) {
        if (write(rl, "0", 1) < 0)
            msg("[inspect] printk_ratelimit: %s\n", strerror(errno));
        else
            msg("[inspect] printk ratelimit disabled\n");
        close(rl);
    } else {
        msg("[inspect] printk_ratelimit: %s\n", strerror(errno));
    }

    snprintf(path, sizeof(path), "/remu-proc/%d/root", tracee);
    if (chroot(path) < 0) {
        msg("[inspect] chroot %s: %s\n", path, strerror(errno));
        return;
    }
    chdir("/");
    msg("[inspect] adopted tracee root\n");
    msg("[check] /system/bin/apexd: %s\n",
        access("/system/bin/apexd", X_OK) == 0 ? "executable" : strerror(errno));
    dump_file("/system/etc/init/apexd.rc");
    dump_file("/system/etc/init/hw/init.rc");
    dump_file("/system/etc/init/keystore2.rc");
    dump_file("/vendor/etc/init/hw/init.ranchu.rc");
    dump_file("/system/etc/init/vold.rc");
    scan_grep("/system/etc/init", "keymint", 0);
    scan_grep("/vendor/etc/init", "keymint", 0);
    scan_grep("/system/etc/init", "start keystore", 0);
    scan_grep("/vendor/etc/init", "start keystore", 0);
}

/* Print new kernel ring records until the machine resets. */

/* Recursively grep a directory tree for a needle (small find | xargs grep). */
static __attribute__((unused)) void scan_grep(const char *dir_path, const char *needle, int depth)
{
    DIR *dir;
    struct dirent *de;

    if (depth > 4)
        return;
    dir = opendir(dir_path);
    if (!dir)
        return;
    while ((de = readdir(dir)) != NULL) {
        char path[512];
        struct stat st;

        if (!strcmp(de->d_name, ".") || !strcmp(de->d_name, ".."))
            continue;
        snprintf(path, sizeof(path), "%s/%s", dir_path, de->d_name);
        if (stat(path, &st) < 0)
            continue;
        if (S_ISDIR(st.st_mode)) {
            scan_grep(path, needle, depth + 1);
        } else if (S_ISREG(st.st_mode)) {
            char line[512];
            FILE *f = fopen(path, "re");

            if (!f)
                continue;
            while (fgets(line, sizeof(line), f)) {
                if (strstr(line, needle)) {
                    size_t n = strlen(line);

                    while (n && (line[n - 1] == '\n' || line[n - 1] == '\r'))
                        line[--n] = 0;
                    msg("[scan] %s: %s\n", path, line);
                }
            }
            fclose(f);
        }
    }
    closedir(dir);
}

static void follow_kmsg(void)
{
    char buf[2048];
    int fd;

    mknod("/dev/kmsg", S_IFCHR | 0400, 0x010b);
    fd = open("/dev/kmsg", O_RDONLY | O_NONBLOCK);
    if (fd < 0) {
        msg("[follow] kmsg: %s\n", strerror(errno));
        return;
    }
    msg("[follow] following kernel ring\n");
    while (read(fd, buf, sizeof(buf) - 1) > 0)
        ;
    msg("[follow] ring drained, printing new records\n");
    for (;;) {
        ssize_t n = read(fd, buf, sizeof(buf) - 1);
        if (n > 0) {
            char *text = strchr(buf, ';'), *nl;

            if (!text)
                continue;
            text++;
            nl = strchr(text, '\n');
            if (nl)
                *nl = 0;
            msg("[k] %s\n", text);
        } else {
            usleep(200);
        }
    }
}

/* Attach to the tracee again (it is no longer traced after the exec). */
static __attribute__((unused)) bool reattach(void)
{
    int status, i;
    char path[64];

    mkdir("/remu-proc", 0755);
    msg("[trace] reattach: mounting proc\n");
    if (mount("proc", "/remu-proc", "proc", 0, NULL) < 0 && errno != EBUSY)
        msg("[trace] mount proc: %s\n", strerror(errno));
    snprintf(path, sizeof(path), "/remu-proc/%d/stat", tracee);
    for (i = 0; i < 300; i++) {
        if (access(path, F_OK) == 0)
            break;
        usleep(10000);
    }
    if (i == 300) {
        msg("[trace] PID %d disappeared before re-attach\n", tracee);
        return false;
    }
    msg("[trace] reattach: attaching to %d\n", tracee);
    if (ptrace(PTRACE_ATTACH, tracee, NULL, NULL) < 0) {
        msg("[trace] re-attach to %d failed: %s\n", tracee, strerror(errno));
        return false;
    }
    if (waitpid(tracee, &status, __WALL) < 0) {
        msg("[trace] waitpid after re-attach failed: %s\n", strerror(errno));
        return false;
    }
    if (ptrace(PTRACE_SETOPTIONS, tracee, NULL, (void *)(long)PTRACE_O_TRACESYSGOOD) < 0) {
        msg("[trace] SETOPTIONS after re-attach failed: %s\n", strerror(errno));
        return false;
    }
    msg("[trace] re-attached to PID %d after exec\n", tracee);
    if (ptrace(PTRACE_SYSCALL, tracee, NULL, (void *)0) < 0) {
        msg("[trace] PTRACE_SYSCALL after re-attach failed: %s\n", strerror(errno));
        return false;
    }
    return true;
}

static void trace_loop(void)
{
    bool have_entry = false;
    long entry_nr = 0;
    unsigned long entry_args[6] = { 0 };
    int status;
    long stops = 0;

    for (;;) {
        struct user_regs_struct regs;
        int sig;

        if (waitpid(tracee, &status, __WALL) < 0) {
            if (errno == EINTR)
                continue;
            msg("[trace] waitpid failed: %s\n", strerror(errno));
            return;
        }
        if (stops++ < 8)
            msg("[trace] stop 0x%x (sig %d)\n", status,
                WIFSTOPPED(status) ? WSTOPSIG(status) : -1);
        if (WIFEXITED(status)) {
            msg("[trace] PID %d exited with code %d\n", tracee, WEXITSTATUS(status));
            return;
        }
        if (WIFSIGNALED(status)) {
            msg("[trace] PID %d killed by signal %d (%s)\n", tracee, WTERMSIG(status),
                strsignal(WTERMSIG(status)));
            return;
        }
        if (!WIFSTOPPED(status))
            continue;
        sig = WSTOPSIG(status);
        if (sig == (SIGTRAP | 0x80)) {
            if (ptrace(PTRACE_GETREGS, tracee, NULL, &regs) < 0) {
                msg("[trace] GETREGS failed: %s\n", strerror(errno));
                return;
            }
            if (!have_entry) {
                if ((long)regs.rax == -ENOSYS) {
                    entry_nr = (long)regs.orig_rax;
                    entry_args[0] = regs.rdi;
                    entry_args[1] = regs.rsi;
                    entry_args[2] = regs.rdx;
                    entry_args[3] = regs.r10;
                    entry_args[4] = regs.r8;
                    entry_args[5] = regs.r9;
                    have_entry = true;
                    /*
                     * exec of a privileged file (setuid or file capabilities)
                     * fails with EPERM while traced. Detach and let the second
                     * stage run on its own.
                     */
                    if (entry_nr == SYS_execve) {
                        char path[STR_MAX];
                        read_str(tracee, entry_args[0], path, sizeof(path));
                        if (!strncmp(path, "/system/bin/init", 16)) {
                            inspect_root();
                            msg("[trace] detaching before execve(\"%s\")\n", path);
                            ptrace(PTRACE_DETACH, tracee, NULL, (void *)0);
                            have_entry = false;
                            follow_kmsg();
                            return;
                        }
                    }
                } else {
                    /* Syscall entered before tracing started. */
                    msg("[%d] (in-flight syscall %ld) = %ld\n", tracee, (long)regs.orig_rax,
                        (long)regs.rax);
                }
            } else {
                if (!noisy_syscall(entry_nr))
                    log_syscall(tracee, entry_nr, entry_args, (long)regs.rax);
                have_entry = false;
            }
            resume_tracee(0);
        } else if (sig == SIGTRAP || sig == SIGSTOP) {
            /* Attach/exec/group stops: no signal to deliver. */
            resume_tracee(0);
        } else {
            /* Deliver the signal to the tracee. */
            resume_tracee(sig);
        }
    }
}

/* ------------------------------------------------------------------------- */
/* Wrapper mode: /init forks and traces /init.real                            */
/* ------------------------------------------------------------------------- */

static void dump_file(const char *path)
{
    char buf[512];
    char line[1024];
    size_t used = 0;
    int fd = open(path, O_RDONLY);
    ssize_t n;

    if (fd < 0) {
        msg("[dump] %s: %s\n", path, strerror(errno));
        return;
    }
    msg("[dump] %s:\n", path);
    while ((n = read(fd, buf, sizeof(buf))) > 0) {
        for (ssize_t i = 0; i < n; i++) {
            if (buf[i] == '\n') {
                line[used] = 0;
                msg("[dump]   %s\n", line);
                used = 0;
            } else if (used + 1 < sizeof(line)) {
                line[used++] = buf[i];
            }
        }
    }
    if (used) {
        line[used] = 0;
        msg("[dump]   %s\n", line);
    }
    close(fd);
}

static void dump_dir(const char *path)
{
    DIR *dir = opendir(path);
    struct dirent *de;

    if (!dir) {
        msg("[dump] %s: %s\n", path, strerror(errno));
        return;
    }
    msg("[dump] %s:\n", path);
    while ((de = readdir(dir)) != NULL) {
        char target[256];
        char full[320];
        ssize_t n;

        if (!strcmp(de->d_name, ".") || !strcmp(de->d_name, ".."))
            continue;
        snprintf(full, sizeof(full), "%s/%s", path, de->d_name);
        n = readlink(full, target, sizeof(target) - 1);
        if (n > 0) {
            target[n] = 0;
            msg("[dump]   %s -> %s\n", de->d_name, target);
        } else {
            msg("[dump]   %s\n", de->d_name);
        }
    }
    closedir(dir);
}

static void dump_link(const char *path)
{
    char target[512];
    ssize_t n = readlink(path, target, sizeof(target) - 1);

    if (n < 0) {
        msg("[dump] readlink %s: %s\n", path, strerror(errno));
        return;
    }
    target[n] = 0;
    msg("[dump] %s -> %s\n", path, target);
}

static void dump_stat(const char *path)
{
    struct stat st;

    if (stat(path, &st) < 0) {
        msg("[dump] stat %s: %s\n", path, strerror(errno));
        return;
    }
    msg("[dump] stat %s: dev=%llu:%llu ino=%llu mode=0%o\n", path,
        (unsigned long long)(st.st_dev >> 32), (unsigned long long)(st.st_dev & 0xffffffff),
        (unsigned long long)st.st_ino, st.st_mode);
}

static void dump_state(void)
{
    dump_file("/proc/mounts");
    dump_file("/proc/self/mountinfo");
    dump_dir("/dev/block/by-name");
    dump_dir("/");
    dump_stat("/");
    dump_stat("/init.real");
    dump_stat("/system_ext");
    dump_stat("/dev/block/dm-0");
    mount("/dev/block/dm-0", "/mnt", "erofs", MS_RDONLY, NULL);
    dump_dir("/mnt");
    dump_link("/mnt/system");
    dump_link("/mnt/system/bin/init");
    dump_link("/mnt/bin/init");
    dump_file("/mnt/etc/fstab.ranchu");
    dump_file("/mnt/etc/fstab.goldfish");
    dump_file("/etc/fstab.ranchu");
    dump_file("/etc/fstab.goldfish");
    dump_link("/system");
    dump_link("/system/bin/init");
    dump_link("/bin/init");
    dump_link("/init");
}


/* ------------------------------------------------------------------------- */
/* Monitor mode: fork a child from /init that follows PID 1's root later and  */
/* dumps guest diagnostics (tombstones, logcat) to the serial console.        */
/* The main /init process execs the real init, so PID 1 stays init.          */
/* ------------------------------------------------------------------------- */

static void mon_msg(const char *fmt, ...)
{
    char buf[512];
    va_list ap;
    int n;

    va_start(ap, fmt);
    n = vsnprintf(buf, sizeof(buf), fmt, ap);
    va_end(ap);
    if (n <= 0)
        return;
    if (uart_ready)
        uart_write(buf, (size_t)n);
    write(STDOUT_FILENO, buf, (size_t)n);
}

static void dump_path(const char *path, int max_lines)
{
    char line[512];
    FILE *f = fopen(path, "re");
    int n = 0;

    if (!f) {
        mon_msg("[mon] %s: %s\n", path, strerror(errno));
        return;
    }
    mon_msg("[mon] ----- %s -----\n", path);
    while (n++ < max_lines && fgets(line, sizeof(line), f)) {
        size_t len = strlen(line);
        while (len && (line[len - 1] == '\n' || line[len - 1] == '\r'))
            line[--len] = 0;
        mon_msg("[mon] %s\n", line);
    }
    fclose(f);
    mon_msg("[mon] ----- end %s -----\n", path);
}

static void monitor_main(void)
{
    int i;
    DIR *dir;
    struct dirent *de;
    char path[400];
    char procdir[32];

    mon_msg("[mon] started as pid %d\n", getpid());
    /* Let init finish switching root; mounting proc earlier would add a
     * mount that SwitchRoot has to move. */
    sleep(10);
    /*
     * The monitor still lives in the old ramdisk rootfs (init chrooted
     * itself only), and init's FreeRamdisk has emptied it, so there is
     * nothing writable to create a mount point in. /dev is an existing
     * directory on that rootfs; mounting a fresh procfs there only affects
     * the monitor's own view of the old rootfs.
     */
    strcpy(procdir, "/dev");
    if (mount("proc", procdir, "proc", 0, NULL) < 0 && errno != EBUSY) {
        mon_msg("[mon] mount proc on %s: %s\n", procdir, strerror(errno));
        _exit(1);
    }
    snprintf(path, sizeof(path), "%s/1/root/system/bin/logcat", procdir);
    for (i = 0; i < 600; i++) {
        if (access(path, X_OK) == 0)
            break;
        usleep(100000);
    }
    mon_msg("[mon] init root available after %d00 ms\n", i / 10);
    snprintf(path, sizeof(path), "%s/1/root", procdir);
    if (chroot(path) < 0) {
        mon_msg("[mon] chroot: %s\n", strerror(errno));
        _exit(1);
    }
    chdir("/");
    mon_msg("[mon] chroot ok, sleeping\n");
    for (i = 0; i < 20; i++)
        sleep(1);
    mon_msg("[mon] dumping diagnostics\n");
    dump_path("/proc/version", 2);
    dir = opendir("/data/tombstones");
    if (dir) {
        while ((de = readdir(dir)) != NULL) {
            struct stat st;
            if (!strncmp(de->d_name, "tombstone_", 10) && strchr(de->d_name, '.') == NULL) {
                snprintf(path, sizeof(path), "/data/tombstones/%s", de->d_name);
                if (stat(path, &st) == 0 && st.st_size > 0)
                    dump_path(path, 200);
            }
        }
        closedir(dir);
    } else {
        mon_msg("[mon] /data/tombstones: %s\n", strerror(errno));
    }
    for (;;)
        pause();
}

static int wrapper_mode(void)
{
    pid_t child;
    int status;

    mkdir("/dev", 0755);
    /* The kernel usually mounts devtmpfs itself (CONFIG_DEVTMPFS_MOUNT). */
    if (mount("devtmpfs", "/dev", "devtmpfs", 0, NULL) < 0 && errno != EBUSY) {
        if (access("/dev/kmsg", F_OK) != 0) {
            mount("tmpfs", "/dev", "tmpfs", 0, "mode=0755");
            mknod("/dev/kmsg", S_IFCHR | 0600, 0x010b);
            mknod("/dev/console", S_IFCHR | 0600, 0x0501);
            mknod("/dev/null", S_IFCHR | 0666, 0x0103);
        }
    }
    uart_init();
    {
        int kmsg = open("/dev/kmsg", O_WRONLY);
        if (kmsg >= 0) {
            dup2(kmsg, STDOUT_FILENO);
            dup2(kmsg, STDERR_FILENO);
            if (kmsg > STDERR_FILENO)
                close(kmsg);
        }
        /* Keep the console from dropping our burst of trace lines. */
        {
            int rl = open("/proc/sys/kernel/printk_ratelimit", O_WRONLY);
            if (rl >= 0) {
                if (write(rl, "0", 1) < 0)
                    msg("[trace] cannot disable printk_ratelimit: %s\n", strerror(errno));
                close(rl);
            }
        }
    }
    if (access("/trace-init", F_OK) != 0) {
        /* Fork a monitor that dumps guest diagnostics later, then hand PID 1
         * to the real init so that it keeps its normal PID 1 semantics. */
        if (fork() == 0)
            monitor_main();
        {
            char *argv[] = { "/init", NULL };
            char *envp[] = { "HOME=/", "TERM=linux", NULL };
            execve("/init.real", argv, envp);
        }
        msg("[inspect] exec init.real failed: %s\n", strerror(errno));
        for (;;) pause();
    }

    msg("[trace] REMU first-stage wrapper: tracing /init.real\n");

    child = fork();
    if (child < 0) {
        msg("[trace] fork failed: %s\n", strerror(errno));
        return 1;
    }
    if (child == 0) {
        char *argv[] = { "/init", NULL };
        char *envp[] = { "HOME=/", "TERM=linux", "PATH=/sbin:/system/sbin:/system/bin:/system/xbin",
                         NULL };

        if (ptrace(PTRACE_TRACEME, 0, NULL, NULL) < 0)
            _exit(127);
        execve("/init.real", argv, envp);
        _exit(127);
    }
    tracee = child;
    msg("[trace] forked init as PID %d\n", child);
    if (waitpid(child, &status, 0) < 0) {
        msg("[trace] waitpid after exec failed: %s\n", strerror(errno));
        return 1;
    }
    msg("[trace] exec wait returned status 0x%x (stopped=%d sig=%d exited=%d)\n", status,
        WIFSTOPPED(status), WIFSTOPPED(status) ? WSTOPSIG(status) : -1, WIFEXITED(status));
    if (!WIFSTOPPED(status)) {
        msg("[trace] unexpected exec status 0x%x\n", status);
        return 1;
    }
    if (ptrace(PTRACE_SETOPTIONS, child, NULL, (void *)(long)PTRACE_O_TRACESYSGOOD) < 0) {
        msg("[trace] SETOPTIONS failed: %s\n", strerror(errno));
        return 1;
    }
    if (ptrace(PTRACE_SYSCALL, child, NULL, (void *)0) < 0) {
        msg("[trace] initial PTRACE_SYSCALL failed: %s\n", strerror(errno));
        return 1;
    }
    trace_loop();
    msg("[trace] tracing finished\n");
    dump_state();
    sync();
    if (reboot(RB_POWER_OFF) < 0)
        reboot(RB_HALT_SYSTEM);
    /* If the reboot requests return, exit and let the kernel panic. */
    return 0;
}

/* ------------------------------------------------------------------------- */
/* Console mode: /first_stage.sh attaches to PID 1                            */
/* ------------------------------------------------------------------------- */

static void tracer(int ready_fd)
{
    int fd, status;

    fd = open("/proc/sys/kernel/yama/ptrace_scope", O_WRONLY);
    if (fd >= 0) {
        if (write(fd, "0", 1) < 0)
            msg("[trace] cannot relax yama ptrace_scope: %s\n", strerror(errno));
        close(fd);
    }
    if (ptrace(PTRACE_ATTACH, tracee, NULL, NULL) < 0) {
        msg("[trace] PTRACE_ATTACH to %d failed: %s\n", tracee, strerror(errno));
        if (write(ready_fd, "x", 1) < 0)
            _exit(1);
        _exit(1);
    }
    if (waitpid(tracee, &status, __WALL) < 0) {
        msg("[trace] waitpid after attach failed: %s\n", strerror(errno));
        if (write(ready_fd, "x", 1) < 0)
            _exit(1);
        _exit(1);
    }
    if (ptrace(PTRACE_SETOPTIONS, tracee, NULL, (void *)(long)PTRACE_O_TRACESYSGOOD) < 0) {
        msg("[trace] SETOPTIONS failed: %s\n", strerror(errno));
        if (write(ready_fd, "x", 1) < 0)
            _exit(1);
        _exit(1);
    }
    msg("[trace] attached to PID %d, logging syscalls\n", tracee);
    if (write(ready_fd, "x", 1) < 0)
        _exit(1);
    close(ready_fd);
    if (ptrace(PTRACE_SYSCALL, tracee, NULL, (void *)0) < 0) {
        msg("[trace] PTRACE_SYSCALL failed: %s\n", strerror(errno));
        _exit(1);
    }
    trace_loop();
    _exit(0);
}

static int console_mode(void)
{
    int pipefd[2];
    pid_t pid;
    char c;

    if (pipe(pipefd) < 0)
        return 1;
    pid = fork();
    if (pid < 0)
        return 1;
    if (pid > 0) {
        /* Wait until the tracer is attached, then let init continue. */
        close(pipefd[1]);
        if (read(pipefd[0], &c, 1) < 0)
            return 1;
        close(pipefd[0]);
        return 0;
    }
    close(pipefd[0]);
    tracer(pipefd[1]);
    return 0;
}

int main(void)
{
    if (access("/init.real", X_OK) == 0)
        return wrapper_mode();
    return console_mode();
}
