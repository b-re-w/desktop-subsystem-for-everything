// SPDX-License-Identifier: Apache-2.0
// The log service, without the service (include/os/log.h).
#include <os/log.h>
#include <os/log_private.h>
#include <string.h>

struct os_log_s {
	void *unused;
};
struct os_log_s _os_log_default;

void _libtrace_init(void) {}
void _libtrace_fork_child(void) {}

os_log_t os_log_create(const char *subsystem, const char *category) { return OS_LOG_DEFAULT; }
bool os_log_type_enabled(os_log_t log, os_log_type_t type) { return false; }

// The caller frees the text. A message's arguments are packed in a way Apple does not publish, so
// the text is the format alone.
char *os_log_pack_send_and_compose(os_log_pack_t pack, os_log_t log, os_log_type_t type,
	char *text, size_t size)
{
	if (text != NULL) {
		strlcpy(text, pack->olp_format, size);
		return text;
	}
	return strdup(pack->olp_format);
}
