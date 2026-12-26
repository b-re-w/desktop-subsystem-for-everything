// SPDX-License-Identifier: Apache-2.0
// The sandbox's question, for a kernel without the sandbox (include/sandbox.h).
#include <sandbox.h>

int sandbox_check(pid_t pid, const char *operation, enum sandbox_filter_type type, ...)
{
	return 0;
}
