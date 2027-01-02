/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* The functions of FreeBSD's libmd for one digest, as its manual page has them (sha256(3) there). */
#include <corecrypto/ccdigest.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#define LIBMD_DIGEST(name, which, size)						\
typedef struct { struct ccdigest_ctx state[256]; } name##_CTX;			\
static inline void name##_Init(name##_CTX *context)				\
{										\
	if (which()->state_size > sizeof(context->state)) {			\
		abort();							\
	}									\
	ccdigest_init(which(), context->state);					\
}										\
static inline void name##_Update(name##_CTX *context, const void *data, size_t length) \
{										\
	ccdigest_update(which(), context->state, length, data);			\
}										\
/* In hexadecimal, in `text` or in memory of its own without one. */		\
static inline char *name##_End(name##_CTX *context, char *text)		\
{										\
	uint8_t digest[size];							\
										\
	ccdigest_final(which(), context->state, digest);			\
	if (text == NULL && (text = malloc(2 * sizeof(digest) + 1)) == NULL) {	\
		return NULL;							\
	}									\
	for (size_t i = 0; i < sizeof(digest); i++) {				\
		snprintf(text + 2 * i, 3, "%02x", digest[i]);			\
	}									\
	return text;								\
}										\
static inline char *name##_File(const char *path, char *text)			\
{										\
	static uint8_t part[64 * 1024];						\
	const int file = open(path, O_RDONLY | O_CLOEXEC);			\
	name##_CTX context;							\
	ssize_t got;								\
										\
	if (file < 0) {								\
		return NULL;							\
	}									\
	name##_Init(&context);							\
	while ((got = read(file, part, sizeof(part))) > 0) {			\
		name##_Update(&context, part, (size_t)got);			\
	}									\
	close(file);								\
	return got < 0 ? NULL : name##_End(&context, text);			\
}
