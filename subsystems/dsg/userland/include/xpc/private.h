/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
#include <stdbool.h>
#include <sys/cdefs.h>
#include <xpc/xpc.h>

__BEGIN_DECLS
bool _xpc_runtime_is_app_sandboxed(void);
__END_DECLS
