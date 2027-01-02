// How the program of a guest process is linked, so that it starts with few of the host's
// libraries. This package's build script and each subsystem's that ships its own program of a
// guest process include this file (include!), so the rule exists once.
//
// On Linux the program is also built static and position-independent, which is the whole
// compile's setting rather than a link argument:
// `cargo rustc --bin <the program> -- -C target-feature=+crt-static`.
// The compiler takes a static program for Android as one that lies at a fixed address, so the rest of it is said here.

/// Gives the program of a guest process `program` (its binary's name) its link arguments.
fn link_guest_program(program: &str) {
    /// What only some guest processes need: those that reach the network, ask for a name, send an
    /// echo request or go through a proxy, or that check who answers. The last one has the random
    /// numbers that the standard library's hash maps begin with. Each library a process has loaded
    /// costs it pages of its own, and there is a process for every one of the guest's, most of
    /// which never call these.
    /// tests/at_start holds what may be loaded at the start instead.
    const LATER: [&str; 9] = [
        "ws2_32.dll",
        "mswsock.dll",
        "advapi32.dll",
        "dnsapi.dll",
        "iphlpapi.dll",
        "winhttp.dll",
        "secur32.dll",
        "bcrypt.dll",
        "bcryptprimitives.dll",
    ];

    let argument = |argument: &str| {
        println!("cargo:rustc-link-arg-bin={program}={argument}");
    };
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        // Position-independent, with no loader and no place in its code that would have to be changed. It starts where
        // it fills in its own addresses, which Android's C library leaves to a loader (`guest_start.android.rs`).
        argument("-Wl,-pie,--no-dynamic-linker,-z,text");
        argument("-Wl,-u,dsx_android_start,-e,dsx_android_start");
        // What Android's C library asks of the processor is in the compiler's own library, which the NDK's linker
        // program names. Without one the link itself says what is missing.
        let linker = std::env::var_os("RUSTC_LINKER");
        let named = linker.and_then(|linker| {
            let asked = std::process::Command::new(linker)
                .arg("--print-libgcc-file-name")
                .output()
                .ok()?;
            String::from_utf8(asked.stdout).ok()
        });
        if let Some(library) = named.filter(|library| !library.trim().is_empty()) {
            argument(library.trim());
        }
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    for library in LATER {
        argument(&format!("/DELAYLOAD:{library}"));
    }
    argument("delayimp.lib");
    // A library that is loaded later is looked for among the system's only, as one loaded at
    // the start would be found there: never beside the program or where it was started.
    argument("/DEPENDENTLOADFLAG:0x800");
}
