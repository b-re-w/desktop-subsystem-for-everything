//! The features of a distribution, from its own dpkg: which files each package has and what it needs, and where
//! the disk has the files so that those of a package are together.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use dsl_integration_protocol::packages;
use dsx_files::bytes::Bytes;
use dsx_files::features::{next_place, Feature, Places};
use dsx_files::pieces::PIECE;

use super::comes::{Ahead, Disk, BLOCK};

const STATUS: &[u8] = b"var/lib/dpkg/status";
const LISTS: &str = "var/lib/dpkg/info/";
/// Where the apps of the menu are, each in a file `<name>.desktop`.
const APPS: &str = "usr/share/applications/";
/// Folders at the top that are links into `usr`, by whose names dpkg may still list files.
const MOVED: [&[u8]; 4] = [b"bin/", b"lib/", b"lib64/", b"sbin/"];

/// The number of each file by its path, without the first `/`.
type Files = BTreeMap<Vec<u8>, u64>;

/// The features of the image, in the order of the disk, and where its files are. An image without dpkg has
/// none, and its files are where an install writes them.
pub fn features(image: Ahead) -> io::Result<(Vec<Feature>, Places)> {
    let mut files = Files::new();
    let disk = Disk::named(image, None, &mut |path, file| {
        let number = match file {
            Ok(number) => Some(number),
            Err(first) => files.get(plain(first)).copied(),
        };
        if let Some(number) = number {
            files.insert(plain(path).to_vec(), number);
        }
    })?;
    let read = |path: &[u8]| -> io::Result<String> {
        let number = files.get(path);
        let file = disk
            .files()
            .iter()
            .find(|file| Some(&file.file) == number)
            .map(|file| disk.take(file.at, file.size as usize));
        // Names of files in other encodings match nothing, which no package of Ubuntu has.
        file.map_or_else(
            || Ok(String::new()),
            |bytes| Ok(String::from_utf8_lossy(&bytes?).into_owned()),
        )
    };
    let mut all = packages::installed(&read(STATUS)?);
    all.sort_by(|one, other| one.name.cmp(&other.name));

    // Which package has each file. Of several it is the first.
    let mut owners = BTreeMap::new();
    let lists: Vec<_> = (files.range(LISTS.as_bytes().to_vec()..))
        .map(|(path, _)| path)
        .take_while(|path| path.starts_with(LISTS.as_bytes()))
        .filter_map(|path| {
            let name = std::str::from_utf8(path).ok()?;
            let name = name.strip_prefix(LISTS)?.strip_suffix(".list")?;
            // `libc6:amd64.list`
            Some((name.split(':').next()?, path))
        })
        .collect();
    for (name, list) in lists {
        let Ok(package) = all.binary_search_by(|one| one.name.as_str().cmp(name)) else {
            continue;
        };
        for path in read(list)?.lines() {
            if let Some(file) = find(&files, path) {
                owners.entry(file).or_insert(package);
            }
        }
    }

    let mut apps: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let of_apps = files.range(APPS.as_bytes().to_vec()..);
    for (path, file) in of_apps.take_while(|(path, _)| path.starts_with(APPS.as_bytes())) {
        let name = std::str::from_utf8(&path[APPS.len()..]).ok();
        let name = name.and_then(|name| name.strip_suffix(".desktop"));
        if let (Some(name), Some(&package)) = (name, owners.get(file)) {
            // One in a folder there has the folder's name in its own.
            apps.entry(package)
                .or_default()
                .push(name.replace('/', "-"));
        }
    }

    // What Python made of a package's file as that was installed is no package's.
    for (path, file) in &files {
        if let Some(source) = source_of(path).and_then(|source| files.get(&source)) {
            if let Some(&package) = owners.get(source) {
                owners.entry(*file).or_insert(package);
            }
        }
    }

    let mut blocks = vec![0; disk.count()];
    let mut end = BLOCK;
    let mut put = |file: &dsx_files::image::erofs::Later, end: &mut u64| -> io::Result<()> {
        let block =
            u32::try_from(*end / BLOCK).map_err(|_| super::wrong("the disk is too large"))?;
        blocks[file.file as usize] = block;
        *end += file.size.next_multiple_of(BLOCK);
        Ok(())
    };
    let mut of: BTreeMap<usize, Vec<_>> = BTreeMap::new();
    for file in disk.files() {
        match owners.get(&file.file) {
            Some(package) => of.entry(*package).or_default().push(file),
            None => put(file, &mut end)?,
        }
    }
    let numbers: BTreeMap<String, u32> =
        (all.iter()).map(|one| one.name.clone()).zip(0..).collect();
    let mut features = Vec::with_capacity(all.len());
    for (number, package) in all.into_iter().enumerate() {
        end = next_place(end);
        let start = end;
        for file in of.remove(&number).unwrap_or_default() {
            put(file, &mut end)?;
        }
        let needs: BTreeSet<u32> = (package.needs.iter())
            .filter_map(|need| numbers.get(need).copied())
            .collect();
        features.push(Feature {
            name: package.name,
            pieces: start / PIECE..end.div_ceil(PIECE),
            needs: needs.into_iter().collect(),
            apps: apps.remove(&number).unwrap_or_default(),
        });
    }
    let end = next_place(end);
    Ok((features, Places { blocks, end }))
}

/// The file that `a/__pycache__/b.cpython-312.pyc` was made of: `a/b.py`.
fn source_of(path: &[u8]) -> Option<Vec<u8>> {
    const MADE: &[u8] = b"/__pycache__/";
    let at = path.windows(MADE.len()).rposition(|part| part == MADE)?;
    let name = path[at + MADE.len()..].strip_suffix(b".pyc")?;
    let end = name.windows(9).position(|part| part == b".cpython-")?;
    Some([&path[..at], b"/", &name[..end], b".py"].concat())
}

fn plain(path: &[u8]) -> &[u8] {
    path.strip_prefix(b"/").unwrap_or(path)
}

fn find(files: &Files, path: &str) -> Option<u64> {
    let path = plain(path.as_bytes());
    if let Some(file) = files.get(path) {
        return Some(*file);
    }
    MOVED.iter().find(|moved| path.starts_with(moved))?;
    files.get(&[b"usr/", path].concat()).copied()
}

#[cfg(test)]
mod tests {
    use super::super::squashfs::tests::of_files;
    use super::*;
    use std::sync::Arc;

    #[test]
    fn x_fr38_what_python_made_of_a_file_is_of_that_files_package() {
        let made = b"usr/lib/python3/json/__pycache__/decoder.cpython-312.opt-1.pyc";
        assert_eq!(source_of(made).unwrap(), b"usr/lib/python3/json/decoder.py");
        assert_eq!(source_of(b"usr/lib/python3/json/decoder.py"), None);
        assert_eq!(source_of(b"a/__pycache__/b.txt"), None);
    }

    #[test]
    fn x_fr38_the_features_are_the_packages_and_each_has_its_files_together() {
        let status = b"Package: tool\nStatus: install ok installed\nDepends: base\n\n\
                       Package: base\nStatus: install ok installed\n\n\
                       Package: meta\nStatus: install ok installed\nDepends: tool\n";
        let big = vec![7; 70_000];
        // In the order of a squashfs, by their names.
        let info = |name: &str| format!("var/lib/dpkg/info/{name}.list");
        let (base, meta, tool) = (info("base:amd64"), info("meta"), info("tool"));
        let image = of_files(&[
            ("a", b"nobody's"),
            ("b", &big),
            ("usr/lib/c", b"of base"),
            ("usr/lib/d", b"of tool"),
            ("usr/lib/empty", b""),
            (
                "usr/share/applications/org.tool.desktop",
                b"[Desktop Entry]\n",
            ),
            (&base, b"/.\n/usr/lib/c\n/usr/lib/empty\n"),
            (&meta, b"/.\n"),
            (
                &tool,
                b"/b\n/lib/d\n/not/there\n/usr/share/applications/org.tool.desktop\n",
            ),
            ("var/lib/dpkg/status", status),
        ]);
        let whole = Disk::of(Ahead::of(Arc::new(image.clone())).unwrap(), None).unwrap();
        let (features, places) = features(Ahead::of(Arc::new(image.clone())).unwrap()).unwrap();
        let names: Vec<_> = features.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["base", "meta", "tool"]);
        let pieces: Vec<_> = features.iter().map(|one| one.pieces.clone()).collect();
        assert_eq!(pieces, [1..2, 2..2, 2..4]);
        assert_eq!(features[1].needs, [2]);
        assert_eq!(features[2].needs, [0]);
        assert_eq!(features[2].apps, ["org.tool"]);
        assert!(features[0].apps.is_empty());

        // The files are the same, wherever they are.
        let disk = Disk::of(Ahead::of(Arc::new(image)).unwrap(), Some(&places)).unwrap();
        let files = |disk: &Disk| {
            let bytes = disk.take(0, disk.length() as usize).unwrap();
            let all = super::super::erofs::read::all(&bytes);
            let all = all
                .into_iter()
                .map(|(path, file)| (path, file.mode, file.data));
            all.filter(|(_, mode, _)| mode & 0o170_000 == 0o100_000)
                .collect::<Vec<_>>()
        };
        assert_eq!(files(&disk), files(&whole));
        let of_tool = disk.take(2 * PIECE, 70_000).unwrap();
        assert!(of_tool == big);
    }
}
