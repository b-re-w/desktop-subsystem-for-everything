/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* Activities group log messages. There is no log service, so there is nothing to group. */
typedef struct os_activity_s *os_activity_t;

#define os_activity_create(description, parent, flags) ((os_activity_t)0)
#define os_activity_scope(activity) ((void)(activity))
