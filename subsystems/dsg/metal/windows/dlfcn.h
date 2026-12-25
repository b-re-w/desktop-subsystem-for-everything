// The part of POSIX that indium uses, on Windows. See posix.cpp.
#pragma once

#define RTLD_LAZY 1
#define RTLD_NOW 2

void* dlopen(const char* name, int mode);
void* dlsym(void* handle, const char* symbol);
int dlclose(void* handle);
const char* dlerror();
