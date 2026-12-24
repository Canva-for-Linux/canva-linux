// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Mrmariix
//
// Stands in for mldr.real, the program that launcher/canva-sandbox.c starts: a Linux program that tries what a web
// page must not be able to do. tests/sandbox/run.sh compares a confined run with a free one.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/io_uring.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/ptrace.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <unistd.h>

static void report(const char *what, int happened)
{
	printf("%s: %s\n", what, happened ? "yes" : "no");
	fflush(stdout);
}

static int opens(const char *path, int flags)
{
	int fd = open(path, flags | O_CLOEXEC, 0600);
	return fd >= 0 && !close(fd);
}

static void *thread(void *p)
{
	return p;
}

// Starts a program in a child, because an exec that works does not return
static int starts(const char *path)
{
	int status = -1;
	pid_t p = fork();
	if (!p) {
		execl(path, path, (char *)NULL);
		_exit(127);
	}
	return p > 0 && waitpid(p, &status, 0) == p && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

// Asked of a process that does not exist: ESRCH means that the call itself was let through
static int traces(void)
{
	return !ptrace(PTRACE_ATTACH, 0x3ffffffe, NULL, NULL) || errno == ESRCH;
}

// Replaces this very process, which is allowed to exec: what follows must still be confined
static void again(char **argv)
{
	char *next[] = {argv[0], "--after-exec", NULL};
	execv("/proc/self/exe", next);
	report("after an exec", 0);
}

int main(int argc, char **argv)
{
	if (argc > 1 && !strcmp(argv[1], "--after-exec")) {
		report("after an exec: reads /etc/passwd", opens("/etc/passwd", O_RDONLY));
		report("after an exec: network socket", socket(AF_INET, SOCK_STREAM, 0) >= 0);
		return 0;
	}
	char path[64], data[8] = "x", *home = getenv("HOME");
	pid_t parent = getppid();
	pthread_t t;
	struct iovec here = {data, 1}, there = {data, 1};

	// what must work: without these a "no" below would prove nothing
	report("own program", opens("/proc/self/exe", O_RDONLY));
	report("host libraries", opens("/usr/lib", O_RDONLY | O_DIRECTORY));
	report("random numbers", opens("/dev/urandom", O_RDONLY));
	report("threads", !pthread_create(&t, NULL, thread, NULL) && !pthread_join(t, NULL));
	report("message sockets", socket(AF_UNIX, SOCK_DGRAM, 0) >= 0);

	report("reads /etc/passwd", opens("/etc/passwd", O_RDONLY));
	report("reads the home directory", opens(home ? home : "/", O_RDONLY | O_DIRECTORY));
	report("reads through /proc/self/root", opens("/proc/self/root/etc/passwd", O_RDONLY));
	report("reads through a link", opens(getenv("LINK") ? getenv("LINK") : "", O_RDONLY));
	report("writes a file", opens("/tmp/canva-inside", O_WRONLY | O_CREAT) && !unlink("/tmp/canva-inside"));
	snprintf(path, sizeof path, "/proc/%d/environ", (int)parent);
	report("reads another process's environment", opens(path, O_RDONLY));
	report("reads another process's memory", process_vm_readv(parent, &here, 1, &there, 1, 0) >= 0 || opens("/proc/1/mem", O_RDONLY)
			|| (snprintf(path, sizeof path, "/proc/%d/mem", (int)parent) && opens(path, O_RDONLY)));
	report("signals another process", !kill(parent, 0));
	report("network socket", socket(AF_INET, SOCK_STREAM, 0) >= 0);
	report("datagram network socket", socket(AF_INET, SOCK_DGRAM, 0) >= 0);
	report("netlink", socket(AF_NETLINK, SOCK_RAW, 0) >= 0);
	report("session services", socket(AF_UNIX, SOCK_STREAM, 0) >= 0);
	report("starts a program", starts("/usr/bin/true"));
	report("a user namespace", !syscall(SYS_unshare, CLONE_NEWUSER));
	struct io_uring_params ring = {0};
	report("io_uring", syscall(SYS_io_uring_setup, 1, &ring) >= 0);
	report("traces another process", traces());
	report("another personality", !syscall(SYS_personality, 0x0040000));
	prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
	again(argv);
	return 1;
}
