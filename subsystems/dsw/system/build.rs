//! Gives the library the drivers that go onto the guest's disk: that of its screen, which `guest/screen/build.ps1` builds,
//! and that of its keyboard and mouse (`guest/input/build.ps1`). Their paths are in `DSW_SCREEN_DRIVER` and
//! `DSW_INPUT_DRIVER`. Without the first the guest shows nothing, and without the second it hears nothing of the user.
//!
//! Also the two programs that tell of the guest's windows (`guest/windows/build.ps1`), whose paths are in
//! `DSW_SERVICE_PROGRAM` and `DSW_AGENT_PROGRAM`. Without them the guest starts all the same, and tells of none.
//! `DSW_TEXT_LIBRARY` and `DSW_TEXT_LIBRARY_32` name what puts the host's text into the apps there (`guest/text`).
//! `DSW_PROBE_PROGRAM` is what the service starts in a guest that is looked into, and only a build with `leave-out` has it.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = std::env::var_os("OUT_DIR").expect("cargo names the folder");
    for (named, name) in [
        ("DSW_SCREEN_DRIVER", "dswscreen.sys"),
        ("DSW_INPUT_DRIVER", "dswinput.sys"),
        ("DSW_SERVICE_PROGRAM", "dswservice.exe"),
        ("DSW_AGENT_PROGRAM", "dswagent.exe"),
        ("DSW_TEXT_LIBRARY", "dswtext.dll"),
        ("DSW_TEXT_LIBRARY_32", "dswtext32.dll"),
        ("DSW_PROBE_PROGRAM", "dswprobe.exe"),
    ] {
        println!("cargo:rerun-if-env-changed={named}");
        let driver = std::env::var_os(named).filter(|path| !path.is_empty());
        let bytes = driver.map_or_else(Vec::new, |path| {
            println!("cargo:rerun-if-changed={}", path.to_string_lossy());
            std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.to_string_lossy()))
        });
        let into = std::path::Path::new(&out).join(name);
        std::fs::write(into, bytes).expect("it is written for the library");
    }
}
