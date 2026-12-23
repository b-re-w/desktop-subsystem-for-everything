"""The least a program does on the GPU, with the CUDA driver's library alone.

    uv run --no-project first.py

It needs nothing beside Python: no CUDA runtime, no toolkit. It says each call that failed by its
name and CUDA's own error, and ends with 0 when the device computed what it was asked to. Run it
before PyTorch: when this passes and PyTorch does not, what fails is above the driver's library.
"""

import ctypes
import sys

COUNT = 1 << 20
KERNEL = b"""
.version 6.4
.target sm_70
.address_size 64
.visible .entry thrice(.param .u64 at)
{
    .reg .u64 %base, %place;
    .reg .u32 %group, %size, %thread, %number, %value;
    ld.param.u64 %base, [at];
    mov.u32 %group, %ctaid.x;
    mov.u32 %size, %ntid.x;
    mov.u32 %thread, %tid.x;
    mad.lo.u32 %number, %group, %size, %thread;
    mul.wide.u32 %place, %number, 4;
    add.u64 %place, %base, %place;
    ld.global.u32 %value, [%place];
    mul.lo.u32 %value, %value, 3;
    st.global.u32 [%place], %value;
    ret;
}
"""


def main() -> int:
    try:
        cuda = ctypes.CDLL("libcuda.so.1")
    except OSError as why:
        print(f"no CUDA here: {why}")
        return 1

    def call(name, *arguments):
        result = getattr(cuda, name)(*arguments)
        if result:
            text = ctypes.c_char_p()
            cuda.cuGetErrorString(result, ctypes.byref(text))
            sys.exit(f"{name}: error {result}, {(text.value or b'unknown').decode()}")

    number, device = ctypes.c_int(), ctypes.c_int()
    call("cuInit", 0)
    call("cuDriverGetVersion", ctypes.byref(number))
    call("cuDeviceGet", ctypes.byref(device), 0)
    name = ctypes.create_string_buffer(128)
    call("cuDeviceGetName", name, len(name), device)
    print(f"{name.value.decode()}, CUDA {number.value // 1000}.{number.value % 1000 // 10}")

    context, module, function = ctypes.c_void_p(), ctypes.c_void_p(), ctypes.c_void_p()
    call("cuDevicePrimaryCtxRetain", ctypes.byref(context), device)
    call("cuCtxSetCurrent", context)
    call("cuModuleLoadData", ctypes.byref(module), ctypes.c_char_p(KERNEL))
    call("cuModuleGetFunction", ctypes.byref(function), module, b"thrice")

    numbers = (ctypes.c_uint32 * COUNT)(*range(COUNT))
    size = ctypes.c_size_t(ctypes.sizeof(numbers))
    memory = ctypes.c_uint64()
    call("cuMemAlloc_v2", ctypes.byref(memory), size)
    call("cuMemcpyHtoD_v2", memory, numbers, size)
    parameters = (ctypes.c_void_p * 1)(ctypes.addressof(memory))
    groups, threads = COUNT // 256, 256
    call("cuLaunchKernel", function, groups, 1, 1, threads, 1, 1, 0, None, parameters, None)
    call("cuCtxSynchronize")
    call("cuMemcpyDtoH_v2", numbers, memory, size)
    call("cuMemFree_v2", memory)
    call("cuDevicePrimaryCtxRelease_v2", device)
    wrong = sum(value != 3 * at for at, value in enumerate(numbers))
    print(f"{COUNT} numbers computed, {wrong} wrong")
    return int(wrong != 0)


if __name__ == "__main__":
    sys.exit(main())
