// Which of our libraries a program gets, and how it gets it.
//
// The libraries lie in one folder and differ in the end of their names:
//
//   ...64.dll   programs of the computer's own processor
//   ...x64.dll  programs of x64 on an ARM64 computer
//   ...32.dll   programs of x86
//
// Whoever starts a program names the first, and here the one that fits the program is taken. A
// program of the other word size can only be changed by a program of that size: dsw-helper.

#include <windows.h>
#include <strsafe.h>
#include "detours.h"

namespace {

const char OWN[] = "64.dll";

// The end of the name of the library for `process`.
const char* EndFor(HANDLE process)
{
    USHORT guest = IMAGE_FILE_MACHINE_UNKNOWN;
    USHORT host = IMAGE_FILE_MACHINE_UNKNOWN;
    if (!IsWow64Process2(process, &guest, &host)) {
        return nullptr;
    }
    if (guest != IMAGE_FILE_MACHINE_UNKNOWN) {
        return guest == IMAGE_FILE_MACHINE_I386 ? "32.dll" : nullptr;
    }
    if (host == IMAGE_FILE_MACHINE_ARM64) {
        // A system that does not know the question runs no program of x64 on this processor.
        PROCESS_MACHINE_INFORMATION machine = {};
        if (GetProcessInformation(process, ProcessMachineTypeInfo, &machine, sizeof(machine))
            && machine.ProcessMachine == IMAGE_FILE_MACHINE_AMD64) {
            return "x64.dll";
        }
    }
    return OWN;
}

}  // namespace

// Gives the suspended `process` the library that fits it, of those beside `library`.
extern "C" BOOL WINAPI PutLibraryIn(HANDLE process, LPCSTR library)
{
    const char* end = EndFor(process);
    size_t length = 0;
    char name[4096];
    if (end == nullptr
        || FAILED(StringCchLengthA(library, ARRAYSIZE(name), &length))
        || length < sizeof(OWN)
        || _stricmp(library + length - (sizeof(OWN) - 1), OWN) != 0
        || FAILED(StringCchCopyNA(name, ARRAYSIZE(name), library, length - (sizeof(OWN) - 1)))
        || FAILED(StringCchCatA(name, ARRAYSIZE(name), end))) {
        SetLastError(ERROR_INVALID_PARAMETER);
        return FALSE;
    }
    LPCSTR names[] = { name };
    return DetourUpdateProcessWithDll(process, names, 1);
}

// What the import table of each program of the sandbox names, by its number: Detours puts the
// library there, and an entry must name something. Nothing calls it.
extern "C" VOID WINAPI InEveryProgram()
{
}
