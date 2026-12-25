/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* The name server's interface. The server is launchd, which Apple does not publish for this
 * release; lib/xpc.c answers for it. */
#include <mach/mach.h>

#define BOOTSTRAP_SUCCESS 0
#define BOOTSTRAP_NOT_PRIVILEGED 1100
#define BOOTSTRAP_NAME_IN_USE 1101
#define BOOTSTRAP_UNKNOWN_SERVICE 1102
#define BOOTSTRAP_SERVICE_ACTIVE 1103
#define BOOTSTRAP_BAD_COUNT 1104
#define BOOTSTRAP_NO_MEMORY 1105
#define BOOTSTRAP_NO_CHILDREN 1106

typedef char name_t[128];

__BEGIN_DECLS
extern mach_port_t bootstrap_port;
kern_return_t bootstrap_look_up(mach_port_t server, const char *name, mach_port_t *port);
kern_return_t bootstrap_parent(mach_port_t server, mach_port_t *parent);
const char *bootstrap_strerror(kern_return_t result);
__END_DECLS
