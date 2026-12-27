//! Which parts a new system of an edition has, and which version of each.
//!
//! The files tell of every version that is still there, and of what is only there to be turned on. So:
//!
//! 1. Of the versions of one part or package, the newest is the one that is used.
//! 2. The edition's own package names others, and they name parts. What a user can turn on counts where the package
//!    says that it is on in a new system, and what is only for another one of these where that one is on.
//! 3. A package that names one of these as the one it belongs to counts as well: languages, and what is
//!    delivered apart.
//! 4. A part brings those that it depends on.

use std::collections::{HashMap, HashSet};

use roxmltree::{Document, Node};

use super::packed::text;
use super::{each, version, Store, Told, Version};

/// What a part or a package is, whichever its version. All in small letters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    pub name: String,
    pub key: String,
    /// The processor it is for. `wow64` and `x86` are for programs of 32 bits.
    pub processor: String,
    pub language: String,
}

/// Of no language, or of whichever.
const NEUTRAL: &str = "neutral";

impl Id {
    fn of(node: Node) -> Option<Id> {
        let read = |name: &str| node.attribute(name).unwrap_or_default().to_lowercase();
        let name = read("name");
        let language = match read("language") {
            all if all.is_empty() || all == "*" => NEUTRAL.to_owned(),
            language => language,
        };
        (!name.is_empty()).then(|| Id {
            name,
            key: read("publicKeyToken"),
            processor: read("processorArchitecture"),
            language,
        })
    }

    /// Whether whoever names `self` means `other`, which is alike but for the language.
    fn means(&self, other: &Id) -> bool {
        self.language == NEUTRAL || self.language == other.language
    }

    fn without_language(&self) -> [String; 3] {
        [&self.name, &self.key, &self.processor].map(String::clone)
    }
}

/// A part that a new system has.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Part {
    pub id: Id,
    /// The file that tells of it.
    pub file: String,
}

struct Known {
    id: Id,
    /// What else tells two parts of one name apart.
    kind: [String; 2],
    version: Version,
    file: String,
    needs: Vec<Id>,
}

/// One of the things that a package has.
#[derive(Default)]
struct Update {
    name: String,
    /// Whether it is on in a new system.
    is_on: bool,
    /// Of each of these lists, one of the updates or packages is to be on.
    only_with: Vec<Vec<String>>,
    packages: Vec<Id>,
    parts: Vec<Id>,
}

struct Package {
    id: Id,
    belongs_to: Vec<String>,
    updates: Vec<Update>,
}

pub(super) fn below<'a, 'i>(
    node: Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    let below = node.children().filter(Node::is_element);
    below.filter(move |child| child.tag_name().name() == name)
}

fn ids(node: Node) -> Vec<Id> {
    below(node, NAMED).filter_map(Id::of).collect()
}

const NAMED: &str = "assemblyIdentity";

fn update(node: Node) -> Update {
    let mut update = Update {
        name: node.attribute("name").unwrap_or_default().to_lowercase(),
        is_on: true,
        ..Update::default()
    };
    for child in node.children() {
        match child.tag_name().name() {
            "selectable" => {
                let mut said = below(child, "detectNone");
                update.is_on = said.any(|said| said.attribute("default") == Some("true"));
            }
            "applicable" => {
                let with = below(child, "detectUpdate").flat_map(|with| with.children());
                let with: Vec<String> = with
                    .filter_map(|one| Some(one.attribute("name")?.to_lowercase()))
                    .collect();
                if !with.is_empty() {
                    update.only_with.push(with);
                }
            }
            "package" => update.packages.extend(ids(child)),
            "component" | "driver" => update.parts.extend(ids(child)),
            _ => {}
        }
    }
    update
}

fn package(told: &str) -> Result<Package, String> {
    let document = Document::parse(told).map_err(|why| why.to_string())?;
    let root = document.root_element();
    let id = ids(root).into_iter().next().ok_or("it has no name")?;
    let whole: Vec<Node> = below(root, "package").collect();
    let whole = || whole.iter().copied();
    let owners = whole().flat_map(|one| below(one, "parent")).flat_map(ids);
    Ok(Package {
        id,
        belongs_to: owners.map(|owner| owner.name).collect(),
        updates: (whole().flat_map(|one| below(one, "update")))
            .map(update)
            .collect(),
    })
}

fn known(told: &str, file: &str) -> Result<Known, String> {
    let document = Document::parse(told).map_err(|why| why.to_string())?;
    let root = document.root_element();
    let named = below(root, NAMED).next().ok_or("it has no name")?;
    let said = |name: &str| named.attribute(name).unwrap_or_default().to_lowercase();
    let needs = below(root, "dependency").flat_map(|one| one.children());
    Ok(Known {
        id: Id::of(named).ok_or("it has no name")?,
        kind: ["versionScope", "type"].map(said),
        version: version(&said("version")).ok_or("it has no version")?,
        file: file.to_owned(),
        needs: needs.flat_map(ids).collect(),
    })
}

/// Of the packages `files`, whose names say what they are, the newest version of each.
fn newest_packages(files: Vec<String>) -> Vec<String> {
    let mut newest: HashMap<String, (Version, String)> = HashMap::new();
    for file in files {
        let said = (file.strip_suffix(".mum")).and_then(|all| all.rsplit_once('~'));
        let said = said.and_then(|(what, last)| Some((what.to_lowercase(), version(last)?)));
        let Some((what, version)) = said else {
            continue;
        };
        if (newest.get(&what)).is_none_or(|(known, _)| *known < version) {
            newest.insert(what, (version, file));
        }
    }
    let mut files: Vec<String> = newest.into_values().map(|(_, file)| file).collect();
    files.sort_unstable();
    files
}

/// The parts that those of `packages` name that a new system of `edition` has.
fn named_parts(packages: &[Package], edition: &str) -> Result<Vec<Id>, String> {
    let mut alike: HashMap<[String; 3], Vec<usize>> = HashMap::new();
    for (index, one) in packages.iter().enumerate() {
        let like = alike.entry(one.id.without_language()).or_default();
        like.push(index);
    }
    let first = format!("microsoft-windows-{}edition", edition.to_lowercase());
    let first = packages.iter().position(|one| one.id.name == first);
    let first =
        first.ok_or_else(|| format!("the system has no package of the edition {edition}"))?;
    let mut chosen = HashSet::from([first]);
    let mut waiting = vec![first];
    // The names of the updates and packages that are on.
    let mut on: HashSet<&str> = HashSet::new();
    let mut undecided: Vec<&Update> = Vec::new();
    let mut parts = Vec::new();
    loop {
        while let Some(index) = waiting.pop() {
            on.insert(&packages[index].id.name);
            undecided.extend(packages[index].updates.iter().filter(|one| one.is_on));
        }
        let (now, later): (Vec<&Update>, Vec<_>) = undecided.into_iter().partition(|one| {
            let mut all = one.only_with.iter();
            all.all(|with| with.iter().any(|name| on.contains(&**name)))
        });
        undecided = later;
        let mut more: Vec<usize> = Vec::new();
        for update in &now {
            on.insert(&update.name);
            parts.extend(update.parts.iter().cloned());
            for named in &update.packages {
                let like = alike.get(&named.without_language());
                let like = like.into_iter().flatten().copied();
                more.extend(like.filter(|index| named.means(&packages[*index].id)));
            }
        }
        if now.is_empty() {
            // Nothing names any more. Others may name one of these as theirs.
            let theirs = packages.iter().enumerate().filter(|(_, one)| {
                let mut owners = one.belongs_to.iter();
                owners.any(|owner| on.contains(&**owner))
            });
            more.extend(theirs.map(|(index, _)| index));
        }
        more.retain(|index| chosen.insert(*index));
        if now.is_empty() && more.is_empty() {
            return Ok(parts);
        }
        waiting.extend(more);
    }
}

/// Of `all`, the newest version of each that is in `named` or that one of those needs, in the order of their
/// names.
fn with_what_they_need(all: Vec<Known>, named: &[Id]) -> Vec<Part> {
    // Two that differ in the first two numbers of their version are there side by side.
    let mut newest: HashMap<_, Known> = HashMap::new();
    for one in all {
        let [first, second, ..] = one.version;
        let key = (one.id.clone(), one.kind.clone(), [first, second]);
        if (newest.get(&key)).is_none_or(|known| known.version < one.version) {
            newest.insert(key, one);
        }
    }
    let mut alike: HashMap<[String; 3], Vec<&Known>> = HashMap::new();
    for one in newest.values() {
        let like = alike.entry(one.id.without_language()).or_default();
        like.push(one);
    }
    let mut chosen: HashSet<&str> = HashSet::new();
    let mut parts = Vec::new();
    let mut asked: HashSet<&Id> = named.iter().collect();
    let mut waiting: Vec<&Id> = asked.iter().copied().collect();
    while let Some(id) = waiting.pop() {
        for one in alike.get(&id.without_language()).into_iter().flatten() {
            if !id.means(&one.id) || !chosen.insert(&one.file) {
                continue;
            }
            parts.push(Part {
                id: one.id.clone(),
                file: one.file.clone(),
            });
            waiting.extend(one.needs.iter().filter(|needed| asked.insert(needed)));
        }
    }
    parts.sort_unstable();
    parts
}

/// The parts of a new system of `edition`, which `store` tells of. `common` is what its files are like.
pub fn choose(store: &dyn Store, common: &[u8], edition: &str) -> Result<Vec<Part>, String> {
    let read = |told: Told, name: &str| {
        let file = store.read(told, name).map_err(|why| why.to_string())?;
        text(common, file)
    };
    let names = |told: Told| {
        let names = store.names(told);
        names.map_err(|why| format!("the list of the system's {told:?}: {why}"))
    };
    let files = newest_packages(names(Told::Packages)?);
    let packages = each(&files, |file| {
        let read = read(Told::Packages, file).and_then(|told| package(&told));
        read.map_err(|why| format!("{file}: {why}"))
    })?;
    let named = named_parts(&packages, edition)?;
    let mut files = names(Told::Parts)?;
    files.retain(|file| file.ends_with(".manifest"));
    let all = each(&files, |file| {
        let read = read(Told::Parts, file).and_then(|told| known(&told, file));
        read.map_err(|why| format!("{file}: {why}"))
    })?;
    Ok(with_what_they_need(all, &named))
}

#[cfg(test)]
mod tests {
    use super::super::testing::Files;
    use super::*;

    fn id(name: &str, version: &str, language: &str) -> String {
        format!(
            "<assemblyIdentity name='{name}' version='{version}' language='{language}' \
             publicKeyToken='31bf' processorArchitecture='amd64'/>"
        )
    }

    fn any(name: &str) -> String {
        id(name, "1.0.0.0", "*")
    }

    const EDITION: &str = "Microsoft-Windows-ProfessionalEdition";

    fn packages(files: &mut Files) {
        let mut add = |name: &str, version: &str, language: &str, inside: &str| {
            let id = id(name, version, language);
            let told = format!("<assembly>{id}<package>{inside}</package></assembly>");
            let file = format!("{name}~31bf~amd64~{language}~{version}.mum");
            files.packages.insert(file, told.into_bytes());
        };
        let part = |name: &str| format!("<component>{}</component>", any(name));
        let update =
            |name: &str, inside: String| format!("<update name='{name}'>{inside}</update>");
        let can_be = |is_on: bool| {
            let said = format!("<detectNone default='{is_on}'/>");
            format!("<selectable disposition='staged'>{said}</selectable>")
        };
        let only = |name: &str| {
            let with = format!("<update name='{name}'/>");
            format!("<applicable><detectUpdate>{with}</detectUpdate></applicable>")
        };
        let owner = |name: &str| format!("<parent>{}</parent>", any(name));
        add(EDITION, "1.0.0.3", "", &update("u", part("Old")));
        let inside = [
            update("Base", format!("<package>{}</package>", any("Base"))),
            update("On", can_be(true) + &part("On")),
            update("Off", can_be(false) + &part("Off")),
            update("With", only("on") + &part("With")),
            update("Without", only("off") + &part("Without")),
        ];
        add(EDITION, "1.0.0.20", "", &inside.concat());
        add("Base", "1.0.0.3", "", &update("b", part("Base")));
        let theirs = owner("Base") + &update("l", part("Language"));
        add("Base-Words", "1.0.0.3", "ko-KR", &theirs);
        let other = owner("Enterprise") + &update("e", part("Enterprise"));
        add("Enterprise-More", "1.0.0.3", "", &other);
    }

    fn parts(files: &mut Files) {
        let mut add = |name: &str, version: &str, language: &str, needs: &str| {
            let needs = match needs {
                "" => String::new(),
                needs => {
                    let named = any(needs);
                    format!(
                        "<dependency><dependentAssembly>{named}</dependentAssembly></dependency>"
                    )
                }
            };
            let told = format!(
                "<assembly>{}{needs}</assembly>",
                id(name, version, language)
            );
            let file = format!("{name}_{version}_{language}.manifest");
            files.parts.insert(file, told.into_bytes());
        };
        let alone = [
            "Old",
            "On",
            "Off",
            "With",
            "Without",
            "Language",
            "Enterprise",
        ];
        for name in alone {
            add(name, "1.0.0.1", "neutral", "");
        }
        add("Base", "1.0.0.9", "neutral", "Off");
        add("Base", "1.0.0.10", "neutral", "Words");
        add("Words", "1.0.0.10", "en-US", "");
        add("Words", "1.0.0.10", "ko-KR", "Base");
        // Side by side with the other.
        add("Base", "2.0.0.1", "neutral", "");
    }

    #[test]
    fn w_fr4_a_new_system_has_the_newest_parts_that_its_edition_names() {
        let mut store = Files::default();
        packages(&mut store);
        parts(&mut store);
        let parts = choose(&store, b"", "Professional").unwrap();
        let mut files: Vec<_> = parts.iter().map(|one| &*one.file).collect();
        files.sort_unstable();
        let expected = [
            "Base_1.0.0.10_neutral.manifest",
            "Base_2.0.0.1_neutral.manifest",
            "Language_1.0.0.1_neutral.manifest",
            "On_1.0.0.1_neutral.manifest",
            "With_1.0.0.1_neutral.manifest",
            "Words_1.0.0.10_en-US.manifest",
            "Words_1.0.0.10_ko-KR.manifest",
        ];
        assert_eq!(files, expected);
        let why = choose(&store, b"", "Home").unwrap_err();
        assert!(why.contains("Home"), "{why}");
        store.parts.insert("x.manifest".to_owned(), b"<a".to_vec());
        let why = choose(&store, b"", "Professional").unwrap_err();
        assert!(why.starts_with("x.manifest"), "{why}");
    }
}
