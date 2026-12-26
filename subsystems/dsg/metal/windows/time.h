// The part of POSIX that indium uses, on Windows. See posix.cpp.
#pragma once

#include_next <time.h>

#define CLOCK_MONOTONIC 1

int clock_gettime(int clock, struct timespec* time);
