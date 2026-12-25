// SPDX-License-Identifier: Apache-2.0
// The C and C++ allocation functions inside dyld, on dyld's own allocator: dyld runs before there
// is a malloc(3).
#include "Allocator.h"

#include <cstring>
#include <new>

using lsl::MemoryManager;

extern "C" {

void* malloc(size_t size)
{
    return MemoryManager::defaultAllocator().malloc(size);
}

void* calloc(size_t count, size_t size)
{
    size_t total;
    if ( __builtin_mul_overflow(count, size, &total) )
        return nullptr;
    void* result = malloc(total);
    if ( result != nullptr )
        bzero(result, total);
    return result;
}

void free(void* pointer)
{
    if ( pointer != nullptr )
        MemoryManager::defaultAllocator().free(pointer);
}

void* realloc(void* pointer, size_t size)
{
    if ( pointer == nullptr )
        return malloc(size);
    // The allocator grows a block where it is, or says that it cannot.
    if ( MemoryManager::defaultAllocator().realloc(pointer, size) )
        return pointer;
    void* result = malloc(size);
    if ( result != nullptr ) {
        size_t before = lsl::Allocator::size(pointer);
        memcpy(result, pointer, before < size ? before : size);
        free(pointer);
    }
    return result;
}

void* reallocf(void* pointer, size_t size)
{
    void* result = realloc(pointer, size);
    if ( result == nullptr )
        free(pointer);
    return result;
}

void* aligned_alloc(size_t alignment, size_t size)
{
    return MemoryManager::defaultAllocator().aligned_alloc(alignment, size);
}

} // extern "C"

void* operator new(size_t size) { return malloc(size); }
void* operator new[](size_t size) { return malloc(size); }
void* operator new(size_t size, std::align_val_t alignment)
{
    return aligned_alloc((size_t)alignment, size);
}
void* operator new[](size_t size, std::align_val_t alignment)
{
    return aligned_alloc((size_t)alignment, size);
}
void operator delete(void* pointer) noexcept { free(pointer); }
void operator delete[](void* pointer) noexcept { free(pointer); }
void operator delete(void* pointer, size_t) noexcept { free(pointer); }
void operator delete[](void* pointer, size_t) noexcept { free(pointer); }
void operator delete(void* pointer, std::align_val_t) noexcept { free(pointer); }
void operator delete[](void* pointer, std::align_val_t) noexcept { free(pointer); }
void operator delete(void* pointer, size_t, std::align_val_t) noexcept { free(pointer); }
void operator delete[](void* pointer, size_t, std::align_val_t) noexcept { free(pointer); }
