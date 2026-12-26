//! The terminal programs of a Linux desktop, a guest's or the host's.

/// What runs a command in a terminal window, and the words before the command. The first that is
/// installed is taken.
pub const TERMINALS: [(&str, &[&str]); 7] = [
    ("xdg-terminal-exec", &[]),
    ("x-terminal-emulator", &["-e"]),
    ("gnome-terminal", &["--"]),
    ("konsole", &["-e"]),
    ("kgx", &["-e"]),
    ("foot", &[]),
    ("xterm", &["-e"]),
];
