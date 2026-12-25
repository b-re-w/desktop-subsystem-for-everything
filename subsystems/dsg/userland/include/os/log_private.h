/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * What os/assumes.h needs of the log service to say why a process stops. Apple's service sends the
 * message to the log and gives back its text. There is no log here, so only the text is made: it
 * reaches the kernel as the reason of the process's end, and the crash note.
 */
/* The last three are for os/assumes.h itself, which uses their names and does not say so. */
#include <os/log.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdio.h>
#include <mach/kern_return.h>
#include <mach/port.h>
#include <string.h>

#define OS_LOG_F_SEND 0x1
#define OS_LOG_F_COMPOSE 0x2

/* A message that waits to be sent. Only its format is looked at. */
typedef struct os_log_pack_s {
	const char *olp_format;
} *os_log_pack_t;

/* The log's formats may name how a value is shown, "%{errno}d". printf's do not. */
__attribute__((unused, format(printf, 3, 4)))
static char *
_dsx_log_compose(char *text, size_t size, const char *format, ...)
{
	char plain[256];
	size_t length = 0;
	va_list arguments;

	for (const char *from = format; *from != 0 && length < sizeof(plain) - 1; from++) {
		plain[length++] = *from;
		if (from[0] != '%') {
			continue;
		}
		if (from[1] == '{') {
			while (from[1] != 0 && *from != '}') {
				from++;
			}
		} else if (from[1] == '%' && length < sizeof(plain) - 1) {
			plain[length++] = *++from;
		}
	}
	plain[length] = 0;
	va_start(arguments, format);
	(void)vsnprintf(text, size, plain, arguments);
	va_end(arguments);
	return text;
}

#define os_log_send_and_compose(flags, format_out, text, size, log, type, format, ...) \
	({ *(format_out) = (format); _dsx_log_compose((text), (size), (format), ##__VA_ARGS__); })
