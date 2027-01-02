// SPDX-License-Identifier: Apache-2.0
// Keeping a password as PBKDF2 with HMAC-SHA-256 (RFC 8018) makes it.
#include <CommonCrypto/CommonDigest.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "password.h"

#define KIND "$pbkdf2-sha256$"
// So many take about half a second, for each password that somebody tries.
#define ROUNDS 600000u
#define ROUNDS_MOST 10000000u
#define SALT 16
#define KEY CC_SHA256_DIGEST_LENGTH
#define BLOCK 64

// SHA-256 after the two paddings of the password, from where each of the hashes goes on.
struct keyed {
	CC_SHA256_CTX inner, outer;
};

static void begin(struct keyed *keyed, const char *password)
{
	const size_t length = strlen(password);
	uint8_t key[BLOCK] = { 0 }, pad[BLOCK];

	if (length > BLOCK) {
		CC_SHA256_CTX whole;

		CC_SHA256_Init(&whole);
		CC_SHA256_Update(&whole, password, length);
		CC_SHA256_Final(key, &whole);
	} else {
		memcpy(key, password, length);
	}
	for (int i = 0; i < BLOCK; i++) {
		pad[i] = key[i] ^ 0x36;
	}
	CC_SHA256_Init(&keyed->inner);
	CC_SHA256_Update(&keyed->inner, pad, BLOCK);
	for (int i = 0; i < BLOCK; i++) {
		pad[i] = key[i] ^ 0x5c;
	}
	CC_SHA256_Init(&keyed->outer);
	CC_SHA256_Update(&keyed->outer, pad, BLOCK);
	memset_s(key, sizeof(key), 0, sizeof(key));
	memset_s(pad, sizeof(pad), 0, sizeof(pad));
}

static void hash(const struct keyed *keyed, const uint8_t *text, size_t length, uint8_t to[KEY])
{
	CC_SHA256_CTX now = keyed->inner;

	CC_SHA256_Update(&now, text, length);
	CC_SHA256_Final(to, &now);
	now = keyed->outer;
	CC_SHA256_Update(&now, to, KEY);
	CC_SHA256_Final(to, &now);
}

static void derive(const char *password, const uint8_t salt[SALT], unsigned int rounds, uint8_t key[KEY])
{
	// The key is as long as one block of the function's, whose number is 1.
	uint8_t first[SALT + 4] = { [SALT + 3] = 1 }, last[KEY];
	struct keyed keyed;

	memcpy(first, salt, SALT);
	begin(&keyed, password);
	hash(&keyed, first, sizeof(first), last);
	memcpy(key, last, KEY);
	for (unsigned int round = 1; round < rounds; round++) {
		hash(&keyed, last, KEY, last);
		for (int i = 0; i < KEY; i++) {
			key[i] ^= last[i];
		}
	}
	memset_s(&keyed, sizeof(keyed), 0, sizeof(keyed));
}

static char *write_hex(char *to, const uint8_t *bytes, size_t length)
{
	for (size_t i = 0; i < length; i++) {
		to += sprintf(to, "%02x", bytes[i]);
	}
	return to;
}

static bool read_hex(const char **from, uint8_t *bytes, size_t length)
{
	static const char digits[] = "0123456789abcdef";

	for (size_t i = 0; i < 2 * length; i++) {
		const char *digit = **from == '\0' ? NULL : strchr(digits, *(*from)++);

		if (digit == NULL) {
			return false;
		}
		bytes[i / 2] = (uint8_t)(bytes[i / 2] << 4 | (digit - digits));
	}
	return true;
}

void password_keep(const char *password, char kept[PASSWORD_KEPT])
{
	uint8_t salt[SALT], key[KEY];
	char *to;

	arc4random_buf(salt, sizeof(salt));
	derive(password, salt, ROUNDS, key);
	to = kept + snprintf(kept, PASSWORD_KEPT, KIND "%u$", ROUNDS);
	to = write_hex(to, salt, SALT);
	*to++ = '$';
	write_hex(to, key, KEY);
}

bool password_is(const char *password, const char *kept)
{
	uint8_t salt[SALT], wanted[KEY], key[KEY], differ = 0;
	unsigned long rounds;
	char *at;

	if (strncmp(kept, KIND, strlen(KIND)) != 0) {
		return false;
	}
	rounds = strtoul(kept + strlen(KIND), &at, 10);
	kept = at;
	if (rounds == 0 || rounds > ROUNDS_MOST || *kept++ != '$' || !read_hex(&kept, salt, SALT) ||
		*kept++ != '$' || !read_hex(&kept, wanted, KEY) || *kept != '\0') {
		return false;
	}
	derive(password, salt, (unsigned int)rounds, key);
	// It takes as long wherever they differ.
	for (int i = 0; i < KEY; i++) {
		differ |= key[i] ^ wanted[i];
	}
	return differ == 0;
}

char *dsg_crypt(const char *password, const char *kept)
{
	return password_is(password, kept) ? (char *)(uintptr_t)kept : NULL;
}
