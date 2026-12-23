/* SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Starts the Canva for Linux manager behind a small Wayland and D-Bus proxy:
 *  - Wayland: hides zwp_linux_dmabuf_v1 (compositors refuse the buffers the
 *    runtime makes, and Canva quits) and the shortcuts inhibitor (a full
 *    screen Canva kept the window manager's own shortcuts from working).
 *  - D-Bus: inside Darling's container the user looks like uid 0; the sign-in
 *    to the session bus must name the real one, or no link opens.
 * The proxy is one small process per session. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#ifndef MANAGER
#define MANAGER "/usr/lib/canva-linux/canva-linux"
#endif
#ifndef RUNTIME
#define RUNTIME "/usr/lib/canva-linux/runtime"
#endif

#define CHUNK 65536
#define MAX_PENDING (1 << 20)
#define FDS_PER_SEND 28 /* what libwayland reads at once */
#define MAX_FDS 1024
#define PROBE_MS 15000
#define MAX_MISSED 5

enum { WAYLAND, BUS };

struct half {
    uint8_t *in, *out; /* incomplete message; bytes waiting to be written */
    size_t in_len, in_cap, out_len, out_off, out_cap;
    int *fds;
    size_t nfds, fds_cap;
    int eof;
};

struct conn {
    int fd[2]; /* 0: the application, 1: the real server */
    struct half h[2];
    int kind, began, dead;
    uint32_t regs[16];
    int nregs;
};

static char rt[96], proxy_path[2][128], real_path[2][108];
static int have[2];

static int grow(void **p, size_t *cap, size_t need, size_t item)
{
    if (need <= *cap)
        return 0;
    size_t n = *cap ? *cap : 256;
    while (n < need)
        n *= 2;
    void *q = realloc(*p, n * item);
    if (!q)
        return -1;
    *p = q;
    *cap = n;
    return 0;
}

static int append(uint8_t **p, size_t *len, size_t *cap, const void *d, size_t n)
{
    if (!n)
        return 0;
    if (grow((void **)p, cap, *len + n, 1))
        return -1;
    memcpy(*p + *len, d, n);
    *len += n;
    return 0;
}

static int is_registry(struct conn *c, uint32_t id)
{
    for (int i = 0; i < c->nregs; i++)
        if (c->regs[i] == id)
            return 1;
    return 0;
}

static int hidden(const uint8_t *m, size_t size)
{
    static const char *const names[] = {"zwp_linux_dmabuf_v1", "zwp_keyboard_shortcuts_inhibit_manager_v1"};
    uint32_t n;
    if (size < 16)
        return 0;
    memcpy(&n, m + 12, 4);
    if (n == 0 || n > size - 16)
        return 0;
    for (size_t i = 0; i < 2; i++)
        if (n == strlen(names[i]) + 1 && !memcmp(m + 16, names[i], n))
            return 1;
    return 0;
}

/* Moves whole messages from in to out, and drops the hidden globals. */
static int filter_wayland(struct conn *c, int d)
{
    struct half *h = &c->h[d];
    size_t pos = 0;
    while (h->in_len - pos >= 8) {
        uint32_t obj, w, id;
        memcpy(&obj, h->in + pos, 4);
        memcpy(&w, h->in + pos + 4, 4);
        size_t size = w >> 16;
        unsigned op = w & 0xffff;
        if (size < 8)
            return -1;
        if (h->in_len - pos < size)
            break;
        const uint8_t *m = h->in + pos;
        pos += size;
        if (d == 0 && obj == 1 && op == 1 && size >= 12) { /* wl_display.get_registry */
            memcpy(&id, m + 8, 4);
            if (!is_registry(c, id)) {
                if (c->nregs == 16) { /* the oldest one has long been answered */
                    memmove(c->regs, c->regs + 1, 15 * sizeof *c->regs);
                    c->nregs = 15;
                }
                c->regs[c->nregs++] = id;
            }
        } else if (d == 1 && op == 0 && is_registry(c, obj) && hidden(m, size)) {
            continue;
        }
        if (append(&h->out, &h->out_len, &h->out_cap, m, size))
            return -1;
    }
    if (!pos)
        return 0;
    memmove(h->in, h->in + pos, h->in_len - pos);
    h->in_len -= pos;
    return 0;
}

static int filter_bus(struct conn *c, int d)
{
    struct half *h = &c->h[d];
    while (d == 0 && !c->began) {
        uint8_t *end = h->in_len ? memmem(h->in, h->in_len, "\r\n", 2) : NULL;
        if (!end)
            return h->in_len > 65536 ? -1 : 0;
        size_t n = end - h->in, zero = n && h->in[0] == 0;
        if (n - zero == 16 && !memcmp(h->in + zero, "AUTH EXTERNAL 30", 16)) {
            char uid[16], line[64];
            int k = snprintf(uid, sizeof uid, "%u", getuid());
            size_t o = 0;
            if (zero)
                line[o++] = 0;
            memcpy(line + o, "AUTH EXTERNAL ", 14);
            o += 14;
            for (int i = 0; i < k; i++)
                o += snprintf(line + o, 3, "%02x", uid[i]);
            memcpy(line + o, "\r\n", 2);
            if (append(&h->out, &h->out_len, &h->out_cap, line, o + 2))
                return -1;
        } else if (append(&h->out, &h->out_len, &h->out_cap, h->in, n + 2)) {
            return -1;
        }
        c->began = n - zero == 5 && !memcmp(h->in + zero, "BEGIN", 5);
        h->in_len -= n + 2;
        memmove(h->in, h->in + n + 2, h->in_len);
    }
    if (append(&h->out, &h->out_len, &h->out_cap, h->in, h->in_len))
        return -1;
    h->in_len = 0;
    return 0;
}

static int flush_half(struct conn *c, int d)
{
    struct half *h = &c->h[d];
    while (h->out_off < h->out_len) {
        size_t nf = h->nfds > FDS_PER_SEND ? FDS_PER_SEND : h->nfds;
        union {
            char b[CMSG_SPACE(FDS_PER_SEND * sizeof(int))];
            struct cmsghdr align;
        } u;
        struct iovec v = {h->out + h->out_off, h->out_len - h->out_off};
        struct msghdr m = {.msg_iov = &v, .msg_iovlen = 1};
        if (h->nfds > nf)
            v.iov_len = 1; /* the rest of the descriptors goes with the next bytes */
        if (nf) {
            memset(&u, 0, sizeof u);
            m.msg_control = u.b;
            m.msg_controllen = CMSG_SPACE(nf * sizeof(int));
            struct cmsghdr *cm = CMSG_FIRSTHDR(&m);
            cm->cmsg_level = SOL_SOCKET;
            cm->cmsg_type = SCM_RIGHTS;
            cm->cmsg_len = CMSG_LEN(nf * sizeof(int));
            memcpy(CMSG_DATA(cm), h->fds, nf * sizeof(int));
        }
        ssize_t n = sendmsg(c->fd[!d], &m, MSG_DONTWAIT | MSG_NOSIGNAL);
        if (n < 0)
            return errno == EAGAIN || errno == EINTR ? 0 : -1;
        for (size_t i = 0; i < nf; i++)
            close(h->fds[i]);
        h->nfds -= nf;
        if (h->nfds)
            memmove(h->fds, h->fds + nf, h->nfds * sizeof(int));
        h->out_off += n;
    }
    h->out_off = h->out_len = 0;
    return 0;
}

static int read_half(struct conn *c, int d)
{
    static uint8_t buf[CHUNK];
    struct half *h = &c->h[d];
    union {
        char b[CMSG_SPACE(253 * sizeof(int))];
        struct cmsghdr align;
    } u;
    struct iovec v = {buf, sizeof buf};
    struct msghdr m = {.msg_iov = &v, .msg_iovlen = 1, .msg_control = u.b, .msg_controllen = sizeof u.b};
    ssize_t n = recvmsg(c->fd[d], &m, MSG_DONTWAIT | MSG_CMSG_CLOEXEC);
    if (n < 0)
        return errno == EAGAIN || errno == EINTR ? 0 : -1;
    int bad = 0;
    for (struct cmsghdr *cm = CMSG_FIRSTHDR(&m); cm; cm = CMSG_NXTHDR(&m, cm)) {
        if (cm->cmsg_level != SOL_SOCKET || cm->cmsg_type != SCM_RIGHTS)
            continue;
        size_t k = (cm->cmsg_len - CMSG_LEN(0)) / sizeof(int);
        int *got = (int *)CMSG_DATA(cm);
        if (h->nfds + k > MAX_FDS || grow((void **)&h->fds, &h->fds_cap, h->nfds + k, sizeof(int))) {
            for (size_t i = 0; i < k; i++)
                close(got[i]);
            bad = 1;
            continue;
        }
        memcpy(h->fds + h->nfds, got, k * sizeof(int));
        h->nfds += k;
    }
    if (bad)
        return -1;
    if (!n) {
        h->eof = 1;
        return 0;
    }
    if (h->in_len + n > MAX_PENDING || append(&h->in, &h->in_len, &h->in_cap, buf, n))
        return -1;
    if (c->kind == WAYLAND ? filter_wayland(c, d) : filter_bus(c, d))
        return -1;
    return flush_half(c, d);
}

static void drop(struct conn *c)
{
    for (int d = 0; d < 2; d++) {
        close(c->fd[d]);
        for (size_t i = 0; i < c->h[d].nfds; i++)
            close(c->h[d].fds[i]);
        free(c->h[d].in);
        free(c->h[d].out);
        free(c->h[d].fds);
    }
    free(c);
}

static int dial(const char *path)
{
    struct sockaddr_un a = {.sun_family = AF_UNIX};
    int s = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (s < 0)
        return -1;
    snprintf(a.sun_path, sizeof a.sun_path, "%s", path);
    if (connect(s, (struct sockaddr *)&a, sizeof a)) {
        close(s);
        return -1;
    }
    return s;
}

static int alive(const char *path)
{
    int s = dial(path);
    if (s < 0)
        return 0;
    close(s);
    return 1;
}

static int real_servers_alive(void)
{
    for (int k = 0; k < 2; k++)
        if (have[k] && !alive(real_path[k]))
            return 0;
    return 1;
}

static int64_t now_ms(void)
{
    struct timespec t;
    clock_gettime(CLOCK_BOOTTIME, &t);
    return t.tv_sec * 1000LL + t.tv_nsec / 1000000;
}

static int serve(void)
{
    char lock[128];
    snprintf(lock, sizeof lock, "%s/canva-fix.lock", rt);
    int lk = open(lock, O_WRONLY | O_CREAT | O_CLOEXEC, 0600);
    if (lk < 0 || flock(lk, LOCK_EX | LOCK_NB))
        return 0; /* another one serves this session */
    signal(SIGHUP, SIG_IGN);
    signal(SIGPIPE, SIG_IGN);
    umask(0177);
    int ls[2] = {-1, -1};
    for (int k = 0; k < 2; k++) {
        if (!have[k])
            continue;
        struct sockaddr_un a = {.sun_family = AF_UNIX};
        snprintf(a.sun_path, sizeof a.sun_path, "%s", proxy_path[k]);
        unlink(proxy_path[k]);
        ls[k] = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
        if (ls[k] < 0 || bind(ls[k], (struct sockaddr *)&a, sizeof a) || listen(ls[k], 512)) {
            perror(proxy_path[k]);
            return 1;
        }
    }
    struct conn **cs = NULL;
    struct pollfd *pf = NULL;
    size_t n = 0, cs_cap = 0, pf_cap = 0;
    int missed = 0, paused = 0;
    int64_t probe = now_ms() + PROBE_MS;
    while (missed < MAX_MISSED || n) {
        if (grow((void **)&pf, &pf_cap, 2 + 2 * n, sizeof *pf))
            return 1;
        for (int k = 0; k < 2; k++)
            pf[k] = (struct pollfd){paused ? -1 : ls[k], POLLIN, 0};
        for (size_t i = 0; i < n; i++)
            for (int s = 0; s < 2; s++) {
                short ev = 0;
                if (!cs[i]->h[s].out_len && !cs[i]->h[s].eof)
                    ev |= POLLIN; /* a slow reader stops its sender, not the others */
                if (cs[i]->h[!s].out_len)
                    ev |= POLLOUT;
                /* poll reports a hang-up even when nothing is asked: leave the socket out until it can be served */
                pf[2 + 2 * i + s] = (struct pollfd){ev ? cs[i]->fd[s] : -1, ev, 0};
            }
        int64_t left = probe - now_ms();
        if (paused && left > 200)
            left = 200;
        if (poll(pf, 2 + 2 * n, left > 0 ? (int)left : 0) < 0 && errno != EINTR)
            return 1;
        paused = 0;
        size_t old = n;
        for (size_t i = 0; i < old; i++) {
            struct conn *c = cs[i];
            for (int s = 0; s < 2 && !c->dead; s++) {
                short r = pf[2 + 2 * i + s].revents;
                if ((r & POLLOUT) && flush_half(c, !s))
                    c->dead = 1;
                /* what a peer wrote before it left is still to be read */
                if (!c->dead && (r & (POLLIN | POLLHUP | POLLERR)) && !c->h[s].out_len && !c->h[s].eof && read_half(c, s))
                    c->dead = 1;
                if (!c->dead && (r & (POLLHUP | POLLERR)) && c->h[!s].out_len)
                    c->dead = 1; /* nobody is left to take it */
            }
            for (int d = 0; d < 2; d++)
                if (c->h[d].eof && !c->h[d].out_len)
                    c->dead = 1;
        }
        for (int k = 0; k < 2; k++) {
            if (!(pf[k].revents & POLLIN))
                continue;
            for (;;) {
                int a = accept4(ls[k], NULL, NULL, SOCK_CLOEXEC);
                if (a < 0) {
                    if (errno == EMFILE || errno == ENFILE || errno == ENOMEM || errno == ENOBUFS)
                        paused = 1;
                    break;
                }
                int b = dial(real_path[k]);
                struct conn *c = b < 0 ? NULL : calloc(1, sizeof *c);
                if (!c || grow((void **)&cs, &cs_cap, n + 1, sizeof *cs)) {
                    free(c);
                    close(a);
                    if (b >= 0)
                        close(b);
                    continue;
                }
                c->fd[0] = a;
                c->fd[1] = b;
                c->kind = k;
                cs[n++] = c;
            }
        }
        for (size_t i = 0; i < n;) {
            if (cs[i]->dead) {
                drop(cs[i]);
                cs[i] = cs[--n];
            } else {
                i++;
            }
        }
        if (now_ms() >= probe) {
            missed = real_servers_alive() ? 0 : missed + 1;
            probe = now_ms() + PROBE_MS;
        }
    }
    return 0;
}

static void find_servers(void)
{
    const char *r = getenv("XDG_RUNTIME_DIR"), *w = getenv("WAYLAND_DISPLAY"), *b = getenv("DBUS_SESSION_BUS_ADDRESS");
    if (r && *r && strlen(r) < sizeof rt)
        strcpy(rt, r);
    else
        snprintf(rt, sizeof rt, "/run/user/%u", getuid());
    snprintf(proxy_path[WAYLAND], sizeof proxy_path[0], "%s/wayland-canva", rt);
    snprintf(proxy_path[BUS], sizeof proxy_path[0], "%s/bus-canva", rt);
    if (w && *w && strcmp(w, "wayland-canva") && strcmp(w, proxy_path[WAYLAND])) {
        int n = *w == '/' ? snprintf(real_path[WAYLAND], sizeof real_path[0], "%s", w)
                          : snprintf(real_path[WAYLAND], sizeof real_path[0], "%s/%s", rt, w);
        have[WAYLAND] = n > 0 && (size_t)n < sizeof real_path[0];
    }
    if (!b || !*b) {
        snprintf(real_path[BUS], sizeof real_path[0], "%s/bus", rt);
        have[BUS] = 1;
    } else if (!strncmp(b, "unix:path=", 10)) {
        size_t n = strcspn(b + 10, ",;");
        if (n && n < sizeof real_path[0]) {
            memcpy(real_path[BUS], b + 10, n);
            real_path[BUS][n] = 0;
            have[BUS] = strcmp(real_path[BUS], proxy_path[BUS]) != 0;
        }
    }
}

static int proxies_alive(void)
{
    for (int k = 0; k < 2; k++)
        if (have[k] && !alive(proxy_path[k]))
            return 0;
    return 1;
}

static int run_quiet(char *const argv[], int wait)
{
    pid_t p = fork();
    if (!p) {
        int n = open("/dev/null", O_RDWR);
        for (int i = 0; i < 3 && n >= 0; i++)
            dup2(n, i);
        if (!wait)
            setsid();
        execvp(argv[0], argv);
        _exit(127);
    }
    int st = 0;
    if (p < 0)
        return -1;
    if (!wait)
        return 0;
    while (waitpid(p, &st, 0) < 0)
        if (errno != EINTR)
            return -1;
    return WIFEXITED(st) ? WEXITSTATUS(st) : -1;
}

static void start_proxy(char *self)
{
    static const char *const keep[] = {"WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"};
    char env[3][256];
    char *a[24] = {"systemd-run", "--user", "--quiet", "--collect", "--unit=canva-proxy",
                   "-p", "Restart=on-failure", "-p", "RestartSec=0",
                   /* if a window manager kills a hung Canva, it kills this process: clean up, so the next start works */
                   "-p", "ExecStopPost=-" MANAGER " stop"};
    int n = 11;
    for (int i = 0; i < 3; i++) {
        const char *v = getenv(keep[i]);
        if (v && (size_t)snprintf(env[i], sizeof env[i], "--setenv=%s=%s", keep[i], v) < sizeof env[i])
            a[n++] = env[i];
    }
    a[n++] = self;
    a[n++] = "--proxy";
    a[n] = NULL;
    if (run_quiet(a, 1)) {
        char *d[] = {self, "--proxy", NULL};
        run_quiet(d, 0);
    }
    for (int i = 0; i < 250 && !proxies_alive(); i++)
        nanosleep(&(struct timespec){0, 20000000}, NULL);
}

/* The packaged runtime is shared by all users; the manager looks for it here. */
static void link_runtime(void)
{
    const char *data = getenv("XDG_DATA_HOME"), *home = getenv("HOME");
    char base[3072], p[3300];
    if (access(RUNTIME "/bin/darling", X_OK) || !home || !*home)
        return;
    int n = data && *data == '/' ? snprintf(base, sizeof base, "%s/canva-linux/runtimes", data)
                                 : snprintf(base, sizeof base, "%s/.local/share/canva-linux/runtimes", home);
    if (n < 0 || (size_t)n >= sizeof base)
        return;
    for (char *s = base + 1; *s; s++)
        if (*s == '/') {
            *s = 0;
            mkdir(base, 0700);
            *s = '/';
        }
    mkdir(base, 0700);
    snprintf(p, sizeof p, "%s/system", base);
    if (symlink(RUNTIME, p) && errno != EEXIST)
        return;
    snprintf(p, sizeof p, "%s/current", base);
    int first = !symlink("system", p); /* a build the user chose stays in use */
    char now[16];
    ssize_t len = readlink(p, now, sizeof now);
    if (len == 6 && !memcmp(now, "system", 6))
        setenv("DARLING_NONROOT", "1", 1); /* its files are root's: this lets a guest change its own copy of them */
    if (!first)
        return;
    char *soft[] = {MANAGER, "config", "--gpu", "software", NULL};
    run_quiet(soft, 1); /* first start on this account: the drawing path that works everywhere */
}

/* xdg-open outside the big desktops does not unquote the program name, so the
 * canva:// link of the sign-in would not come back. */
static void fix_menu_entry(void)
{
    /* what earlier versions wrote; the second one also went past this launcher */
    static const char *const old[] = {"\nExec=\"canva-linux\" run", "\nExec=\"" MANAGER "\" run"};
    static const char good[] = "\nExec=canva-linux run";
    const char *bad = old[0];
    const char *data = getenv("XDG_DATA_HOME"), *home = getenv("HOME");
    char p[3400], t[3410], buf[16384], *at;
    int n = data && *data == '/'
                ? snprintf(p, sizeof p, "%s/applications/io.github.canva_for_linux.Canva.desktop", data)
                : snprintf(p, sizeof p, "%s/.local/share/applications/io.github.canva_for_linux.Canva.desktop", home ? home : "");
    if (n < 0 || (size_t)n >= sizeof p)
        return;
    FILE *f = fopen(p, "re");
    if (!f)
        return;
    size_t len = fread(buf, 1, sizeof buf - 1, f);
    fclose(f);
    buf[len] = 0;
    if (len == sizeof buf - 1)
        return;
    if (!(at = strstr(buf, bad)) && !(at = strstr(buf, bad = old[1])))
        return;
    snprintf(t, sizeof t, "%s.new", p);
    if (!(f = fopen(t, "we")))
        return;
    fprintf(f, "%.*s%s%s", (int)(at - buf), buf, good, at + strlen(bad));
    if (fclose(f) || rename(t, p))
        unlink(t);
}

int main(int argc, char **argv)
{
    char self[4096];
    ssize_t n = readlink("/proc/self/exe", self, sizeof self - 1);
    if (n < 0)
        return perror("/proc/self/exe"), 1;
    self[n] = 0;
    find_servers();
    if (argc == 2 && !strcmp(argv[1], "--proxy"))
        return serve();
    setenv("CANVA_LINUX_LAUNCHER", self, 1); /* what menu entries have to start */
    if (getuid()) {
        link_runtime();
        fix_menu_entry();
    }
    if (argc < 2 || !strcmp(argv[1], "run") || !strcmp(argv[1], "gui")) {
        if (!proxies_alive())
            start_proxy(self);
        char bus[160];
        snprintf(bus, sizeof bus, "unix:path=%s", proxy_path[BUS]);
        if (have[WAYLAND] && alive(proxy_path[WAYLAND]))
            setenv("WAYLAND_DISPLAY", "wayland-canva", 1);
        if (have[BUS] && alive(proxy_path[BUS]))
            setenv("DBUS_SESSION_BUS_ADDRESS", bus, 1);
    }
    argv[0] = "canva-linux";
    execv(MANAGER, argv);
    perror(MANAGER);
    return 127;
}
