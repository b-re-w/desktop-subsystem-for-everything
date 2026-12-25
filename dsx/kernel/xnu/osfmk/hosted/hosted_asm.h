/* SPDX-License-Identifier: Apache-2.0 */
/*
 * How assembly code reaches the data of the processor it runs on.
 */
#ifndef _HOSTED_HOSTED_ASM_H_
#define _HOSTED_HOSTED_ASM_H_

#if CONFIG_HOSTED
/* The same as CPU_DATA() in cpu_data.h: the pointer in the stack that runs. */
#define LOAD_CPU_DATA(reg)			  \
	leaq	-0x1000(%rsp), reg		; \
	orq	$0x3fff, reg			; \
	movq	(0x1001 - 16)(reg), reg
#define CPU_FIELD(field, reg)	field(reg)
#else
#define LOAD_CPU_DATA(reg)
#define CPU_FIELD(field, reg)	%gs:field
#endif

#endif /* _HOSTED_HOSTED_ASM_H_ */
