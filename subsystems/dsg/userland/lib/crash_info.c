// SPDX-License-Identifier: Apache-2.0
// The crash note of the image this is linked into (include/CrashReporterClient.h).
#include <CrashReporterClient.h>

__attribute__((section("__DATA," CRASHREPORTER_ANNOTATIONS_SECTION), used))
struct crashreporter_annotations_t gCRAnnotations = {
	.version = CRASHREPORTER_ANNOTATIONS_VERSION,
};
