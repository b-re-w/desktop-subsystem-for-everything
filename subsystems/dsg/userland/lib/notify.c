// SPDX-License-Identifier: Apache-2.0
// Notifications between processes without notifyd, the server that passes them on: every call says
// that the server is not there.
#include <mach/mach.h>
#include <notify.h>
#include <notify_private.h>

void _notify_fork_child(void) {}

#define NOT_THERE return NOTIFY_STATUS_SERVER_NOT_FOUND

uint32_t notify_post(const char *name) { NOT_THERE; }
uint32_t notify_register_dispatch(const char *name, int *out_token, dispatch_queue_t queue,
	notify_handler_t handler)
{
	*out_token = NOTIFY_TOKEN_INVALID;
	NOT_THERE;
}
uint32_t notify_register_check(const char *name, int *out_token)
{
	*out_token = NOTIFY_TOKEN_INVALID;
	NOT_THERE;
}
uint32_t notify_register_signal(const char *name, int sig, int *out_token)
{
	*out_token = NOTIFY_TOKEN_INVALID;
	NOT_THERE;
}
uint32_t notify_register_mach_port(const char *name, mach_port_t *notify_port, int flags,
	int *out_token)
{
	*out_token = NOTIFY_TOKEN_INVALID;
	NOT_THERE;
}
uint32_t notify_register_file_descriptor(const char *name, int *notify_fd, int flags,
	int *out_token)
{
	*out_token = NOTIFY_TOKEN_INVALID;
	NOT_THERE;
}
uint32_t notify_register_plain(const char *name, int *out_token)
{
	*out_token = NOTIFY_TOKEN_INVALID;
	NOT_THERE;
}
uint32_t notify_check(int token, int *check) { NOT_THERE; }
uint32_t notify_peek(int token, uint32_t *value) { NOT_THERE; }
uint32_t notify_cancel(int token) { NOT_THERE; }
uint32_t notify_suspend(int token) { NOT_THERE; }
uint32_t notify_resume(int token) { NOT_THERE; }
uint32_t notify_set_state(int token, uint64_t state64) { NOT_THERE; }
uint32_t notify_get_state(int token, uint64_t *state64) { NOT_THERE; }
uint32_t notify_monitor_file(int token, char *path, int flags) { NOT_THERE; }
bool notify_is_valid_token(int token) { return false; }
