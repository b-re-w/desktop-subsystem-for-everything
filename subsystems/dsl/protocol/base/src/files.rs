//! What the host and the guest's first program tell each other of a distribution's files, beside the
//! messages: how many bytes they take, and the tarball that a distribution is exported to. Both sides
//! are of one build.

/// The kernel command line's word that has the first program write the tarball of one distribution
/// instead of starting any: its id follows.
pub const EXPORT_WORD: &str = "dsl.export=";

/// The link that the tarball goes over, in frames. The first byte of each says what it is.
pub const EXPORT_LINK: &str = "dsl-export";
/// The next bytes of the tarball.
pub const EXPORT_BYTES: u8 = 0;
/// All of it was sent.
pub const EXPORT_DONE: u8 = 1;
/// No more comes, and the text says why.
pub const EXPORT_FAILED: u8 = 2;

/// The link over which the first program asks for the most that a distribution's files may take: a frame
/// with its id. The first byte of the answer says what it is.
pub const LIMIT_LINK: &str = "dsl-limit";
/// They may take what the host's drive has.
pub const LIMIT_NONE: u8 = 0;
/// The limit and what they take now, two numbers of bytes as text with a space between.
pub const LIMIT_IS: u8 = 1;
/// The host cannot say, and the text says why.
pub const LIMIT_UNKNOWN: u8 = 2;
