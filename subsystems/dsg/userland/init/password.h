/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * What master.passwd has of a password, for which macOS has its directory service, which is not published:
 * $pbkdf2-sha256$<rounds>$<salt>$<key>, the last two in hexadecimal.
 */
#include <stdbool.h>

#define PASSWORD_KEPT 160

/* What is kept of `password`, with a salt of its own. */
extern void password_keep(const char *password, char kept[PASSWORD_KEPT]);
/* Whether `password` is the one that `kept` is of. Nothing else that may stand there is one. */
extern bool password_is(const char *password, const char *kept);

/* The same for sudo, which asks as crypt(3) is asked: `kept` itself, or NULL for another password. */
extern char *dsg_crypt(const char *password, const char *kept);
