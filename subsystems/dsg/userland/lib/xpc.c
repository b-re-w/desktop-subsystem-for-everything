// SPDX-License-Identifier: Apache-2.0
// libxpc without launchd: there is no server to ask and no name to find, so the library starts,
// lives through fork(2), and says so to whoever asks.
#include <mach/mach_error.h>
#include <servers/bootstrap.h>
#include <stddef.h>
#include <vproc_priv.h>
#include <xpc/private.h>

void _libxpc_initializer(void) {}
void xpc_atfork_prepare(void) {}
void xpc_atfork_parent(void) {}
void xpc_atfork_child(void) {}

// Nothing puts an app into a sandbox here.
bool _xpc_runtime_is_app_sandboxed(void) { return false; }

// Whether launchd started this process is 0, "no", which is what *out holds already.
vproc_err_t vproc_swap_integer(vproc_t vp, vproc_gsk_t key, int64_t *in, int64_t *out)
{
	return (vproc_err_t)vproc_swap_integer;
}

kern_return_t bootstrap_look_up(mach_port_t server, const char *name, mach_port_t *port)
{
	*port = MACH_PORT_NULL;
	return BOOTSTRAP_UNKNOWN_SERVICE;
}

kern_return_t bootstrap_parent(mach_port_t server, mach_port_t *parent)
{
	*parent = MACH_PORT_NULL;
	return BOOTSTRAP_NOT_PRIVILEGED;
}

const char *bootstrap_strerror(kern_return_t result)
{
	switch (result) {
	case BOOTSTRAP_SUCCESS:
		return "success";
	case BOOTSTRAP_NOT_PRIVILEGED:
		return "Permission denied";
	case BOOTSTRAP_UNKNOWN_SERVICE:
		return "Unknown service name";
	default:
		return mach_error_string(result);
	}
}
