//! A distribution that goes to a tarball and comes back.

use crate::{given, program, shell, Shell};

/// Says all that is known of every file, in a fixed order: of the ones that the distribution's programs
/// do not write by themselves.
const LOOK: &str = r#"
import hashlib, os, stat
skipped = ("/dev", "/proc", "/sys", "/run", "/tmp", "/var/tmp", "/var/log", "/var/cache",
           "/var/lib/systemd", "/var/lib/dbus", "/root/.cache")
for folder, folders, files in os.walk("/"):
    folders[:] = sorted(f for f in folders
                        if not os.path.join(folder, f).startswith(skipped))
    for name in sorted(folders + files):
        path = os.path.join(folder, name)
        about = os.lstat(path)
        said = [ascii(path), oct(about.st_mode), about.st_uid, about.st_gid]
        said += sorted((n, os.getxattr(path, n, follow_symlinks=False))
                       for n in os.listxattr(path, follow_symlinks=False))
        if stat.S_ISLNK(about.st_mode):
            said.append(ascii(os.readlink(path)))
        if stat.S_ISREG(about.st_mode):
            said += [about.st_size, about.st_nlink]
            if about.st_size < 1 << 24:
                with open(path, "rb") as file:
                    said.append(hashlib.sha256(file.read()).hexdigest())
        print(*said)
"#;

/// Runs `dsl` with the test's state, and gives how it went and what it said.
fn dsl(shell: &Shell, words: &[&str]) -> std::process::Output {
    let done = program(&shell.programs, "dsl")
        .arg("--state")
        .arg(&shell.state)
        .args(words)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    Shell::show(&format!("dsl {words:?}"), &done);
    done
}

fn must(shell: &Shell, words: &[&str]) {
    assert!(dsl(shell, words).status.success(), "dsl {words:?}");
}

fn look(shell: &Shell) -> Vec<String> {
    let said = shell.must(&["python3", "-c", LOOK]);
    said.lines().map(str::to_owned).collect()
}

fn same(one: &[String], other: &[String]) {
    let only = |these: &[String], those: &[String]| {
        let those: std::collections::BTreeSet<_> = those.iter().collect();
        let only = these.iter().filter(|line| !those.contains(line));
        only.take(40).cloned().collect::<Vec<_>>()
    };
    let (gone, new) = (only(one, other), only(other, one));
    assert!(
        gone.is_empty() && new.is_empty(),
        "before: {gone:#?}\nafter: {new:#?}"
    );
    assert!(one.len() > 1000, "only {} files", one.len());
}

/// What a user has that a tarball has to keep: owners, modes, attributes, links, holes, a file that was
/// deleted and a service that was turned on.
fn write_files(shell: &Shell) {
    shell.script(
        "set -e
mkdir -p /srv/tree
cd /srv/tree
seq 100000 > numbers
ln numbers same
ln -s numbers link
ln -s /nowhere/at/all broken
echo x > \"$(printf 'a name\\twith\\nmuch')\"
mkdir -p \"$(printf 'long%.0s' $(seq 60))\"
echo y > \"$(printf 'long%.0s' $(seq 60))/file\"
printf secret > owned
chown 1234:3000000 owned
chmod 4750 owned
python3 -c 'import os; os.setxattr(\"owned\", \"user.word\", b\"a\\nb=\\0\")'
mkfifo pipe
truncate -s 1G hole
echo end >> hole
rm /etc/issue.net
cat > /etc/systemd/system/came-along.service <<END
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/true
[Install]
WantedBy=multi-user.target
END
systemctl enable came-along.service",
    );
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr14_an_exported_distribution_is_the_same_under_another_name() {
    let mut shell = shell("tarball");
    shell.say_faults();
    write_files(&shell);
    let before = look(&shell);
    let file = shell.state.join("own.tar.gz");
    let file = file.to_str().unwrap().to_owned();
    // It runs, and nobody is at a terminal to be asked.
    let refused = dsl(&shell, &["export", &shell.id, &file]);
    assert!(!refused.status.success());
    shell.power_off();
    must(&shell, &["export", &shell.id, &file, "--gzip"]);
    must(&shell, &["import", "copied", &file]);
    let taken = dsl(&shell, &["import", "copied", &file]);
    assert!(!taken.status.success());
    must(&shell, &["remove", &shell.id]);
    std::fs::remove_file(&file).unwrap();

    // A shell opens in the distribution that is there.
    shell.id = "copied".to_owned();
    same(&before, &look(&shell));
    shell.script(
        "set -e
cd /srv/tree
[ \"$(stat --format=%i numbers)\" = \"$(stat --format=%i same)\" ]
[ -p pipe ]
[ ! -e /etc/issue.net ]",
    );
    shell.wait_for_unit("came-along.service", "active");
    // Once it is the user's, turning it off holds.
    shell.must(&["systemctl", "disable", "came-along.service"]);
    shell.power_off();
    let state = shell.states(&["came-along.service"]);
    assert_eq!(state, ["inactive"]);
}

/// What the user has already needs no network: the publisher's image, by itself, and any tarball of a
/// distribution's files, which another tool made.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr14_a_distribution_is_made_of_a_file_that_the_user_has() {
    let mut shell = shell("own-file");
    let image = given("DSL_TEST_IMAGE");
    must(&shell, &["remove", &shell.id]);
    must(&shell, &["install", "--from-file", image.to_str().unwrap()]);
    let has_it = || {
        let listed = dsl(&shell, &["list"]).stdout;
        let listed = String::from_utf8_lossy(&listed).into_owned();
        listed.contains(&format!("* {}", shell.id))
    };
    assert!(has_it());
    must(&shell, &["remove", &shell.id]);
    assert!(!has_it());

    let made = program(&shell.programs, "dsl")
        .arg("--state")
        .arg(&shell.state)
        .args(["import", "mine", "-"])
        .stdin(std::fs::File::open(&image).unwrap())
        .status()
        .unwrap();
    assert!(made.success());
    shell.id = "mine".to_owned();
    assert_eq!(shell.must(&["cat", "/proc/1/comm"]).trim(), "systemd");
}
