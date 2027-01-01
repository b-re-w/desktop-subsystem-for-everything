// SPDX-License-Identifier: Apache-2.0
// The first process, in the place of launchd: it starts one program, waits for it and for every
// process whose parent ended, and halts the kernel when that program is over. Which one it is stands
// on the kernel's command line:
//
//   dsg.run=<path>   and nothing else of it: a program that needs words is started by a script
#include <errno.h>
#include <fcntl.h>
#include <paths.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/reboot.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include <unistd.h>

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
	const char *path;
	pid_t child, ended;
	int console, status, error;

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
