// SPDX-License-Identifier: Apache-2.0
// The two forms of operator new that are told what type they are for, which Apple's compiler calls for a
// system that has them. dyld asks for both by name as it starts a program with C++ of its own. Nothing here
// is kept apart by type: the memory is as any other.
#include <cstddef>

namespace std {
enum class __type_descriptor_t : unsigned long long;
}

__attribute__((weak, visibility("default"))) void *operator new(std::size_t size, std::__type_descriptor_t)
{
	return ::operator new(size);
}

__attribute__((weak, visibility("default"))) void *operator new[](std::size_t size, std::__type_descriptor_t)
{
	return ::operator new[](size);
}
