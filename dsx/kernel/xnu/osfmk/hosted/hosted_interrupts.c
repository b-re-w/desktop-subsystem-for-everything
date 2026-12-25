/* SPDX-License-Identifier: Apache-2.0 */
/*
 * Interrupts of a kernel that is a host program. Nothing interrupts it: the host sets a bit
 * in the processor's word of the host table, and the processor looks at its word where the
 * kernel turns interrupts on or waits. The interrupt flag is a field of the processor's data.
 */
#include <mach/mach_types.h>
#include <kern/ast.h>
#include <kern/assert.h>
#include <kern/cpu_number.h>
#include <kern/misc_protos.h>
#include <i386/cpu_data.h>
#include <i386/machine_routines.h>

#include <hosted/host_table.h>
#include <hosted/hosted.h>

extern void kernel_preempt_check(void);

static void
hosted_take_interrupts(void)
{
	if (__improbable(__atomic_load_n(&hosted_table->pending[cpu_number()], __ATOMIC_ACQUIRE) != 0)) {
		hosted_not_yet("taking an interrupt");
	}
}

/* Takes the preemption that waits. Interrupts are on, and are on again when it returns. */
static void
hosted_preempt(cpu_data_t *cdp)
{
	cdp->cpu_interrupts_enabled = false;
	ast_taken_kernel();
	/* The thread may be on another processor now. */
	current_cpu_datap()->cpu_interrupts_enabled = true;
}

boolean_t
ml_get_interrupts_enabled(void)
{
	return current_cpu_datap()->cpu_interrupts_enabled;
}

boolean_t
ml_set_interrupts_enabled(boolean_t enable)
{
	cpu_data_t *cdp = current_cpu_datap();
	boolean_t istate = cdp->cpu_interrupts_enabled;

	assert(get_interrupt_level() ? (enable == FALSE) : TRUE);

	cdp->cpu_interrupts_enabled = enable;
	if (enable) {
		hosted_take_interrupts();
		if ((get_preemption_level() == 0) && (*ast_pending() & AST_URGENT)) {
			hosted_preempt(cdp);
		}
	}
	return istate;
}

void
kernel_preempt_check(void)
{
	assert(get_preemption_level() == 0);

	if (__improbable(*ast_pending() & AST_URGENT) && ml_get_interrupts_enabled()) {
		hosted_preempt(current_cpu_datap());
	}
}

void
hosted_wait(void)
{
	hosted_not_yet("a processor with nothing to run");
}

void
hosted_stop(void)
{
	hosted_not_yet("a processor that stops");
}
