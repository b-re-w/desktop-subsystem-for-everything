//! The list of works that the licence screen shows, from files as a package has them.

use std::io::Write;
use std::path::{Path, PathBuf};

use dsx_settings_licences::{read, rows, Folder, Row, Shown, Words};

const MIT: &str = "Copyright (c) 2014 Ann\n\nPermission is hereby granted, free of charge.";

/// A folder that is gone at the end of the test.
struct Root(PathBuf);

impl Root {
    fn new(test: &str) -> Root {
        let root = std::env::temp_dir().join(format!("licences-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        Root(root)
    }

    /// Writes a list as `licences/listing.py` does. Each work is its fields in JSON and its texts.
    fn list(&self, name: &str, works: &[(&str, &[&str])]) -> Folder {
        let folder = self.0.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let (mut packed, mut listed) = (Vec::new(), Vec::new());
        for (fields, texts) in works {
            let mut places = Vec::new();
            for text in *texts {
                let at = packed.len();
                let mut zip = flate2::write::GzEncoder::new(Vec::new(), Default::default());
                zip.write_all(format!("{text}\n\n").as_bytes()).unwrap();
                packed.extend(zip.finish().unwrap());
                let size = packed.len() - at;
                places.push(format!(r#"{{"title":"LICENSE","at":{at},"size":{size}}}"#));
            }
            listed.push(format!(r#"{{{fields},"texts":[{}]}}"#, places.join(",")));
        }
        let list = format!(r#"{{"format":1,"works":[{}]}}"#, listed.join(","));
        std::fs::write(folder.join("licences.json"), list).unwrap();
        std::fs::write(folder.join("licence-texts.gz"), packed).unwrap();
        Folder::new(folder)
    }

    fn product(&self) -> Folder {
        self.list(
            "one",
            &[
                (r#""id":"linux","name":"Linux","group":"foundation","licence_name":"GNU General Public License 2 WITH Linux Syscall Note","holders":["Copyright (C) 1991, 1992 Linus Torvalds"],"purpose":{"en":"The kernel","ko":"커널"},"offer":"beside it""#, &["GPL"]),
                (r#""id":"rust","name":"Rust","group":"foundation","licence_name":"MIT License","holders":["Ann"]"#, &[MIT]),
                (r#""id":"b","name":"beta","version":"1.0.0","group":"library","licence_name":"MIT License OR Apache License 2.0","holders":["Ann"],"about":"Reads things""#, &[MIT, "한글 고지"]),
                (r#""id":"a","name":"Alpha","group":"library","licence_name":"MIT License","holders":["(c) A","(c) B","(c) Jürgen"]"#, &[MIT]),
            ],
        )
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn works(rows: &[Row]) -> Vec<&Shown> {
    (rows.iter())
        .filter_map(|row| match row {
            Row::Work(work) => Some(work),
            _ => None,
        })
        .collect()
}

fn names(rows: &[Row]) -> Vec<&str> {
    (works(rows).iter())
        .map(|shown| shown.work.name.as_str())
        .collect()
}

#[test]
fn x_nfr6_the_list_thanks_first_and_puts_the_large_works_above_the_others() {
    let root = Root::new("order");
    let words = Words::new("ko");
    let all = rows(&words, &read(&[root.product()], &words), true, "");
    assert!(matches!(&all[0], Row::Thanks(text) if text == words.get("Thanks")));
    assert!(matches!(&all[1], Row::Heading(text) if text.ends_with("(2)")));
    assert_eq!(names(&all), ["Linux", "Rust", "Alpha", "beta"]);
    let linux = works(&all)[0];
    assert!(linux.large);
    assert_eq!(linux.detail, "커널");
    assert_eq!(linux.holders, "Copyright (C) 1991, 1992 Linus Torvalds");
    assert_eq!(
        linux.licence,
        "GNU General Public License 2 + Linux Syscall Note"
    );
    for part in ["Linux", "커널", "Linus Torvalds", "General Public"] {
        assert!(linux.spoken.contains(part), "{part}");
    }
    // The first one is named, and how many more there are.
    assert_eq!(works(&all)[2].holders, "(c) A (+2)");
}

#[test]
fn x_nfr6_a_text_is_read_whole_and_as_it_is() {
    let root = Root::new("text");
    let words = Words::new("en");
    let works = read(&[root.product()], &words);
    let texts: Vec<_> = (works[2].texts.iter())
        .map(|text| text.read().unwrap())
        .collect();
    assert_eq!(texts, [MIT, "한글 고지"]);
    std::fs::remove_file(root.0.join("one/licence-texts.gz")).unwrap();
    assert!(works[2].texts[0].read().is_err());
}

#[test]
fn x_nfr6_a_search_looks_at_names_holders_and_licences() {
    let root = Root::new("search");
    let words = Words::new("en");
    let all = read(&[root.product()], &words);
    for (search, found) in [
        ("torvalds", vec!["Linux"]),
        ("jurgen", vec!["Alpha"]),
        ("apache mit", vec!["beta"]),
        ("READS", vec!["beta"]),
        ("  ", vec!["Linux", "Rust", "Alpha", "beta"]),
    ] {
        assert_eq!(names(&rows(&words, &all, true, search)), found, "{search}");
    }
    // The row shows the one that was searched for.
    let jurgen = rows(&words, &all, true, "jurgen");
    assert_eq!(works(&jurgen)[0].holders, "(c) Jürgen (+2)");
    let none = rows(&words, &all, true, "nobody at all");
    assert!(matches!(none.as_slice(), [Row::Nothing(_)]));
}

#[test]
fn x_nfr6_what_several_products_have_is_listed_once_with_their_names() {
    let root = Root::new("products");
    let mut folders = ["DSL", "DSG"].map(|name| {
        let glibc = format!(r#""id":"glibc","name":"glibc","group":"part","offer":"{name}""#);
        let works: [(&str, &[&str]); 2] = [
            (r#""id":"a","name":"alpha","group":"library""#, &[MIT]),
            (&glibc, &["LGPL"]),
        ];
        root.list(name, &works)
    });
    folders[0].product = "DSL".into();
    folders[1].product = "DSG".into();
    let works = read(&folders, &Words::new("en"));
    assert_eq!(works.len(), 3);
    assert_eq!(works[0].products, ["DSL", "DSG"]);
    // Each of these says where the source of its own is.
    assert_eq!(
        (works[1].offer.as_str(), works[2].offer.as_str()),
        ("DSL", "DSG")
    );
}

#[test]
fn x_nfr6_every_language_has_every_word_that_the_screen_asks_for() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = ["lib.rs", "view.rs"]
        .map(|file| std::fs::read_to_string(here.join(file)).unwrap())
        .join("\n");
    let asked: Vec<&str> = ["get(\"", "fill(\""]
        .iter()
        .flat_map(|call| source.split(call).skip(1))
        .filter_map(|rest| rest.split('"').next())
        .filter(|key| key.starts_with(|first: char| first.is_ascii_uppercase()))
        .collect();
    assert!(asked.len() > 10);
    for tag in [
        "en", "ko", "ja", "zh-CN", "zh-TW", "es", "fr", "de", "pt-BR", "ru", "it", "vi", "id", "tr",
    ] {
        let words = Words::new(tag);
        for key in &asked {
            assert!(!words.get(key).is_empty(), "{tag}: {key}");
        }
    }
}
