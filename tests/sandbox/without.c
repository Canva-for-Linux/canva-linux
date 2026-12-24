// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Mrmariix
//
// Runs a program on a system that lacks one of the kernel's mechanisms. usage: without landlock|old-landlock|seccomp program argv0 argument...
#include <errno.h>
#include <linux/filter.h>
#include <linux/landlock.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <unistd.h>

int main(int argc, char **argv)
{
	if (argc < 4)
		return 2;
	int landlock = strstr(argv[1], "landlock") != NULL;
	// "old-landlock": the kernel answers 0, less than any version that is enough, when it is asked for its version
	unsigned answer = strcmp(argv[1], "old-landlock") ? SECCOMP_RET_ERRNO | ENOSYS : SECCOMP_RET_ERRNO | 0;
	struct sock_filter f[] = {
		BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
		BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, landlock ? SYS_landlock_create_ruleset : SYS_seccomp, 0, 1),
		BPF_STMT(BPF_RET | BPF_K, answer),
		BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
	};
	struct sock_fprog p = {sizeof f / sizeof *f, f};
	if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) || prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &p))
		return perror("without"), 2;
	execv(argv[2], argv + 3);
	return perror(argv[2]), 2;
}
