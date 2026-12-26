/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * The note an image leaves for a crash report. A debugger looks for it in the image's
 * __DATA,__crash_info section; the layout is the one LLVM publishes in
 * llvm/lib/Support/PrettyStackTrace.cpp. lib/crash_info.c is linked into each image that has one.
 */
#include <stdint.h>

#define CRASHREPORTER_ANNOTATIONS_SECTION "__crash_info"
#define CRASHREPORTER_ANNOTATIONS_VERSION 5

struct crashreporter_annotations_t {
	uint64_t version;
	uint64_t message;
	uint64_t signature_string;
	uint64_t backtrace;
	uint64_t message2;
	uint64_t thread;
	uint64_t dialog_mode;
	uint64_t abort_cause;
};

#ifdef __cplusplus
extern "C"
#else
extern
#endif
__attribute__((visibility("hidden"))) struct crashreporter_annotations_t gCRAnnotations;

#define CRSetCrashLogMessage(m) ((void)(gCRAnnotations.message = (uint64_t)(uintptr_t)(m)))
#define CRSetCrashLogMessage2(m) ((void)(gCRAnnotations.message2 = (uint64_t)(uintptr_t)(m)))
#define CRGetCrashLogMessage() ((const char *)(uintptr_t)gCRAnnotations.message)
#define CRGetCrashLogMessage2() ((const char *)(uintptr_t)gCRAnnotations.message2)
