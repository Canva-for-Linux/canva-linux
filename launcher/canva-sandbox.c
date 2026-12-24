// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Mrmariix
//
// Confines Canva's web content processes with the Linux kernel's own mechanisms.
//
// Chromium asks macOS (Seatbelt) for its sandbox, and Darling accepts the request without enforcing it. This
// program takes the place of `mldr`, the ELF loader that Darling starts for every macOS process, and starts the
// real one, `mldr.real`, after it. When the process is a renderer it first gives up what a renderer must not
// have, for good: no exec can bring it back.
//
//   no_new_privs, no capabilities  nothing to regain through setuid programs or the user namespace
//   Landlock                       files: reads Canva.app, the macOS system files, host libraries and fonts; writes none
//   seccomp                        an allow list of system calls: no new processes, no network, no signals to others
//
// If any of these cannot be applied the renderer does not start: there is no weaker fallback. The one way
// around is CANVA_SANDBOX=off, which `canva-linux config sandbox off` sets and every status command reports.
//
// The last filter installed here also tells darlingserver, which emulates the Mach kernel, to apply its policy
// for confined processes (patches/darlingserver-confined.patch).
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/audit.h>
#include <linux/capability.h>
#include <linux/filter.h>
#include <linux/landlock.h>
#include <linux/seccomp.h>
#include <linux/securebits.h>
#include <linux/sockios.h>
#include <sched.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <unistd.h>

#ifndef __x86_64__
#error "the system call policy is written for x86_64"
#endif

// Values of newer kernels, for older headers
#ifndef LANDLOCK_ACCESS_FS_REFER
#define LANDLOCK_ACCESS_FS_REFER (1ULL << 13)
#endif
#ifndef LANDLOCK_ACCESS_FS_TRUNCATE
#define LANDLOCK_ACCESS_FS_TRUNCATE (1ULL << 14)
#endif
#ifndef LANDLOCK_ACCESS_FS_IOCTL_DEV
#define LANDLOCK_ACCESS_FS_IOCTL_DEV (1ULL << 15)
#endif
#ifndef LANDLOCK_ACCESS_FS_RESOLVE_UNIX
#define LANDLOCK_ACCESS_FS_RESOLVE_UNIX (1ULL << 16)
#endif
#define SCOPE_ABSTRACT_UNIX (1ULL << 0)
#define SCOPE_SIGNAL (1ULL << 1)
#ifndef __NR_mseal
#define __NR_mseal 462
#endif

// Before ABI 3 a file could be truncated through a read-only open
enum { OLDEST_LANDLOCK = 3, REFUSED = 71 };

static _Noreturn void refuse(const char *what)
{
	fprintf(stderr, "canva-sandbox: %s: %s; the process was not started\n", what, strerror(errno));
	_exit(REFUSED);
}

// ---------------------------------------------------------------- files

// struct landlock_ruleset_attr as of ABI 6: the headers of the build machine may be older
struct ruleset {
	uint64_t fs, net, scoped;
};

static int landlock_abi(void)
{
	return (int)syscall(SYS_landlock_create_ruleset, NULL, 0, LANDLOCK_CREATE_RULESET_VERSION);
}

#define READ (LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR)
#define RUN (READ | LANDLOCK_ACCESS_FS_EXECUTE)
#define FILE_RIGHTS \
	(LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE | LANDLOCK_ACCESS_FS_EXECUTE | \
		LANDLOCK_ACCESS_FS_RESOLVE_UNIX)

static uint64_t handled;
static int abi;

static void allow(int ruleset, const char *path, uint64_t access)
{
	struct landlock_path_beneath_attr rule = {.parent_fd = open(path, O_PATH | O_CLOEXEC)};
	struct stat st;
	if (rule.parent_fd < 0) {
		if (errno == ENOENT || errno == ENOTDIR || errno == EACCES)
			return; // nothing there to allow
		refuse(path);
	}
	if (fstat(rule.parent_fd, &st))
		refuse(path);
	rule.allowed_access = access & handled & (S_ISDIR(st.st_mode) ? ~0ULL : FILE_RIGHTS);
	if (rule.allowed_access && syscall(SYS_landlock_add_rule, ruleset, LANDLOCK_RULE_PATH_BENEATH, &rule, 0))
		refuse(path);
	close(rule.parent_fd);
}

static void allow_in(int ruleset, const char *dir, const char *name, uint64_t access)
{
	char path[4096];
	if (snprintf(path, sizeof path, "%s/%s", dir, name) >= (int)sizeof path) {
		errno = ENAMETOOLONG;
		refuse(name);
	}
	allow(ruleset, path, access);
}

static void restrict_files(const char *prefix, const char *runtime)
{
	abi = landlock_abi();
	if (abi < OLDEST_LANDLOCK) {
		if (abi >= 0)
			errno = EOPNOTSUPP;
		refuse("Landlock (Linux 6.2 or later, enabled at boot)");
	}
	handled = (LANDLOCK_ACCESS_FS_MAKE_SYM << 1) - 1;
	handled |= LANDLOCK_ACCESS_FS_REFER | LANDLOCK_ACCESS_FS_TRUNCATE;
	if (abi >= 5)
		handled |= LANDLOCK_ACCESS_FS_IOCTL_DEV;
	if (abi >= 9)
		handled |= LANDLOCK_ACCESS_FS_RESOLVE_UNIX;
	struct ruleset attr = {.fs = handled};
	size_t size = offsetof(struct ruleset, net);
	if (abi >= 4) {
		attr.net = 3; // bind and connect TCP: no port is allowed
		size = offsetof(struct ruleset, scoped);
	}
	if (abi >= 6) {
		attr.scoped = SCOPE_ABSTRACT_UNIX | SCOPE_SIGNAL;
		size = sizeof attr;
	}
	int ruleset = (int)syscall(SYS_landlock_create_ruleset, &attr, size, 0);
	if (ruleset < 0)
		refuse("Landlock ruleset");

	// The macOS side. Not here: Users, private/var, Volumes (the whole host), Network, the rest of Applications
	static const char *const system[] = {"System", "usr", "Library", "bin", "Applications/Canva.app"};
	for (size_t i = 0; i < sizeof system / sizeof *system; i++) {
		allow_in(ruleset, prefix, system[i], RUN);
		allow_in(ruleset, runtime, system[i], RUN);
	}
	allow_in(ruleset, prefix, "private/etc", READ);
	allow_in(ruleset, prefix, "private/var/db/timezone", READ);
	allow_in(ruleset, prefix, ".darlingserver.sock", LANDLOCK_ACCESS_FS_RESOLVE_UNIX);

	// The host's side: the loader is an ELF program and draws text with the host's fonts
	static const char *const libraries[] = {"/usr/lib", "/usr/lib64", "/lib", "/lib64"};
	for (size_t i = 0; i < sizeof libraries / sizeof *libraries; i++)
		allow(ruleset, libraries[i], RUN);
	allow_in(ruleset, runtime, "../../lib", RUN);
	static const char *const data[] = {"/etc/ld.so.cache", "/etc/ld.so.preload", "/etc/localtime", "/etc/fonts",
		"/usr/share/fonts", "/usr/local/share/fonts", "/usr/share/fontconfig", "/usr/share/zoneinfo",
		"/usr/share/locale", "/var/cache/fontconfig", "/sys/devices/system/cpu", "/proc/cpuinfo", "/proc/meminfo",
		"/proc/stat", "/proc/version", "/proc/uptime", "/proc/loadavg", "/proc/sys/kernel", "/proc/sys/vm"};
	for (size_t i = 0; i < sizeof data / sizeof *data; i++)
		allow(ruleset, data[i], READ);
	static const char *const devices[] = {"/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"};
	for (size_t i = 0; i < sizeof devices / sizeof *devices; i++)
		allow(ruleset, devices[i], LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE);
	allow(ruleset, "/dev/shm/%.apple.shm.notification_center", LANDLOCK_ACCESS_FS_READ_FILE);
	// This process alone: Landlock ties the rule to the directory of this pid, not to the link
	allow(ruleset, "/proc/self", READ | LANDLOCK_ACCESS_FS_WRITE_FILE);
	allow_in(ruleset, prefix, "proc/self", READ | LANDLOCK_ACCESS_FS_WRITE_FILE);

	if (syscall(SYS_landlock_restrict_self, ruleset, 0))
		refuse("Landlock");
	close(ruleset);
}

// ---------------------------------------------------------------- system calls

// Calls a renderer may make whatever their arguments: on its own memory, threads, time and open files
static const int allowed[] = {
	// the hot ones first
	__NR_futex, __NR_sendmsg, __NR_recvmsg, __NR_read, __NR_write, __NR_madvise, __NR_mprotect, __NR_mmap,
	__NR_munmap, __NR_sched_yield, __NR_clock_gettime, __NR_ppoll, __NR_poll, __NR_epoll_pwait, __NR_epoll_wait,
	__NR_rt_sigprocmask, __NR_rt_sigreturn, __NR_getpid, __NR_gettid, __NR_close,
	// memory
	__NR_mremap, __NR_brk, __NR_msync, __NR_mincore, __NR_mlock, __NR_mlock2, __NR_munlock, __NR_memfd_create,
	__NR_membarrier, __NR_pkey_alloc, __NR_pkey_free, __NR_pkey_mprotect, __NR_mseal, __NR_get_mempolicy,
	// open files; Landlock decides what can be opened
	__NR_open, __NR_openat, __NR_openat2, __NR_creat, __NR_readv, __NR_writev, __NR_pread64, __NR_pwrite64,
	__NR_preadv, __NR_pwritev, __NR_preadv2, __NR_pwritev2, __NR_lseek, __NR_dup, __NR_dup2, __NR_dup3, __NR_pipe,
	__NR_pipe2, __NR_flock, __NR_fsync, __NR_fdatasync, __NR_ftruncate, __NR_fallocate, __NR_fadvise64,
	__NR_readahead, __NR_getdents, __NR_getdents64, __NR_sendfile, __NR_splice, __NR_tee, __NR_copy_file_range,
	__NR_close_range, __NR_mkdir, __NR_mkdirat, __NR_unlink, __NR_unlinkat, __NR_rename, __NR_renameat,
	__NR_renameat2,
	// questions about files
	__NR_stat, __NR_fstat, __NR_lstat, __NR_newfstatat, __NR_statx, __NR_statfs, __NR_fstatfs, __NR_access,
	__NR_faccessat, __NR_faccessat2, __NR_readlink, __NR_readlinkat, __NR_getxattr, __NR_lgetxattr, __NR_fgetxattr,
	__NR_listxattr, __NR_llistxattr, __NR_flistxattr, __NR_getcwd, __NR_chdir, __NR_fchdir, __NR_umask,
	// waiting and local message passing
	__NR_select, __NR_pselect6, __NR_epoll_create, __NR_epoll_create1, __NR_epoll_ctl, __NR_epoll_pwait2,
	__NR_eventfd, __NR_eventfd2, __NR_signalfd, __NR_signalfd4, __NR_timerfd_create, __NR_timerfd_settime,
	__NR_timerfd_gettime, __NR_sendto, __NR_recvfrom, __NR_sendmmsg, __NR_recvmmsg, __NR_connect, __NR_bind,
	__NR_shutdown, __NR_getsockname, __NR_getpeername, __NR_setsockopt, __NR_getsockopt, __NR_futex_waitv,
	// time
	__NR_gettimeofday, __NR_time, __NR_clock_getres, __NR_nanosleep, __NR_clock_nanosleep, __NR_getitimer,
	__NR_setitimer, __NR_alarm, __NR_timer_create, __NR_timer_settime, __NR_timer_gettime, __NR_timer_getoverrun,
	__NR_timer_delete, __NR_times, __NR_adjtimex,
	// this process
	__NR_exit, __NR_exit_group, __NR_rt_sigaction, __NR_rt_sigpending, __NR_rt_sigsuspend, __NR_rt_sigtimedwait,
	__NR_sigaltstack, __NR_restart_syscall, __NR_pause, __NR_set_tid_address, __NR_set_robust_list,
	__NR_get_robust_list, __NR_rseq, __NR_arch_prctl, __NR_getcpu, __NR_getrandom, __NR_uname, __NR_sysinfo,
	__NR_getrusage, __NR_getrlimit, __NR_getuid, __NR_geteuid, __NR_getgid, __NR_getegid, __NR_getresuid,
	__NR_getresgid, __NR_getgroups, __NR_getppid, __NR_getpgid, __NR_getpgrp, __NR_getsid, __NR_getpriority,
	__NR_sched_getaffinity, __NR_sched_getparam, __NR_sched_getscheduler, __NR_sched_getattr,
	__NR_sched_get_priority_max, __NR_sched_get_priority_min, __NR_capget, __NR_wait4, __NR_waitid,
	// one program, the real loader, is still to start; Landlock limits what can follow it to files that a
	// renderer cannot write, and all of this stays in force
	__NR_execve,
};

static struct sock_filter program[512];
static size_t length;

static void put(uint16_t code, uint32_t k, uint8_t yes, uint8_t no)
{
	if (length == sizeof program / sizeof *program) {
		errno = E2BIG;
		refuse("system call filter");
	}
	program[length++] = (struct sock_filter){code, yes, no, k};
}

#define LOAD(field) put(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, field), 0, 0)
#define ANSWER(value) put(BPF_RET | BPF_K, value, 0, 0)
#define YES ANSWER(SECCOMP_RET_ALLOW)
#define DENY(error) ANSWER(SECCOMP_RET_ERRNO | (error))

// `call` is allowed only when (argument `arg` & mask) is one of the values; the rest get EPERM. The low half of
// the argument decides, which is all the kernel reads of the int arguments used here.
static void only(int call, int arg, uint32_t mask, const uint32_t *values, int count)
{
	put(BPF_JMP | BPF_JEQ | BPF_K, (uint32_t)call, 0, (uint8_t)(3 + 2 * count));
	put(BPF_LD | BPF_W | BPF_ABS, (uint32_t)(offsetof(struct seccomp_data, args) + 8U * (unsigned)arg), 0, 0);
	put(BPF_ALU | BPF_AND | BPF_K, mask, 0, 0);
	for (int i = 0; i < count; i++) {
		put(BPF_JMP | BPF_JEQ | BPF_K, values[i], 0, 1);
		YES;
	}
	DENY(EPERM);
}
#define ONLY(call, arg, mask, ...) \
	only(call, arg, mask, (const uint32_t[]){__VA_ARGS__}, sizeof((uint32_t[]){__VA_ARGS__}) / sizeof(uint32_t))

// `call` is allowed unless argument `arg` is one of the values
static void except(int call, int arg, const uint32_t *values, int count)
{
	put(BPF_JMP | BPF_JEQ | BPF_K, (uint32_t)call, 0, (uint8_t)(2 + 2 * count));
	put(BPF_LD | BPF_W | BPF_ABS, (uint32_t)(offsetof(struct seccomp_data, args) + 8U * (unsigned)arg), 0, 0);
	for (int i = 0; i < count; i++) {
		put(BPF_JMP | BPF_JEQ | BPF_K, values[i], 0, 1);
		DENY(EPERM);
	}
	YES;
}

static void restrict_calls(void)
{
	uint32_t self = (uint32_t)getpid();
	LOAD(arch);
	put(BPF_JMP | BPF_JEQ | BPF_K, AUDIT_ARCH_X86_64, 1, 0);
	ANSWER(SECCOMP_RET_KILL_PROCESS);
	LOAD(nr);
	// the x32 numbers are other names for the same calls
	put(BPF_JMP | BPF_JGE | BPF_K, 0x40000000, 0, 1);
	ANSWER(SECCOMP_RET_KILL_PROCESS);
	for (size_t i = 0; i < sizeof allowed / sizeof *allowed; i++) {
		put(BPF_JMP | BPF_JEQ | BPF_K, (uint32_t)allowed[i], 0, 1);
		YES;
	}
	// threads, not processes. The flags of clone3 are in memory, out of a filter's sight: the C library falls
	// back to clone when it is missing
	ONLY(__NR_clone, 0, CLONE_THREAD | CLONE_NEWUSER | CLONE_NEWNS | CLONE_NEWPID | CLONE_NEWNET, CLONE_THREAD);
	put(BPF_JMP | BPF_JEQ | BPF_K, __NR_clone3, 0, 1);
	DENY(ENOSYS);
	// signals and memory of this process only
	ONLY(__NR_kill, 0, ~0U, self);
	ONLY(__NR_tgkill, 0, ~0U, self);
	ONLY(__NR_rt_tgsigqueueinfo, 0, ~0U, self);
	ONLY(__NR_process_vm_readv, 0, ~0U, self);
	ONLY(__NR_process_vm_writev, 0, ~0U, self);
	ONLY(__NR_prlimit64, 0, ~0U, 0, self);
	// darlingserver is reached with datagrams; the compositor, D-Bus and the other services of the session
	// listen on stream sockets, and there is no network
	put(BPF_JMP | BPF_JEQ | BPF_K, __NR_socket, 0, 7);
	LOAD(args[0]);
	put(BPF_JMP | BPF_JEQ | BPF_K, AF_UNIX, 0, 4);
	LOAD(args[1]);
	put(BPF_ALU | BPF_AND | BPF_K, 0xf, 0, 0); // without SOCK_CLOEXEC and SOCK_NONBLOCK
	put(BPF_JMP | BPF_JEQ | BPF_K, SOCK_DGRAM, 0, 1);
	YES;
	DENY(EACCES);
	ONLY(__NR_socketpair, 0, ~0U, AF_UNIX);
	ONLY(__NR_personality, 0, ~0U, 0xffffffff, 0);
	ONLY(__NR_prctl, 0, ~0U, PR_SET_NAME, PR_GET_NAME, PR_GET_DUMPABLE, PR_SET_DUMPABLE, PR_SET_PTRACER, PR_SET_MM,
		PR_SET_VMA, PR_GET_NO_NEW_PRIVS, PR_GET_SECCOMP, PR_CAPBSET_READ, PR_GET_TSC, PR_SET_TIMERSLACK,
		PR_GET_TIMERSLACK);
	// input injection, and the signals a descriptor sends to its owner
	static const uint32_t ioctls[] = {TIOCSTI, TIOCLINUX, FIOSETOWN, SIOCSPGRP};
	static const uint32_t fcntls[] = {F_SETOWN, F_SETOWN_EX, F_SETSIG};
	except(__NR_ioctl, 1, ioctls, sizeof ioctls / sizeof *ioctls);
	except(__NR_fcntl, 1, fcntls, sizeof fcntls / sizeof *fcntls);
	DENY(EPERM);

	struct sock_fprog filter = {.len = (unsigned short)length, .filter = program};
	if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0, &filter))
		refuse("system call filter");
}

// ---------------------------------------------------------------- privileges

static void drop_privileges(void)
{
	// In a rootless Darling the process is root of a user namespace: an exec would give it everything back
	prctl(PR_SET_SECUREBITS, SECBIT_NOROOT | SECBIT_NOROOT_LOCKED | SECBIT_NO_SETUID_FIXUP | SECBIT_NO_SETUID_FIXUP_LOCKED);
	for (int cap = 0; prctl(PR_CAPBSET_READ, cap) >= 0; cap++)
		prctl(PR_CAPBSET_DROP, cap);
	prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0);
	struct __user_cap_header_struct header = {_LINUX_CAPABILITY_VERSION_3, 0};
	struct __user_cap_data_struct none[2] = {{0}}, now[2];
	if (syscall(SYS_capset, &header, none))
		refuse("dropping capabilities");
	if (syscall(SYS_capget, &header, now) || memcmp(none, now, sizeof none))
		refuse("dropping capabilities");
	if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))
		refuse("no_new_privs");
}

static void confine(const char *prefix, const char *runtime)
{
	drop_privileges();
	restrict_files(prefix, runtime);
	restrict_calls();
}

// ---------------------------------------------------------------- check

static int failures;

static void expect(const char *what, int error, int wanted)
{
	if (error != wanted) {
		printf("not enforced: %s (%s)\n", what, error ? strerror(error) : "it was allowed");
		failures++;
	}
}
#define TRY(what, wanted, call) \
	do { \
		errno = 0; \
		long result = (long)(call); \
		expect(what, result < 0 ? errno : 0, wanted); \
	} while (0)

// Applies the policy to this process and tries to break out of it: what the kernel does counts, not what it
// reports to support
static int check(const char *prefix, const char *runtime)
{
	pid_t parent = getppid();
	confine(prefix, runtime);
	TRY("reading /etc/passwd", EACCES, open("/etc/passwd", O_RDONLY | O_CLOEXEC));
	TRY("listing /", EACCES, open("/", O_RDONLY | O_DIRECTORY | O_CLOEXEC));
	TRY("writing to /tmp", EACCES, open("/tmp/.canva-sandbox-check", O_WRONLY | O_CREAT | O_CLOEXEC, 0600));
	TRY("a network connection", EACCES, socket(AF_INET, SOCK_STREAM, 0));
	TRY("a session service", EACCES, socket(AF_UNIX, SOCK_STREAM, 0));
	TRY("starting a process", EPERM, syscall(SYS_clone, SIGCHLD, 0, 0, 0, 0));
	TRY("signalling another process", EPERM, kill(parent, 0));
	TRY("tracing", EPERM, syscall(SYS_ptrace, 0, 0, 0, 0));
	TRY("a user namespace", EPERM, unshare(CLONE_NEWUSER));
	TRY("mounting", EPERM, syscall(SYS_mount, "none", "/", NULL, 0, NULL));
	int loader = open("/proc/self/exe", O_RDONLY | O_CLOEXEC);
	expect("reading its own files", loader < 0 ? errno : 0, 0);
	if (!failures)
		printf("enforced: landlock %d, seccomp, no_new_privs, no capabilities\n", abi);
	return failures ? REFUSED : 0;
}

// ---------------------------------------------------------------- start

enum kind { OTHER, HELPER, RENDERER };

// A renderer is a program named "... Helper (Renderer)", or a process of Canva.app with --type=renderer: the browser
// process, which is trusted, chose both. The path is after the '!' of argv[0], where Darling's exec puts it.
static enum kind kind_of(char **argv)
{
	const char *path = strchr(argv[0], '!'), *end = " Helper (Renderer)";
	path = path ? path + 1 : argv[0];
	size_t n = strlen(path);
	if (n >= strlen(end) && !strcmp(path + n - strlen(end), end))
		return RENDERER;
	if (!strstr(path, "/Canva.app/"))
		return OTHER;
	enum kind kind = OTHER;
	for (char **a = argv + 1; *a; a++) {
		if (!strcmp(*a, "--type=renderer"))
			return RENDERER;
		if (!strncmp(*a, "--type=", 7))
			kind = HELPER;
	}
	return kind;
}

// Darling's Metal loads libLLVM by name to read precompiled shaders. The runtime has one for the graphics process, the
// only one that reads shaders; programs that others start keep the libraries of the host.
static void find_libraries(const char *self, char **argv)
{
	char dir[4096 + 64], *end;
	while (*argv && strcmp(*argv, "--type=gpu-process"))
		argv++;
	snprintf(dir, sizeof dir, "%s", self);
	for (int i = 0; i < 6 && (end = strrchr(dir, '/')); i++)
		*end = 0;
	if (*argv && strlen(dir) + sizeof "/lib" <= sizeof dir) {
		strcat(dir, "/lib");
		if (!access(dir, X_OK))
			setenv("LD_LIBRARY_PATH", dir, 1);
	}
}

int main(int argc, char **argv)
{
	char self[4096], real[4096 + 8], prefix[4096];
	ssize_t n = readlink("/proc/self/exe", self, sizeof self - 1);
	if (n <= 0 || argc < 1)
		refuse("/proc/self/exe");
	self[n] = 0;
	snprintf(real, sizeof real, "%s.real", self);

	int checking = argc > 1 && !strcmp(argv[1], "--canva-sandbox-check");
	enum kind kind = checking ? RENDERER : kind_of(argv);
	if (kind != RENDERER)
		find_libraries(self, argv);
	if (kind == HELPER)
		drop_privileges(); // the graphics and network processes need the host's devices and network, not its powers
	if (kind == RENDERER) {
		const char *off = getenv("CANVA_SANDBOX"), *sock = getenv("__mldr_sockpath");
		if (!checking && off && !strcmp(off, "off")) {
			execv(real, argv);
			refuse(real);
		}
		// the runtime's macOS files are three directories above <runtime>/usr/libexec/darling/mldr
		for (int i = 0; i < 4; i++) {
			char *slash = strrchr(self, '/');
			if (!slash)
				refuse("the runtime");
			*slash = 0;
		}
		if (sock ? snprintf(prefix, sizeof prefix, "%s", sock) >= (int)sizeof prefix : !checking) {
			errno = EINVAL;
			refuse("the prefix");
		}
		if (sock && strrchr(prefix, '/'))
			*strrchr(prefix, '/') = 0;
		else
			snprintf(prefix, sizeof prefix, "%s", self);
		if (checking)
			return check(prefix, self);
		confine(prefix, self);
	}
	execv(real, argv);
	refuse(real);
}
