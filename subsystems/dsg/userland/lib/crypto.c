// SPDX-License-Identifier: Apache-2.0
// What Libc, libmalloc, libSystem and dyld call of Apple's cryptography library, by BearSSL, which
// the kernel's cryptography is too (dsx/kernel/xnu/crypto). The random numbers are the kernel's.
#include <bearssl_hash.h>
#include <corecrypto/cc_priv.h>
#include <corecrypto/ccrng.h>
#include <corecrypto/ccsha1.h>
#include <corecrypto/ccsha2.h>
#include <string.h>
#include <sys/random.h>
#include <sys/reason.h>

extern void abort_with_reason(uint32_t reason_namespace, uint64_t reason_code,
	const char *reason_string, uint64_t reason_flags) __attribute__((noreturn));

struct digest {
	struct ccdigest_info info;
	const br_hash_class *hash;
};

#define DIGEST(name, size, context) \
	static const struct digest name = { { size, sizeof(br_##context##_context) }, &br_##context##_vtable }; \
	const struct ccdigest_info *cc##context##_di(void) { return &name.info; }

DIGEST(sha1, CCSHA1_OUTPUT_SIZE, sha1)
DIGEST(sha256, CCSHA256_OUTPUT_SIZE, sha256)
DIGEST(sha384, CCSHA384_OUTPUT_SIZE, sha384)
DIGEST(sha512, CCSHA512_OUTPUT_SIZE, sha512)

static const br_hash_class *hash(const struct ccdigest_info *info)
{
	return ((const struct digest *)info)->hash;
}

// Each of the library's contexts begins with which digest it is of.
static const br_hash_class **context(ccdigest_ctx_t state)
{
	return (const br_hash_class **)state;
}

void ccdigest_init(const struct ccdigest_info *info, ccdigest_ctx_t state)
{
	hash(info)->init(context(state));
}

void ccdigest_update(const struct ccdigest_info *info, ccdigest_ctx_t state, size_t size,
	const void *data)
{
	hash(info)->update(context(state), data, size);
}

void ccdigest_final(const struct ccdigest_info *info, ccdigest_ctx_t state, unsigned char *digest)
{
	hash(info)->out(context(state), digest);
}

void ccdigest_clear(const struct ccdigest_info *info, ccdigest_ctx_t state)
{
	memset(state, 0, info->state_size);
	__asm__ volatile ("" : : "r"(state) : "memory");
}

// The kernel's generator has the state, so there is none here to keep apart in parent and child.
struct ccrng_state {
	char none;
};

struct ccrng_state *ccrng(int *error)
{
	static struct ccrng_state one;

	if (error != NULL) {
		*error = 0;
	}
	return &one;
}

int ccrng_generate(struct ccrng_state *rng, size_t size, void *out)
{
	(void)rng;
	while (size != 0) {
		// As much as the call gives at a time.
		const size_t part = size < 256 ? size : 256;

		if (getentropy(out, part) != 0) {
			// Whoever asks for a random number may not look at the answer, and must not go on without.
			abort_with_reason(OS_REASON_LIBSYSTEM, 1, "the kernel gave no random numbers", 0);
		}
		out = (char *)out + part;
		size -= part;
	}
	return 0;
}

int ccrng_uniform(struct ccrng_state *rng, uint64_t bound, uint64_t *out)
{
	// The lowest numbers are left out, as many as are too many for each answer to be as likely.
	const uint64_t from = bound == 0 ? 0 : -bound % bound;
	uint64_t number;

	if (bound == 0) {
		return -1;
	}
	do {
		ccrng_generate(rng, sizeof(number), &number);
	} while (number < from);
	*out = number % bound;
	return 0;
}

void cc_atfork_prepare(void) {}
void cc_atfork_parent(void) {}
void cc_atfork_child(void) {}
