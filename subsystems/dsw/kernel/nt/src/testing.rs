//! Files of our own that are made as the guest's system has them, for the tests: program files, a file of
//! symbols and a hive. Nothing of the system's own is in them.

pub mod hive;
pub mod program;
pub mod symbols;
pub mod system;

use std::collections::HashMap;

/// An installed system that has these files.
pub struct Files(pub HashMap<&'static str, Vec<u8>>);

impl crate::linked::Files for Files {
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.0.get(name).cloned()
    }
}
