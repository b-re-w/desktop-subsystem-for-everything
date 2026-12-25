# Builds indium and its translator for DSG's Metal, and their tests:
#
#   dsg_iridium  AIR to SPIR-V. Needs LLVM's C library when it runs, and no Vulkan.
#   dsg_indium   Metal's devices, resources, pipelines and encoders on Vulkan, as C++ classes
#
# Neither has anything of Objective-C. The sources are fetched and patched by fetch.sh; indium's own
# CMakeLists.txt is not used, as it asks for an installed LLVM that describes itself to CMake, which
# LLVM has not on Windows as it is needed here.
#
#   DSG_METAL_SOURCES       the folder fetch.sh wrote, by default .scratch/metal
#   DSG_METAL_LLVM_INCLUDE  the folder that has llvm-c/
#   DSG_METAL_LLVM_LIBRARY  the name the program loads LLVM's C library by
#   DSG_METAL_LLVM_AS       llvm-as of the same major version, for the tests
#   DSG_METAL_SANITIZE      builds everything with AddressSanitizer and UndefinedBehaviorSanitizer
cmake_minimum_required(VERSION 3.20)
project(dsg_metal CXX)

set(DSG_METAL_SOURCES "${CMAKE_CURRENT_SOURCE_DIR}/../../../.scratch/metal" CACHE PATH "The folder fetch.sh wrote")
set(DSG_METAL_LLVM_INCLUDE "" CACHE PATH "The folder that has llvm-c/")
if (WIN32)
    set(DSG_METAL_LLVM_LIBRARY "LLVM-C.dll" CACHE STRING "The name LLVM's C library is loaded by")
else()
    set(DSG_METAL_LLVM_LIBRARY "" CACHE STRING "The name LLVM's C library is loaded by")
endif()
set(DSG_METAL_LLVM_AS "llvm-as" CACHE FILEPATH "llvm-as of the same major version")
option(DSG_METAL_SANITIZE "Build with AddressSanitizer and UndefinedBehaviorSanitizer" OFF)

if (NOT CMAKE_CXX_COMPILER_ID MATCHES "Clang")
    message(FATAL_ERROR "indium's sources are compiled with Clang, not ${CMAKE_CXX_COMPILER_ID}")
endif()
file(STRINGS "${DSG_METAL_LLVM_INCLUDE}/llvm/Config/llvm-config.h" llvm_version_line REGEX "#define LLVM_VERSION_STRING ")
if (NOT llvm_version_line MATCHES "\"(([0-9]+)[^\"]*)\"")
    message(FATAL_ERROR "DSG_METAL_LLVM_INCLUDE has no llvm/Config/llvm-config.h: ${DSG_METAL_LLVM_INCLUDE}")
endif()
set(llvm_version "${CMAKE_MATCH_1}")
if (NOT DSG_METAL_LLVM_LIBRARY)
    set(DSG_METAL_LLVM_LIBRARY "libLLVM-${CMAKE_MATCH_2}.so.1")
endif()

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

add_library(dsg_metal_options INTERFACE)
if (DSG_METAL_SANITIZE)
    # indium calls through function pointers of a type it knows only by name, which the check of
    # function types takes for a mistake
    set(sanitize -fsanitize=address,undefined -fno-sanitize=function -fno-sanitize-recover=undefined)
    target_compile_options(dsg_metal_options INTERFACE ${sanitize} -fno-omit-frame-pointer)
    target_link_options(dsg_metal_options INTERFACE ${sanitize})
endif()
if (WIN32)
    # the part of POSIX that indium uses; the C library's own names for it take other arguments
    add_library(dsg_metal_posix STATIC windows/posix.cpp)
    target_include_directories(dsg_metal_posix SYSTEM BEFORE PUBLIC windows)
    target_compile_definitions(dsg_metal_posix PUBLIC _CRT_DECLARE_NONSTDC_NAMES=0 _CRT_SECURE_NO_WARNINGS NOMINMAX)
    # Clang converts half floats with its own library's functions, which Microsoft's has not
    execute_process(
        COMMAND "${CMAKE_CXX_COMPILER}" --rtlib=compiler-rt -print-libgcc-file-name
        OUTPUT_VARIABLE compiler_library OUTPUT_STRIP_TRAILING_WHITESPACE COMMAND_ERROR_IS_FATAL ANY)
    file(TO_CMAKE_PATH "${compiler_library}" compiler_library)
    message(STATUS "Clang's library: ${compiler_library}")
    target_link_libraries(dsg_metal_options INTERFACE dsg_metal_posix "${compiler_library}")
else()
    target_link_libraries(dsg_metal_options INTERFACE ${CMAKE_DL_LIBS})
endif()

set(indium "${DSG_METAL_SOURCES}/indium")
file(GLOB iridium_sources CONFIGURE_DEPENDS "${indium}/src/iridium/*.cpp")
file(GLOB indium_sources CONFIGURE_DEPENDS "${indium}/src/indium/*.cpp")
if (NOT iridium_sources OR NOT indium_sources)
    message(FATAL_ERROR "no sources in ${DSG_METAL_SOURCES}: run fetch.sh first")
endif()

# indium keeps translations on disk under a key made of what they depend on, which is a header that
# its own script writes.
function(dsg_metal_id target macro header)
    set(flags "${CMAKE_CXX_FLAGS} ${CMAKE_BUILD_TYPE} ${DSG_METAL_SANITIZE}")
    set(output "${CMAKE_CURRENT_BINARY_DIR}/generated/${target}/${header}")
    add_custom_command(
        OUTPUT "${output}"
        COMMAND "${CMAKE_COMMAND}" "-DINPUTS=${ARGN}" "-DLLVM_VERSION=${llvm_version}" "-DFLAGS=${flags}" "-DMACRO=${macro}" "-DOUTPUT=${output}" -P "${indium}/cmake/translator-id.cmake"
        DEPENDS ${ARGN} "${indium}/cmake/translator-id.cmake"
        VERBATIM)
    target_sources(${target} PRIVATE "${output}")
    target_include_directories(${target} PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/generated/${target}")
endfunction()

add_library(dsg_iridium STATIC ${iridium_sources})
target_include_directories(dsg_iridium PUBLIC "${indium}/include" "${indium}/private-include" PRIVATE SYSTEM "${DSG_METAL_LLVM_INCLUDE}")
target_compile_definitions(dsg_iridium PRIVATE "HOST_LLVM_LIBNAME=\"${DSG_METAL_LLVM_LIBRARY}\"")
target_link_libraries(dsg_iridium PUBLIC dsg_metal_options)
file(GLOB iridium_headers CONFIGURE_DEPENDS "${indium}/include/iridium/*.hpp" "${indium}/private-include/iridium/*.hpp")
dsg_metal_id(dsg_iridium INDIUM_TRANSLATOR_ID iridium-id.hpp ${iridium_sources} ${iridium_headers})

add_library(dsg_indium STATIC ${indium_sources})
target_include_directories(dsg_indium SYSTEM PUBLIC "${DSG_METAL_SOURCES}/vulkan-headers/include")
# No texture is handed to another device here: the source file for it has another licence (see
# patches/indium/README.md).
target_compile_definitions(dsg_indium PRIVATE INDIUM_WITHOUT_PEER_TEXTURES)
target_link_libraries(dsg_indium PUBLIC dsg_iridium)
if (NOT WIN32)
    find_package(Threads REQUIRED)
    target_link_libraries(dsg_indium PUBLIC Threads::Threads)
endif()
dsg_metal_id(dsg_indium INDIUM_RECORD_ID record-id.hpp "${indium}/src/indium/translation-record.cpp" "${indium}/private-include/indium/translation-record.private.hpp")

# ---- tests

enable_testing()
find_program(UV uv REQUIRED)

# A Metal library made of functions of tests/shaders, each named for its file.
function(dsg_metal_library name)
    set(entries)
    set(modules)
    foreach (function IN LISTS ARGN)
        string(REPLACE ":" ";" parts "${function}")
        list(GET parts 1 shader)
        set(module "${CMAKE_CURRENT_BINARY_DIR}/${shader}.bc")
        if (NOT TARGET "shader_${shader}")
            add_custom_command(
                OUTPUT "${module}"
                COMMAND "${DSG_METAL_LLVM_AS}" "${CMAKE_CURRENT_SOURCE_DIR}/tests/shaders/${shader}.ll" -o "${module}"
                DEPENDS "tests/shaders/${shader}.ll"
                VERBATIM)
            add_custom_target("shader_${shader}" DEPENDS "${module}")
        endif()
        list(APPEND modules "${module}" "shader_${shader}")
        list(APPEND entries "${function}:${module}")
    endforeach()
    add_custom_command(
        OUTPUT "${CMAKE_CURRENT_BINARY_DIR}/${name}.metallib"
        COMMAND "${UV}" run --no-project python "${CMAKE_CURRENT_SOURCE_DIR}/tests/metallib.py" "${CMAKE_CURRENT_BINARY_DIR}/${name}.metallib" ${entries}
        DEPENDS tests/metallib.py ${modules}
        VERBATIM)
    add_custom_target("library_${name}" ALL DEPENDS "${CMAKE_CURRENT_BINARY_DIR}/${name}.metallib")
endfunction()

dsg_metal_library(scene kernel:scale vertex:corner fragment:paint)
dsg_metal_library(unknown kernel:unknown)

add_executable(damaged tests/damaged.cpp)
target_link_libraries(damaged PRIVATE dsg_iridium)
add_executable(scene tests/scene.cpp)
target_link_libraries(scene PRIVATE dsg_indium)
if (WIN32)
    target_link_libraries(scene PRIVATE dbghelp)
endif()

set(scene_library "${CMAKE_CURRENT_BINARY_DIR}/scene.metallib")
add_test(NAME gfr3_pixels_and_numbers_are_those_of_the_functions COMMAND scene "${scene_library}")
add_test(NAME gfr3_what_there_is_not_is_refused_with_an_error COMMAND scene "${scene_library}" refuse missing)
add_test(NAME gfr3_a_damaged_library_is_refused COMMAND damaged "${scene_library}")
add_test(NAME gfr3_an_unknown_feature_is_refused COMMAND damaged "${CMAKE_CURRENT_BINARY_DIR}/unknown.metallib" refused)
add_test(NAME gfr3_a_failed_vulkan_call_is_an_error
    COMMAND "${UV}" run --no-project python "${CMAKE_CURRENT_SOURCE_DIR}/tests/failures.py" $<TARGET_FILE:scene> "${scene_library}")
set_tests_properties(gfr3_a_failed_vulkan_call_is_an_error PROPERTIES RUN_SERIAL ON TIMEOUT 1800)
