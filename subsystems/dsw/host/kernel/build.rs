//! Gives the program its name, version and icon, and the driver of the guest's system disk, which `guest/disk/build.ps1`
//! builds: its path is in `DSW_DISK_DRIVER`. Without it the program starts a guest that has no disk.

use dsw_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dsw-kernel", &names::KERNEL);

    println!("cargo:rerun-if-env-changed=DSW_DISK_DRIVER");
    let driver = std::env::var_os("DSW_DISK_DRIVER").filter(|path| !path.is_empty());
    let bytes = driver.map_or_else(Vec::new, |path| {
        println!("cargo:rerun-if-changed={}", path.to_string_lossy());
        std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.to_string_lossy()))
    });
    let out = std::env::var_os("OUT_DIR").expect("cargo names the folder");
    let into = std::path::Path::new(&out).join("dswdisk.sys");
    std::fs::write(into, bytes).expect("the driver is written for the program");
}
