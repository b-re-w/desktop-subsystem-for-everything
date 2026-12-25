//! Asks for the dialogs of the sixth version of the common controls: the notice has buttons with
//! words of its own, which older ones do not.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for bin in ["dsw", "dsw-open"] {
            println!("cargo:rustc-link-arg-bin={bin}=/MANIFEST:EMBED");
            println!(
                "cargo:rustc-link-arg-bin={bin}=/MANIFESTDEPENDENCY:type='win32' \
                 name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
                 processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
            );
        }
    }
}
