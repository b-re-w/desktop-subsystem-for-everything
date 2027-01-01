/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * What sort(1) calls of Apple's CommonCrypto, which is not published, over the digests of
 * lib/crypto.c. The names are as their manual pages say.
 */
#include <corecrypto/ccsha2.h>

#define CC_SHA256_DIGEST_LENGTH CCSHA256_OUTPUT_SIZE

typedef struct {
	struct ccdigest_ctx state[32];
} CC_SHA256_CTX;

static inline int CC_SHA256_Init(CC_SHA256_CTX *context)
{
	const struct ccdigest_info *info = ccsha256_di();

	if (info->state_size > sizeof(context->state)) {
		return 0;
	}
	ccdigest_init(info, context->state);
	return 1;
}

static inline int CC_SHA256_Update(CC_SHA256_CTX *context, const void *data, size_t size)
{
	ccdigest_update(ccsha256_di(), context->state, size, data);
	return 1;
}

static inline int CC_SHA256_Final(unsigned char *digest, CC_SHA256_CTX *context)
{
	ccdigest_final(ccsha256_di(), context->state, digest);
	return 1;
}
