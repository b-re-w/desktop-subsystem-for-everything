//! Writes a distribution to a tarball, as its own programs see its files.
//!
//! The guest's kernel reads them, so owners, modes, attributes and links are right on every host: DSL's
//! kernel starts with this one distribution, and the guest's first program writes the tarball over a
//! link instead of starting it. The distribution does not run meanwhile.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use dsl_base_protocol::files::{
    EXPORT_BYTES, EXPORT_DONE, EXPORT_FAILED, EXPORT_LINK, EXPORT_WORD,
};
use dsx_memory::host_facts::HostFacts;
use dsx_process::link_listener::Carries;
use dsx_transport::{Connection, Listener};

#[cfg(windows)]
use dsx_memory::host_facts::host::ComputerFacts as Facts;
#[cfg(target_os = "macos")]
use dsx_memory::host_facts::host::MacFacts as Facts;
#[cfg(target_os = "linux")]
use dsx_memory::host_facts::host::ProcFacts as Facts;

use crate::channels::{self, Caller};
use crate::kernel::{self, Distribution, Start};
use crate::parts::{service_user, Given};
use crate::running;
use crate::{container, data_files, install, layout, updating};

/// How a tarball is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compress {
    Not,
    Gzip,
    Xz,
}

/// Exports the distribution `id` to the file `to`, which is there whole or not at all, or to `output`
/// without one.
pub fn export(
    state: &Path,
    id: &str,
    to: Option<&Path>,
    output: &mut dyn Write,
    compress: Compress,
) -> Result<(), String> {
    let Some(to) = to else {
        return write(state, id, output, compress);
    };
    if to.exists() {
        return Err(format!("{} is there already", to.display()));
    }
    let mut name = to.as_os_str().to_owned();
    name.push(".partial");
    let partial = PathBuf::from(name);
    let at = |why: io::Error| format!("{}: {why}", partial.display());
    let file = File::create(&partial).map_err(at)?;
    let done = write(state, id, &mut &file, compress)
        .and_then(|()| file.sync_all().map_err(at))
        .and_then(|()| {
            drop(file);
            std::fs::rename(&partial, to).map_err(|why| format!("{}: {why}", to.display()))
        });
    if done.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    done
}

fn write(state: &Path, id: &str, to: &mut dyn Write, compress: Compress) -> Result<(), String> {
    let said = |why: io::Error| why.to_string();
    let mut to = BufWriter::with_capacity(1 << 20, to);
    match compress {
        Compress::Not => read(state, id, &mut to)?,
        Compress::Gzip => {
            let level = flate2::Compression::default();
            let mut gzip = flate2::write::GzEncoder::new(&mut to, level);
            read(state, id, &mut gzip)?;
            gzip.finish().map_err(said)?;
        }
        Compress::Xz => {
            let options = lzma_rust2::XzOptions::default();
            let mut xz = lzma_rust2::XzWriter::new(&mut to, options).map_err(said)?;
            read(state, id, &mut xz)?;
            xz.finish().map_err(said)?;
        }
    }
    to.flush().map_err(said)
}

/// Has the guest write the tarball of `id` to `to`.
fn read(state: &Path, id: &str, to: &mut dyn Write) -> Result<(), String> {
    updating::check()?;
    let still = install::hold_still(state, "exported")?;
    let failed = |why: io::Error| format!("{id}: {why}");
    channels::make_folders(state).map_err(failed)?;
    let old = data_files::ready(state, id).map_err(failed)?;
    let distribution = Distribution {
        id: id.to_owned(),
        system: layout::system(state, id),
        data: layout::data(state, id),
        old,
    };
    let own = std::env::current_exe().map_err(failed)?;
    let programs = own.parent().ok_or("this program is in no folder")?;
    let memory_mb = Facts
        .physical_memory_kb()
        .ok_or("the computer does not say how much memory it has")?
        >> 10;
    let link = channels::link(state, EXPORT_LINK);
    let mut listener = channels::bind(&link, Carries::Frames, Caller::Guest)?;
    let given = Given {
        arguments: service_user()?,
        words: vec![format!("{EXPORT_WORD}{id}")],
        ..Given::default()
    };
    let program = programs.join(format!("dsl-kernel{}", std::env::consts::EXE_SUFFIX));
    let plan = kernel::plan(&Start {
        program: &program,
        image: &layout::kernel_image(programs),
        first_files: &layout::first_files(programs),
        container: &container::name().map_err(failed)?,
        memory_mb,
        report: false,
        distributions: &[distribution],
        links: &[(EXPORT_LINK.to_owned(), link)],
        given: &given,
    })
    .map_err(|why| why.to_string())?;
    let mut command = Command::new(&plan.program);
    // What the guest says goes nowhere: this program's output may be the tarball. What goes wrong with
    // that comes over the link.
    command
        .args(&plan.arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    let mut kernel = still
        .start(state, &mut command)
        .map_err(|why| format!("starting {}: {why}", plan.program.display()))?;
    // Its end is the guest's power button.
    let input = kernel.stdin.take();
    let closer = listener.closer();
    let (taken, status) = std::thread::scope(|scope| {
        let ended = scope.spawn(move || {
            let status = kernel.wait();
            // A guest that ended early may never have connected.
            closer.close();
            status
        });
        let taken = match listener.accept(None) {
            Ok(mut guest) => take(&mut *guest, to),
            Err(_) => Err("the guest ended before it wrote anything".to_owned()),
        };
        drop(input);
        (taken, ended.join())
    });
    taken.map_err(|why| format!("{id} could not be exported: {why}"))?;
    match status {
        Ok(Ok(status)) if status.success() => Ok(()),
        // All of the tarball came, and the user's files are the guest's to close well.
        Ok(Ok(status)) => {
            let how = running::how_ended(status);
            eprintln!("dsl: the guest did not end well after the export ({how})");
            Ok(())
        }
        Ok(Err(why)) => Err(why.to_string()),
        Err(_) => Err("waiting for the guest failed".to_owned()),
    }
}

/// Writes what the guest sends until it says that this is all.
fn take(guest: &mut dyn Connection, to: &mut dyn Write) -> Result<(), String> {
    loop {
        let frame = guest
            .recv(None)
            .map_err(|_| "the guest ended in the middle of it".to_owned())?;
        match frame.split_first() {
            Some((&EXPORT_BYTES, bytes)) => to.write_all(bytes).map_err(|why| why.to_string())?,
            Some((&EXPORT_DONE, _)) => return Ok(()),
            Some((&EXPORT_FAILED, why)) => return Err(String::from_utf8_lossy(why).into_owned()),
            _ => return Err("the guest sent something else".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr14_an_export_is_whole_only_when_the_guest_says_so() {
        for (last, wanted) in [
            (Some(vec![EXPORT_DONE]), Ok(())),
            (
                Some([&[EXPORT_FAILED][..], b"no room"].concat()),
                Err("no room"),
            ),
            (None, Err("the guest ended in the middle of it")),
        ] {
            let (mut host, mut guest) = dsx_transport::memory::connection_pair();
            guest.send(&[EXPORT_BYTES, b'a', b'b']).unwrap();
            guest.send(&[EXPORT_BYTES, b'c']).unwrap();
            if let Some(last) = last {
                guest.send(&last).unwrap();
            }
            drop(guest);
            let mut to = Vec::new();
            let done = take(&mut host, &mut to);
            assert_eq!(done, wanted.map_err(str::to_owned));
            assert_eq!(to, b"abc");
        }
    }

    #[test]
    fn l_fr14_no_file_is_written_over_and_a_failed_export_leaves_none() {
        let folder = std::env::temp_dir().join(format!("dsl-export-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("mine.tar");
        let try_export = || export(&folder, "mine", Some(&file), &mut io::sink(), Compress::Not);
        std::fs::write(&file, "the user's").unwrap();
        assert!(try_export().unwrap_err().contains("already"));
        assert_eq!(std::fs::read(&file).unwrap(), b"the user's");
        std::fs::remove_file(&file).unwrap();
        // There is no such distribution.
        assert!(try_export().is_err());
        assert!(!file.exists() && !folder.join("mine.tar.partial").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
