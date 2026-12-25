// The part of POSIX that indium uses, on Windows. See posix.cpp.
#pragma once

struct dirent {
    char d_name[260 * 3 + 1];
};

struct DIR;

DIR* opendir(const char* path);
dirent* readdir(DIR* directory);
int dirfd(DIR* directory);
int closedir(DIR* directory);
