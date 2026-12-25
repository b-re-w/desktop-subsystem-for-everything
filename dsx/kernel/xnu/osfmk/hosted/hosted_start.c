/* SPDX-License-Identifier: Apache-2.0 */
/*
 * The kernel's start as a host program, in place of vstart() and i386_init(): there is no
 * boot loader, no page table to make for the image and no descriptor table to load.
 */
#include <mach/mach_types.h>
#include <mach/i386/vm_param.h>
#include <kern/debug.h>
#include <kern/misc_protos.h>
#include <kern/processor.h>
#include <kern/startup.h>
#include <kern/thread.h>
#include <kern/timer_call.h>
#include <console/serial_protos.h>
#include <i386/cpu_data.h>
#include <i386/misc_protos.h>
#include <i386/mp.h>
#include <i386/mp_desc.h>
#include <machine/pal_routines.h>
#include <pexpert/pexpert.h>
#include <pexpert/protos.h>
#include <pexpert/boot.h>
#include <string.h>

#include <hosted/host_table.h>
#include <hosted/hosted.h>
#include <hosted/hosted_pmap.h>

extern unsigned long __stack_chk_guard;
extern int disableConsoleOutput;
extern bool serial_console_enabled;
extern void serial_putc(char c);
extern void hosted_main(const struct hosted_host *table) __attribute__((noreturn));

static boot_args hosted_boot_args;

/*
 * The host's table is in the memory of its own program, and the kernel's code also runs where that
 * is not: in the compartments of programs, which have the kernel's memory alone. So the kernel
 * reads a copy.
 */
static SECURITY_READ_ONLY_LATE(struct hosted_host) hosted_table_copy;

/*
 * The device tree a boot loader hands over, with nothing in it but what is no device: a hosted
 * kernel has none of a machine. An entry is how many properties and children it has, and then
 * they are; a property is a name of 32 bytes, its length and its value. The kernel takes its first
 * random numbers from `random-seed`, and leaves zeros there.
 */
extern uint32_t hosted_device_tree[];
extern const uint32_t hosted_device_tree_size;

#define FOUR(a, b, c, d) \
	((uint32_t)(a) | (uint32_t)(b) << 8 | (uint32_t)(c) << 16 | (uint32_t)(d) << 24)

#define SEED_WORDS      16      /* 64 bytes, what the kernel asks for */

uint32_t hosted_device_tree[] __attribute__((aligned(8))) = {
	1, 1,
	FOUR('n', 'a', 'm', 'e'), 0, 0, 0, 0, 0, 0, 0,
	12,
	FOUR('d', 'e', 'v', 'i'), FOUR('c', 'e', '-', 't'), FOUR('r', 'e', 'e', 0),
	2, 0,
	FOUR('n', 'a', 'm', 'e'), 0, 0, 0, 0, 0, 0, 0,
	8,
	FOUR('c', 'h', 'o', 's'), FOUR('e', 'n', 0, 0),
	FOUR('r', 'a', 'n', 'd'), FOUR('o', 'm', '-', 's'), FOUR('e', 'e', 'd', 0), 0, 0, 0, 0, 0,
	SEED_WORDS * sizeof(uint32_t),
	0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
};
const uint32_t hosted_device_tree_size = sizeof(hosted_device_tree);

/* How many processors the host has for the kernel, and how many of them the kernel is to start. */
static void
hosted_processors_count(void)
{
	unsigned int cpus;

	max_cpus_from_firmware = (unsigned int)MIN(MAX(hosted_table->processors, 1), MAX_CPUS);
	if (PE_parse_boot_argn("cpus", &cpus, sizeof(cpus)) && 0 < cpus && cpus < max_ncpus) {
		max_ncpus = cpus;
	}
}

/* It changes the stack protector's word, so its own frame must not have one. */
__attribute__((no_stack_protector))
void
hosted_main(const struct hosted_host *table)
{
	unsigned long guard;
	unsigned long seed[SEED_WORDS * sizeof(uint32_t) / sizeof(unsigned long)];
	thread_t thread;

	hosted_table_copy = *table;
	hosted_table = &hosted_table_copy;
	if (table->random(&guard, 1) == 0 ||
	    table->random(seed, sizeof(seed) / sizeof(seed[0])) == 0) {
		hosted_print("dsx: the host has no random numbers\n");
		table->halt(HOSTED_EXIT_PANIC);
	}
	/* A zero byte in it stops a string that runs over, as on a real machine. */
	__stack_chk_guard = guard & ~0xff00UL;
	memcpy(&hosted_device_tree[sizeof(hosted_device_tree) / sizeof(uint32_t) - SEED_WORDS], seed,
	    sizeof(seed));
	memset_s(seed, sizeof(seed), 0, sizeof(seed));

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

	/*
	 * The first random number takes in the seed. On a processor the place of the direct map is
	 * chosen with it, in Idle_PTs_init(), and what follows reads random bytes with read_frandom(),
	 * which counts on that. Here the host chose the places, so the number itself is not used.
	 */
	(void)early_random();

	/* The memory of each processor's data is taken as the memory manager starts. */
	hosted_processors_count();
	hosted_vm_init(&hosted_boot_args);

	thread = thread_bootstrap();
	machine_set_current_thread(thread);
	processor_bootstrap();

	machine_startup();
	hosted_not_yet("what comes after machine_startup()");
}
