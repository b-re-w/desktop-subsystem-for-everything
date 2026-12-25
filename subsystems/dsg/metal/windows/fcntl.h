// The part of POSIX that indium uses, on Windows. See posix.cpp.
#pragma once

#define O_RDONLY 0x0000
#define O_WRONLY 0x0001
#define O_RDWR 0x0002
#define O_CREAT 0x0100
#define O_EXCL 0x0400
// a reparse point is never followed, and no handle is inherited, whether or not these are given
#define O_NOFOLLOW 0
#define O_CLOEXEC 0

#define AT_SYMLINK_NOFOLLOW 0x100

#define F_DUPFD_CLOEXEC 1030

int open(const char* path, int flags, int mode = 0);
// Descriptors are duplicated only for DMA-BUF and sync files, which Windows does not have: fails with ENOTSUP.
int fcntl(int fd, int command, int argument);
