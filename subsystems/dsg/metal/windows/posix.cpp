// The part of POSIX that indium uses, over Win32: the files of its two caches on disk, the loading of
// the Vulkan loader and of LLVM, the page size and the clock. The headers beside this file declare it,
// so that indium's sources are compiled as they are. Nothing else is meant to include them.
//
// A file is opened so that others may rename or delete it, as on POSIX, which the caches rely on to
// replace an entry that another process is reading. What does not exist here fails with an error that
// indium handles by going on without the cache.

#include <dirent.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#include <errno.h>
#include <io.h>
#include <string.h>

#include <string>

#define WIN32_LEAN_AND_MEAN
#include <windows.h>

namespace {

int fail(DWORD error) {
    switch (error) {
    case ERROR_FILE_NOT_FOUND:
    case ERROR_PATH_NOT_FOUND:
    case ERROR_INVALID_NAME:
        errno = ENOENT;
        break;
    case ERROR_FILE_EXISTS:
    case ERROR_ALREADY_EXISTS:
        errno = EEXIST;
        break;
    case ERROR_LOCK_VIOLATION:
    case ERROR_IO_PENDING:
        errno = EWOULDBLOCK;
        break;
    case ERROR_ACCESS_DENIED:
    case ERROR_SHARING_VIOLATION:
        errno = EACCES;
        break;
    case ERROR_DISK_FULL:
        errno = ENOSPC;
        break;
    default:
        errno = EIO;
    }
    return -1;
}

int fail() { return fail(GetLastError()); }

HANDLE handleOf(int fd) { return reinterpret_cast<HANDLE>(_get_osfhandle(fd)); }

constexpr DWORD shareAll = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

// Opens a file or a folder for its attributes only.
HANDLE openForAttributes(const char* path, DWORD access, bool follow) {
    DWORD flags = FILE_FLAG_BACKUP_SEMANTICS | (follow ? 0 : FILE_FLAG_OPEN_REPARSE_POINT);
    return CreateFileA(path, access, shareAll, nullptr, OPEN_EXISTING, flags, nullptr);
}

time_t toTime(const FILETIME& time) {
    // 100 ns since 1601, and the seconds from there to 1970
    unsigned long long ticks = (static_cast<unsigned long long>(time.dwHighDateTime) << 32) | time.dwLowDateTime;
    return static_cast<time_t>(ticks / 10000000ull) - 11644473600ll;
}

int statHandle(HANDLE handle, struct stat* info) {
    BY_HANDLE_FILE_INFORMATION file;
    if (!GetFileInformationByHandle(handle, &file)) {
        return fail();
    }
    info->st_dev = file.dwVolumeSerialNumber;
    info->st_ino = (static_cast<unsigned long long>(file.nFileIndexHigh) << 32) | file.nFileIndexLow;
    info->st_mode = (file.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) ? S_IFLNK
        : (file.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)                ? S_IFDIR
                                                                            : S_IFREG;
    info->st_uid = 0;
    info->st_size = (static_cast<long long>(file.nFileSizeHigh) << 32) | file.nFileSizeLow;
    info->st_mtime = toTime(file.ftLastWriteTime);
    return 0;
}

int statPath(const char* path, struct stat* info, bool follow) {
    HANDLE handle = openForAttributes(path, FILE_READ_ATTRIBUTES, follow);
    if (handle == INVALID_HANDLE_VALUE) {
        return fail();
    }
    int result = statHandle(handle, info);
    CloseHandle(handle);
    return result;
}

// The path of a name in an open folder; empty when it cannot be told.
std::string pathIn(int directory, const char* name) {
    std::string path(32768, '\0');
    DWORD length = GetFinalPathNameByHandleA(handleOf(directory), path.data(), static_cast<DWORD>(path.size()), 0);
    if (length == 0 || length >= path.size()) {
        return "";
    }
    path.resize(length);
    return path + "\\" + name;
}

thread_local DWORD loadError = 0;

}

// ---- dlfcn.h

void* dlopen(const char* name, int) {
    // A plain name is looked for beside the program and in the system's folder, never in the current
    // folder or on PATH, where anybody could put one.
    bool hasFolder = strpbrk(name, "/\\") != nullptr;
    HMODULE module = LoadLibraryExA(name, nullptr,
        hasFolder ? LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS : LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    loadError = module ? 0 : GetLastError();
    return module;
}

void* dlsym(void* handle, const char* symbol) {
    auto address = reinterpret_cast<void*>(GetProcAddress(static_cast<HMODULE>(handle), symbol));
    loadError = address ? 0 : GetLastError();
    return address;
}

// The library stays loaded, as POSIX allows. LLVM leaves Windows a function to call when a thread or the
// process ends, and a process that ends after LLVM was unloaded crashes in it.
int dlclose(void*) { return 0; }

const char* dlerror() {
    if (loadError == 0) {
        return nullptr;
    }
    static thread_local char text[32];
    snprintf(text, sizeof(text), "error %lu", loadError);
    loadError = 0;
    return text;
}

// ---- fcntl.h and unistd.h

int open(const char* path, int flags, int) {
    DWORD access = (flags & O_RDWR) ? GENERIC_READ | GENERIC_WRITE : (flags & O_WRONLY) ? GENERIC_WRITE : GENERIC_READ;
    DWORD creation = !(flags & O_CREAT) ? OPEN_EXISTING : (flags & O_EXCL) ? CREATE_NEW : OPEN_ALWAYS;
    HANDLE handle = CreateFileA(path, access, shareAll, nullptr, creation, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    if (handle == INVALID_HANDLE_VALUE) {
        return fail();
    }
    int fd = _open_osfhandle(reinterpret_cast<intptr_t>(handle), (flags & (O_RDWR | O_WRONLY)) ? 0 : O_RDONLY);
    if (fd < 0) {
        CloseHandle(handle);
        errno = EMFILE;
    }
    return fd;
}

int fcntl(int, int, int) {
    errno = ENOTSUP;
    return -1;
}

int close(int fd) { return _close(fd); }

ssize_t read(int fd, void* bytes, size_t count) {
    DWORD done = 0;
    DWORD wanted = count > 0x40000000 ? 0x40000000 : static_cast<DWORD>(count);
    return ReadFile(handleOf(fd), bytes, wanted, &done, nullptr) ? static_cast<ssize_t>(done) : fail();
}

ssize_t write(int fd, const void* bytes, size_t count) {
    DWORD done = 0;
    DWORD wanted = count > 0x40000000 ? 0x40000000 : static_cast<DWORD>(count);
    return WriteFile(handleOf(fd), bytes, wanted, &done, nullptr) ? static_cast<ssize_t>(done) : fail();
}

off_t lseek(int fd, off_t offset, int origin) { return _lseeki64(fd, offset, origin); }

int unlink(const char* path) { return DeleteFileA(path) ? 0 : fail(); }

int unlinkat(int directory, const char* name, int) { return unlink(pathIn(directory, name).c_str()); }

int rename_replacing(const char* from, const char* to) {
    return MoveFileExA(from, to, MOVEFILE_REPLACE_EXISTING) ? 0 : fail();
}

ssize_t readlink(const char* path, char* buffer, size_t size) {
    if (strcmp(path, "/proc/self/exe") != 0) {
        errno = EINVAL;
        return -1;
    }
    DWORD length = GetModuleFileNameA(nullptr, buffer, static_cast<DWORD>(size));
    return length == 0 ? fail() : static_cast<ssize_t>(length);
}

int getpid() { return static_cast<int>(GetCurrentProcessId()); }

unsigned geteuid() { return 0; }

long sysconf(int name) {
    if (name != _SC_PAGESIZE) {
        errno = EINVAL;
        return -1;
    }
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    return static_cast<long>(info.dwPageSize);
}

// ---- dirent.h

struct DIR {
    HANDLE find = INVALID_HANDLE_VALUE;
    int fd = -1;
    std::string pattern;
    dirent entry {};
};

DIR* opendir(const char* path) {
    HANDLE handle = openForAttributes(path, FILE_LIST_DIRECTORY, true);
    if (handle == INVALID_HANDLE_VALUE) {
        fail();
        return nullptr;
    }
    int fd = _open_osfhandle(reinterpret_cast<intptr_t>(handle), O_RDONLY);
    if (fd < 0) {
        CloseHandle(handle);
        errno = EMFILE;
        return nullptr;
    }
    auto* directory = new DIR;
    directory->fd = fd;
    directory->pattern = pathIn(fd, "*");
    return directory;
}

dirent* readdir(DIR* directory) {
    WIN32_FIND_DATAA data;
    if (directory->find == INVALID_HANDLE_VALUE) {
        directory->find = FindFirstFileA(directory->pattern.c_str(), &data);
        if (directory->find == INVALID_HANDLE_VALUE) {
            return nullptr;
        }
    } else if (!FindNextFileA(directory->find, &data)) {
        return nullptr;
    }
    strncpy(directory->entry.d_name, data.cFileName, sizeof(directory->entry.d_name) - 1);
    return &directory->entry;
}

int dirfd(DIR* directory) { return directory->fd; }

int closedir(DIR* directory) {
    if (directory->find != INVALID_HANDLE_VALUE) {
        FindClose(directory->find);
    }
    close(directory->fd);
    delete directory;
    return 0;
}

// ---- sys/file.h, sys/stat.h and sys/time.h

int flock(int fd, int operation) {
    // A lock here keeps others from the bytes it covers. This one covers a byte no file reaches, so it
    // only keeps others from the lock.
    OVERLAPPED at {};
    at.Offset = 0xfffffffe;
    at.OffsetHigh = 0x7fffffff;
    if (operation & LOCK_UN) {
        return UnlockFileEx(handleOf(fd), 0, 1, 0, &at) ? 0 : fail();
    }
    DWORD flags = LOCKFILE_EXCLUSIVE_LOCK | ((operation & LOCK_NB) ? LOCKFILE_FAIL_IMMEDIATELY : 0);
    return LockFileEx(handleOf(fd), flags, 0, 1, 0, &at) ? 0 : fail();
}

int stat(const char* path, struct stat* info) { return statPath(path, info, true); }

int lstat(const char* path, struct stat* info) { return statPath(path, info, false); }

int fstat(int fd, struct stat* info) { return statHandle(handleOf(fd), info); }

int fstatat(int directory, const char* name, struct stat* info, int flags) {
    return statPath(pathIn(directory, name).c_str(), info, !(flags & AT_SYMLINK_NOFOLLOW));
}

int mkdir(const char* path, int) {
    if (CreateDirectoryA(path, nullptr)) {
        return 0;
    }
    DWORD error = GetLastError();
    // the root of a drive exists and is refused with another error
    DWORD attributes = GetFileAttributesA(path);
    if (attributes != INVALID_FILE_ATTRIBUTES && (attributes & FILE_ATTRIBUTE_DIRECTORY)) {
        errno = EEXIST;
        return -1;
    }
    return fail(error);
}

int utimes(const char* path, const timeval* times) {
    if (times) {
        errno = ENOTSUP;
        return -1;
    }
    HANDLE handle = openForAttributes(path, FILE_WRITE_ATTRIBUTES, true);
    if (handle == INVALID_HANDLE_VALUE) {
        return fail();
    }
    FILETIME now;
    GetSystemTimeAsFileTime(&now);
    int result = SetFileTime(handle, nullptr, &now, &now) ? 0 : fail();
    CloseHandle(handle);
    return result;
}

// ---- time.h

int clock_gettime(int clock, struct timespec* time) {
    if (clock != CLOCK_MONOTONIC) {
        errno = EINVAL;
        return -1;
    }
    LARGE_INTEGER frequency, counter;
    QueryPerformanceFrequency(&frequency);
    QueryPerformanceCounter(&counter);
    time->tv_sec = counter.QuadPart / frequency.QuadPart;
    time->tv_nsec = static_cast<long>(counter.QuadPart % frequency.QuadPart * 1000000000ll / frequency.QuadPart);
    return 0;
}
