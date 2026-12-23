//! Packs the first files of DSL's guest, which the kernel unpacks before it starts `/init`.
//!
//! `dsl-first-files <archive> <dsl-init> [<part>=<folder>]...`
//!
//! The archive holds `dsl-init` as `/init` and as `/sbin/poweroff`, and each part's folder as
//! `/dsl/<part>/`. It is a cpio archive of the form the kernel reads ("newc"), written here so
//! that it is the same bytes on every host and needs no administrator: every file is root's, and
//! no time is kept.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::process::ExitCode;

const FOLDER: u32 = 0o040_755;
const PROGRAM: u32 = 0o100_755;
const PLAIN: u32 = 0o100_644;
const LINK: u32 = 0o120_777;

/// The files by their paths, so a folder comes before what is in it.
type Files = BTreeMap<String, (u32, Vec<u8>)>;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [archive, init, parts @ ..] = arguments.as_slice() else {
        eprintln!("usage: dsl-first-files <archive> <dsl-init> [<part>=<folder>]...");
        return ExitCode::from(2);
    };
    match gather(Path::new(init), parts).and_then(|files| std::fs::write(archive, pack(&files))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dsl-first-files: {error}");
            ExitCode::FAILURE
        }
    }
}

fn gather(init: &Path, parts: &[String]) -> io::Result<Files> {
    let read = |path: &Path| {
        std::fs::read(path)
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
    };
    let mut files = Files::from([
        ("dsl".to_owned(), (FOLDER, Vec::new())),
        ("init".to_owned(), (PROGRAM, read(init)?)),
        ("sbin".to_owned(), (FOLDER, Vec::new())),
        ("sbin/poweroff".to_owned(), (LINK, b"/init".to_vec())),
    ]);
    for part in parts {
        let (name, folder) = part
            .split_once('=')
            .filter(|(name, _)| !name.is_empty() && !name.contains(['/', '\\', '.']))
            .ok_or_else(|| io::Error::other(format!("{part} is not <part>=<folder>")))?;
        walk(Path::new(folder), &format!("dsl/{name}"), &mut files)?;
    }
    Ok(files)
}

fn walk(folder: &Path, name: &str, files: &mut Files) -> io::Result<()> {
    files.insert(name.to_owned(), (FOLDER, Vec::new()));
    let entries = std::fs::read_dir(folder)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", folder.display())))?;
    for entry in entries {
        let entry = entry?;
        let own = entry.file_name();
        let own = own
            .to_str()
            .ok_or_else(|| io::Error::other(format!("{own:?} is no name of a file of DSL's")))?;
        let name = format!("{name}/{own}");
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), &name, files)?;
        } else if kind.is_symlink() {
            let target = std::fs::read_link(entry.path())?;
            let target = target.to_string_lossy().replace('\\', "/");
            files.insert(name, (LINK, target.into_bytes()));
        } else {
            let bytes = std::fs::read(entry.path())?;
            // Not every host's files say whether they are programs, so what is in them does.
            let mode = match bytes.starts_with(b"\x7fELF") || bytes.starts_with(b"#!") {
                true => PROGRAM,
                false => PLAIN,
            };
            files.insert(name, (mode, bytes));
        }
    }
    Ok(())
}

fn pack(files: &Files) -> Vec<u8> {
    let mut archive = Vec::new();
    for (number, (name, (mode, bytes))) in files.iter().enumerate() {
        entry(&mut archive, number as u32 + 1, name, *mode, bytes);
    }
    entry(&mut archive, 0, "TRAILER!!!", 0, &[]);
    archive
}

fn entry(archive: &mut Vec<u8>, number: u32, name: &str, mode: u32, bytes: &[u8]) {
    let links = if mode & 0o170_000 == 0o040_000 { 2 } else { 1 };
    // The file's number, mode, owner, group, links, time, size, its disk's two numbers, its own
    // two as a device, the length of its name, and a sum that this form leaves out.
    let fields = [
        number,
        mode,
        0,
        0,
        links,
        0,
        bytes.len() as u32,
        0,
        0,
        0,
        0,
        name.len() as u32 + 1,
        0,
    ];
    archive.extend_from_slice(b"070701");
    for field in fields {
        archive.extend_from_slice(format!("{field:08x}").as_bytes());
    }
    archive.extend_from_slice(name.as_bytes());
    archive.push(0);
    align(archive);
    archive.extend_from_slice(bytes);
    align(archive);
}

fn align(archive: &mut Vec<u8>) {
    archive.resize(archive.len().next_multiple_of(4), 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr1_the_first_files_are_a_newc_archive() {
        let base = std::env::temp_dir().join(format!("dsl-first-files-{}", std::process::id()));
        std::fs::create_dir_all(base.join("part/bin")).unwrap();
        std::fs::write(base.join("init"), b"\x7fELF init").unwrap();
        std::fs::write(base.join("part/bin/run"), b"#!/bin/sh\n").unwrap();
        std::fs::write(base.join("part/data"), b"data").unwrap();
        let part = format!("windows={}", base.join("part").display());
        let files = gather(&base.join("init"), &[part]).unwrap();
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "dsl",
                "dsl/windows",
                "dsl/windows/bin",
                "dsl/windows/bin/run",
                "dsl/windows/data",
                "init",
                "sbin",
                "sbin/poweroff"
            ]
        );
        assert_eq!(files["dsl/windows/bin/run"].0, PROGRAM);
        assert_eq!(files["dsl/windows/data"].0, PLAIN);
        let archive = pack(&files);
        assert_eq!(archive.len() % 4, 0);
        // The first entry: its header, its name with a zero, filled up to four bytes.
        assert!(archive.starts_with(b"07070100000001000041ed"));
        assert_eq!(&archive[110..114], b"dsl\0");
        assert_eq!(&archive[116..122], b"070701");
        assert_eq!(
            archive,
            pack(
                &gather(
                    &base.join("init"),
                    &[format!("windows={}", base.join("part").display())]
                )
                .unwrap()
            )
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_part_has_a_plain_name() {
        let init = std::env::current_exe().unwrap();
        assert!(gather(&init, &["../x=.".to_owned()]).is_err());
        assert!(gather(&init, &["windows".to_owned()]).is_err());
    }
}
