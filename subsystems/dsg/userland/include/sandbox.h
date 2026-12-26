/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* The sandbox's question. Apple publishes neither its kernel part nor its library, and without the
 * kernel part nothing is denied: the answer is 0, "allowed". */
#include <sys/types.h>

enum sandbox_filter_type {
	SANDBOX_FILTER_NONE = 0,
	SANDBOX_FILTER_PATH = 1,
	SANDBOX_FILTER_SYSCALL_NUMBER = 2,
	SANDBOX_CHECK_NO_REPORT = 0x40000000,
};
#ifndef __cplusplus
typedef enum sandbox_filter_type sandbox_filter_type;
#endif

#ifdef __cplusplus
extern "C"
#else
extern
#endif
int sandbox_check(pid_t pid, const char *operation, enum sandbox_filter_type type, ...);
