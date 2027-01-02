// SPDX-License-Identifier: Apache-2.0
// Becoming another user: login [-fp] [<user>], su [-] [-lm] [<user> [<argument>...]] and passwd [<user>].
// Apple's ask the directory service and the audit of macOS, which are not published, and these ask the
// files that the guest's users are in (accounts.h). Their words are those of a Mac's manual pages.
#include <err.h>
#include <fcntl.h>
#include <grp.h>
#include <limits.h>
#include <paths.h>
#include <pwd.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "accounts.h"

#define WHEEL 0
#define ADMIN 80

extern char **environ;

static char *copy(const char *text)
{
	char *made = strdup(text);

	if (made == NULL) {
		err(1, NULL);
	}
	return made;
}

// Runs the shell of the user `name` as them, and does not return. With `first` it is the first one of a
// session, and has nothing of this program's surroundings but the terminal's kind, unless it is to `keep` them.
static void become(const char *name, bool first, bool keep, char *const words[]) __attribute__((noreturn));
static void become(const char *name, bool first, bool keep, char *const words[])
{
	const struct passwd *user = getpwnam(name);
	const char *home, *own, *shell, *last, *kind = getenv("TERM");
	static char *none[] = { NULL };
	char called[128], *arguments[64] = { called };
	size_t count = 1;

	if (user == NULL) {
		errx(1, "there is no user %s", name);
	}
	home = copy(user->pw_dir);
	own = copy(user->pw_shell[0] != '\0' ? user->pw_shell : _PATH_BSHELL);
	kind = kind != NULL ? copy(kind) : NULL;
	shell = !first && keep && getenv("SHELL") != NULL ? copy(getenv("SHELL")) : own;
	if (first && !keep) {
		environ = none;
		setenv("PATH", _PATH_STDPATH, 1);
		setenv("LANG", "C.UTF-8", 1);
		if (kind != NULL) {
			setenv("TERM", kind, 1);
		}
	}
	if (first || !keep) {
		setenv("HOME", home, 1);
		setenv("SHELL", own, 1);
		if (first || user->pw_uid != 0) {
			setenv("USER", name, 1);
			setenv("LOGNAME", name, 1);
		}
	}
	if (first) {
		if (isatty(STDIN_FILENO)) {
			(void)fchown(STDIN_FILENO, user->pw_uid, (gid_t)-1);
		}
		(void)setlogin(name);
	}
	// It reads the files of the users too, so what is used of them afterwards is kept.
	{
		const uid_t number = user->pw_uid;
		const gid_t group = user->pw_gid;

		if (initgroups(name, (int)group) != 0 || setgid(group) != 0 || setuid(number) != 0) {
			err(1, "the rights of %s", name);
		}
	}
	if (first && chdir(home) != 0) {
		warn("%s", home);
		(void)chdir("/");
	}
	last = strrchr(shell, '/');
	snprintf(called, sizeof(called), "%s%s", first ? "-" : "", last != NULL ? last + 1 : shell);
	for (; words != NULL && *words != NULL && count < sizeof(arguments) / sizeof(arguments[0]) - 1; words++) {
		arguments[count++] = *words;
	}
	execv(shell, arguments);
	err(1, "%s", shell);
}

static int login(int argc, char *argv[], uid_t caller)
{
	const struct passwd *user;
	bool known = false, keep = false;
	char name[256];
	int option;

	while ((option = getopt(argc, argv, "fh:lpq")) != -1) {
		switch (option) {
		case 'f':
			known = true;
			break;
		case 'p':
			keep = true;
			break;
		case 'h':
		case 'l':
		case 'q':
			break;
		default:
			fprintf(stderr, "usage: login [-fp] [<user>]\n");
			return 1;
		}
	}
	if (optind < argc) {
		strlcpy(name, argv[optind], sizeof(name));
	} else {
		printf("login: ");
		fflush(stdout);
		if (fgets(name, sizeof(name), stdin) == NULL) {
			return 1;
		}
		name[strcspn(name, "\n")] = '\0';
	}
	user = getpwnam(name);
	// Nobody has to show who they are to go on as they are, and root need not for anybody.
	known = known && (caller == 0 || (user != NULL && user->pw_uid == caller));
	if (!known && !accounts_is(name, "Password:")) {
		fprintf(stderr, "Login incorrect\n");
		return 1;
	}
	become(name, true, keep, NULL);
}

static bool may_become_root(void)
{
	gid_t groups[NGROUPS_MAX + 1];
	const int count = getgroups(NGROUPS_MAX + 1, groups);

	for (int i = 0; i < count; i++) {
		if (groups[i] == WHEEL || groups[i] == ADMIN) {
			return true;
		}
	}
	return false;
}

static int su(int argc, char *argv[], uid_t caller)
{
	const struct passwd *user;
	const char *name;
	bool first = false, keep = false;
	int option;

	while ((option = getopt(argc, argv, "-flm")) != -1) {
		switch (option) {
		case '-':
		case 'l':
			first = true;
			break;
		case 'm':
			keep = true;
			break;
		case 'f':
			break;
		default:
			fprintf(stderr, "usage: su [-] [-lm] [<user> [<argument>...]]\n");
			return 1;
		}
	}
	if (optind < argc && strcmp(argv[optind], "-") == 0) {
		first = true;
		optind++;
	}
	name = optind < argc ? argv[optind++] : "root";
	user = getpwnam(name);
	if (user == NULL) {
		errx(1, "there is no user %s", name);
	}
	if (caller != 0 && user->pw_uid == 0 && !may_become_root()) {
		errx(1, "only an administrator becomes root");
	}
	if (caller != 0 && !accounts_is(name, "Password:")) {
		fprintf(stderr, "Sorry\n");
		return 1;
	}
	become(name, first, keep && !first, argv + optind);
}

static int passwd(int argc, char *argv[], uid_t caller)
{
	const struct passwd *user = argc > 1 ? getpwnam(argv[1]) : getpwuid(caller);
	char kept[PASSWORD_KEPT];
	const char *name, *new = kept;
	uid_t number;
	int lock;

	if (argc > 2 || (argc == 2 && argv[1][0] == '-')) {
		fprintf(stderr, "usage: passwd [<user>]\n");
		return 1;
	}
	if (user == NULL) {
		errx(1, "there is no such user");
	}
	number = user->pw_uid;
	name = copy(user->pw_name);
	if (caller != 0 && number != caller) {
		errx(1, "only root changes the password of somebody else");
	}
	printf("Changing password for %s.\n", name);
	fflush(stdout);
	if (caller != 0 && !accounts_is(name, "Old password: ")) {
		return 1;
	}
	if (!accounts_ask(kept)) {
		errx(1, "the password stays as it is");
	}
	lock = open(ETC "group", O_RDONLY | O_EXLOCK | O_CLOEXEC);
	if (lock < 0) {
		err(1, ETC "group");
	}
	return accounts_change("master.passwd", 0600, ^bool(char *line, char *to, size_t size) {
		const size_t length = strlen(name);
		const char *rest = NULL;

		if (strncmp(line, name, length) == 0 && line[length] == ':') {
			rest = strchr(line + length + 1, ':');
		}
		if (rest != NULL) {
			snprintf(to, size, "%s:%s%s", name, new, rest);
		}
		return rest != NULL;
	}, NULL) ? 0 : 1;
}

int main(int argc, char *argv[])
{
	const char *name = strrchr(argv[0], '/') != NULL ? strrchr(argv[0], '/') + 1 : argv[0];
	const uid_t caller = getuid();

	if (geteuid() != 0) {
		errx(1, "this program has to belong to root and to have its rights");
	}
	if (strcmp(name, "passwd") == 0) {
		return passwd(argc, argv, caller);
	}
	return strcmp(name, "su") == 0 ? su(argc, argv, caller) : login(argc, argv, caller);
}
