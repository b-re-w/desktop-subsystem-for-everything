/* SPDX-License-Identifier: Apache-2.0 */
/*
 * What programs do, for whoever brings one up (dsx_tells=1, or 2). Nothing of it runs without that word.
 */
#include <mach/mach_types.h>
#include <mach/vm_param.h>
#include <kern/clock.h>
#include <kern/misc_protos.h>
#include <kern/startup.h>
#include <kern/task.h>
#include <kern/thread.h>
#include <kern/thread_call.h>
#include <pexpert/pexpert.h>
#include <i386/machine_routines.h>
#include <i386/seg.h>
#include <i386/thread.h>
#include <mach/i386/syscall_sw.h>
#include <vm/pmap.h>
#include <i386/pmap_internal.h>
#include <vm/vm_map_internal.h>
#include <vm/vm_map_lock_internal.h>
#include <vm/vm_map_xnu.h>
#include <vm/vm_protos.h>
#include <string.h>
#include <sys/errno.h>

#include <hosted/host_table.h>
#include <hosted/hosted.h>
#include <hosted/hosted_door.h>

TUNABLE(unsigned int, hosted_tells, "dsx_tells", 0);

static thread_call_t where_call;

/* Where a call of the BSD side has a text, by its place among the arguments, and -1 for none. */
static int
text_of(unsigned int number)
{
	switch (number) {
	case 5: case 9: case 10: case 12: case 15: case 16: case 20 ... 23: case 33: case 57: case 58: case 59:
	case 128: case 136: case 137: case 167: case 188: case 190: case 200: case 216: case 220: case 234:
	case 338: case 340: case 345: case 398: case 466:
		return 0;
	case 244: case 463: case 464: case 467: case 469: case 470:
		return 1;
	case 521:       /* abort_with_payload: why */
		return 4;
	default:
		return -1;
	}
}

static void
tell(const char *what, const char *text)
{
	task_t task = current_task();
	char line[400];

	(void)snprintf(line, sizeof(line), "dsx: %d %s %llx: %s%s\n", task_pid(task),
	    proc_best_name(get_bsdtask_info(task)), thread_tid(current_thread()), what, text);
	hosted_print(line);
}

void
hosted_tell_call(x86_saved_state_t *state)
{
	const x86_saved_state64_t *from = saved_state64(state);
	const uint64_t arguments[] = { from->rdi, from->rsi, from->rdx, from->r10, from->r8, from->r9 };
	const uint32_t number = (uint32_t)from->rax, call = number & SYSCALL_NUMBER_MASK;
	const bool unix_call = (number & SYSCALL_CLASS_MASK) >> SYSCALL_CLASS_SHIFT == SYSCALL_CLASS_UNIX;
	const bool before = ml_set_interrupts_enabled(TRUE);
	char what[160], text[160] = "";
	size_t length = 0;
	int place = unix_call ? text_of(call) : -1;

	if (place >= 0 && copyinstr(arguments[place], text, sizeof(text), &length) != 0) {
		strlcpy(text, "(no text)", sizeof(text));
	}
	if (unix_call && (call == 4 || call == 397)) {
		length = MIN(arguments[2], sizeof(text) - 1);
		if (copyinmsg(arguments[1], text, (mach_msg_size_t)length) != 0) {
			length = 0;
		}
		text[length] = '\0';
	}
	(void)snprintf(what, sizeof(what), "%s %u(%llx, %llx, %llx, %llx, %llx, %llx) at %llx ",
	    unix_call ? "call" : "other call", unix_call ? call : number, arguments[0], arguments[1],
	    arguments[2], arguments[3], arguments[4], arguments[5], from->isf.rip);
	tell(what, text);
	(void)ml_set_interrupts_enabled(before);
}

void
hosted_tell_answer(const x86_saved_state_t *state)
{
	const x86_saved_state64_t *from = &state->ss_64;
	char what[96];

	if (from->isf.cs == SYSCALL_CS) {
		(void)snprintf(what, sizeof(what), "   gives %llx%s", from->rax,
		    from->isf.rflags & 1 ? ", an error" : "");
		tell(what, "");
	}
}

/*
 * One that comes again and again is told of at its second time and then ever more seldom. What the kernel's
 * tables say of the page then is what the fault before made of them.
 */
void
hosted_tell_fault(const x86_saved_state_t *state, unsigned int trap, uint64_t address, unsigned long access)
{
	static uint64_t last_address, last_code, times;
	const uint64_t code = state->ss_64.isf.rip;
	vm_map_t map = current_map();
	const pt_entry_t *at;
	vm_map_entry_t entry;
	char what[256];
	uint64_t start = 0, end = 0;
	unsigned int may = 0, may_ever = 0, copies = 0;

	if (address == last_address && code == last_code) {
		times++;
	} else {
		last_address = address;
		last_code = code;
		times = 1;
	}
	if ((times & (times - 1)) != 0) {
		return;
	}
	at = address < hosted_table->user_end ? pmap_pte(map->pmap, address) : NULL;
	vm_map_ilk_lock_shared(map);
	entry = vm_map_lookup(map, address);
	if (entry != VM_MAP_ENTRY_NULL) {
		start = entry->vme_start;
		end = entry->vme_end;
		may = entry->protection;
		may_ever = entry->max_protection;
		copies = entry->needs_copy;
	}
	vm_map_ilk_unlock_shared(map);
	(void)snprintf(what, sizeof(what), "fault %u at %llx for %llx, access %#lx, time %llu; its entry is %llx; "
	    "%llx to %llx may %x of %x%s", trap, code, address, access, times, at == NULL ? 0 : (uint64_t)*at,
	    start, end, may, may_ever, copies ? ", to be copied" : "");
	tell(what, "");
}

/* Where in its file the code at `at` is, for a thread of `task`. */
static void
tell_thread(task_t task, thread_t thread)
{
	x86_saved_state_t *state = USER_STATE(thread);
	const uint64_t at = state == NULL ? 0 : state->ss_64.isf.rip;
	vm_map_entry_t entry;
	uint64_t start = 0, offset = 0;

	if (task->map != VM_MAP_NULL) {
		vm_map_ilk_lock_shared(task->map);
		entry = vm_map_lookup(task->map, at);
		if (entry != VM_MAP_ENTRY_NULL) {
			start = entry->vme_start;
			offset = VME_OFFSET(entry);
		}
		vm_map_ilk_unlock_shared(task->map);
	}
	printf("dsx: %d thread %llx: state %#x, waits for %#llx (%u), its code at %#llx, %#llx of what is at %#llx, "
	    "which is %#llx of its file, stack %#llx, last said %#llx\n", task_pid(task), thread_tid(thread),
	    thread->state, (uint64_t)thread->wait_event, thread->block_hint, at, at - start, start, offset,
	    state == NULL ? 0 : state->ss_64.isf.rsp, state == NULL ? 0 : state->ss_64.rax);
}

static void
where(__unused thread_call_param_t one, __unused thread_call_param_t two)
{
	uint64_t next;
	task_t task;
	thread_t thread;

	lck_mtx_lock(&tasks_threads_lock);
	queue_iterate(&tasks, task, task_t, tasks) {
		if (task == kernel_task) {
			continue;
		}
		task_lock(task);
		queue_iterate(&task->threads, thread, thread_t, task_threads) {
			tell_thread(task, thread);
		}
		task_unlock(task);
	}
	lck_mtx_unlock(&tasks_threads_lock);
	hosted_programs_report();
	clock_interval_to_deadline(10, NSEC_PER_SEC, &next);
	(void)thread_call_enter_delayed(where_call, next);
}

static void
where_call_make(void)
{
	uint64_t next;

	if (hosted_tells) {
		where_call = thread_call_allocate_with_options(where, NULL, THREAD_CALL_PRIORITY_KERNEL,
		    THREAD_CALL_OPTIONS_ONCE);
		clock_interval_to_deadline(10, NSEC_PER_SEC, &next);
		(void)thread_call_enter_delayed(where_call, next);
	}
}
STARTUP(THREAD_CALL, STARTUP_RANK_MIDDLE, where_call_make);
