//! Tells the kernel which files are an app's (`dsx_program/files` of its security file system). A process
//! that runs one has the app's name for the host. An app that the host opens says its name by itself
//! ([`of_a_process`]), as what starts it may be no file of its own.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsRawFd;

use crate::root::Root;

const FILES: &str = "/sys/kernel/security/dsx_program/files";

/// In which root, or whom it gives the file open, says what a process goes by.
const OF_A_PROCESS: &str = "/sys/kernel/security/dsx_program/child";

/// That file, for a program that is to say it. `None` when the kernel takes no names.
pub fn of_a_process() -> io::Result<Option<File>> {
    match OpenOptions::new().write(true).open(OF_A_PROCESS) {
        Ok(file) => Ok(Some(file)),
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
        Err(why) => Err(why),
    }
}

/// Says all of them: a file of a distribution's `root`, and the name. The kernel goes by the files before
/// until the last one is said. One that is gone by now is left out; whoever watches it says the list again.
/// `false` when the kernel takes no names.
pub fn say<'a>(all: impl Iterator<Item = (&'a Root, &'a str, String)>) -> io::Result<bool> {
    let list = match OpenOptions::new().write(true).open(FILES) {
        Ok(list) => list,
        Err(why) if why.kind() == ErrorKind::NotFound => return Ok(false),
        Err(why) => return Err(why),
    };
    write(list, all).map(|()| true)
}

fn write<'a>(
    mut list: impl Write,
    all: impl Iterator<Item = (&'a Root, &'a str, String)>,
) -> io::Result<()> {
    for (root, path, name) in all {
        let Ok(file): Result<File, _> = root.at(path, libc::O_PATH) else {
            continue;
        };
        // In one write, which is one line to the kernel.
        list.write_all(format!("{} {name}\n", file.as_raw_fd()).as_bytes())?;
    }
    list.write_all(b"end\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each write had, and the file that its number was of.
    #[derive(Default)]
    struct Kernel(Vec<(Option<std::path::PathBuf>, String)>);

    impl Write for &mut Kernel {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let line = std::str::from_utf8(bytes).unwrap().trim_end();
            self.0.push(match line.split_once(' ') {
                Some((number, name)) => {
                    let file = std::fs::read_link(format!("/proc/self/fd/{number}")).unwrap();
                    (Some(file), name.to_owned())
                }
                None => (None, line.to_owned()),
            });
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn l_fr28_the_kernel_is_given_each_file_open_and_then_the_end() {
        let folder = std::env::temp_dir().join(format!("dsl-named-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("usr/bin")).unwrap();
        std::fs::write(folder.join("usr/bin/calc"), "").unwrap();
        let root = Root::open(&folder).unwrap();
        let mut kernel = Kernel::default();
        let all = [
            (
                &root,
                "/usr/bin/calc",
                "ubuntu/org.x Calc.desktop".to_owned(),
            ),
            (&root, "/usr/bin/gone", "ubuntu/gone.desktop".to_owned()),
        ];
        write(&mut kernel, all.into_iter()).unwrap();
        let real = std::fs::canonicalize(folder.join("usr/bin/calc")).unwrap();
        assert_eq!(
            kernel.0,
            [
                (Some(real), "ubuntu/org.x Calc.desktop".to_owned()),
                (None, "end".to_owned())
            ]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }
}
