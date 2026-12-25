// SPDX-License-Identifier: Apache-2.0
// What macOS's libsystem_m has beside openlibm's functions: the questions about a number, whose
// answers have macOS's own values, the old names math.h still declares, and the functions the
// compiler calls by itself.
#include <fenv.h>
#include <math.h>

#undef finite

#define CLASSIFY(name, type) \
	int name(type x) \
	{ \
		return __builtin_fpclassify(FP_NAN, FP_INFINITE, FP_NORMAL, FP_SUBNORMAL, FP_ZERO, x); \
	}
CLASSIFY(__fpclassifyf, float)
CLASSIFY(__fpclassifyd, double)
CLASSIFY(__fpclassifyl, long double)
CLASSIFY(__fpclassify, long double)

#define ASK(name, type, question) \
	int name(type x) { return question(x) != 0; }
#define ASK_ALL(name, question) \
	ASK(__##name##f, float, question) \
	ASK(__##name##d, double, question) \
	ASK(__##name##l, long double, question) \
	ASK(__##name, long double, question)
ASK_ALL(isnormal, __builtin_isnormal)
ASK_ALL(isfinite, __builtin_isfinite)
ASK_ALL(signbit, __builtin_signbit)
// openlibm has isinf(), isnan() and their float and long double forms.
ASK(__isinfd, double, __builtin_isinf)
ASK(__isinf, long double, __builtin_isinf)
ASK(__isnand, double, __builtin_isnan)
ASK(__isnan, long double, __builtin_isnan)
ASK(finite, double, __builtin_isfinite)

float __inff(void) { return __builtin_inff(); }
double __inf(void) { return __builtin_inf(); }
long double __infl(void) { return __builtin_infl(); }
float __nan(void) { return __builtin_nanf(""); }
int __math_errhandling(void) { return MATH_ERREXCEPT; }

// openlibm has these two in files that its assembler for x86_64 replaces, or under another name.
long double nexttowardl(long double x, long double y) { return nextafterl(x, y); }
// rint() without its sign that the result is not exact.
long double nearbyintl(long double x)
{
	fenv_t before;

	fegetenv(&before);
	x = rintl(x);
	fesetenv(&before);
	return x;
}

double drem(double x, double y) { return remainder(x, y); }
double gamma(double x) { return lgamma(x); }
long int rinttol(double x) { return lrint(x); }
long int roundtol(double x) { return lround(x); }
double significand(double x) { return scalb(x, (double)-ilogb(x)); }
int matherr(struct exception *what) { return 0; }

double scalb(double x, double n)
{
	if (__builtin_isnan(x) || __builtin_isnan(n)) {
		return x * n;
	}
	if (!__builtin_isfinite(n)) {
		return n > 0 ? x * n : x / -n;
	}
	if (rint(n) != n) {
		return (n - n) / 0.0;
	}
	return scalbn(x, n > 65000 ? 65000 : n < -65000 ? -65000 : (int)n);
}

struct __float2 {
	float sin, cos;
};
struct __double2 {
	double sin, cos;
};
struct __float2 __sincosf_stret(float x) { return (struct __float2){(sinf)(x), (cosf)(x)}; }
struct __double2 __sincos_stret(double x) { return (struct __double2){(sin)(x), (cos)(x)}; }
double __exp10(double x) { return pow(10.0, x); }
float __exp10f(float x) { return (float)pow(10.0, x); }
