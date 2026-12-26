// SPDX-License-Identifier: Apache-2.0
// include/work_interval_instance.h, over the calls the kernel's library publishes.
#include "work_interval_instance.h"

#include <errno.h>
#include <stdlib.h>
#include <string.h>

struct work_interval_instance {
	work_interval_t interval;
	uint64_t start, finish, deadline, complexity;
};

work_interval_instance_t work_interval_instance_alloc(work_interval_t interval)
{
	work_interval_instance_t instance = calloc(1, sizeof(*instance));
	if (instance != NULL) {
		instance->interval = interval;
	}
	return instance;
}

void work_interval_instance_free(work_interval_instance_t instance) { free(instance); }

void work_interval_instance_clear(work_interval_instance_t instance)
{
	instance->start = instance->finish = instance->deadline = instance->complexity = 0;
}

void work_interval_instance_set_start(work_interval_instance_t instance, uint64_t time)
{
	instance->start = time;
}
void work_interval_instance_set_finish(work_interval_instance_t instance, uint64_t time)
{
	instance->finish = time;
}
void work_interval_instance_set_deadline(work_interval_instance_t instance, uint64_t time)
{
	instance->deadline = time;
}
void work_interval_instance_set_complexity(work_interval_instance_t instance, uint64_t amount)
{
	instance->complexity = amount;
}

// The kernel is told of a run when it is over: the call it publishes takes the start, the finish
// and the deadline together.
int work_interval_instance_start(work_interval_instance_t instance) { return 0; }
int work_interval_instance_update(work_interval_instance_t instance) { return 0; }
int work_interval_instance_finish(work_interval_instance_t instance)
{
	return work_interval_notify(instance->interval, instance->start, instance->finish,
	    instance->deadline, 0, 0);
}

int work_interval_instance_get_telemetry_data(work_interval_instance_t instance,
	work_interval_data_t data, size_t size)
{
	if (size != sizeof(*data)) {
		errno = EINVAL;
		return -1;
	}
	memset(data, 0, size);
	return 0;
}
