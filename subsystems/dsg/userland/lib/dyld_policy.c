// SPDX-License-Identifier: Apache-2.0
// Whether the environment may change how a program is linked, for dyld. On macOS a kernel extension
// Apple does not publish decides. The kernel's own code signing state answers here: a program that
// changed its user, that has a restricted segment or that its signature restricts gets nothing, and
// every other one what macOS allows a program that is not restricted. What Apple allows only on its
// internal systems is never allowed.
#include <libamfi.h>
#include <sandbox.h>
#include <sys/codesign.h>
#include <unistd.h>

int amfi_check_dyld_policy_self(uint64_t input_flags, uint64_t *output_flags)
{
	uint32_t status = 0;

	*output_flags = 0;
	if (csops(getpid(), CS_OPS_STATUS, &status, sizeof(status)) != 0) {
		return -1;
	}
	if (issetugid() || (input_flags & AMFI_DYLD_INPUT_PROC_HAS_RESTRICT_SEG) ||
	    (status & (CS_RESTRICT | CS_RUNTIME))) {
		return 0;
	}
	*output_flags = AMFI_DYLD_OUTPUT_ALLOW_AT_PATH | AMFI_DYLD_OUTPUT_ALLOW_PATH_VARS |
	    AMFI_DYLD_OUTPUT_ALLOW_CUSTOM_SHARED_CACHE | AMFI_DYLD_OUTPUT_ALLOW_FALLBACK_PATHS |
	    AMFI_DYLD_OUTPUT_ALLOW_PRINT_VARS | AMFI_DYLD_OUTPUT_ALLOW_FAILED_LIBRARY_INSERTION |
	    AMFI_DYLD_OUTPUT_ALLOW_LIBRARY_INTERPOSING | AMFI_DYLD_OUTPUT_ALLOW_EMBEDDED_VARS;
	return 0;
}

// dyld links no library, so it has its own copy of sandbox.c's answer.
int sandbox_check(pid_t pid, const char *operation, enum sandbox_filter_type type, ...)
{
	return 0;
}
