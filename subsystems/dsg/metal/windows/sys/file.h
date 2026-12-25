// The part of POSIX that indium uses, on Windows. See ../posix.cpp.
#pragma once

#define LOCK_EX 2
#define LOCK_NB 4
#define LOCK_UN 8

int flock(int fd, int operation);
