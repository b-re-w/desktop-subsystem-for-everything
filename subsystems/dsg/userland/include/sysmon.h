/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * What pgrep and pkill ask of macOS's monitor of processes, which is not published: a row for each process,
 * from the kernel's own list. Their values are XPC's there, and here the few kinds that are asked for.
 */
#include <dispatch/dispatch.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/param.h>
#include <sys/proc.h>
#include <sys/sysctl.h>
#include <xpc/xpc.h>

enum {
	SYSMON_ATTR_PROC_PID,
	SYSMON_ATTR_PROC_FLAGS,
	SYSMON_ATTR_PROC_UID,
	SYSMON_ATTR_PROC_COMM,
	SYSMON_ATTR_PROC_ARGUMENTS,
	SYSMON_ATTR_PROC_RUID,
	SYSMON_ATTR_PROC_RGID,
	SYSMON_ATTR_PROC_PPID,
	SYSMON_ATTR_PROC_PGID,
	SYSMON_ATTR_PROC_TDEV,
	SYSMON_ATTR_PROC_START,
	SYSMON_ATTRS,
};
#define SYSMON_REQUEST_TYPE_PROCESS 1
#define PROC_FLAG_SYSTEM P_SYSTEM
#define PROC_FLAG_CONTROLT P_CONTROLT

struct sysmon_value {
	uint64_t number;
	const char *text;
	size_t count;
	struct sysmon_value *items;
};
struct sysmon_row {
	struct sysmon_value values[SYSMON_ATTRS];
};
typedef struct sysmon_row *sysmon_row_t;
typedef struct sysmon_table {
	size_t count;
	struct sysmon_row rows[];
} *sysmon_table_t;
typedef void (^sysmon_handler_t)(sysmon_table_t table, const char *error);
typedef struct {
	sysmon_handler_t handler;
} *sysmon_request_t;

/* The words that the program of `pid` was started with. None where the kernel does not say them. */
static inline void sysmon_arguments(pid_t pid, struct sysmon_value *to)
{
	int name[] = { CTL_KERN, KERN_PROCARGS2, pid }, count;
	char *words, *at, *end;
	size_t size = ARG_MAX;

	words = malloc(size);
	if (words == NULL || sysctl(name, 3, words, &size, NULL, 0) != 0 || size < sizeof(count)) {
		free(words);
		return;
	}
	memcpy(&count, words, sizeof(count));
	end = words + size;
	/* The path comes first, and zeros behind it. */
	at = words + sizeof(count);
	at += strnlen(at, (size_t)(end - at));
	while (at < end && *at == '\0') {
		at++;
	}
	to->items = count > 0 ? calloc((size_t)count, sizeof(*to->items)) : NULL;
	while (to->items != NULL && to->count < (size_t)count && at < end) {
		const size_t length = strnlen(at, (size_t)(end - at));

		if (at + length == end) {
			break;
		}
		to->items[to->count++].text = at;
		at += length + 1;
	}
}

static inline sysmon_table_t sysmon_processes(const char **error)
{
	int name[] = { CTL_KERN, KERN_PROC, KERN_PROC_ALL, 0 };
	struct kinfo_proc *all = NULL;
	sysmon_table_t table = NULL;
	size_t size = 0, count;

	/* More may come between the two calls. */
	if (sysctl(name, 4, NULL, &size, NULL, 0) == 0) {
		size += 32 * sizeof(*all);
		all = malloc(size);
	}
	if (all == NULL || sysctl(name, 4, all, &size, NULL, 0) != 0) {
		*error = "the kernel does not list its processes";
		free(all);
		return NULL;
	}
	count = size / sizeof(*all);
	table = calloc(1, sizeof(*table) + count * sizeof(table->rows[0]));
	if (table == NULL) {
		*error = "there is no memory for the list of processes";
		free(all);
		return NULL;
	}
	table->count = count;
	for (size_t i = 0; i < count; i++) {
		const struct kinfo_proc *from = &all[i];
		struct sysmon_value *to = table->rows[i].values;

		to[SYSMON_ATTR_PROC_PID].number = (uint64_t)from->kp_proc.p_pid;
		to[SYSMON_ATTR_PROC_FLAGS].number = (uint64_t)from->kp_proc.p_flag;
		to[SYSMON_ATTR_PROC_UID].number = from->kp_eproc.e_ucred.cr_uid;
		to[SYSMON_ATTR_PROC_COMM].text = strdup(from->kp_proc.p_comm);
		to[SYSMON_ATTR_PROC_RUID].number = from->kp_eproc.e_pcred.p_ruid;
		to[SYSMON_ATTR_PROC_RGID].number = from->kp_eproc.e_pcred.p_rgid;
		to[SYSMON_ATTR_PROC_PPID].number = (uint64_t)from->kp_eproc.e_ppid;
		to[SYSMON_ATTR_PROC_PGID].number = (uint64_t)from->kp_eproc.e_pgid;
		to[SYSMON_ATTR_PROC_TDEV].number = (uint64_t)from->kp_eproc.e_tdev;
		to[SYSMON_ATTR_PROC_START].number = (uint64_t)from->kp_proc.p_starttime.tv_sec * 1000000u +
			(uint64_t)from->kp_proc.p_starttime.tv_usec;
		sysmon_arguments(from->kp_proc.p_pid, &to[SYSMON_ATTR_PROC_ARGUMENTS]);
	}
	free(all);
	return table;
}

static inline sysmon_request_t sysmon_request_create_with_error(int type, sysmon_handler_t handler)
{
	sysmon_request_t request = calloc(1, sizeof(*request));

	(void)type;
	if (request == NULL) {
		abort();
	}
	request->handler = handler;
	return request;
}

/* The handler is the caller's own block, which is there until the caller returns. */
static inline void sysmon_request_execute(sysmon_request_t request)
{
	const char *error = NULL;
	sysmon_table_t table = sysmon_processes(&error);

	request->handler(table, error);
}

static inline void sysmon_request_add_attribute(sysmon_request_t request, int attribute)
{
	(void)request;
	(void)attribute;
}

#define sysmon_retain(table) (table)
#define sysmon_release(request) free(request)

static inline size_t sysmon_table_get_count(sysmon_table_t table)
{
	return table == NULL ? 0 : table->count;
}

static inline sysmon_row_t sysmon_table_get_row(sysmon_table_t table, size_t at)
{
	return &table->rows[at];
}

static inline struct sysmon_value *sysmon_row_get_value(const struct sysmon_row *row, int attribute)
{
	struct sysmon_value *value = (struct sysmon_value *)(uintptr_t)&row->values[attribute];

	return attribute == SYSMON_ATTR_PROC_ARGUMENTS && value->count == 0 ? NULL : value;
}

/* The same names over these values, for the file that includes this. */
#define xpc_object_t struct sysmon_value *
#define xpc_uint64_get_value(value) ((value)->number)
#define xpc_date_get_value(value) ((int64_t)(value)->number)
#define xpc_string_get_string_ptr(value) ((value)->text)
#define xpc_array_get_count(array) ((array)->count)
#define xpc_array_get_string(array, at) ((array)->items[at].text)
#define xpc_array_apply(array, block) sysmon_each(array, block)

static inline bool sysmon_each(struct sysmon_value *array, bool (^block)(size_t at, struct sysmon_value *value))
{
	for (size_t i = 0; i < array->count; i++) {
		if (!block(i, &array->items[i])) {
			return false;
		}
	}
	return true;
}
