// The part of POSIX that indium uses, on Windows. See posix.cpp.
#pragma once

#include <io.h>
#include <stddef.h>
#include <stdio.h>
#include <cstdio>

typedef ptrdiff_t ssize_t;
typedef long long off_t;

#define _SC_PAGESIZE 30

int close(int fd);
ssize_t read(int fd, void* bytes, size_t count);
ssize_t write(int fd, const void* bytes, size_t count);
off_t lseek(int fd, off_t offset, int origin);
int unlink(const char* path);
int unlinkat(int directory, const char* name, int flags);
// Only "/proc/self/exe" is a link here: the file of the running program.
ssize_t readlink(const char* path, char* buffer, size_t size);
int getpid();
// Files have an access list here, not an owner number: every file and the process have the number 0.
unsigned geteuid();
long sysconf(int name);

// The C library's rename() fails when the new name exists, where POSIX replaces that file.
int rename_replacing(const char* from, const char* to);
#define rename rename_replacing
