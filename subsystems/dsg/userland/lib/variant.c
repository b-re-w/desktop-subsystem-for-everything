// SPDX-License-Identifier: Apache-2.0
// Which kind of system this is. Libc's own variant.c reads files with XPC, which is not published.
// This system is always the ordinary one: not Apple's internal one, not recovery, not an installer.
#include <os/boot_mode_private.h>
#include <os/variant_private.h>
#include <string.h>

#define ORDINARY(question) \
	bool question(const char *subsystem) { return false; }

ORDINARY(os_variant_has_internal_content)
ORDINARY(os_variant_has_internal_diagnostics)
ORDINARY(os_variant_has_internal_ui)
ORDINARY(os_variant_allows_internal_security_policies)
ORDINARY(os_variant_has_factory_content)
ORDINARY(os_variant_is_darwinos)
ORDINARY(os_variant_uses_ephemeral_storage)
ORDINARY(os_variant_allows_security_research)
ORDINARY(os_variant_is_basesystem)
ORDINARY(os_variant_is_recovery)
ORDINARY(os_variant_has_full_logging)

bool os_variant_check(const char *subsystem, const char *variant) { return false; }
char *os_variant_copy_description(const char *subsystem) { return strdup(""); }
void os_variant_init_4launchd(const char *boot_mode) {}

// NULL is the ordinary way of starting.
bool os_boot_mode_query(const char **boot_mode_out)
{
	*boot_mode_out = NULL;
	return true;
}
