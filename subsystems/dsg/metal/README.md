# Metal

An app brings its shaders compiled, as a Metal library (`metallib`): a container with the LLVM bitcode
of each function. This folder builds what translates them to SPIR-V and draws with the host's Vulkan:
[indium](https://github.com/darlinghq/indium) and the translator in it, Iridium, with the patches of
`patches/indium/`.

It makes two libraries of C++, and neither has anything of Objective-C:

- `dsg_iridium` reads a Metal library and gives SPIR-V and a description of the functions' arguments.
- `dsg_indium` has Metal's devices, buffers, textures, pipelines and encoders on Vulkan.

The classes an app calls (`MTLDevice` and the rest) are not here yet. They need DSG's Objective-C
runtime, and will be a layer on top of `dsg_indium`.

## Build

The sources are fetched at pinned revisions (`revision`); no file of Apple's is used, and no Mac.
On Linux, with Clang, CMake, Ninja, uv and LLVM 20 (`llvm-20-dev`):

    bash subsystems/dsg/metal/fetch.sh
    cmake -S subsystems/dsg/metal -B .scratch/metal/build -G Ninja -DCMAKE_CXX_COMPILER=clang++-20 \
        -DDSG_METAL_LLVM_INCLUDE="$(llvm-config-20 --includedir)" \
        -DDSG_METAL_LLVM_AS="$(llvm-config-20 --bindir)/llvm-as"
    cmake --build .scratch/metal/build
    ctest --test-dir .scratch/metal/build

On Windows `windows/tools.sh` fetches LLVM's headers and library and a software Vulkan first, and
`.github/workflows/test-dsg-metal.yml` shows the rest. indium is written for POSIX; the small part of it
that it uses is in `windows/`.

LLVM's C library is loaded when a library is first translated, and has to be of the major version of
the headers.

## Tests

`tests/shaders/` has functions written by hand in AIR, and `tests/metallib.py` packs them into a Metal
library. They show that the translator and Vulkan agree with what the functions say:

- a compute, a vertex and a fragment function run, and every number and every pixel is compared;
- a library that is cut at every length, or has any number of its container changed, is refused;
- what there is not (a missing function, an unknown feature, a buffer larger than any memory) is refused
  with an error;
- each Vulkan call fails once, and the caller gets an error instead of a crash.

They do not show that a library of Apple's compiler is read well: no such library may be in this
repository, and the hand-written ones have only what the reader looks for.

One thing they cannot show on Windows is Vulkan's pipeline cache on the disk: lavapipe gives less than a
cache's header there, and indium keeps no such file. The translations are kept, on Windows as on Linux.
On Windows neither is kept unless `INDIUM_PIPELINE_CACHE_DIR` names a folder.
