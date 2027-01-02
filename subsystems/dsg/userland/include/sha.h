/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* What install(1) calls of FreeBSD's libmd, over the digests of lib/crypto.c. */
#include <corecrypto/ccsha1.h>
#include <libmd_digest.h>

LIBMD_DIGEST(SHA1, ccsha1_di, CCSHA1_OUTPUT_SIZE)
