//! Whether the kernel's work of an app is finished when the host ended the app's process, has it stand
//! still, or runs it behind all others.
//!
//! This program is the kernel's process. It starts itself again for each app, which runs in that
//! process's own compartment, and it runs its tests one after the other on one thread. A name given as
//! an argument picks the tests that have it in theirs, `DSW_TEST_ROUNDS` says how often a test ends or
//! stops an app, and `DSW_TEST_GROUP` names a control group of this user's in which this program is in
//! the group `main`: the tests that need one fail without it, and run only when they are picked.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "finish/apps.linuxX64.rs"]
mod apps;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "finish/items.linuxX64.rs"]
mod items;

fn main() {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    items::main();
}
