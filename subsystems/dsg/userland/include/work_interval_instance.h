/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * One run of a work interval, as libdispatch's workgroups use it. The kernel's published header
 * names the types and describes neither them nor their functions. A run here is told to the kernel
 * by the call it does publish, work_interval_notify(). The kernel publishes no way to read what a
 * run cost, so the telemetry is 0.
 */
#include <sys/work_interval.h>
#include <stddef.h>
#include <stdint.h>

struct work_interval_data {
	uint32_t wid_external_wakeups;
	uint32_t wid_total_wakeups;
	uint64_t wid_cycles;
	uint64_t wid_instructions;
	uint64_t wid_user_time_mach;
	uint64_t wid_system_time_mach;
};

__BEGIN_DECLS
work_interval_instance_t work_interval_instance_alloc(work_interval_t interval);
void work_interval_instance_free(work_interval_instance_t instance);
void work_interval_instance_clear(work_interval_instance_t instance);
void work_interval_instance_set_start(work_interval_instance_t instance, uint64_t time);
void work_interval_instance_set_finish(work_interval_instance_t instance, uint64_t time);
void work_interval_instance_set_deadline(work_interval_instance_t instance, uint64_t time);
void work_interval_instance_set_complexity(work_interval_instance_t instance, uint64_t amount);
int work_interval_instance_start(work_interval_instance_t instance);
int work_interval_instance_update(work_interval_instance_t instance);
int work_interval_instance_finish(work_interval_instance_t instance);
int work_interval_instance_get_telemetry_data(work_interval_instance_t instance,
	work_interval_data_t data, size_t size);
__END_DECLS
