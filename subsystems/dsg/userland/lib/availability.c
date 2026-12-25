// SPDX-License-Identifier: Apache-2.0
// The question behind @available: is the running system at least of this version? What the compiler
// adds to a program asks it here. The library is part of one release, so it knows the answer.
#include <mach-o/dyld_priv.h>
#include <mach-o/loader.h>
#include <stdbool.h>
#include <stdint.h>

__attribute__((visibility("default")))
bool _availability_version_check(uint32_t count, dyld_build_version_t versions[])
{
	for (uint32_t index = 0; index < count; index++) {
		if (versions[index].platform == PLATFORM_MACOS) {
			return versions[index].version <= DSX_MACOS_VERSION;
		}
	}
	return false;
}
