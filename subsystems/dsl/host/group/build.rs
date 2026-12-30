//! Gives `dsl-app` its name, version and icon. Each app runs it under a name of its own, with the app's name
//! and icon in a file of resources beside it.

use dsl_exe_resources::{embed_for_apps, names};

fn main() {
    println!("cargo:rerun-if-changed=../../../../dsx/process/apps/group.rs");
    embed_for_apps("dsl-app", &names::APP_GROUP);
}
