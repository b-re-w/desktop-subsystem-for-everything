// Which of our libraries a program gets, and how it gets it.
//
// The libraries lie in one folder and differ in the end of their names:
//
//   ...64.dll   programs of the computer's own processor
//   ...x64.dll  programs of x64 on an ARM64 computer
//   ...32.dll   programs of x86
//
// Whoever starts a program names the first, and here the one that fits the program is taken. A
// program of the other word size can only be changed by a program of that size: Detours starts one
// with our library in it, which calls FinishHelper.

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
extern "C" BOOL PutLibraryIn(HANDLE process, LPCSTR library)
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

// What Detours has the program of the other word size do. It never returns.
extern "C" VOID CALLBACK FinishHelper(HWND, HINSTANCE, LPSTR, INT)
{
    DWORD size = 0;
    const DETOUR_EXE_HELPER* asked = static_cast<const DETOUR_EXE_HELPER*>(
        DetourFindPayloadEx(DETOUR_EXE_HELPER_GUID, &size));
    if (asked == nullptr || size < sizeof(*asked)) {
        ExitProcess(1);
    }
    // Detours has written its own word size into the name, and a name is wanted here that says
    // nothing of the program yet.
    char name[MAX_PATH];
    size_t length = 0;
    if (FAILED(StringCchCopyA(name, ARRAYSIZE(name), asked->rDlls))
        || FAILED(StringCchLengthA(name, ARRAYSIZE(name), &length))
        || length < sizeof(OWN)) {
        ExitProcess(2);
    }
    memcpy(name + length - (sizeof(OWN) - 1), OWN, sizeof(OWN) - 1);
    HANDLE process = OpenProcess(PROCESS_ALL_ACCESS, FALSE, asked->pid);
    if (process == nullptr) {
        ExitProcess(3);
    }
    ExitProcess(PutLibraryIn(process, name) ? 0 : 4);
}
