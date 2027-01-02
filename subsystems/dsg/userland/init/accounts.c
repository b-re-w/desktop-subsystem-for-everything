// SPDX-License-Identifier: Apache-2.0
#include <err.h>
#include <fcntl.h>
#include <pwd.h>
#include <readpassphrase.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "accounts.h"

#define TRIES 3

bool accounts_change(const char *name, mode_t mode, bool (^each)(char *line, char *to, size_t size), const char *last)
{
	char from[64], to[64], read[2048], instead[2048];
	FILE *in, *out;
	bool whole;
	int file;

	snprintf(from, sizeof(from), ETC "%s", name);
	snprintf(to, sizeof(to), ETC "%s.new", name);
	(void)unlink(to);
	in = fopen(from, "r");
	file = open(to, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, mode);
	out = file < 0 ? NULL : fdopen(file, "w");
	if (in == NULL || out == NULL) {
		warn("%s", in == NULL ? from : to);
		return false;
	}
	(void)fchmod(file, mode);
	while (fgets(read, sizeof(read), in) != NULL) {
		read[strcspn(read, "\n")] = '\0';
		fprintf(out, "%s\n", each != NULL && each(read, instead, sizeof(instead)) ? instead : read);
	}
	if (last != NULL) {
		fprintf(out, "%s\n", last);
	}
	whole = !ferror(in) && fflush(out) == 0 && fsync(file) == 0;
	fclose(in);
	whole = fclose(out) == 0 && whole;
	if (!whole || rename(to, from) != 0) {
		warn("%s", to);
		(void)unlink(to);
		return false;
	}
	return true;
}

bool accounts_ask(char kept[PASSWORD_KEPT])
{
	char one[256], two[256];
	bool same;

	for (;;) {
		if (readpassphrase("New password: ", one, sizeof(one), RPP_REQUIRE_TTY) == NULL || one[0] == '\0' ||
			readpassphrase("Type it again: ", two, sizeof(two), RPP_REQUIRE_TTY) == NULL) {
			return false;
		}
		same = strcmp(one, two) == 0;
		if (same) {
			password_keep(one, kept);
		}
		memset_s(one, sizeof(one), 0, sizeof(one));
		memset_s(two, sizeof(two), 0, sizeof(two));
		if (same) {
			return true;
		}
		fprintf(stderr, "These were two passwords. An empty one gives up.\n");
	}
}

bool accounts_is(const char *name, const char *question)
{
	const struct passwd *user = getpwnam(name);
	// Somebody who is not there is asked for a password too, and no answer is the right one.
	char *kept = strdup(user != NULL ? user->pw_passwd : "*"), typed[256];
	bool right = false;

	for (int i = 0; kept != NULL && !right && i < TRIES; i++) {
		if (readpassphrase(question, typed, sizeof(typed), RPP_REQUIRE_TTY) == NULL) {
			break;
		}
		right = password_is(typed, kept);
		memset_s(typed, sizeof(typed), 0, sizeof(typed));
		if (!right) {
			// Whoever tries many has to wait for each.
			sleep(1);
			fprintf(stderr, "That is not the password.\n");
		}
	}
	free(kept);
	return right;
}
