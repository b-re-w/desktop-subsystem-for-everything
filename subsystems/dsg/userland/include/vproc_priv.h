/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* What dyld asks launchd about the process: whether launchd started it. */
#include <stdint.h>

typedef void *vproc_t;
typedef void *vproc_err_t;
typedef enum {
	VPROC_GSK_IS_MANAGED = 1,
} vproc_gsk_t;

#ifdef __cplusplus
extern "C"
#else
extern
#endif
vproc_err_t vproc_swap_integer(vproc_t vp, vproc_gsk_t key, int64_t *in, int64_t *out);
