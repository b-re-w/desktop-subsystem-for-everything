//! The files that a volume is made of.

use std::io;

use crate::table::Table;

/// Which one of the files and folders it is, by the order in which they were told of.
pub type Which = u32;

/// The top folder is the first one.
pub const TOP: Which = 0;

/// A file or a folder, without its names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Node {
    pub is_folder: bool,
    /// How many bytes it holds. None for a folder.
    pub len: u64,
    /// What Windows calls its attributes: read-only, hidden, of the system, and the like.
    pub attributes: u32,
    pub times: Times,
    /// Which one of [`Tree::rights`] it has.
    pub rights: u32,
    /// What tells it from every other file as long as it exists, whatever its names are. 0 where nothing does.
    pub id: u64,
}

/// Tenths of a microsecond since the year 1601.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Times {
    pub made: u64,
    pub written: u64,
    /// When anything of it changed, its name as well.
    pub changed: u64,
    pub read: u64,
}

/// A name of a file, in a folder. A file can have more than one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub folder: Which,
    pub of: Which,
    pub name: String,
}

/// All that a volume has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    /// The first is the top folder, which has no name. A folder is before what is in it.
    pub nodes: Vec<Node>,
    pub names: Vec<Name>,
    /// Who may do what: the descriptors of Windows, each in one piece, as `GetFileSecurity` gives them.
    pub rights: Vec<Vec<u8>>,
}

/// What the files hold, wherever that is.
pub trait Contents: Send + Sync {
    /// Fills `into` with what `file` has at `at`. Nothing behind its end is asked for. `table` says where the file is
    /// and how long it was when the volume was made of it.
    fn read(&self, table: &Table, file: Which, at: u64, into: &mut [u8]) -> io::Result<()>;
}
