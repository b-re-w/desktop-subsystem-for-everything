//! What a program of the guest asks about the GPU, from the library it loads to one that is this
//! test's own, and back.

mod fake;

use fake::Here;
use nvidia_ml::calls::*;
use std::ffi::CStr;
use std::sync::Arc;

#[test]
fn lfr8_a_program_is_told_about_the_hosts_gpu() {
    dsl_cuda_link::reach(Arc::new(Here {
        serves: fake::with_nvml,
    }));
    // SAFETY: words and room to write.
    unsafe {
        assert_eq!(nvmlInit_v2(), 0);
        let mut count = 0u32;
        assert_eq!(nvmlDeviceGetCount_v2((&raw mut count).cast()), 0);
        assert_eq!(count, 1);
        let mut device = 0u64;
        let to = (&raw mut device).cast();
        assert_eq!(nvmlDeviceGetHandleByIndex_v2(1, to), 2);
        assert_eq!(nvmlDeviceGetHandleByIndex_v2(0, to), 0);
        let mut name = [0u8; 96];
        assert_eq!(nvmlDeviceGetName(device, name.as_mut_ptr(), 96), 0);
        let name = CStr::from_bytes_until_nul(&name).unwrap();
        assert_eq!(name, c"A GPU of a test");
        // A handle the library did not give.
        assert_eq!(nvmlDeviceGetName(device + 8, [0u8; 96].as_mut_ptr(), 96), 2);
        // Programs of the host are not programs of the guest.
        let mut programs = 7u32;
        let result = nvmlDeviceGetComputeRunningProcesses_v3(device, (&raw mut programs) as u64, 0);
        assert_eq!((result, programs), (0, 0));
        let text = CStr::from_ptr(nvmlErrorString(2).cast());
        assert_eq!(text, c"Invalid Argument");
        assert_eq!(nvmlShutdown(), 0);
    }
}
