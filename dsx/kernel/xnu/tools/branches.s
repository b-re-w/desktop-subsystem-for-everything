/* SPDX-License-Identifier: Apache-2.0 */
/*
 * What the kernel's indirect branches and its returns go by.
 *
 * The compiler makes each of them a jump to a function here (build.sh), and so does the kernel's own assembly
 * (builtins.h). Which instructions are safe there beside a program that nobody trusts differs from processor
 * to processor, so the functions are here once for each kind, in sets of one layout. Whoever places the image
 * copies the set for its processor over the first one (dsx/kernel/image.rs). The kinds and the layout are in
 * dsx/kernel/linux/arch/hosted/include/asm/branches.h, and which processor is of which kind is in
 * dsx/syscall/defences_x86_64.rs.
 *
 *   plain        the processor's own instructions
 *   unforeseen   an indirect branch is a return whose foreseen way is a loop that does nothing ("Retpoline: a
 *                software construct for preventing branch-target-injection", Google, 2018)
 *   safe 17, 19  that, and each return is one that the way in made the processor forget what it was taught of:
 *                the "safe RET" of AMD's "Technical update regarding speculative return stack overflow" (2023),
 *                which differs between families 17h and 19h
 *
 * A branch that the processor could take for another's is in the upper half of a cache line in every set. A
 * set refers to nothing outside of it but by the distance from where the first is.
 *
 * link.py assembles this and puts it first, so its sections say in which order the linker has those of
 * __TEXT: on family 19h the processor takes two addresses for one that differ in four bits alone
 * (HOSTED_BRANCHES_APART), and what is between the two is the kernel's strings and constants, and then room
 * that nobody reads. None of the sections says that it is instructions: the linker would put it with the code,
 * before all strings. BEGINS and GAP are how much room is before the first and before the second.
 */
#include <hosted/host_numbers.h>

/* Where things are in a set, beside what its header says. */
#define TAIL		0x160
#define SAFE_19		0x104
#define SAFE_17		0x640

/* Zeros: nobody runs them, and a page with nothing else takes no memory. */
	.section __TEXT,__branch_begin
#if BEGINS
	.space	BEGINS
#endif
	/* Zen 3 and 4 forget the one return as they run this, whose address is the other of the two. */
	.section __TEXT,__branch_forget
	.balign	64
	.globl	_hosted_branches_forget
_hosted_branches_forget:
	.byte	0x66, 0x90
	lfence
	jmp	___x86_return_thunk

#if !WITHOUT_STRINGS
	.section __TEXT,__cstring,cstring_literals
	.byte	0
#endif
#if !WITHOUT_CONSTANTS
	.section __TEXT,__const
	.byte	0
#endif

	.section __TEXT,__branch_gap
#if GAP
	.space	GAP
#endif

/* The function that goes to what is in a register. */
.macro THROUGH kind, set, register, number
	.org	\set + HOSTED_BRANCHES_REGISTERS + 64 * \number + 32, 0xcc
.if \kind == HOSTED_BRANCHES_PLAIN
	jmp	*%\register
.else
	call	1f
0:
	pause
	lfence
	jmp	0b
1:
	movq	%\register, (%rsp)
.if \kind == HOSTED_BRANCHES_UNFORESEEN
	ret
.else
	jmp	\set + HOSTED_BRANCHES_RETURN
.endif
.endif
	int3
.endm

.macro SET kind, set
\set:
	.long	\kind

	/* A return. */
	.org	\set + HOSTED_BRANCHES_RETURN, 0xcc
.if \kind == HOSTED_BRANCHES_SAFE_17
	call	\set + SAFE_17
	ud2
.elseif \kind == HOSTED_BRANCHES_SAFE_19
	call	\set + SAFE_19
	ud2
.else
	ret
	int3
.endif

	/* Called on each way into the kernel, before anything else returns. */
	.org	\set + HOSTED_BRANCHES_GUARD, 0xcc
.if \kind == HOSTED_BRANCHES_SAFE_17
	jmp	\set + SAFE_17 - 2
.elseif \kind == HOSTED_BRANCHES_SAFE_19
	/* A jump to hosted_branches_forget, counted from where the set is when it runs. */
	.byte	0xe9
	.long	-(HOSTED_BRANCHES_APART + HOSTED_BRANCHES_GUARD + 5)
.else
	ret
	int3
.endif

.if \kind == HOSTED_BRANCHES_SAFE_19
	.org	\set + SAFE_19, 0xcc
	leaq	8(%rsp), %rsp
	ret
	int3
.endif

	/* The last of hosted_door_back(), to the host's code that the stack leads to. No return is foreseen that
	 * takes a selector with it: here it is the one that this code runs with. */
	.org	\set + TAIL, 0xcc
.if \kind == HOSTED_BRANCHES_SAFE_17 || \kind == HOSTED_BRANCHES_SAFE_19
	pushq	(%rsp)
	movw	%cs, 8(%rsp)
	lretq
.else
	ret
.endif
	int3

	.org	\set + HOSTED_BRANCHES_TAIL_END, 0xcc
	THROUGH	\kind, \set, rax, 0
	THROUGH	\kind, \set, rcx, 1
	THROUGH	\kind, \set, rdx, 2
	THROUGH	\kind, \set, rbx, 3
	THROUGH	\kind, \set, rbp, 5
	THROUGH	\kind, \set, rsi, 6
	THROUGH	\kind, \set, rdi, 7
	THROUGH	\kind, \set, r8, 8
	THROUGH	\kind, \set, r9, 9
	THROUGH	\kind, \set, r10, 10
	THROUGH	\kind, \set, r11, 11
	THROUGH	\kind, \set, r12, 12
	THROUGH	\kind, \set, r13, 13
	THROUGH	\kind, \set, r14, 14
	THROUGH	\kind, \set, r15, 15

	/* Zen 1 and 2 forget the one return as they run its bytes as the number in a longer instruction, which
	 * begins two bytes before it. The return begins a cache line. */
.if \kind == HOSTED_BRANCHES_SAFE_17
	.org	\set + SAFE_17 - 2, 0xcc
	.byte	0x48, 0xb8
	leaq	8(%rsp), %rsp
	ret
	int3
	int3
	lfence
	call	\set + SAFE_17
	ud2
.endif
	.org	\set + HOSTED_BRANCHES_LEN, 0xcc
.endm

	.section __TEXT,__branches
	.balign	64
	SET	HOSTED_BRANCHES_PLAIN, Lfirst

.macro NAME name, at
	.globl	\name
	.set	\name, Lfirst + \at
.endm
	NAME	___x86_return_thunk, HOSTED_BRANCHES_RETURN
	NAME	_hosted_branches_guard, HOSTED_BRANCHES_GUARD
	NAME	_hosted_branches_tail, TAIL
	NAME	_hosted_branches_tail_end, HOSTED_BRANCHES_TAIL_END
	NAME	___x86_indirect_thunk_rax, HOSTED_BRANCHES_REGISTERS + 64 * 0 + 32
	NAME	___x86_indirect_thunk_rcx, HOSTED_BRANCHES_REGISTERS + 64 * 1 + 32
	NAME	___x86_indirect_thunk_rdx, HOSTED_BRANCHES_REGISTERS + 64 * 2 + 32
	NAME	___x86_indirect_thunk_rbx, HOSTED_BRANCHES_REGISTERS + 64 * 3 + 32
	NAME	___x86_indirect_thunk_rbp, HOSTED_BRANCHES_REGISTERS + 64 * 5 + 32
	NAME	___x86_indirect_thunk_rsi, HOSTED_BRANCHES_REGISTERS + 64 * 6 + 32
	NAME	___x86_indirect_thunk_rdi, HOSTED_BRANCHES_REGISTERS + 64 * 7 + 32
	NAME	___x86_indirect_thunk_r8, HOSTED_BRANCHES_REGISTERS + 64 * 8 + 32
	NAME	___x86_indirect_thunk_r9, HOSTED_BRANCHES_REGISTERS + 64 * 9 + 32
	NAME	___x86_indirect_thunk_r10, HOSTED_BRANCHES_REGISTERS + 64 * 10 + 32
	NAME	___x86_indirect_thunk_r11, HOSTED_BRANCHES_REGISTERS + 64 * 11 + 32
	NAME	___x86_indirect_thunk_r12, HOSTED_BRANCHES_REGISTERS + 64 * 12 + 32
	NAME	___x86_indirect_thunk_r13, HOSTED_BRANCHES_REGISTERS + 64 * 13 + 32
	NAME	___x86_indirect_thunk_r14, HOSTED_BRANCHES_REGISTERS + 64 * 14 + 32
	NAME	___x86_indirect_thunk_r15, HOSTED_BRANCHES_REGISTERS + 64 * 15 + 32

	/* What the first is written over with. Nobody runs them here, where they are data. */
	.section __DATA_CONST,__branch_sets
	.balign	64
	SET	HOSTED_BRANCHES_PLAIN, Lplain
	SET	HOSTED_BRANCHES_UNFORESEEN, Lunforeseen
	SET	HOSTED_BRANCHES_SAFE_17, Lsafe_17
	SET	HOSTED_BRANCHES_SAFE_19, Lsafe_19
