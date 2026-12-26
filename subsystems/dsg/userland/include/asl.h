/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * The part of the old system log's interface that Libc and Libinfo call. There is no log to write
 * to or to search: lib/asl.c gives back nothing for each of them.
 */
#include <stdint.h>
#include <sys/cdefs.h>
#include <sys/syslog.h>
#include <sys/types.h>

typedef struct __asl_object_s *asl_object_t;
typedef asl_object_t aslclient;
typedef asl_object_t aslmsg;
typedef asl_object_t aslresponse;

#define ASL_LEVEL_EMERG 0
#define ASL_LEVEL_ALERT 1
#define ASL_LEVEL_CRIT 2
#define ASL_LEVEL_ERR 3
#define ASL_LEVEL_WARNING 4
#define ASL_LEVEL_NOTICE 5
#define ASL_LEVEL_INFO 6
#define ASL_LEVEL_DEBUG 7

#define ASL_KEY_TIME "Time"
#define ASL_KEY_LEVEL "Level"
#define ASL_KEY_MSG "Message"

/* Only this folder's own two sides use the values below. */
#define ASL_TYPE_MSG 0
#define ASL_TYPE_QUERY 1
#define ASL_TYPE_LIST 2
#define ASL_OPT_NO_REMOTE 0x1
#define ASL_QUERY_OP_EQUAL 0x1
#define ASL_QUERY_TIMEOUT 0
#define ASL_MATCH_DIRECTION_REVERSE (-1)

__BEGIN_DECLS
asl_object_t asl_new(uint32_t type);
asl_object_t asl_open(const char *ident, const char *facility, uint32_t options);
void asl_append(asl_object_t list, asl_object_t item);
void asl_free(asl_object_t object);
void asl_release(asl_object_t object);
asl_object_t asl_next(asl_object_t list);
asl_object_t asl_match(asl_object_t client, asl_object_t query, size_t *last, size_t start,
	size_t count, uint32_t timeout, int32_t direction);
const char *asl_get(asl_object_t object, const char *key);
int asl_set(asl_object_t object, const char *key, const char *value);
int asl_set_query(asl_object_t object, const char *key, const char *value, uint32_t operation);
int asl_send(asl_object_t client, asl_object_t message);
int asl_log(asl_object_t client, asl_object_t message, int level, const char *format, ...)
	__printflike(4, 5);
__END_DECLS
