//! What the host and the guest's first program tell each other of a distribution's files, beside the
//! messages: how many bytes they take, and the tarball that a distribution is exported to. Both sides
//! are of one build.

/// Where Docker, containerd and Podman keep the layers of their containers, below the root of a
/// distribution, with the mode their packages give each folder. They put a container's files together out
/// of layers, as DSL does a distribution's, and the kernel takes no layer that programs write which is in
/// layers itself. So these folders are only ever among the user's files.
pub const STORES: [(&str, u32); 3] = [
    ("var/lib/containerd", 0o711),
    ("var/lib/containers", 0o755),
    ("var/lib/docker", 0o710),
];

/// The folder of the user's files on the file system that has them, and on a disk that they are copied
/// from.
pub const USER_FILES: &str = "files";

/// The link that the tarball goes over, a connection for each. The guest says the distribution's id in
/// the first frame. The first byte of each frame after it says what it is.
pub const EXPORT_LINK: &str = "dsl-export";
/// The next bytes of the tarball.
pub const EXPORT_BYTES: u8 = 0;
/// All of it was sent.
pub const EXPORT_DONE: u8 = 1;
/// No more comes, and the text says why.
pub const EXPORT_FAILED: u8 = 2;

/// The key in the tarball that says that this file is how the user turned a service on, which a
/// distribution's image cannot say of its own links.
pub const TURNED_ON: &str = "DSL.turned-on";
/// The key, for all of the tarball, that says that the links with [`TURNED_ON`] are all of those.
pub const EXPORTED: &str = "DSL.exported";

/// The link over which the first program asks for the most that a distribution's files may take: a frame
/// with its id. The first byte of the answer says what it is.
pub const LIMIT_LINK: &str = "dsl-limit";
/// They may take what the host's drive has.
pub const LIMIT_NONE: u8 = 0;
/// The limit and what they take now, two numbers of bytes as text with a space between.
pub const LIMIT_IS: u8 = 1;
/// The host cannot say, and the text says why.
pub const LIMIT_UNKNOWN: u8 = 2;
