/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * Memory that one thread can write while another can only run it. The processor has to offer that,
 * and no x86_64 one does as Apple's do. Apple publishes this header without its contents.
 */
#include <stdbool.h>

static inline bool os_thread_self_restrict_rwx_is_supported(void) { return false; }
static inline void os_thread_self_restrict_rwx_to_rw(void) {}
static inline void os_thread_self_restrict_rwx_to_rx(void) {}
