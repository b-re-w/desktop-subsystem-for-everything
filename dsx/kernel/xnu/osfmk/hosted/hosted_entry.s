/* SPDX-License-Identifier: Apache-2.0 */
/*
 * Where the host enters the kernel, in place of x86_64/start.s, which brings a processor from
 * its 32 bit mode to the kernel. The host's processor is in 64 bit mode already, with the
 * image loaded and its addresses filled in.
 */
#include <i386/asm.h>
#include <i386/proc_reg.h>
#include <assym.s>

/*
 * The stack the kernel starts on, which is processor 0's interrupt stack until
 * cpu_data_realloc() makes another. It is laid out as every kernel stack (CPU_DATA() in
 * cpu_data.h): one page after a multiple of its size, with the processor's pointer in the
 * frame at its top.
 */
	.section __DATA, __data
	.align	14
	.space	4096
	.globl	EXT(low_intstack)
	.globl	EXT(gIOHibernateRestoreStack)
EXT(low_intstack):
EXT(gIOHibernateRestoreStack):
	.space	INTSTACK_SIZE - IKS_SIZE
	.globl	EXT(low_eintstack)
	.globl	EXT(gIOHibernateRestoreStackEnd)
EXT(low_eintstack):
EXT(gIOHibernateRestoreStackEnd):
	.space	IKS_SIZE

/* No machine check comes to a host program, so nothing runs on this one. */
	.globl	EXT(mc_task_stack)
	.globl	EXT(mc_task_stack_end)
EXT(mc_task_stack):
	.space	16
EXT(mc_task_stack_end):

/* Descriptor tables and real mode code are the host's: these are names that are asked for. */
	.globl	EXT(protected_mode_gdtr)
	.globl	EXT(master_gdtr)
EXT(protected_mode_gdtr):
EXT(master_gdtr):
	.space	16
	.globl	EXT(real_mode_bootstrap_base)
	.globl	EXT(real_mode_bootstrap_end)
EXT(real_mode_bootstrap_base):
EXT(real_mode_bootstrap_end):
	.space	16

	.section __TEXT, __text
	.code64

/*
 * hosted_start(const struct hosted_host *table), with the System V calling convention, on a
 * stack of the host's that the kernel leaves at once.
 */
	.globl	EXT(hosted_start)
	.align	4, 0x90
EXT(hosted_start):
	cld
	movq	EXT(cpu_data_ptr)(%rip), %rax
	leaq	EXT(low_eintstack)(%rip), %rsp
	movq	%rax, KSS_CPU_DATA(%rsp)
	xorl	%ebp, %ebp
	call	EXT(hosted_main)
	ud2

/*
 * The same for each processor after the first. The host starts a thread at the address it is given
 * and hands it the table, so the address says which processor it is: 16 bytes for each.
 */
	.globl	EXT(hosted_processor_entries)
	.align	4, 0x90
EXT(hosted_processor_entries):
	.rept	MAX_CPUS
	.align	4, 0x90
	leaq	0(%rip), %rax
	jmp	processor_entry
	.endr
	.align	4, 0x90
processor_entry:
	cld
	leaq	EXT(hosted_processor_entries)(%rip), %rcx
	subq	%rcx, %rax
	shrq	$4, %rax
	leaq	EXT(cpu_data_ptr)(%rip), %rcx
	movq	(%rcx,%rax,8), %rax
	movq	CPU_INT_STACK_TOP(%rax), %rsp	/* it has the processor's pointer already */
	xorl	%ebp, %ebp
	call	EXT(hosted_processor_main)
	ud2

/*
 * hosted_on_interrupt_stack(function, argument, top): calls function(argument) on the stack that
 * ends at `top`, and returns on this one.
 */
	.globl	EXT(hosted_on_interrupt_stack)
	.align	4, 0x90
EXT(hosted_on_interrupt_stack):
	pushq	%rbp
	movq	%rsp, %rbp
	movq	%rdx, %rsp
	andq	$-16, %rsp
	movq	%rdi, %rax
	movq	%rsi, %rdi
	call	*%rax
	movq	%rbp, %rsp
	popq	%rbp
	ret

/*
 * Entries from a mode of the processor, or from a sleep of the machine, that a host program
 * never comes from.
 */
	.globl	EXT(_start)
	.globl	EXT(pstart)
	.globl	EXT(slave_pstart)
	.globl	EXT(hibernate_machine_entrypoint)
	.globl	EXT(acpi_sleep_cpu)
	.globl	EXT(acpi_wake_prot)
	.globl	EXT(acpi_wake_prot_entry)
	.align	4, 0x90
EXT(_start):
EXT(pstart):
EXT(slave_pstart):
EXT(hibernate_machine_entrypoint):
EXT(acpi_sleep_cpu):
EXT(acpi_wake_prot):
EXT(acpi_wake_prot_entry):
	leaq	never_entered(%rip), %rdi
	andq	$-16, %rsp
	call	EXT(hosted_not_yet)
	ud2

	.section __TEXT, __const
never_entered:
	.asciz	"an entry that only a real machine has"
