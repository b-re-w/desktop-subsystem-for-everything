/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/* Feature flags. There is no list of flags to read, so each one has its built-in value. */
#include <stdbool.h>

#define os_feature_enabled(domain, feature) false
#define os_feature_enabled_simple(domain, feature, value) (value)
