//! Gives `dsl-kernel`, `dsl-process` and `dsl-notice` their names, versions and icons, and links `dsl-process` as
//! the shared core links the program of a guest process (link_guest_program.rs).

use dsl_exe_resources::{embed, embed_for_apps, names};

include!("../../../../dsx/process/link_guest_program.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../../../dsx/process/link_guest_program.rs");
    link_guest_program("dsl-process");
    embed("dsl-kernel", &names::KERNEL);
    embed_for_apps("dsl-process", &names::PROCESS);
    embed("dsl-notice", &names::NOTICE);
}
