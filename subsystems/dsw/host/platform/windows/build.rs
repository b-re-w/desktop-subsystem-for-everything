//! Gives the programs their names, version and icon, and asks for the dialogs of the sixth version
//! of the common controls: the notice has buttons with words of its own, which older ones do not.

use dsw_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for (bin, name) in [("dsw", names::COMMAND), ("dsw-open", names::OPENER)] {
        embed(bin, &name);
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bin={bin}=/MANIFEST:EMBED");
            println!(
                "cargo:rustc-link-arg-bin={bin}=/MANIFESTDEPENDENCY:type='win32' \
                 name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
                 processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
            );
        }
    }
}
