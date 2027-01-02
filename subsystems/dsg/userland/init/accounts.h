/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* The files of the guest's users, for the programs of root that read or change them. */
#include <stdbool.h>
#include <sys/types.h>

#include "password.h"

#define ETC "/private/etc/"

/*
 * Puts a new file in the place of `name` of /etc. `each` writes what stands there instead of a line, without
 * its end, to `to`, or returns false for a line that stays; it may be NULL. `last` is one more line, or NULL.
 * Whoever reads the file meanwhile has the one or the other, and never a part.
 */
extern bool accounts_change(const char *name, mode_t mode, bool (^each)(char *line, char *to, size_t size),
	const char *last);

/* Asks at the terminal until the same new password was typed twice. False when it is given up. */
extern bool accounts_ask(char kept[PASSWORD_KEPT]);

/* Asks for the password of the user `name`, as often as login does. Whether it was the right one. */
extern bool accounts_is(const char *name, const char *question);
