//! Gives the program its name, version and icon, and the drivers of the guest that are ours: that of its system disk, which
//! `guest/disk/build.ps1` builds, and that of its screen (`guest/screen/build.ps1`). Their paths are in `DSW_DISK_DRIVER`
//! and `DSW_SCREEN_DRIVER`. Without the first the program starts a guest that has no disk, and without the second one that
//! shows nothing.

use dsw_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dsw-kernel", &names::KERNEL);
    // It starts also where the host has no interface to its hypervisor, so that it can say so.
    let of = |what: &str| std::env::var(format!("CARGO_CFG_TARGET_{what}")).unwrap_or_default();
    if of("ENV") == "msvc" && of("ARCH") == "x86_64" {
        for argument in [
            "/DELAYLOAD:WinHvPlatform.dll",
            "delayimp.lib",
            "/DEPENDENTLOADFLAG:0x800",
        ] {
            println!("cargo:rustc-link-arg-bin=dsw-kernel={argument}");
        }
    }

    let out = std::env::var_os("OUT_DIR").expect("cargo names the folder");
    for (named, name) in [
        ("DSW_DISK_DRIVER", "dswdisk.sys"),
        ("DSW_SCREEN_DRIVER", "dswscreen.sys"),
    ] {
        println!("cargo:rerun-if-env-changed={named}");
        let driver = std::env::var_os(named).filter(|path| !path.is_empty());
        let bytes = driver.map_or_else(Vec::new, |path| {
            println!("cargo:rerun-if-changed={}", path.to_string_lossy());
            std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.to_string_lossy()))
        });
        let into = std::path::Path::new(&out).join(name);
        std::fs::write(into, bytes).expect("the driver is written for the program");
    }
}
