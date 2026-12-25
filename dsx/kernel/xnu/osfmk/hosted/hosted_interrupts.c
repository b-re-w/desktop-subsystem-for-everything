/* SPDX-License-Identifier: Apache-2.0 */
/*
 * Interrupts of a kernel that is a host program. Nothing interrupts it: the host sets a bit
 * in the processor's word of the host table, and the processor looks at its word where the
 * kernel turns interrupts on, where it allows preemption again, where it spins and where it waits.
 * The interrupt flag is a field of the processor's data.
 *
 * What the kernel then does is what it does on a real machine: interrupt() in i386/trap.c runs on
 * the interrupt stack with the vector that a machine would give.
 */
#include <mach/mach_types.h>
#include <kern/ast.h>
#include <kern/assert.h>
#include <kern/cpu_number.h>
#include <kern/misc_protos.h>
#include <kern/recount.h>
#include <kern/task.h>
#include <kern/thread.h>
#include <i386/cpu_data.h>
#include <i386/lapic.h>
#include <i386/machine_routines.h>
#include <i386/seg.h>
#include <i386/trap_internal.h>

#include <hosted/host_table.h>
#include <hosted/hosted.h>
#include <hosted/hosted_pages.h>

extern void kernel_preempt_check(void);
extern void interrupt(x86_saved_state_t *state);

/* What hosted_on_interrupt_stack() (hosted_entry.s) hands on. */
struct taking {
	x86_saved_state_t state;        /* where the kernel was */
	unsigned long bits;             /* what to take beside the processor's word */
};
extern void hosted_on_interrupt_stack(void (*function)(struct taking *), struct taking *taking,
    vm_offset_t top);

static inline bool
waits(const cpu_data_t *cdp)
{
	return __atomic_load_n(cdp->cpu_hosted_pending, __ATOMIC_ACQUIRE) != 0;
}

static void
vector(struct taking *taking, uint16_t number)
{
	taking->state.ss_64.isf.trapno = number;
	interrupt(&taking->state);
}

/* On the interrupt stack, as the entry of an interrupt in x86_64/idt64.s. */
static void
take_on_interrupt_stack(struct taking *taking)
{
	cpu_data_t *cdp = current_cpu_datap();
	x86_saved_state_t *before = cdp->cpu_int_state;
	thread_t thread = current_thread();
	unsigned long bits = taking->bits;

	cdp->cpu_int_state = &taking->state;
	recount_enter_intel_interrupt(&taking->state);
	if (get_threadtask_early(thread) != TASK_NULL && get_threadtask_early(thread)->vtimers != 0) {
		cdp->cpu_pending_ast |= AST_BSD;
		thread_ast_set(thread, AST_BSD);
	}
	cdp->cpu_preemption_level++;
	cdp->cpu_interrupt_level++;

	for (;;) {
		bits |= __atomic_exchange_n(cdp->cpu_hosted_pending, 0, __ATOMIC_ACQ_REL);
		if (bits == 0) {
			break;
		}
		if (bits & HOSTED_IRQ_STOP) {
			hosted_stop();
		}
		/* The time first: what follows asks for it. */
		if (bits & HOSTED_IRQ_CLOCK) {
			hosted_time_changed();
		}
		if (bits & HOSTED_IRQ_CALL) {
			vector(taking, LAPIC_VECTOR(INTERPROCESSOR));
		}
		if (bits & HOSTED_IRQ_RESCHEDULE) {
			vector(taking, LAPIC_VECTOR(KICK));
		}
		if (bits & HOSTED_IRQ_TIMER) {
			vector(taking, LAPIC_VECTOR(TIMER));
		}
		if (bits & HOSTED_IRQ_ROOM) {
			hosted_room_came();
		}
		/* The others tell of what this kernel does not ask the host for. */
		bits = 0;
	}

	cdp->cpu_interrupt_level--;
	cdp->cpu_preemption_level--;
	recount_leave_intel_interrupt();
	cdp->cpu_int_state = before;
}

/* Takes what waits, and `bits`. Interrupts are off, and stay off. The processor stays the same. */
__attribute__((noinline))
static void
take(cpu_data_t *cdp, unsigned long bits)
{
	struct taking taking = {
		.state.flavor = x86_SAVED_STATE64,
		.state.ss_64.rbp = (uint64_t)__builtin_frame_address(0),
		.state.ss_64.isf.rip = (uint64_t)__builtin_return_address(0),
		.state.ss_64.isf.cs = KERNEL64_CS,
		.state.ss_64.isf.ss = KERNEL64_SS,
		.bits = bits,
	};

	assert(!cdp->cpu_interrupts_enabled && cdp->cpu_interrupt_level == 0);
	taking.state.ss_64.isf.rsp = (uint64_t)&taking;
	hosted_on_interrupt_stack(take_on_interrupt_stack, &taking, cdp->cpu_int_stack_top);
}

/* Interrupts are on. Takes what waits and the preemption that is due, and they are on again. */
static void
take_and_preempt(cpu_data_t *cdp, unsigned long bits)
{
	if (bits != 0 || waits(cdp)) {
		cdp->cpu_interrupts_enabled = false;
		take(cdp, bits);
		cdp->cpu_interrupts_enabled = true;
	}
	if (cdp->cpu_preemption_level == 0 && (cdp->cpu_pending_ast & AST_URGENT)) {
		cdp->cpu_interrupts_enabled = false;
		ast_taken_kernel();
		/* The thread may be on another processor now. */
		current_cpu_datap()->cpu_interrupts_enabled = true;
	}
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
		take_and_preempt(cdp, 0);
	}
	return istate;
}

void
kernel_preempt_check(void)
{
	cpu_data_t *cdp = current_cpu_datap();

	assert(get_preemption_level() == 0);

	if (cdp->cpu_interrupts_enabled) {
		take_and_preempt(cdp, 0);
	}
}

void
hosted_pause(void)
{
	cpu_data_t *cdp = current_cpu_datap();

	__builtin_ia32_pause();
	/* What this one waits for may need it to take an interrupt first. */
	if (cdp->cpu_interrupts_enabled) {
		take_and_preempt(cdp, 0);
	}
}

void
hosted_timer_now(void)
{
	cpu_data_t *cdp = current_cpu_datap();

	assert(cdp->cpu_interrupts_enabled);
	take_and_preempt(cdp, HOSTED_IRQ_TIMER);
}

void
hosted_wait(void)
{
	assert(!ml_get_interrupts_enabled());
	hosted_table->idle();
	(void)ml_set_interrupts_enabled(TRUE);
}

void
hosted_wait_for_lock(boolean_t enable)
{
	/* It returns when an interrupt waits, so none is lost between the look at the lock and this. */
	hosted_table->idle();
	if (enable) {
		(void)ml_set_interrupts_enabled(TRUE);
	}
}
