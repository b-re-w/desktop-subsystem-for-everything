/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * The names user space calls of Apple's cryptography library, and nothing else of it: Apple
 * publishes that library for reading only. lib/crypto_missing.c answers for now. The kernel's
 * folder gets a layer with these names over a free library, and this folder and its answers go when
 * it is there.
 */
#include <stddef.h>
#include <stdint.h>

struct ccdigest_info {
	size_t output_size;
	/* What a digest under way needs, in bytes. */
	size_t state_size;
};

struct ccdigest_ctx {
	uint64_t word;
};
typedef struct ccdigest_ctx *ccdigest_ctx_t;

#define ccdigest_di_decl(info, name) \
	struct ccdigest_ctx name[((info)->state_size + sizeof(struct ccdigest_ctx) - 1) / \
		sizeof(struct ccdigest_ctx)]
#define ccdigest_di_clear(info, name) ccdigest_clear((info), (name))

#ifdef __cplusplus
extern "C" {
#endif
void ccdigest_init(const struct ccdigest_info *info, ccdigest_ctx_t state);
void ccdigest_update(const struct ccdigest_info *info, ccdigest_ctx_t state, size_t size,
	const void *data);
void ccdigest_final(const struct ccdigest_info *info, ccdigest_ctx_t state, unsigned char *digest);
void ccdigest_clear(const struct ccdigest_info *info, ccdigest_ctx_t state);
#ifdef __cplusplus
}
#endif
