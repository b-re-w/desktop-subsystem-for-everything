// SPDX-License-Identifier: Apache-2.0
// The first process, in the place of launchd: it mounts the user's disk, starts one program, waits for
// it and for every process whose parent ended, and halts the kernel when that program is over. The
// kernel's command line says which:
//
//   dsg.data=<disk>  the disk with what the user writes, which its file system fills as it is mounted
//   dsg.run=<path>   and nothing else of it: a program that needs words is started by a script
#include <errno.h>
#include <fcntl.h>
#include <paths.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/disk.h>
#include <sys/fsctl.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include <unistd.h>

// Of the sources of HFS Plus.
#include <hfs/hfs_format.h>
#include <hfs/hfs_fsctl.h>
#include <hfs/hfs_mount.h>

// Where the root's links lead (tools/system.py).
#define DATA "/System/Volumes/Data"

// Not with stdio, so that it is out also when the next step ends this process.
static void say(const char *format, ...)
{
	char text[256] = "dsg-init: ";
	const size_t own = strlen(text);
	va_list arguments;

	va_start(arguments, format);
	vsnprintf(text + own, sizeof(text) - own - 1, format, arguments);
	va_end(arguments);
	strlcat(text, "\n", sizeof(text));
	(void)write(STDERR_FILENO, text, strlen(text));
}

// The value of `name` on the kernel's command line, or NULL.
static const char *asked(const char *name)
{
	static char line[1024];
	size_t size = sizeof(line) - 1;
	char *rest = line, *word;

	if (sysctlbyname("kern.bootargs", line, &size, NULL, 0) != 0) {
		say("the kernel does not say its command line: %s", strerror(errno));
		return NULL;
	}
	while ((word = strsep(&rest, " ")) != NULL) {
		const size_t length = strlen(name);

		if (strncmp(word, name, length) == 0 && word[length] == '=') {
			return word + length + 1;
		}
	}
	return NULL;
}

// Mounts the user's disk, and has its file system take all of the disk. False when it cannot be had.
static bool mount_data(const char *disk)
{
	char device[64], raw[64];
	struct hfs_mount_args how = { .fspec = device, .hfs_mask = S_IRWXU | S_IRWXG | S_IRWXO };
	struct statfs now;
	uint64_t blocks = 0, size;
	uint32_t block = 0;
	int file;

	snprintf(device, sizeof(device), _PATH_DEV "%s", disk);
	snprintf(raw, sizeof(raw), _PATH_DEV "r%s", disk);
	if (mount("hfs", DATA, MNT_NODEV, &how) != 0) {
		say("%s cannot be mounted: %s", device, strerror(errno));
		return false;
	}
	file = open(raw, O_RDONLY | O_CLOEXEC);
	if (file < 0 || ioctl(file, DKIOCGETBLOCKSIZE, &block) != 0 ||
		ioctl(file, DKIOCGETBLOCKCOUNT, &blocks) != 0 || statfs(DATA, &now) != 0) {
		say("how large %s is cannot be told: %s", device, strerror(errno));
	} else {
		size = blocks * block;
		if ((uint64_t)now.f_blocks * now.f_bsize < size && fsctl(DATA, HFSIOC_RESIZE_VOLUME, &size, 0) != 0) {
			// It stays as large as it is, and the next start tries again.
			say("%s does not grow: %s", device, strerror(errno));
		}
	}
	if (file >= 0) {
		close(file);
	}
	return true;
}

static void halt(void)
{
	sync();
	reboot(RB_HALT);
	say("the kernel does not halt: %s", strerror(errno));
	for (;;) {
		pause();
	}
}

int main(void)
{
	char *environment[] = { "PATH=" _PATH_STDPATH, "HOME=/var/root", NULL };
	const char *path, *data;
	pid_t child, ended;
	int console, status, error, quiet = 0;

	console = open(_PATH_CONSOLE, O_RDWR | O_NOCTTY);
	if (console >= 0) {
		for (int i = 0; i < 3; i++) {
			if (console != i) {
				dup2(console, i);
			}
		}
		if (console > 2) {
			close(console);
		}
	}
	say("started as process %d", getpid());
	// There is no cache of libraries here, which the kernel says on the console for every program.
	(void)sysctlbyname("vm.shared_region_trace_level", NULL, NULL, &quiet, sizeof(quiet));

	data = asked("dsg.data");
	// What the user would write then would be gone with the next start.
	if (data != NULL && !mount_data(data)) {
		halt();
	}
	path = asked("dsg.run");
	if (path == NULL) {
		say("nothing is asked for (dsg.run=<path>)");
		halt();
	}
	char *arguments[] = { (char *)path, NULL };
	error = posix_spawn(&child, path, NULL, NULL, arguments, environment);
	if (error != 0) {
		say("%s cannot start: %s", path, strerror(error));
		halt();
	}
	do {
		ended = wait(&status);
	} while (ended != child && (ended > 0 || errno == EINTR));
	if (WIFSIGNALED(status)) {
		say("%s ended by signal %d", path, WTERMSIG(status));
	} else {
		say("%s ended with %d", path, WEXITSTATUS(status));
	}
	halt();
}
