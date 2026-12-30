//! `dsl-admin`: what needs an administrator's rights for DSL, done for a user's programs that have none. It is
//! a service of Windows' which runs only while it is asked (`dsx_apps::admin`), and only by Windows.

fn main() {
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
    if let Err(why) = run() {
        eprintln!("dsl-admin: {why}");
        std::process::exit(1);
    }
    #[cfg(not(all(windows, any(target_arch = "x86_64", target_arch = "aarch64"))))]
    {
        eprintln!("dsl-admin: only Windows has a use for this program");
        std::process::exit(1);
    }
}

#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
fn run() -> Result<(), String> {
    use dsl_host_admin::{rules, DSL, PLACE};
    use dsx_apps::admin::host::{run, Programs};
    use std::sync::Arc;

    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    let folder = own.parent().ok_or("this program is in no folder")?;
    let programs = Programs::new(&DSL, folder, Box::new(rules()));
    for left in programs.clear_gone(dsx_base::user::has_profile) {
        eprintln!("dsl-admin: {left}");
    }
    run(PLACE, Arc::new(programs))
}
