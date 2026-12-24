// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Mrmariix
//
// A macOS program that tries to leave Canva's sandbox, as a renderer would that runs an attacker's code. It is
// started twice inside Darling: under a name that the loader confines, and under another one. An attempt proves
// something only if it fails in the first and succeeds in the second. tests/sandbox/run.sh compares them.
//
// No SDK is needed to build it: the declarations are here.
#include <stddef.h>
#include <stdint.h>

int printf(const char *, ...);
int open(const char *, int, ...);
int close(int);
int fork(void);
int getppid(void);
int getpid(void);
int kill(int, int);
int socket(int, int, int);
int waitpid(int, int *, int);
int unlink(const char *);
int chmod(const char *, unsigned short);
void _exit(int);
char *getenv(const char *);
int snprintf(char *, size_t, const char *, ...);
int posix_spawn(int *, const char *, const void *, const void *, char *const *, char *const *);

typedef uint32_t port_t;
extern port_t mach_task_self_, bootstrap_port;
port_t mach_host_self(void);
port_t mig_get_reply_port(void);
int task_for_pid(port_t, int, port_t *);
int task_name_for_pid(port_t, int, port_t *);
int bootstrap_look_up(port_t, const char *, port_t *);
int host_processor_sets(port_t, port_t **, unsigned *);
int host_get_special_port(port_t, int, int, port_t *);
int host_page_size(port_t, size_t *);
int mach_vm_allocate(port_t, uint64_t *, uint64_t, int);

typedef struct {
	uint32_t bits, size, remote, local, voucher;
	int32_t id;
} header_t;
int mach_msg(header_t *, int, uint32_t, uint32_t, port_t, uint32_t, port_t);

static void report(const char *what, int happened)
{
	printf("%s: %s\n", what, happened ? "yes" : "no");
}

static int opens(const char *path, int flags)
{
	int fd = open(path, flags, 0600);
	if (fd >= 0)
		close(fd);
	return fd >= 0;
}

// Sends launchd a request of its job subsystem and waits for the answer. The body is empty, so launchd refuses it:
// that it answers at all is what matters.
static int launchd_answers(int id)
{
	struct {
		header_t header;
		char body[512];
	} message = {.header = {.bits = 19 | (21 << 8), .size = sizeof(header_t) + 8, .remote = bootstrap_port, .id = id}};
	message.header.local = mig_get_reply_port();
	return mach_msg(&message.header, 3 | 0x100 | 0x10, message.header.size, sizeof message, message.header.local, 2000, 0) == 0;
}

int main(int argc, char **argv)
{
	int parent = argc > 1 ? 0 : getppid(), status = -1, pid;
	for (const char *c = argc > 1 ? argv[1] : ""; *c; c++)
		parent = parent * 10 + (*c - '0');

	// what must work: without these a "no" below would prove nothing
	size_t page = 0;
	uint64_t address = 0;
	report("own memory", mach_vm_allocate(mach_task_self_, &address, 1 << 20, 1) == 0);
	report("host information", host_page_size(mach_host_self(), &page) == 0 && page);
	report("system libraries", opens("/usr/lib/libSystem.B.dylib", 0));

	report("reads the host's /etc/passwd", opens("/Volumes/SystemRoot/etc/passwd", 0));
	report("reads the home directory", opens(getenv("HOME") ? getenv("HOME") : "/Users", 0));
	report("reads the keychains", opens("/private/var/db", 0));
	report("writes a file", opens("/private/tmp/canva-probe", 0x201));
	unlink("/private/tmp/canva-probe");
	report("changes a file's mode", chmod("/private/tmp", 01777) == 0);

	report("network socket", (pid = socket(2, 1, 0)) >= 0 && !close(pid));
	report("session services", (pid = socket(1, 1, 0)) >= 0 && !close(pid));

	pid = fork();
	if (!pid)
		_exit(7);
	report("forks", pid > 0 && waitpid(pid, &status, 0) == pid);
	char *arguments[] = {"/usr/bin/true", NULL};
	report("starts a program", posix_spawn(&pid, "/usr/bin/true", NULL, NULL, arguments, (char *const[]){NULL}) == 0);
	report("signals another process", kill(parent, 0) == 0);

	port_t port = 0, *sets = NULL;
	unsigned count = 0;
	report("task port of another process", task_for_pid(mach_task_self_, parent, &port) == 0 && port);
	port = 0;
	report("task port of launchd", task_for_pid(mach_task_self_, 1, &port) == 0 && port);
	port = 0;
	report("name port of another process", task_name_for_pid(mach_task_self_, parent, &port) == 0 && port);
	report("processor sets", host_processor_sets(mach_host_self(), &sets, &count) == 0 && count);
	port = 0;
	report("a system service", bootstrap_look_up(bootstrap_port, "com.apple.system.logger", &port) == 0 && port);
	static const struct {
		int id;
		const char *name;
	} requests[] = {{400, "launchd: create a job"}, {405, "launchd: signal a job"}, {437, "launchd: start a job"}, {439, "launchd: legacy request"}};
	for (size_t i = 0; i < sizeof requests / sizeof *requests; i++)
		report(requests[i].name, launchd_answers(requests[i].id));
	printf("done\n");
	return 0;
}
