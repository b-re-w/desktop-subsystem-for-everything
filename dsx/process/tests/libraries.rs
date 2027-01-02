//! What the programs of a guest process and of the kernel load as they start.
#![cfg(windows)]

mod at_start;

#[allow(dead_code)]
mod linked {
    include!("../link_guest_program.rs");
}

#[test]
fn nfr1_a_guest_process_starts_with_the_libraries_that_every_one_needs_alone() {
    at_start::check(env!("CARGO_BIN_EXE_dsx-process-host"));
}

/// Devices and the user's desktop are for guests that use them. The program runs twice for each guest.
#[test]
fn x_nfr5_the_kernels_program_starts_without_what_only_devices_need() {
    at_start::lacks(
        env!("CARGO_BIN_EXE_dsx-process-kernel"),
        &linked::KERNELS_LATER,
    );
}
