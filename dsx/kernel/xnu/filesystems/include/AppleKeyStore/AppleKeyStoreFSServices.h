/* SPDX-License-Identifier: Apache-2.0 */
/*
 * The names that HFS Plus takes of the extension that keeps a device's keys, which is not published.
 * A volume of this kernel has no key for each file, so nothing calls a function that takes one.
 */
#ifndef DSX_APPLEKEYSTOREFSSERVICES_H
#define DSX_APPLEKEYSTOREFSSERVICES_H

#include <sys/cprotect.h>

typedef struct aks_cred *aks_cred_t;
typedef struct aks_raw_key *aks_raw_key_t;
typedef struct aks_wrapped_key *aks_wrapped_key_t;

#endif
