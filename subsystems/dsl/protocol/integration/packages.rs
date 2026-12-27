//! What dpkg says of a distribution's packages (`/var/lib/dpkg/status`), for the host, which makes the list of a
//! distribution's features of it, and for the guest, which tells the host what its user installed.

use std::collections::BTreeMap;

use crate::Package;

/// The installed packages, each with those it does not work without. Where one of several is enough it is the
/// first that is installed. What a package needs and is not there is left out.
pub fn installed(status: &str) -> Vec<Package> {
    struct Said<'a> {
        name: &'a str,
        needs: Vec<&'a str>,
    }
    let mut all = Vec::new();
    // Who is or provides each name. A package itself comes before one that provides its name.
    let (mut own, mut provided) = (BTreeMap::new(), BTreeMap::new());
    for package in status.split("\n\n") {
        let field = |name: &str| {
            package.lines().find_map(|line| {
                let (found, value) = line.split_once(':')?;
                found.eq_ignore_ascii_case(name).then(|| value.trim())
            })
        };
        let is_installed = field("Status").is_some_and(|status| status.ends_with(" installed"));
        let (true, Some(name)) = (is_installed, field("Package")) else {
            continue;
        };
        own.insert(name, name);
        for other in field("Provides").unwrap_or_default().split(',') {
            provided.entry(bare(other)).or_insert(name);
        }
        let needs = ["Pre-Depends", "Depends"].into_iter().filter_map(field);
        let needs = needs.flat_map(|needs| needs.split(',')).collect();
        all.push(Said { name, needs });
    }
    let find = |name: &str| own.get(name).or_else(|| provided.get(name)).copied();
    let one = |said: &Said<'_>| {
        let found = said.needs.iter().filter_map(|need| {
            let mut enough = need.split('|').map(bare);
            enough.find_map(find)
        });
        let mut needs: Vec<String> = found
            .filter(|need| *need != said.name)
            .map(str::to_owned)
            .collect();
        needs.sort_unstable();
        needs.dedup();
        Package {
            name: said.name.to_owned(),
            needs,
        }
    };
    all.iter().map(one).collect()
}

/// The name in `libc6:any (>= 2.38)`.
fn bare(need: &str) -> &str {
    let need = need.trim();
    need.split([' ', '(', ':', '[']).next().unwrap_or(need)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr38_packages_are_read_with_what_they_need() {
        let status = "Package: a\nStatus: install ok installed\nArchitecture: amd64\n\
                      Pre-Depends: libc6 (>= 2.38)\nDepends: x | mail-server, b:any (= 1), gone, a\n\
                      Description: of a\n Depends: no field\n\n\
                      Package: b\nStatus: hold ok installed\n\n\
                      Package: gone\nStatus: deinstall ok config-files\n\n\
                      Package: libc6\nStatus: install ok installed\n\n\
                      Package: postfix\nStatus: install ok installed\nProvides: mail-server, mta (= 1)\n";
        let found = installed(status);
        let names: Vec<_> = found.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "libc6", "postfix"]);
        assert_eq!(found[0].needs, ["b", "libc6", "postfix"]);
        assert!(found[1..].iter().all(|one| one.needs.is_empty()));
        assert!(installed("").is_empty());
    }
}
