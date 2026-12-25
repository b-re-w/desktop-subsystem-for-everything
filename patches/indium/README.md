# Patches to indium

[indium](https://github.com/darlinghq/indium) is an implementation of Metal's API on Vulkan by the
Darling project. The translator of Metal's compiled shaders (AIR, which is LLVM bitcode) to SPIR-V,
Iridium, is part of the same repository. `subsystems/dsg/metal/` builds both.

The patches apply to **`8b64e39a6ca76d39193b8acb3aed361179ba6673`** (2026-12-25), in the order of
their numbers. `subsystems/dsg/metal/fetch.sh` applies them. To change one, commit on a clone of
indium at that revision with the patches applied, and write them again:

    git format-patch --no-signature --zero-commit -N 8b64e39a6ca76d39193b8acb3aed361179ba6673 -o patches/indium

## Pull requests for upstream

indium has no written rules for contributions and no continuous integration. Its commits have a plain
subject, sometimes with the part it concerns first (`iridium: ...`), and a body that gives the reason.
Its tests are programs under `test/`, each with its own shaders; those of these patches are in
`subsystems/dsg/metal/tests/` and have to be put into that form when a pull request is made.

### 0001, bounds of a Metal library

Title: `iridium: check the offsets and sizes of a Metal library against its bytes`

> A Metal library comes from the application, and `readFunctionList()` takes the offsets and sizes of
> its bitcode as they are: a library that is damaged, or made to be, has the translator read outside
> the caller's buffer.
>
> Each section, each tag of a function's description and each function's bitcode now has to lie inside
> the bytes that were given, also when the bitcode has a wrapper with an offset and a size of its own.
> What does not is a failed translation with a message, as unsupported AIR already is.
>
> Bitcode that LLVM cannot read ended the process: an `LLVMContext` without a diagnostic handler prints
> the error and calls `exit(1)`. The translator's context has a handler now, and the message is part of
> the failure.
>
> I tested it with a library that is cut at every length and has every number of its container replaced
> by values around and beyond the file's end, under AddressSanitizer.

### 0002, failed Vulkan calls

Title: `Fail an operation whose Vulkan call fails instead of ending the process`

> Every Vulkan call that fails ends in `abort()`, so a device that runs out of memory, or a driver that
> refuses one pipeline, takes the whole application with it.
>
> A call made for the caller now throws, as unsupported arguments already do, after releasing what was
> made so far. `newLibrary()`, `newBuffer()`, `newTexture()`, the pipelines, the encoders, `contents()`
> and `getBytes()` are such.
>
> The threads that submit and complete command buffers have no caller. For them there is
> `PrivateDevice::failDevice()`: it waits until the GPU is idle and then treats the device as lost, which
> the queue already handles: the command buffers that were not finished complete with an error. The
> timelines of the queue cannot go on after a submission that was promised and not made, so I did not
> try to keep the device.
>
> A command buffer whose recording failed is not submitted and completes with `EndRecording`. Memory
> that cannot be made visible to the CPU after a command buffer gives the new code `ReadBack`.
>
> The four places that record, submit and wait for a one-shot command buffer now share
> `beginOneshot()` and `submitOneshot()`, which check every call.
>
> I tested it with a scene of one dispatch and one draw in which each Vulkan call fails once, a process
> for each: every run reports an error or draws the right pixels, and the same scene works again in the
> same process when the device was not lost.

### 0003, a build without the handover of textures

Title: `Allow a build without the handover of textures between devices`

> `external-image-ownership.private.hpp` is under MPL-2.0 and the rest of the library under 0BSD.
> `INDIUM_WITHOUT_PEER_TEXTURES` leaves that file out for whoever does not need to hand a texture to
> another device: `waitForExternalTexture()` and `signalExternalTexture()` then refuse, as they do for a
> texture that is not shared. The default does not change.

### 0004, the loader's name on Windows

Title: `Load the Vulkan loader by its name on Windows`

> The loader is `vulkan-1.dll` there. The rest of the sources compile with Clang on Windows when the few
> POSIX calls of the disk caches are provided from outside; the CMake files do not support Windows, and
> this does not change them.

### 0005, integers that are not aligned

Title: `iridium: read and write integers that are not aligned`

> A Metal library packs its numbers without padding, and `readInteger()` reads them through a pointer
> to the integer's type, which is undefined at an address that is not aligned for it.
> UndefinedBehaviorSanitizer stops at the first one. It copies the bytes now, which the compiler turns
> into the same load.

### 0006, no bytes from an empty vector

Title: `iridium: do not copy from the null pointer of an empty vector`

> A module without functions, as an empty library gives, has empty sections, and `writeRaw()` passed
> their null `data()` to `memcpy()`. No byte was copied, but the pointer has to be valid all the same.

### 0007, the stencil operations of a pass without a stencil test

Title: `Set the stencil operations also when there is no stencil test`

> Every render pipeline has `VK_DYNAMIC_STATE_STENCIL_OP`, but an encoder without a depth and stencil
> state never calls `vkCmdSetStencilOp()`. The validation layer of Vulkan 1.3.275 reports it for each
> such draw (VUID-vkCmdDraw-None-07848).

## Licences

Read in the files themselves, at the revision above.

| What | Licence | In DSG's build |
| --- | --- | --- |
| indium and Iridium (`LICENSE`) | 0BSD | yes |
| `private-include/indium/external-image-ownership.private.hpp` | MPL-2.0 | **no**, left out by 0003 |
| `test/command-completion`, `test/command-texture-roots`, `test/peer-texture-admission` | MPL-2.0 | no |
| `test/triangle`, `test/sampler`, `test/basic-compute` and others with shaders of Apple's sample code | Apple's sample licence | no |
| every other file under `test/` | 0BSD | no: DSG's tests are its own |
| LLVM, loaded when it runs | Apache-2.0 with the LLVM exception | its library |
| the Vulkan headers | Apache-2.0 or MIT | yes |
| lavapipe (Mesa) | MIT | only on the machine that runs the tests |

Nothing here links or carries a file of Apple's.

## What the translator has from the iOS Simulator and from x86sim

DSG uses no simulator (it is a rule of the project), and indium's authors ran Iridium on the shader
libraries of the iOS Simulator's runtime. This is what came into the translator that way, by its own
notes, its history and `git blame` at the revision above. No code and no file of the simulator is in
indium, and its authors say that they read nothing of those libraries but Iridium's error messages on
them. All five commits are of 2026-12-24.

| Commit | What it brought | Where it is now | What it has from there |
| --- | --- | --- | --- |
| `a9d12be8a5e6749d18604bd523e3e50e51056de8` | `mtl.force_not_checked.load.*` is a plain load | `src/iridium/air.cpp` 28-140 and the call at 1776 | That the function exists and is called unguarded: seen in the **simulator's** libraries (the note at 49-57). The meaning is a guess from the name |
| `d3e21372572af216f49008f406290c2a910f767e` | visible functions, function tables, linked functions | `src/iridium/air.cpp` 925-1559, 9814-9886 and 23 smaller lines | Two facts from error messages on the **simulator's** libraries (`test/visible-functions/README.md`): the suffix `.MTL_VISIBLE_FN_REF` (929 and 942), and that a table arrives as a buffer of addresses. The rest is written from the public description of the format and Metal's documentation |
| `f927b061cb168c3728896cc62db60b0a0b6bb02f` | argument buffers and the heap of resources | `src/iridium/air.cpp`, 365 lines, mainly 5654-5837, 8000-8100, 8697-8720, 9032-9058; `src/indium/resource-heap.cpp` | A hint from the notes of **x86sim** (`2fbce8da`) and its translator metal2vulkan (`1b5fc208`): members that are pointers are plain addresses, and textures index a heap (`test/argument-buffers/README.md`) |
| `2168dcd3af9aa1a2ba3052df6620296da95cbfb0` | resources declared at program scope | `src/iridium/air.cpp` 6448-6576 and four lines | The shape of the AIR, from **x86sim**'s `docs/METAL.md` at `27abeb3` (`test/program-scope-bindings/README.md`) |
| `87aa2d52192e22e638db9e4a6c4e51b3eae9787f` | undefined weak functions are null | `src/iridium/air.cpp` 20-27, 141-177, 250-252, 1777, 9109-9110 | That such a function is declared `extern_weak`, from metal2vulkan's notes; the meaning is LLVM's own (`test/undefined-weak-functions/README.md`) |

Line numbers are those before DSG's patches. DSG uses none of the five commits' test files. Without
the first commit a library that calls that function is refused; without the second, functions that call
through a table or link others are. DSG uses both commits as they are
(decided by the project's owner on 2026-12-26).
