// The part of POSIX that indium uses, on Windows. See ../posix.cpp.
#pragma once

struct timeval;

// Only for `times` null, which is now.
int utimes(const char* path, const timeval* times);
