/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
#include <mach/mach.h>
#include <stdint.h>

/* Never called: see Rosetta.h. */
static inline kern_return_t objc_thread_get_rip(thread_t thread, uint64_t *rip)
{
	return KERN_NOT_SUPPORTED;
}
