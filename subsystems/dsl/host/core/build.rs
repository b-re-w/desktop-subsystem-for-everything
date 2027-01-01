//! Gives DSL's programs their names, versions and icons.

use dsl_exe_resources::{embed, embed_for_apps, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dsl", &names::COMMAND);
    embed("dsl-hostd", &names::SERVICE);
    embed("dsl-open", &names::OPENER);
    embed("dsl-wm", &names::WINDOW_MANAGER);
    embed_for_apps("dsl-app-window", &names::APP_WINDOW);
    embed("dsl-approve", &names::APPROVAL);
}
