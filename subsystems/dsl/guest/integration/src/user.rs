//! The user of a distribution: who the host's user is there. The host's programs open its apps
//! and its files as this user, and the folders the host shares are this user's.

use crate::tree::Tree;

/// The most `/etc/passwd` is read of.
const MOST: usize = 4 * 1024 * 1024;

/// The numbers people have, as distributions give them out.
const PEOPLE: std::ops::Range<u32> = 1000..60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
}

/// The first person of the distribution, or root when it has none.
pub fn find(tree: &dyn Tree) -> User {
    let text = tree.text("/etc/passwd", MOST).unwrap_or_default();
    parse(&text).unwrap_or(User {
        name: "root".into(),
        uid: 0,
        gid: 0,
        home: "/root".into(),
    })
}

fn parse(passwd: &str) -> Option<User> {
    passwd
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split(':').collect();
            let [name, _, uid, gid, _, home, _] = parts[..] else {
                return None;
            };
            let user = User {
                name: name.to_owned(),
                uid: uid.parse().ok()?,
                gid: gid.parse().ok()?,
                home: home.trim_end_matches('/').to_owned(),
            };
            let real = home.starts_with('/') && !home.split('/').any(|part| part == "..");
            (PEOPLE.contains(&user.uid) && real && !user.home.is_empty()).then_some(user)
        })
        .min_by_key(|user| user.uid)
}

/// The language the distribution is set to (`ko_KR`), or an empty text.
pub fn language(tree: &dyn Tree) -> String {
    ["/etc/locale.conf", "/etc/default/locale"]
        .iter()
        .filter_map(|path| tree.text(path, MOST))
        .find_map(|text| {
            let set = text.lines().find_map(|line| line.strip_prefix("LANG="))?;
            let set = set.trim_matches(['"', '\'']);
            Some(set.split('.').next().unwrap_or(set).to_owned())
        })
        .unwrap_or_default()
}

/// The user's folder that programs know as `folder` (`Documents`, `Videos`), below the home. A
/// distribution in another language names it so, and says how in the user's `user-dirs.dirs`.
pub fn standard_folder(tree: &dyn Tree, user: &User, folder: &str) -> String {
    let key = match folder {
        "Downloads" => "XDG_DOWNLOAD_DIR".to_owned(),
        other => format!("XDG_{}_DIR", other.to_ascii_uppercase()),
    };
    let path = format!("{}/.config/user-dirs.dirs", user.home);
    let named = tree.text(&path, MOST).and_then(|text| {
        let value = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix(&key)?.strip_prefix('='))
            .next_back()?
            .trim_matches('"')
            .to_owned();
        let below = value.strip_prefix("$HOME/")?.trim_matches('/').to_owned();
        let plain = !below.is_empty() && !below.split('/').any(|part| part == "..");
        plain.then_some(below)
    });
    named.unwrap_or_else(|| folder.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::Files;

    const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\n\
                          nobody:x:65534:65534::/nonexistent:/usr/sbin/nologin\n\
                          second:x:1001:1001::/home/second:/bin/bash\n\
                          ana:x:1000:100:Ana,,,:/home/ana/:/bin/bash\n";

    #[test]
    fn lfr5_the_hosts_user_is_the_first_person_of_the_distribution() {
        let ana = find(&Files::default().with("/etc/passwd", PASSWD));
        assert_eq!((ana.uid, ana.gid), (1000, 100));
        assert_eq!((ana.name.as_str(), ana.home.as_str()), ("ana", "/home/ana"));
        assert_eq!(find(&Files::default()).home, "/root");
    }

    #[test]
    fn x_fr21_a_standard_folder_has_the_name_the_distribution_gave_it() {
        let files = Files::default().with("/etc/passwd", PASSWD).with(
            "/home/ana/.config/user-dirs.dirs",
            "# made by xdg-user-dirs-update\nXDG_DOCUMENTS_DIR=\"$HOME/문서\"\n\
             XDG_DOWNLOAD_DIR=\"$HOME/다운로드\"\nXDG_MUSIC_DIR=\"$HOME/\"\n\
             XDG_VIDEOS_DIR=\"$HOME/../other\"\n",
        );
        let ana = find(&files);
        for (folder, name) in [
            ("Documents", "문서"),
            ("Downloads", "다운로드"),
            // One that is the home itself, or leaves it, is not taken.
            ("Music", "Music"),
            ("Videos", "Videos"),
            ("Desktop", "Desktop"),
        ] {
            assert_eq!(standard_folder(&files, &ana, folder), name);
        }
    }

    #[test]
    fn lfr5_the_distributions_language_is_read() {
        let files = Files::default().with("/etc/default/locale", "LANG=\"ko_KR.UTF-8\"\n");
        assert_eq!(language(&files), "ko_KR");
        assert_eq!(language(&Files::default()), "");
    }
}
