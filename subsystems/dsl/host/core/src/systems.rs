//! The operating systems of a user and the kernel that each runs on.
//!
//! Every installed distribution has a kernel of its own, which is one process of the host and runs only
//! while the distribution does. A desktop with a file system of its own is a second system of the same
//! kernel, in namespaces of its own. Such a system is named after the distribution it was added to, so
//! that its name says which kernel is its own: a distribution's name has no [`JOINS`] in it
//! ([`crate::import::check_name`]).

/// What joins the names of a distribution and of a desktop of it that has a file system of its own.
pub const JOINS: char = '+';

/// The kernel that the system `id` runs on, by the name of the distribution that has it.
pub fn kernel_of(id: &str) -> &str {
    id.split_once(JOINS).map_or(id, |(kernel, _)| kernel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr39_a_system_says_by_its_name_which_kernel_it_runs_on() {
        assert_eq!(kernel_of("ubuntu-26.04"), "ubuntu-26.04");
        assert_eq!(kernel_of("ubuntu-26.04+zorin-18-core"), "ubuntu-26.04");
        assert!(crate::import::check_name("ubuntu-26.04+zorin-18-core").is_err());
    }
}
