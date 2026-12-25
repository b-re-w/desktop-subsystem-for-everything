/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* XPC is not published, and nothing that is built here calls it but libSystem's own start, which
 * declares what it calls. */
typedef void *xpc_object_t;
