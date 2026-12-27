//! Looks at the disk that a guest gets, without a guest: how long it takes to find its files, how much memory it needs,
//! and what it is as a file, for whoever has a program that reads one. It writes nothing but the file that it is told to.
//!
//! ```text
//! dsw-disk measure [<folder>]...
//! dsw-disk start
//! dsw-disk unread
//! dsw-disk closed <settings> [<settings that are right>]
//! dsw-disk look <words>
//! dsw-disk take <file of the guest's> <file>
//! dsw-disk make <file> [<folder>]...
//! ```
//!
//! A folder is one of the system's, such as `INF`, and without one there are all that a guest gets. A file that ends with
//! `.vhd` is a disk that Windows can attach, and every other one is the volume alone.
//!
//! `look` names the files of a guest that is not running whose path has the words, and `take` copies one of them out:
//! what its system wrote down says more of why something ended than anybody outside sees.
//!
//! `unread` tells what the parts of this computer's system say that nothing here reads, by the names of the elements.
//!
//! `closed` tells which keys in a file of settings the system itself and its administrators may not read, and with a second
//! file only those that they may read there: a start ends where the system is refused its own.
//!
//! `start` gets the disk ready as a guest's start does, with what is kept of it for this user, and says how long it took.

use std::path::Path;
use std::process::ExitCode;

use dsw_nt::closed::{to_administrators, to_the_system};
use dsw_nt::hive::Hive;

const USAGE: &str =
    "usage: dsw-disk measure [<folder>]...\n       dsw-disk start\n       dsw-disk unread\n       dsw-disk closed <settings> [<settings that are right>]\n       dsw-disk look <words>\n       dsw-disk take <file of the guest's> <file>\n       dsw-disk make <file> [<folder>]...";

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        ["start"] => work::as_a_guest(),
        ["unread"] => unread(),
        ["closed", file] => closed(file.as_ref(), None),
        ["closed", file, right] => closed(file.as_ref(), Some(right.as_ref())),
        ["look", words] => work::look(words),
        ["take", path, file] => work::take(path, file.as_ref()),
        ["measure", folders @ ..] => work::start(None, folders),
        ["make", file, folders @ ..] => work::start(Some(file.as_ref()), folders),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("dsw-disk: {why}");
            ExitCode::FAILURE
        }
    }
}

fn unread() -> Result<(), String> {
    println!("parts, times, what");
    for (what, (parts, times)) in dsw_system::unread()? {
        println!("{parts:7} {times:7} {what}");
    }
    Ok(())
}

fn closed(file: &Path, right: Option<&Path>) -> Result<(), String> {
    type Asks = fn(&[u8]) -> dsw_nt::Result<Vec<String>>;
    let read =
        |file: &Path| std::fs::read(file).map_err(|why| format!("{}: {why}", file.display()));
    let file = read(file)?;
    let right = right.map(read).transpose()?;
    let whom: [(&str, Asks); 2] = [
        ("the system", to_the_system),
        ("its administrators", to_administrators),
    ];
    for (who, ask) in whom {
        let mut all = ask(&file)?;
        println!("{} keys that {who} may not read", all.len());
        if let Some(right) = &right {
            let there = ask(right)?;
            println!("and {} in the settings that are right", there.len());
            let hive = Hive::read(right)?;
            all.retain(|path| there.binary_search(path).is_err() && hive.key(path).is_some());
        }
        for path in all {
            println!("  {path}");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
mod work {
    pub fn start(_: Option<&std::path::Path>, _: &[&str]) -> Result<(), String> {
        Err("only a Windows computer has the files of a disk".to_owned())
    }

    pub fn as_a_guest() -> Result<(), String> {
        start(None, &[])
    }

    pub fn look(_: &str) -> Result<(), String> {
        start(None, &[])
    }

    pub fn take(_: &str, _: &std::path::Path) -> Result<(), String> {
        start(None, &[])
    }
}

#[cfg(windows)]
mod work {
    use std::collections::BTreeMap;
    use std::fs::File;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use dsw_nt::linked::Files;
    use dsw_system::folder::Installed;
    use dsw_system::listed;
    use dsw_system::source::{choose, Source};
    use dsw_volume::disk::{end_of_vhd, sectors_of_volume, Disk, BEFORE};
    use dsw_volume::letters;
    use dsw_volume::table::{Form, Table};
    use dsw_volume::volume::Volume;
    use dsw_volume::CLUSTER;
    use dsx_files::bytes::Bytes;

    /// How much is written in one go.
    const PART: u64 = 1 << 20;
    /// What a file has beside what is in use, and how large the disk is that is only measured.
    const FREE: u64 = 64 << 20;
    const LARGE: u64 = 1 << 40;
    /// What this disk is known by. There is one at a time.
    const ID: [u8; 16] = *b"dsw-disk looks a";

    fn system() -> Result<PathBuf, String> {
        match choose(&dsw_system::facts())? {
            Source::Host { folder, .. } => Ok(folder),
            Source::Image { why } => {
                Err(format!("this computer's own files cannot be used: {why}"))
            }
        }
    }

    fn of_the_guest() -> Result<dsw_system::disk::First, String> {
        let disk = dsw_system::first_disk(None, |line| println!("{line}"))?;
        disk.ok_or_else(|| "the guest's system is not this computer's own".to_owned())
    }

    pub fn look(words: &str) -> Result<(), String> {
        let words = words.to_lowercase();
        let files = of_the_guest()?.files();
        let files = files.map_err(|why| format!("the guest's disk: {why}"))?;
        for one in files.iter().filter(|one| !one.is_folder) {
            if one.path.to_lowercase().contains(&words) {
                println!("{}", one.path);
            }
        }
        Ok(())
    }

    pub fn take(path: &str, file: &Path) -> Result<(), String> {
        let disk = of_the_guest()?;
        let failed = |why: std::io::Error| format!("{path}: {why}");
        let files = disk.files().map_err(failed)?;
        let one = files.iter().find(|one| one.path.eq_ignore_ascii_case(path));
        let one = one.ok_or_else(|| format!("the guest has no {path}"))?;
        let bytes = disk.take(one).map_err(failed)?;
        std::fs::write(file, bytes).map_err(|why| format!("{}: {why}", file.display()))
    }

    pub fn as_a_guest() -> Result<(), String> {
        let disk = dsw_system::disk_here()?;
        let begun = Instant::now();
        let volume = disk.open(&|line| println!("{line}"))?;
        println!("the disk was ready after {:?}", begun.elapsed());
        times(volume.table, system()?)
    }

    pub fn start(file: Option<&Path>, folders: &[&str]) -> Result<(), String> {
        let system = system()?;
        let folders = if folders.is_empty() {
            &listed::FOLDERS[..]
        } else {
            folders
        };
        let table = |len: u64| -> Result<Table, String> {
            let begun = Instant::now();
            let found = listed::list(&system, folders, None);
            let found = found.map_err(|why| format!("{}: {why}", system.display()))?;
            let (files, names) = (found.tree.nodes.len(), found.tree.names.len());
            let rights = found.tree.rights.len();
            println!("{files} files and folders with {names} names and {rights} kinds of rights");
            println!("they were found in {:?}", begun.elapsed());
            let spent = found.spent;
            println!(
                "of all processors together: {} folders were read in {:?}, and {} files opened in {:?}",
                spent.folders, spent.on_folders, spent.opened, spent.on_opened
            );
            say_left_out(&found.left_out);
            let large = Installed(system.clone()).file(letters::FILE);
            let large = large.and_then(|file| letters::large(&file));
            let form = Form {
                sectors: sectors_of_volume(len).ok_or("the disk is too small")?,
                before: BEFORE,
                serial: 0x4453_5700_0000_0001,
                name: "Windows".to_owned(),
                letters: large.ok_or_else(|| format!("the system has no {}", letters::FILE))?,
                made: found.tree.nodes[0].times.made,
            };
            let begun = Instant::now();
            let table = Table::new(found.tree, form)?;
            println!("their places were found in {:?}", begun.elapsed());
            println!("the file with the places has {} KiB", table.len() / 1024);
            println!("{} MiB of the volume are in use", table.used() >> 20);
            Ok(table)
        };
        let first = table(LARGE)?;
        let Some(file) = file else {
            return times(first, system);
        };
        // A volume has bits for all of it and is otherwise the same, so the second is no larger than this.
        let len = (first.used() + FREE + BEFORE * 1024).next_multiple_of(PART);
        drop(first);
        println!("again, for a file of {} MiB", len >> 20);
        let volume = Volume {
            table: table(len)?,
            contents: listed::Held::new(system.clone(), PathBuf::new()),
        };
        let failed = |why: std::io::Error| format!("{}: {why}", file.display());
        let mut into = File::create_new(file).map_err(failed)?;
        let mut write = |from: &dyn Bytes, len: u64| -> Result<(), String> {
            for at in (0..len).step_by(PART as usize) {
                let part = from.take(at, PART.min(len - at) as usize);
                let part = part.map_err(|why| format!("reading the disk at {at:#x}: {why}"))?;
                into.write_all(&part).map_err(failed)?;
            }
            Ok(())
        };
        let is_disk = file
            .extension()
            .is_some_and(|it| it.eq_ignore_ascii_case("vhd"));
        if is_disk {
            let sectors = volume.len() / 512;
            let disk = Disk::new(volume, sectors, ID, ID);
            write(&disk, disk.len())?;
            into.write_all(&end_of_vhd(disk.len(), ID))
                .map_err(failed)?;
        } else {
            write(&volume, volume.len())?;
        }
        println!("written");
        Ok(())
    }

    fn say_left_out(all: &[(PathBuf, String)]) {
        let mut by_why: BTreeMap<&str, (usize, &Path)> = BTreeMap::new();
        for (path, why) in all {
            by_why.entry(why).or_insert((0, path)).0 += 1;
        }
        for (why, (count, first)) in by_why {
            println!("left out {count}, such as {}: {why}", first.display());
        }
    }

    /// How long it takes to work out what NTFS keeps of the files. What the files hold is not read.
    fn times(table: Table, system: PathBuf) -> Result<(), String> {
        let volume = Volume {
            table,
            contents: listed::Held::new(system, PathBuf::new()),
        };
        // The first record is right behind the first sectors.
        let (first, all) = (2 * CLUSTER, u64::from(volume.table.records()));
        let begun = Instant::now();
        let mut count = 0;
        for record in (0..all).step_by(4) {
            let part = volume.take(first + record * 1024, CLUSTER as usize);
            part.map_err(|why| why.to_string())?;
            count += 1;
        }
        let each = begun.elapsed() / count;
        println!("{count} parts of {CLUSTER} bytes with four records each were worked out, one in {each:?}");
        Ok(())
    }
}
