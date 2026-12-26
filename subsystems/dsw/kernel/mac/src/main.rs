//! Asks macOS two things about an app's process, in whose compartment the guest's kernel would run.
//!
//! - `heard`: whether its parent is told of a signal that ends it before it ends, also of `SIGKILL`,
//!   and whether the other threads of the process run on until the parent answers. Then they can finish
//!   what they do in the kernel's code, with every register they have. It ends with 3 when the host
//!   does not let the app be traced.
//! - `other-account <pid>`: what a program may do to a process of another account.

#[cfg(target_os = "macos")]
#[path = "account.macos.rs"]
mod account;
#[cfg(target_os = "macos")]
#[path = "heard.macos.rs"]
mod heard;

fn main() {
    #[cfg(target_os = "macos")]
    {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        match arguments.first().map(String::as_str) {
            Some("heard") => {
                let rounds = arguments
                    .get(1)
                    .map_or(1000, |rounds| rounds.parse().expect("how many rounds"));
                let with_root = arguments.get(2).map(String::as_str) != Some("no-root");
                if let Err(refused) = heard::main(rounds, with_root) {
                    println!("{refused}");
                    std::process::exit(3);
                }
            }
            Some("other-account") => account::main(arguments[1].parse().expect("a process")),
            _ => panic!("say what to ask: heard [rounds [no-root]], or other-account <pid>"),
        }
    }
    #[cfg(not(target_os = "macos"))]
    println!("there is nothing to ask on this host");
}
