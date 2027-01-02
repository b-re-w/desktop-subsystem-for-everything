//! The works that a product is made from, whose they are, and their licences in full.
//!
//! The packages come with a list of them (`licences.json`, and their texts in `licence-texts.gz`; what these are
//! is in `apps/settings/common/licences/listing.py`). [`read`] reads the lists, [`Rows`] is what the screen shows of
//! one, and [`view`] is the screen, which only Linux builds.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value;

#[cfg(target_os = "linux")]
pub mod view;

const LIST: &str = "licences.json";
const TEXTS: &str = "licence-texts.gz";

/// The words of the screen in each language, from the tables that the apps of every host read.
const TABLES: [(&str, &str); 14] = [
    ("en", include_str!("../licences/texts/en.json")),
    ("ko", include_str!("../licences/texts/ko.json")),
    ("ja", include_str!("../licences/texts/ja.json")),
    ("zh-CN", include_str!("../licences/texts/zh-CN.json")),
    ("zh-TW", include_str!("../licences/texts/zh-TW.json")),
    ("es", include_str!("../licences/texts/es.json")),
    ("fr", include_str!("../licences/texts/fr.json")),
    ("de", include_str!("../licences/texts/de.json")),
    ("pt-BR", include_str!("../licences/texts/pt-BR.json")),
    ("ru", include_str!("../licences/texts/ru.json")),
    ("it", include_str!("../licences/texts/it.json")),
    ("vi", include_str!("../licences/texts/vi.json")),
    ("id", include_str!("../licences/texts/id.json")),
    ("tr", include_str!("../licences/texts/tr.json")),
];

/// The words of the screen in one language.
pub struct Words {
    language: String,
    table: BTreeMap<String, String>,
}

impl Words {
    /// Those of the language `tag`, or the English ones when the screen is not written in it.
    pub fn new(tag: &str) -> Words {
        let table = TABLES
            .iter()
            .find(|(own, _)| *own == tag)
            .unwrap_or(&TABLES[0]);
        Words {
            language: table.0.to_owned(),
            table: serde_json::from_str(table.1).unwrap_or_default(),
        }
    }

    pub fn get(&self, key: &str) -> &str {
        self.table.get(key).map_or("", String::as_str)
    }

    pub fn fill(&self, key: &str, value: &str) -> String {
        self.get(key).replace("{0}", value)
    }

    /// A licence by its own name, with the words between the names of several in this language.
    pub fn licence(&self, name: &str) -> String {
        [(" OR ", "Or"), (" AND ", "And"), (" WITH ", "With")]
            .iter()
            .fold(name.to_owned(), |name, (between, key)| {
                name.replace(between, &format!(" {} ", self.get(key)))
            })
    }
}

/// A folder that has a list, and the name of the product it is of, for an app that shows several.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub path: PathBuf,
    pub product: String,
}

impl Folder {
    pub fn new(path: impl Into<PathBuf>) -> Folder {
        Folder {
            path: path.into(),
            product: String::new(),
        }
    }

    pub fn has_list(&self) -> bool {
        self.path.join(LIST).is_file()
    }
}

/// A text of a work's licence or notices. It stays on the disk until somebody reads it.
#[derive(Clone, Debug)]
pub struct Text {
    pub title: String,
    file: Rc<PathBuf>,
    at: u64,
    size: u64,
}

impl Text {
    /// The whole text, as the work has it.
    pub fn read(&self) -> io::Result<String> {
        let mut file = File::open(&*self.file)?;
        file.seek(SeekFrom::Start(self.at))?;
        let mut text = String::new();
        flate2::read::GzDecoder::new(file.take(self.size)).read_to_string(&mut text)?;
        text.truncate(text.trim_end_matches('\n').len());
        Ok(text)
    }
}

/// Something that others made and the product has in it.
#[derive(Clone, Debug, Default)]
pub struct Work {
    pub id: String,
    pub name: String,
    pub version: String,
    /// "foundation", "part" or "library".
    pub group: String,
    /// The id of the work that it is a part of.
    pub of: String,
    /// Its licence by name, with OR, AND and WITH as SPDX writes them.
    pub licence: String,
    /// Whose it is, as its own licence or notice says.
    pub holders: Vec<String>,
    /// What it does in the product, in the language of the screen.
    pub purpose: String,
    /// What it is in its makers' own words.
    pub about: String,
    pub page: String,
    pub source: String,
    pub people: String,
    /// Where the project's changes to it are; empty when it is as its makers made it.
    pub changes: String,
    /// Where its whole source is, for a licence that asks for it.
    pub offer: String,
    /// Another list that has what is inside it.
    pub more: String,
    pub texts: Vec<Text>,
    /// The products whose lists have it.
    pub products: Vec<String>,
}

/// The works of every folder that has a list, each once, with the products it is in. A work whose source is
/// offered elsewhere for each product stays apart for each.
pub fn read(folders: &[Folder], words: &Words) -> Vec<Rc<Work>> {
    let mut works: Vec<Work> = Vec::new();
    for folder in folders.iter().filter(|folder| folder.has_list()) {
        for mut work in read_one(&folder.path, words).unwrap_or_default() {
            let same = works.iter().position(|one| {
                (&one.id, &one.version, &one.of) == (&work.id, &work.version, &work.of)
                    && (&one.offer, &one.changes) == (&work.offer, &work.changes)
            });
            let product = Some(folder.product.clone()).filter(|product| !product.is_empty());
            match same {
                Some(at) => works[at].products.extend(product),
                None => {
                    work.products.extend(product);
                    works.push(work);
                }
            }
        }
    }
    works.into_iter().map(Rc::new).collect()
}

fn read_one(folder: &Path, words: &Words) -> io::Result<Vec<Work>> {
    let list: Value = serde_json::from_reader(io::BufReader::new(File::open(folder.join(LIST))?))?;
    let file = Rc::new(folder.join(TEXTS));
    let works = list["works"].as_array().into_iter().flatten();
    Ok(works
        .map(|work| {
            let said = |field: &str| work[field].as_str().unwrap_or_default().to_owned();
            let every = |field: &str| work[field].as_array().into_iter().flatten();
            let purpose = &work["purpose"];
            Work {
                id: said("id"),
                name: said("name"),
                version: said("version"),
                group: said("group"),
                of: said("of"),
                licence: said("licence_name"),
                holders: every("holders")
                    .filter_map(|holder| holder.as_str().map(str::to_owned))
                    .collect(),
                // Of the fourteen languages only the one that is shown is kept.
                purpose: (purpose[&words.language].as_str().or(purpose["en"].as_str()))
                    .unwrap_or_default()
                    .to_owned(),
                about: said("about"),
                page: said("page"),
                source: said("source"),
                people: said("people"),
                changes: said("changes"),
                offer: said("offer"),
                more: said("more"),
                texts: every("texts")
                    .map(|text| Text {
                        title: text["title"].as_str().unwrap_or_default().to_owned(),
                        file: file.clone(),
                        at: text["at"].as_u64().unwrap_or_default(),
                        size: text["size"].as_u64().unwrap_or_default(),
                    })
                    .collect(),
                products: Vec::new(),
            }
        })
        .collect())
}

/// A row of the screen's list.
#[derive(Clone, Debug)]
pub enum Row {
    /// The sentence the list opens with.
    Thanks(String),
    /// The name of a group of works.
    Heading(String),
    /// That there is nothing to show, and why.
    Nothing(String),
    Work(Shown),
}

/// A work in the list. The large ones stand out.
#[derive(Clone, Debug)]
pub struct Shown {
    pub work: Rc<Work>,
    pub large: bool,
    pub detail: String,
    pub holders: String,
    pub licence: String,
    /// What a screen reader says of it.
    pub spoken: String,
}

/// What the list shows of `works` while `search` is searched for: each of its words in the name, the holders, the
/// licence or the description of a work. The first list thanks, and names its groups; that of what one work is
/// made of has no need to.
pub fn rows(words: &Words, works: &[Rc<Work>], first: bool, search: &str) -> Vec<Row> {
    let searched: Vec<String> = search.split_whitespace().map(plain).collect();
    let has = |work: &Work| {
        let all = [
            &work.name,
            &work.licence,
            &work.purpose,
            &work.about,
            &work.holders.join("\n"),
        ]
        .map(|text| plain(text));
        (searched.iter()).all(|word| all.iter().any(|text| text.contains(word.as_str())))
    };
    let found: Vec<&Rc<Work>> = works.iter().filter(|work| has(work)).collect();
    let mut rows = Vec::new();
    if first && searched.is_empty() {
        rows.push(Row::Thanks(words.get("Thanks").to_owned()));
    }
    for group in ["foundation", "part", "library"] {
        let mut works: Vec<_> = found.iter().filter(|work| work.group == group).collect();
        if works.is_empty() {
            continue;
        }
        if first {
            let name = words.get(&format!("Group_{group}"));
            rows.push(Row::Heading(format!("{name} ({})", works.len())));
        }
        // The large works stand in the order the product names them in, the others by their names.
        if group != "foundation" {
            works.sort_by_key(|work| work.name.to_lowercase());
        }
        let large = group == "foundation";
        rows.extend((works.iter()).map(|work| Row::Work(shown(words, work, large, &searched))));
    }
    if found.is_empty() {
        rows.push(Row::Nothing(words.get("None").to_owned()));
    }
    rows
}

fn shown(words: &Words, work: &Rc<Work>, large: bool, searched: &[String]) -> Shown {
    let mut detail = if work.purpose.is_empty() {
        work.about.clone()
    } else {
        work.purpose.clone()
    };
    if !work.products.is_empty() {
        let within = words.fill("In", &work.products.join(", "));
        detail = if detail.is_empty() {
            within
        } else {
            format!("{detail} ({within})")
        };
    }
    // All of them are on the work's own page. The row has the first ones, or those that are searched for, and
    // says how many more there are.
    let few = if large { 2 } else { 1 };
    let is_searched = |holder: &&String| {
        let holder = plain(holder);
        searched.iter().any(|word| holder.contains(word.as_str()))
    };
    let (mut first, rest): (Vec<&String>, Vec<&String>) =
        work.holders.iter().partition(is_searched);
    first.extend(rest);
    first.truncate(few);
    let first: Vec<&str> = first.into_iter().map(String::as_str).collect();
    let mut holders = first.join("\n");
    if work.holders.len() > few {
        holders += &format!(" (+{})", work.holders.len() - few);
    }
    let licence = words.licence(&work.licence);
    let spoken: Vec<&str> = [&work.name, &work.version, &detail, &holders, &licence]
        .into_iter()
        .map(String::as_str)
        .filter(|part| !part.is_empty())
        .collect();
    Shown {
        spoken: spoken.join(", "),
        work: work.clone(),
        large,
        detail,
        holders,
        licence,
    }
}

/// A text as it is searched: in small letters, and the letters of Latin scripts without their marks, since not
/// every keyboard has them.
fn plain(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|letter| match letter {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ì'..='ï' | 'ī' | 'ı' => 'i',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'š' | 'ś' | 'ş' => 's',
            'ž' | 'ź' | 'ż' => 'z',
            'ł' => 'l',
            'ğ' => 'g',
            other => other,
        })
        .collect()
}
