// SPDX-License-Identifier: Apache-2.0
// The floating point environment as macOS's fenv.h describes it: 16 bytes of the x87's control and
// status words and the SSE's control and status register. openlibm's own has another shape.
#include <fenv.h>
#include <stdint.h>

#define SSE_MASKS(excepts) ((unsigned)(excepts) << 7)

const fenv_t _FE_DFL_ENV = {.__control = 0x037f, .__status = 0, .__mxcsr = 0x1f80};
// The same with numbers too small to be normal taken as 0.
const fenv_t _FE_DFL_DISABLE_SSE_DENORMS_ENV = {
	.__control = 0x037f, .__status = 0, .__mxcsr = 0x9fc0,
};

struct x87 {
	uint32_t control, status, tags, others[4];
};

static unsigned mxcsr(void)
{
	unsigned value;
	__asm__ volatile("stmxcsr %0" : "=m"(value));
	return value;
}
static void set_mxcsr(unsigned value) { __asm__ volatile("ldmxcsr %0" : : "m"(value)); }

static uint16_t control(void)
{
	uint16_t value;
	__asm__ volatile("fnstcw %0" : "=m"(value));
	return value;
}
static uint16_t status(void)
{
	uint16_t value;
	__asm__ volatile("fnstsw %0" : "=am"(value));
	return value;
}

// Only with its whole environment can the x87's status be written. fnstenv also masks every
// exception, which loading the environment undoes.
static void set_x87(uint16_t new_control, uint16_t new_status)
{
	struct x87 environment;
	__asm__ volatile("fnstenv %0" : "=m"(environment));
	environment.control = (environment.control & 0xffff0000u) | new_control;
	environment.status = (environment.status & 0xffff0000u) | new_status;
	__asm__ volatile("fldenv %0" : : "m"(environment));
}

int feclearexcept(int excepts)
{
	excepts &= FE_ALL_EXCEPT;
	set_x87(control(), status() & ~excepts);
	set_mxcsr(mxcsr() & ~excepts);
	return 0;
}

int fetestexcept(int excepts) { return (status() | mxcsr()) & excepts & FE_ALL_EXCEPT; }

int fegetexceptflag(fexcept_t *flagp, int excepts)
{
	*flagp = fetestexcept(excepts);
	return 0;
}

int fesetexceptflag(const fexcept_t *flagp, int excepts)
{
	excepts &= FE_ALL_EXCEPT;
	set_x87(control(), (status() & ~excepts) | (*flagp & excepts));
	set_mxcsr((mxcsr() & ~excepts) | (*flagp & excepts));
	return 0;
}

int feraiseexcept(int excepts)
{
	excepts &= FE_ALL_EXCEPT;
	set_mxcsr(mxcsr() | excepts);
	set_x87(control(), status() | excepts);
	// An exception that is not masked stops the program here.
	__asm__ volatile("fwait");
	return 0;
}

int fegetround(void) { return control() & FE_TOWARDZERO; }

int fesetround(int round)
{
	if (round & ~FE_TOWARDZERO) {
		return 1;
	}
	uint16_t word = (control() & ~FE_TOWARDZERO) | round;
	__asm__ volatile("fldcw %0" : : "m"(word));
	set_mxcsr((mxcsr() & ~(FE_TOWARDZERO << 3)) | (round << 3));
	return 0;
}

int fegetenv(fenv_t *envp)
{
	*envp = (fenv_t){.__control = control(), .__status = status(), .__mxcsr = mxcsr()};
	return 0;
}

int fesetenv(const fenv_t *envp)
{
	set_x87(envp->__control, envp->__status);
	set_mxcsr(envp->__mxcsr);
	return 0;
}

int feholdexcept(fenv_t *envp)
{
	fegetenv(envp);
	set_x87(envp->__control | FE_ALL_EXCEPT, envp->__status & ~FE_ALL_EXCEPT);
	set_mxcsr((envp->__mxcsr & ~FE_ALL_EXCEPT) | SSE_MASKS(FE_ALL_EXCEPT));
	return 0;
}

int feupdateenv(const fenv_t *envp)
{
	int raised = fetestexcept(FE_ALL_EXCEPT);
	fesetenv(envp);
	return feraiseexcept(raised);
}
