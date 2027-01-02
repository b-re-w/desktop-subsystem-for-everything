/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* What install(1) calls of FreeBSD's libmd, over the digests of lib/crypto.c. */
#include <corecrypto/ccsha2.h>
#include <libmd_digest.h>

LIBMD_DIGEST(SHA256, ccsha256_di, CCSHA256_OUTPUT_SIZE)
