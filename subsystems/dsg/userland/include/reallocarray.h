/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* A function of BSD's that macOS has not: realloc() for `count` of `size`, and none when that is too many. */
#include <errno.h>
#include <stdlib.h>

static inline void *reallocarray(void *memory, size_t count, size_t size)
{
	size_t whole;

	if (__builtin_mul_overflow(count, size, &whole)) {
		errno = ENOMEM;
		return NULL;
	}
	return realloc(memory, whole);
}
