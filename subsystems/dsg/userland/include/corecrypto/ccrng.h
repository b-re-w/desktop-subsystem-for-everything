/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
#include <stddef.h>
#include <stdint.h>

struct ccrng_state;

#ifdef __cplusplus
extern "C" {
#endif
struct ccrng_state *ccrng(int *error);
int ccrng_generate(struct ccrng_state *rng, size_t size, void *out);
int ccrng_uniform(struct ccrng_state *rng, uint64_t bound, uint64_t *out);
#ifdef __cplusplus
}
#endif
