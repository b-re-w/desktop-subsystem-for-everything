// The part of POSIX that indium uses, on Windows. See ../posix.cpp.
#pragma once

#include <time.h>

#define S_IFMT 0170000
#define S_IFLNK 0120000
#define S_IFREG 0100000
#define S_IFDIR 0040000
#define S_ISDIR(mode) (((mode) & S_IFMT) == S_IFDIR)
#define S_ISREG(mode) (((mode) & S_IFMT) == S_IFREG)
#define S_IWGRP 0020
#define S_IWOTH 0002

struct stat {
    unsigned long long st_dev;
    unsigned long long st_ino;
    // the kind of the file and no permission bits: those are in its access list
    unsigned st_mode;
    unsigned st_uid;
    long long st_size;
    time_t st_mtime;
};

int stat(const char* path, struct stat* info);
int lstat(const char* path, struct stat* info);
int fstat(int fd, struct stat* info);
int fstatat(int directory, const char* name, struct stat* info, int flags);
int mkdir(const char* path, int mode);
