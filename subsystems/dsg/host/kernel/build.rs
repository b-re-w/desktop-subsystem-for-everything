//! Links `dsg-process` as the shared core links the program of a guest process
//! (link_guest_program.rs).

include!("../../../../dsx/process/link_guest_program.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../../../dsx/process/link_guest_program.rs");
    link_guest_program("dsg-process");
}
