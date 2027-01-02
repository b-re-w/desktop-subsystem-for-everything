// SPDX-License-Identifier: Apache-2.0
// The guest's first user, whom `dsg` asks for in the terminal that opens first:
//
//   dsg-user --first           says the name of the user whom shells are opened for, or ends with 1
//   dsg-user --add <name>      makes that user, when there is none, and asks for the password here
//
// The user is as the first one of a Mac: the number 501, the group staff, and among the administrators.
// Root runs it, as every command is root's until there is a user.
#include <ctype.h>
#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <stdio.h>
#include <sys/stat.h>
#include <unistd.h>

#include "accounts.h"
#include "person.h"

// The codes that the host knows (dsx/process/new_user.rs).
#define NAME_NOT_TAKEN 3
#define GIVEN_UP 4

#define STAFF 20
#define ADMIN "admin"
#define NAME_MOST 32
#define HOMES "/Users/"

static bool is_name(const char *name)
{
	const size_t length = strlen(name);

	if (length == 0 || length > NAME_MOST || !(islower((unsigned char)name[0]) || name[0] == '_')) {
		return false;
	}
	for (size_t i = 0; i < length; i++) {
		const unsigned char one = (unsigned char)name[i];

		if (!islower(one) && !isdigit(one) && one != '_' && one != '-') {
			return false;
		}
	}
	return true;
}

static bool make_home(const char *name)
{
	static const char *const folders[] = {
		"", "/Desktop", "/Documents", "/Downloads", "/Library", "/Movies", "/Music", "/Pictures", "/Public",
	};
	char path[128];

	for (size_t i = 0; i < sizeof(folders) / sizeof(folders[0]); i++) {
		const bool open_to_all = folders[i][0] == '\0' || strcmp(folders[i], "/Public") == 0;

		snprintf(path, sizeof(path), HOMES "%s%s", name, folders[i]);
		if ((mkdir(path, 0700) != 0 && errno != EEXIST) || lchown(path, FIRST_PERSON, STAFF) != 0 ||
			chmod(path, open_to_all ? 0755 : 0700) != 0) {
			warn("%s", path);
			return false;
		}
	}
	return true;
}

static bool in_admin(const char *name)
{
	return accounts_change("group", 0644, ^bool(char *line, char *to, size_t size) {
		if (strncmp(line, ADMIN ":", strlen(ADMIN ":")) != 0) {
			return false;
		}
		snprintf(to, size, "%s%s%s", line, line[strlen(line) - 1] == ':' ? "" : ",", name);
		return true;
	}, NULL);
}

static int add(const char *name)
{
	char kept[PASSWORD_KEPT], line[512];
	struct passwd user;
	int lock;

	if (!is_name(name) || getpwnam(name) != NULL || getgrnam(name) != NULL) {
		fprintf(stderr, "%s is no name for a new user here.\n", name);
		return NAME_NOT_TAKEN;
	}
	lock = open(ETC "group", O_RDONLY | O_EXLOCK | O_CLOEXEC);
	if (lock < 0) {
		warn(ETC "group");
		return GIVEN_UP;
	}
	if (first_person(&user)) {
		fprintf(stderr, "%s is the user already.\n", user.pw_name);
		return GIVEN_UP;
	}
	// Whoever has a number without a name owns nothing, so the order says when there is a user: last.
	if (!accounts_ask(kept) || !make_home(name) || !in_admin(name)) {
		return GIVEN_UP;
	}
	snprintf(line, sizeof(line), "%s:*:%d:%d:%s:" HOMES "%s:/bin/zsh", name, FIRST_PERSON, STAFF, name, name);
	if (!accounts_change("passwd", 0644, NULL, line)) {
		return GIVEN_UP;
	}
	snprintf(line, sizeof(line), "%s:%s:%d:%d::0:0:%s:" HOMES "%s:/bin/zsh", name, kept, FIRST_PERSON, STAFF,
		name, name);
	return accounts_change("master.passwd", 0600, NULL, line) ? 0 : GIVEN_UP;
}

int main(int argc, char *argv[])
{
	struct passwd user;

	umask(022);
	if (argc == 2 && strcmp(argv[1], "--first") == 0) {
		if (!first_person(&user)) {
			return 1;
		}
		puts(user.pw_name);
		return 0;
	}
	if (argc == 3 && strcmp(argv[1], "--add") == 0) {
		return add(argv[2]);
	}
	fprintf(stderr, "usage: dsg-user --first | --add <name>\n");
	return 2;
}
