//! Where a distribution's files are on the host, looked at from both sides.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dsl_host_core::{data_files, kernel, layout};

use crate::{shell, Shell};

/// The files of the host in `folder`, and in the folders of it.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            files.extend(files_in(&entry.path()));
        } else {
            files.push(entry.path());
        }
    }
    files
}

/// How much all of these hold. One that goes away meanwhile holds nothing.
fn size_of(files: &[PathBuf]) -> u64 {
    let sizes = files.iter().filter_map(|file| file.metadata().ok());
    sizes.map(|about| about.len()).sum()
}

fn data(shell: &Shell) -> PathBuf {
    layout::data(&shell.state, &shell.id)
}

/// The user writes on the host's drive, not on a disk in a file: each file is one of the host's with
/// the same bytes, what is deleted is the host's again without a command, and `df` says what the
/// drive has.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr15_x_fr6_what_the_user_writes_is_in_files_of_the_host_and_its_room_comes_back() {
    let shell = shell("files");
    shell.say_faults();
    let contents = data(&shell).join(kernel::CONTENTS_FOLDER);
    shell.script(
        "set -e
seq 100000 > numbers
truncate -s 1G hole
echo end >> hole
sync
[ \"$(stat --format=%b hole)\" -lt 2048 ]
[ \"$(du --apparent-size --block-size=1 hole | cut -f1)\" = 1073741828 ]",
    );
    let numbers: Vec<u8> = (1..=100_000)
        .flat_map(|n| format!("{n}\n").into_bytes())
        .collect();
    let same = |file: &PathBuf| std::fs::read(file).is_ok_and(|bytes| bytes == numbers);
    let is_long = |file: &&PathBuf| {
        file.metadata()
            .is_ok_and(|about| about.len() == numbers.len() as u64)
    };
    let found: Vec<_> = files_in(&contents);
    assert_eq!(
        found
            .iter()
            .filter(is_long)
            .filter(|file| same(file))
            .count(),
        1,
        "no file of the host holds what the guest wrote"
    );
    // One cache: a program that maps the file and one that writes it have the same bytes.
    let one = r#"
import mmap, os
file = os.open("one", os.O_RDWR | os.O_CREAT)
os.pwrite(file, b"a" * 10000, 0)
pages = mmap.mmap(file, 10000)
os.pwrite(file, b"written", 5000)
assert pages[5000:5007] == b"written"
pages[9000:9006] = b"mapped"
assert os.pread(file, 6, 9000) == b"mapped"
os.ftruncate(file, 5003)
os.ftruncate(file, 10000)
assert os.pread(file, 5000, 5000) == b"wri" + bytes(4997)
"#;
    shell.must(&["python3", "-c", one]);

    // `df` against the drive. Other programs of the computer write to it meanwhile.
    let said = shell.must(&["df", "--block-size=1", "--output=size,avail", "/"]);
    let said: Vec<u64> = (said.lines().last().unwrap().split_whitespace())
        .map(|number| number.parse().unwrap())
        .collect();
    let (size, free) = data_files::space(&contents).unwrap();
    println!("the guest has {said:?}, and the host {size} and {free}");
    assert!(said[0].abs_diff(size) < 1 << 30);
    assert!(said[1].abs_diff(free) < 1 << 30);
    // No file says that it is a drive's size.
    let names = layout::names(&shell.state, &shell.id);
    assert!(names.metadata().unwrap().len() <= 256 << 20);

    let before = size_of(&files_in(&contents));
    shell.must(&[
        "dd",
        "if=/dev/urandom",
        "of=large",
        "bs=1M",
        "count=1024",
        "conv=fsync",
    ]);
    let with = size_of(&files_in(&contents));
    assert!(with >= before + (1 << 30), "{before} and {with}");
    shell.must(&["rm", "large"]);
    let end = Instant::now() + Duration::from_secs(60);
    while size_of(&files_in(&contents)) > before + (64 << 20) {
        assert!(Instant::now() < end, "the host does not have its room back");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The files of a distribution are not encrypted, and a user who wants some that are has them by Linux's
/// own tools, in a file, as on WSL.
#[test]
#[ignore = "needs DSL's kernel, a distribution's image and the network"]
fn l_fr15_the_users_own_tools_encrypt_a_disk_in_a_file() {
    let shell = shell("encrypted");
    shell.say_faults();
    shell.update();
    shell.must(&["apt-get", "install", "--yes", "cryptsetup-bin"]);
    shell.script(
        "set -e
truncate -s 64M disk
printf word > key
cryptsetup luksFormat --batch-mode --pbkdf-memory 65536 disk key
cryptsetup open --key-file key disk own
mke2fs -q -t ext4 /dev/mapper/own
mount /dev/mapper/own /mnt
echo 'nobody reads this' > /mnt/letter
umount /mnt
cryptsetup close own
! grep -q 'nobody reads this' disk
cryptsetup open --key-file key disk own
mount /dev/mapper/own /mnt
[ \"$(cat /mnt/letter)\" = 'nobody reads this' ]
umount /mnt
cryptsetup close own
rm disk",
    );
}

/// A distribution of DSL's first builds has all its files on one ext4 in a file. It opens with them,
/// and has them as files of the host then. The old one goes only when another start found the new.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr15_a_distribution_with_the_old_disk_opens_with_all_its_files() {
    let shell = shell("old-disk");
    shell.say_faults();
    let (folder, place) = shell.share("made");
    // As the kernel had it: what changed is in `files`, and a file of the publisher's that was
    // deleted is a device there.
    shell.script(&format!(
        "set -e
old=$(mktemp -d /dev/shm/old.XXXXXX)
mkdir -p $old/files/root $old/files/etc $old/files/usr/local/bin $old/work $old/jobs
cd $old/files
seq 100000 > root/numbers
ln root/numbers root/same
ln -s numbers root/link
printf secret > root/owned
chown 1234:5678 root/owned
chmod 4750 root/owned
setfattr -n user.word -v value root/owned 2>/dev/null || python3 -c 'import os; os.setxattr(\"root/owned\", \"user.word\", b\"value\")'
truncate -s 1G root/hole
echo end >> root/hole
touch -d '2020-02-03 04:05:06 UTC' root/numbers
mknod etc/issue.net c 0 0
chmod 700 root
cd /
mke2fs -q -t ext4 -d $old '{place}/data.img' 256M
rm -r $old"
    ));
    shell.power_off();
    let data = data(&shell);
    std::fs::remove_dir_all(&data).unwrap();
    let old_folder = layout::old_data(&shell.state, &shell.id);
    std::fs::create_dir(&old_folder).unwrap();
    let old = old_folder.join(kernel::OLD_DISK_FILE);
    std::fs::copy(folder.join("data.img"), &old).unwrap();
    let before = std::fs::read(&old).unwrap();
    assert!(data_files::is_to_be_carried(&shell.state, &shell.id));

    let look = "set -e
seq 100000 | cmp - numbers
[ \"$(stat --format='%h %i' numbers)\" = \"$(stat --format='%h %i' same)\" ]
[ \"$(stat --format=%h numbers)\" = 2 ]
[ \"$(readlink link)\" = numbers ]
[ \"$(stat --format='%u %g %a' owned)\" = '1234 5678 4750' ]
[ \"$(python3 -c 'import os; print(os.getxattr(\"owned\", \"user.word\").decode())')\" = value ]
[ \"$(cat owned)\" = secret ]
[ \"$(stat --format=%Y numbers)\" = 1580702706 ]
[ \"$(stat --format=%s hole)\" = 1073741828 ]
[ \"$(stat --format=%b hole)\" -lt 2048 ]
[ \"$(tail --lines=1 hole | tr -d '\\0')\" = end ]
[ ! -e /etc/issue.net ]";
    shell.script(look);
    // The old disk is as it was, for as long as nothing else has shown that the new files are there.
    assert!(std::fs::read(&old).unwrap() == before);
    assert!(!files_in(&data.join(kernel::CONTENTS_FOLDER)).is_empty());
    shell.script("echo new > written-after");
    shell.power_off();
    shell.script(&format!("{look}\n[ \"$(cat written-after)\" = new ]"));
    assert!(!old.exists(), "the old disk is still there");
    shell.power_off();
    shell.script(look);
}
