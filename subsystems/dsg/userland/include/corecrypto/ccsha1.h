/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
#include <corecrypto/ccdigest.h>

#define CCSHA1_OUTPUT_SIZE 20

#ifdef __cplusplus
extern "C"
#else
extern
#endif
const struct ccdigest_info *ccsha1_di(void);
