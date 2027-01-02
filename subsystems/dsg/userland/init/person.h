/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* The user whom shells are opened for: the person with the lowest number, as macOS gives them. */
#include <pwd.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

#define FIRST_PERSON 501
#define LAST_PERSON 59999

/* Copies what there is of that user, which stays. False when nobody was made yet. */
static inline bool first_person(struct passwd *found)
{
	const struct passwd *one;
	bool any = false;

	setpwent();
	while ((one = getpwent()) != NULL) {
		if (one->pw_uid < FIRST_PERSON || one->pw_uid > LAST_PERSON ||
			(any && one->pw_uid >= found->pw_uid)) {
			continue;
		}
		*found = *one;
		found->pw_name = strdup(one->pw_name);
		found->pw_dir = strdup(one->pw_dir);
		found->pw_shell = strdup(one->pw_shell);
		any = found->pw_name != NULL && found->pw_dir != NULL && found->pw_shell != NULL;
	}
	endpwent();
	return any;
}
