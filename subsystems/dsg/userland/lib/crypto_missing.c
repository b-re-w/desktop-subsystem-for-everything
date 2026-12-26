// SPDX-License-Identifier: Apache-2.0
// What Libc, libmalloc, libSystem and dyld call of Apple's cryptography library, as long as there
// is no library to answer. Each call but the three around fork(2) ends the process and names the
// function: a random number or a digest that is not one must never be used as one. The kernel
// folder's layer with these names over a free library takes this file's place.
#include <corecrypto/cc_priv.h>
#include <corecrypto/ccrng.h>
#include <corecrypto/ccsha1.h>
#include <corecrypto/ccsha2.h>
#include <sys/reason.h>

extern void abort_with_reason(uint32_t reason_namespace, uint64_t reason_code,
	const char *reason_string, uint64_t reason_flags) __attribute__((noreturn));

#define MISSING(function) \
	abort_with_reason(OS_REASON_LIBSYSTEM, 1, \
		function "() was called, and this system has no cryptography library yet", 0)

struct ccrng_state *ccrng(int *error) { MISSING("ccrng"); }
int ccrng_generate(struct ccrng_state *rng, size_t size, void *out) { MISSING("ccrng_generate"); }
int ccrng_uniform(struct ccrng_state *rng, uint64_t bound, uint64_t *out)
{
	MISSING("ccrng_uniform");
}

const struct ccdigest_info *ccsha1_di(void) { MISSING("ccsha1_di"); }
const struct ccdigest_info *ccsha256_di(void) { MISSING("ccsha256_di"); }
const struct ccdigest_info *ccsha384_di(void) { MISSING("ccsha384_di"); }

void ccdigest_init(const struct ccdigest_info *info, ccdigest_ctx_t state)
{
	MISSING("ccdigest_init");
}
void ccdigest_update(const struct ccdigest_info *info, ccdigest_ctx_t state, size_t size,
	const void *data)
{
	MISSING("ccdigest_update");
}
void ccdigest_final(const struct ccdigest_info *info, ccdigest_ctx_t state, unsigned char *digest)
{
	MISSING("ccdigest_final");
}
void ccdigest_clear(const struct ccdigest_info *info, ccdigest_ctx_t state)
{
	MISSING("ccdigest_clear");
}

// They keep a random generator's state apart in parent and child. No generator has any state here.
void cc_atfork_prepare(void) {}
void cc_atfork_parent(void) {}
void cc_atfork_child(void) {}
