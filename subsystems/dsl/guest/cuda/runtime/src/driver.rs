//! The driver API of `libcuda.so.1`, as far as the runtime does something by it, and what that
//! library has for this one (`joined.rs` there).

#![allow(non_snake_case)]

use crate::Bytes;
use std::ffi::c_char;

extern "C" {
    pub fn dsl_cuda_call(
        number: u32,
        waits: bool,
        forget: u32,
        from: *const u8,
        len: usize,
        to: *mut *const u8,
        to_len: *mut usize,
    ) -> i32;
    pub fn dsl_cuda_lend(address: u64, len: u64) -> i32;
    pub fn dsl_cuda_lend_file(address: u64, len: u64) -> bool;
    pub fn dsl_cuda_unsupported(name: *const c_char) -> i32;
    pub fn dsl_cuda_say(line: *const c_char);

    pub fn cuCtxGetCurrent(context: *mut u64) -> i32;
    pub fn cuCtxSynchronize() -> i32;
    pub fn cuCtxGetStreamPriorityRange(least: u64, greatest: u64) -> i32;
    pub fn cuDriverGetVersion(version: u64) -> i32;
    pub fn cuDeviceGetDefaultMemPool(pool: u64, device: i32) -> i32;
    pub fn cuDeviceGetMemPool(pool: u64, device: i32) -> i32;
    pub fn cuDeviceSetMemPool(device: i32, pool: u64) -> i32;
    pub fn cuDevicePrimaryCtxRetain(context: *mut u64, device: i32) -> i32;
    pub fn cuDevicePrimaryCtxRelease_v2(device: i32) -> i32;
    pub fn cuDevicePrimaryCtxReset_v2(device: i32) -> i32;

    pub fn cuEventCreate(event: u64, flags: u32) -> i32;
    pub fn cuEventDestroy_v2(event: u64) -> i32;
    pub fn cuEventElapsedTime_v2(ms: u64, start: u64, end: u64) -> i32;
    pub fn cuEventQuery(event: u64) -> i32;
    pub fn cuEventRecord(event: u64, stream: u64) -> i32;
    pub fn cuEventRecordWithFlags(event: u64, stream: u64, flags: u32) -> i32;
    pub fn cuEventSynchronize(event: u64) -> i32;

    pub fn cuMemAlloc_v2(at: u64, size: usize) -> i32;
    pub fn cuMemAllocManaged(at: u64, size: usize, flags: u32) -> i32;
    pub fn cuMemAllocAsync(at: u64, size: usize, stream: u64) -> i32;
    pub fn cuMemFree_v2(at: u64) -> i32;
    pub fn cuMemFreeAsync(at: u64, stream: u64) -> i32;
    pub fn cuMemFreeHost(at: u64) -> i32;
    pub fn cuMemHostAlloc(at: u64, size: usize, flags: u32) -> i32;
    pub fn cuMemHostRegister_v2(at: u64, size: usize, flags: u32) -> i32;
    pub fn cuMemHostUnregister(at: u64) -> i32;
    pub fn cuMemHostGetDevicePointer_v2(to: u64, at: u64, flags: u32) -> i32;
    pub fn cuMemHostGetFlags(to: u64, at: u64) -> i32;
    pub fn cuMemGetInfo_v2(free: u64, total: u64) -> i32;
    pub fn cuPointerGetAttributes(count: u32, which: u64, to: u64, at: u64) -> i32;

    pub fn cuMemPoolCreate(pool: u64, about: u64) -> i32;
    pub fn cuMemPoolDestroy(pool: u64) -> i32;
    pub fn cuMemPoolGetAttribute(pool: u64, which: u32, value: u64) -> i32;
    pub fn cuMemPoolSetAttribute(pool: u64, which: u32, value: u64) -> i32;
    pub fn cuMemPoolSetAccess(pool: u64, list: u64, count: usize) -> i32;
    pub fn cuMemPoolTrimTo(pool: u64, keep: usize) -> i32;

    pub fn cuMemcpy(to: u64, from: u64, size: usize) -> i32;
    pub fn cuMemcpyAsync(to: u64, from: u64, size: usize, stream: u64) -> i32;
    pub fn cuMemcpyPeer(to: u64, to_context: u64, from: u64, from_context: u64, size: usize)
        -> i32;
    pub fn cuMemcpyPeerAsync(
        to: u64,
        to_context: u64,
        from: u64,
        from_context: u64,
        size: usize,
        stream: u64,
    ) -> i32;
    pub fn cuMemcpy2DUnaligned_v2(about: *const [u64; 16]) -> i32;
    pub fn cuMemcpy2DAsync_v2(about: *const [u64; 16], stream: u64) -> i32;
    pub fn cuMemsetD8_v2(at: u64, value: u8, size: usize) -> i32;
    pub fn cuMemsetD8Async(at: u64, value: u8, size: usize, stream: u64) -> i32;

    pub fn cuGetProcAddress_v2(name: u64, to: u64, version: i32, flags: u64, status: u64) -> i32;
    pub fn cuGetExportTable(to: u64, name: u64) -> i32;

    pub fn cuGraphCreate(graph: u64, flags: u32) -> i32;
    pub fn cuGraphAddEmptyNode(node: u64, graph: u64, after: u64, count: usize) -> i32;
    pub fn cuGraphDebugDotPrint(graph: u64, path: u64, flags: u32) -> i32;
    pub fn cuGraphDestroy(graph: u64) -> i32;
    pub fn cuGraphExecDestroy(graph: u64) -> i32;
    pub fn cuGraphGetNodes(graph: u64, nodes: u64, count: u64) -> i32;
    pub fn cuGraphInstantiateWithFlags(to: u64, graph: u64, flags: u64) -> i32;
    pub fn cuGraphLaunch(graph: u64, stream: u64) -> i32;
    pub fn cuGraphNodeGetDependencies(node: u64, nodes: u64, count: u64) -> i32;
    pub fn cuGraphNodeGetType(node: u64, kind: u64) -> i32;

    pub fn cuIpcCloseMemHandle(at: u64) -> i32;
    pub fn cuIpcGetEventHandle(handle: u64, event: u64) -> i32;
    pub fn cuIpcGetMemHandle(handle: u64, at: u64) -> i32;
    pub fn cuIpcOpenEventHandle(event: u64, handle: Bytes<64>) -> i32;
    pub fn cuIpcOpenMemHandle_v2(at: u64, handle: Bytes<64>, flags: u32) -> i32;

    pub fn cuLaunchHostFunc(stream: u64, function: u64, data: u64) -> i32;
    pub fn cuLaunchKernel(
        f: u64,
        grid_x: u32,
        grid_y: u32,
        grid_z: u32,
        block_x: u32,
        block_y: u32,
        block_z: u32,
        shared: u32,
        stream: u64,
        parameters: u64,
        extra: u64,
    ) -> i32;
    pub fn cuLaunchKernelEx(config: u64, f: u64, parameters: u64, extra: u64) -> i32;

    pub fn cuStreamAddCallback(stream: u64, function: u64, data: u64, flags: u32) -> i32;
    pub fn cuStreamBeginCapture_v2(stream: u64, mode: u32) -> i32;
    pub fn cuStreamCreate(stream: u64, flags: u32) -> i32;
    pub fn cuStreamCreateWithPriority(stream: u64, flags: u32, priority: i32) -> i32;
    pub fn cuStreamDestroy_v2(stream: u64) -> i32;
    pub fn cuStreamEndCapture(stream: u64, graph: u64) -> i32;
    pub fn cuStreamGetCaptureInfo_v2(
        stream: u64,
        status: u64,
        id: u64,
        graph: u64,
        nodes: u64,
        count: u64,
    ) -> i32;
    pub fn cuStreamGetFlags(stream: u64, flags: u64) -> i32;
    pub fn cuStreamGetPriority(stream: u64, priority: u64) -> i32;
    pub fn cuStreamIsCapturing(stream: u64, status: u64) -> i32;
    pub fn cuStreamQuery(stream: u64) -> i32;
    pub fn cuStreamSynchronize(stream: u64) -> i32;
    pub fn cuStreamUpdateCaptureDependencies(
        stream: u64,
        nodes: u64,
        count: usize,
        flags: u32,
    ) -> i32;
    pub fn cuStreamWaitEvent(stream: u64, event: u64, flags: u32) -> i32;
    pub fn cuThreadExchangeStreamCaptureMode(mode: u64) -> i32;
}
