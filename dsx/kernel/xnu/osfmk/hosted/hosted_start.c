/* SPDX-License-Identifier: Apache-2.0 */
/*
 * The kernel's start as a host program, in place of vstart() and i386_init(): there is no
 * boot loader, no page table to make for the image and no descriptor table to load.
 */
#include <mach/mach_types.h>
#include <mach/i386/vm_param.h>
#include <kern/debug.h>
#include <kern/misc_protos.h>
#include <kern/startup.h>
#include <kern/thread.h>
#include <kern/timer_call.h>
#include <console/serial_protos.h>
#include <i386/cpu_data.h>
#include <i386/misc_protos.h>
#include <i386/mp_desc.h>
#include <machine/pal_routines.h>
#include <pexpert/pexpert.h>
#include <pexpert/protos.h>
#include <pexpert/boot.h>
#include <string.h>

#include <hosted/host_table.h>
#include <hosted/hosted.h>

extern unsigned long __stack_chk_guard;
extern int disableConsoleOutput;
extern bool serial_console_enabled;
extern void serial_putc(char c);
extern void hosted_main(const struct hosted_host *table) __attribute__((noreturn));

static boot_args hosted_boot_args;

/*
 * The device tree a boot loader hands over, with nothing in it but the name of its root: a
 * hosted kernel has no devices of a machine. One property, no children, and the property: a
 * name of 32 bytes, its length, its value.
 */
extern const uint32_t hosted_device_tree[];
extern const uint32_t hosted_device_tree_size;

#define FOUR(a, b, c, d) \
	((uint32_t)(a) | (uint32_t)(b) << 8 | (uint32_t)(c) << 16 | (uint32_t)(d) << 24)

const uint32_t hosted_device_tree[] __attribute__((aligned(8))) = {
	1, 0,
	FOUR('n', 'a', 'm', 'e'), 0, 0, 0, 0, 0, 0, 0,
	12,
	FOUR('d', 'e', 'v', 'i'), FOUR('c', 'e', '-', 't'), FOUR('r', 'e', 'e', 0),
};
const uint32_t hosted_device_tree_size = sizeof(hosted_device_tree);

/* It changes the stack protector's word, so its own frame must not have one. */
__attribute__((no_stack_protector))
void
hosted_main(const struct hosted_host *table)
{
	unsigned long guard;

	hosted_table = table;
	if (table->random(&guard, 1) == 0) {
		hosted_print("dsx: the host has no random numbers\n");
		table->halt(HOSTED_EXIT_PANIC);
	}
	/* A zero byte in it stops a string that runs over, as on a real machine. */
	__stack_chk_guard = guard & ~0xff00UL;

	hosted_boot_args.Version = 2;
	hosted_boot_args.Revision = 0;
	strlcpy(hosted_boot_args.CommandLine, table->command_line,
	    sizeof(hosted_boot_args.CommandLine));

	PE_init_platform(FALSE, &hosted_boot_args);
	/* A panic before the console is there spins without a word when this is not set. */
	PE_kputc = serial_putc;

	cpu_data_alloc(TRUE);
	pal_i386_init();

	kernel_startup_bootstrap();
	timer_call_init();
	kernel_startup_initialize_upto(STARTUP_SUB_KPRINTF);

	serial_console_enabled = true;
	switch_to_serial_console();
	disableConsoleOutput = FALSE;
	PE_init_printf(FALSE);

	if (kernel_stack_size != KERNEL_STACK_SIZE) {
		panic("kernel_stack_pages is not %ld: the processor is found from the size of a stack",
		    (long)(KERNEL_STACK_SIZE / PAGE_SIZE));
	}

#if DSX_XNU_TYPES_NOT_KEPT_APART
	printf("dsx: this kernel was built by a compiler that does not know its types, so its heap does "
	    "not keep them apart. It is for bringing the kernel up, and not for running anything.\n");
#endif

	kernel_bootstrap();
	hosted_not_yet("what comes after kernel_bootstrap()");
}
