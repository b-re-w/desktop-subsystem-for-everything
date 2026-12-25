/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * The log service's interface, for a system without the service: a message goes nowhere, and what
 * it would have said is still checked against its format by the compiler. It stands before the
 * kernel's header of the same name, which describes the kernel's own log.
 */
#include <os/base.h>
#include <os/object.h>
#include <stdbool.h>
#include <stdint.h>

__BEGIN_DECLS

typedef struct os_log_s *os_log_t;

OS_EXPORT struct os_log_s _os_log_default;
#define OS_LOG_DEFAULT (&_os_log_default)
#define OS_LOG_DISABLED ((os_log_t)0)

OS_ENUM(os_log_type, uint8_t,
	OS_LOG_TYPE_DEFAULT = 0x00,
	OS_LOG_TYPE_INFO = 0x01,
	OS_LOG_TYPE_DEBUG = 0x02,
	OS_LOG_TYPE_ERROR = 0x10,
	OS_LOG_TYPE_FAULT = 0x11);

OS_EXPORT os_log_t os_log_create(const char *subsystem, const char *category);
OS_EXPORT bool os_log_type_enabled(os_log_t log, os_log_type_t type);

#define os_log_with_type(log, type, format, ...) \
	({ if (0) { (void)(log); (void)(type); __builtin_printf(format, ##__VA_ARGS__); } })
#define os_log(log, format, ...) os_log_with_type(log, OS_LOG_TYPE_DEFAULT, format, ##__VA_ARGS__)
#define os_log_info(log, format, ...) os_log_with_type(log, OS_LOG_TYPE_INFO, format, ##__VA_ARGS__)
#define os_log_debug(log, format, ...) \
	os_log_with_type(log, OS_LOG_TYPE_DEBUG, format, ##__VA_ARGS__)
#define os_log_error(log, format, ...) \
	os_log_with_type(log, OS_LOG_TYPE_ERROR, format, ##__VA_ARGS__)
#define os_log_fault(log, format, ...) \
	os_log_with_type(log, OS_LOG_TYPE_FAULT, format, ##__VA_ARGS__)

__END_DECLS
