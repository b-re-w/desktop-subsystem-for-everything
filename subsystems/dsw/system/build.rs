//! Gives the library the driver of the guest's screen, which goes onto the guest's disk. `guest/screen/build.ps1` builds
//! it, and its path is in `DSW_SCREEN_DRIVER`. Without it the guest shows nothing.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=DSW_SCREEN_DRIVER");
    let driver = std::env::var_os("DSW_SCREEN_DRIVER").filter(|path| !path.is_empty());
    let bytes = driver.map_or_else(Vec::new, |path| {
        println!("cargo:rerun-if-changed={}", path.to_string_lossy());
        std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.to_string_lossy()))
    });
    let out = std::env::var_os("OUT_DIR").expect("cargo names the folder");
    let into = std::path::Path::new(&out).join("dswscreen.sys");
    std::fs::write(into, bytes).expect("the driver is written for the library");
}
