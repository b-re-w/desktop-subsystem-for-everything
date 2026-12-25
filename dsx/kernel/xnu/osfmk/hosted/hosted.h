/* SPDX-License-Identifier: Apache-2.0 */
/*
 * What the rest of the kernel calls of the machine layer for a host program.
 */
#ifndef _HOSTED_HOSTED_H_
#define _HOSTED_HOSTED_H_

#include <stdarg.h>
#include <stdint.h>
#include <sys/cdefs.h>

struct hosted_host;

__BEGIN_DECLS

/* What the host gave the kernel at its entry (host_table.h). */
extern const struct hosted_host *hosted_table;

/*
 * What the kernel ends the host process with. A panic's is the one every guest's kernel has
 * (dsx/process/orders.rs).
 */
#define HOSTED_EXIT_PANIC       2
#define HOSTED_EXIT_NOT_YET     64

/* Says that the kernel came to a part of the machine layer that is not written, and ends. */
extern void hosted_not_yet(const char *what) __attribute__((noreturn, cold));

/* Writes the panic's message and ends. */
extern void hosted_panic(const char *format, va_list *arguments) __attribute__((noreturn, cold));

/* A processor waits for an interrupt with nothing to run, and takes it. */
extern void hosted_wait(void);

/* A processor stops for good. */
extern void hosted_stop(void) __attribute__((noreturn));

/* Text for whoever reads the host process's output, with no lock and no console. */
extern void hosted_print(const char *text);

__END_DECLS

#endif /* _HOSTED_HOSTED_H_ */
