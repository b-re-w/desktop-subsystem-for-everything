//! The host's side of a program ends while the program uses it: the driver's process is gone.

mod fake;

use cuda::calls::*;
use dsl_cuda_calls::ring::{Doorbell, Region};
use fake::Here;
use std::sync::Arc;

#[test]
fn lfr8_a_program_whose_driver_is_gone_gets_an_error_and_goes_on() {
    fn gone(bell: Doorbell, _: Region) {
        drop(bell);
    }
    cuda::reach(Arc::new(Here { serves: gone }));
    // SAFETY: a call without memory.
    unsafe {
        for _ in 0..2 {
            // `CUDA_ERROR_DEVICE_UNAVAILABLE`: the program hears it, and nothing waits for ever.
            assert_eq!(cuInit(0), 46);
        }
        assert_eq!(std::thread::spawn(|| cuInit(0)).join().unwrap(), 46);
    }
}
