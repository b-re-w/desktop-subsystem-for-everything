// SPDX-License-Identifier: Apache-2.0
// The old system log without its server (include/asl.h). syslog(3) itself is Libc's oldsyslog.c.
#include <asl.h>
#include <stddef.h>

void _asl_fork_child(void) {}

asl_object_t asl_new(uint32_t type) { return NULL; }
asl_object_t asl_open(const char *ident, const char *facility, uint32_t options) { return NULL; }
void asl_append(asl_object_t list, asl_object_t item) {}
void asl_free(asl_object_t object) {}
void asl_release(asl_object_t object) {}
asl_object_t asl_next(asl_object_t list) { return NULL; }
asl_object_t asl_match(asl_object_t client, asl_object_t query, size_t *last, size_t start,
	size_t count, uint32_t timeout, int32_t direction)
{
	return NULL;
}
const char *asl_get(asl_object_t object, const char *key) { return NULL; }
int asl_set(asl_object_t object, const char *key, const char *value) { return -1; }
int asl_set_query(asl_object_t object, const char *key, const char *value, uint32_t operation)
{
	return -1;
}
int asl_send(asl_object_t client, asl_object_t message) { return -1; }
int asl_log(asl_object_t client, asl_object_t message, int level, const char *format, ...)
{
	return -1;
}
