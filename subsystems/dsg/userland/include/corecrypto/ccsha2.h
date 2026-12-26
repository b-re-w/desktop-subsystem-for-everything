/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
#include <corecrypto/ccdigest.h>

#define CCSHA256_OUTPUT_SIZE 32
#define CCSHA384_OUTPUT_SIZE 48

#ifdef __cplusplus
extern "C" {
#endif
const struct ccdigest_info *ccsha256_di(void);
const struct ccdigest_info *ccsha384_di(void);
#ifdef __cplusplus
}
#endif
