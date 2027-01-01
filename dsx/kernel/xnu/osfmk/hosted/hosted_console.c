/* SPDX-License-Identifier: Apache-2.0 */
/*
 * The kernel's serial line is the host process's output and input. This is what the rest of the kernel
 * asks of pexpert/i386/pe_serial.c, which drives the serial ports of a PC. What is typed goes to
 * /dev/console as the host says that it came, where a PC's kernel looks for it on a timer.
 */
#include <mach/mach_types.h>
#include <kern/misc_protos.h>
#include <kern/startup.h>
#include <kern/thread_call.h>
#include <pexpert/pexpert.h>
#include <pexpert/protos.h>
#include <string.h>

#include <hosted/host_table.h>
#include <hosted/hosted.h>
#include <hosted/hosted_door.h>

extern int serial_init(void);
extern void serial_putc(char c);
extern void serial_putc_options(char c, bool poll);
extern int serial_getc(void);
/* In bsd/dev/i386/km.c: whether somebody has the console open, and a byte that was typed for them. */
extern bool hosted_console_is_open(void);
extern void cons_cinput(char c);

const struct hosted_host *hosted_table;

int
serial_init(void)
{
	return hosted_table != NULL;
}

void
serial_putc(char c)
{
	/* The callers put one after each newline, for a terminal. The host's output is text. */
	if (c != '\r') {
		hosted_table->print(&c, 1);
	}
}

void
serial_putc_options(char c, __unused bool poll)
{
	serial_putc(c);
}

int
serial_getc(void)
{
	char c;

	return hosted_table->input(&c, 1) == 1 ? (unsigned char)c : -1;
}

static thread_call_t input_call;

static void
input(__unused thread_call_param_t one, __unused thread_call_param_t two)
{
	int c;

	/* The host keeps what nobody reads yet. */
	while (hosted_console_is_open() && (c = serial_getc()) >= 0) {
		cons_cinput((char)c);
	}
}

static void
input_call_make(void)
{
	input_call = thread_call_allocate_with_options(input, NULL, THREAD_CALL_PRIORITY_KERNEL,
	    THREAD_CALL_OPTIONS_ONCE);
}
STARTUP(THREAD_CALL, STARTUP_RANK_MIDDLE, input_call_make);

void
hosted_input_came(void)
{
	/* The host may have some before the kernel has threads. It is read as the console is opened. */
	if (input_call != NULL) {
		(void)thread_call_enter(input_call);
	}
}

void
lpss_uart_enable(__unused boolean_t on_off)
{
}

void
hosted_print(const char *text)
{
	hosted_table->print(text, strlen(text));
}

void
hosted_not_yet(const char *what)
{
	hosted_ending();
	hosted_print("dsx: not written yet: ");
	hosted_print(what);
	hosted_print("\n");
	hosted_end(HOSTED_EXIT_NOT_YET);
}

void
hosted_panic(const char *format, va_list *arguments)
{
	hosted_ending();
	hosted_print("panic: ");
	_doprnt(format, arguments, serial_putc, 16);
	hosted_print("\n");
	hosted_programs_report();
	hosted_end(HOSTED_EXIT_PANIC);
}
