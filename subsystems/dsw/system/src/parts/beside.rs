//! Libraries that are there in more than one version, side by side: where the system's loader finds which version of one a
//! program gets. A program names a library with the first two numbers of its version, and the settings name the whole
//! version for these. Who installs a part writes that down, and no part says it.

use super::chosen::{shortened, Id, MOST_OF_A_LANGUAGE, MOST_OF_A_NAME, NEUTRAL};
use super::says::{File, Says};
use dsw_nt::settings::{wide, BYTES, TEXT};
use roxmltree::Node;

/// Where it is, in the settings of the programs.
pub const WINNERS: &str = r"Microsoft\Windows\CurrentVersion\SideBySide\Winners";

/// The number of `text` in small letters, as the names of parts have it: of each four letters one goes to each of four sums.
fn number(text: &str) -> u64 {
    let mut sums = [0u32; 4];
    for (index, unit) in text.to_lowercase().encode_utf16().enumerate() {
        let sum = &mut sums[index % 4];
        *sum = sum.wrapping_mul(0x1003F).wrapping_add(unit.into());
    }
    let sums = sums.into_iter().map(u64::from);
    sums.fold(0, next)
}

/// One more in a row of numbers.
fn next(all: u64, one: u64) -> u64 {
    all.wrapping_mul(0x1_FFFF_FFF7).wrapping_add(one)
}

/// What tells a part from all others: the last word of its name. With `version`, of that version alone.
fn mark(id: &Id, kind: Option<&str>, scope: Option<&str>, version: Option<&str>) -> String {
    let language = Some(&*id.language).filter(|one| *one != NEUTRAL);
    let all = [
        ("name", Some(&*id.name)),
        ("culture", language),
        ("type", kind),
        ("version", version),
        ("publicKeyToken", Some(&*id.key)),
        ("processorArchitecture", Some(&*id.processor)),
        ("versionScope", scope),
    ];
    let all = all
        .into_iter()
        .filter_map(|(name, said)| Some((name, said.filter(|it| !it.is_empty())?)));
    let sum = all.fold(0, |sum, (name, said)| {
        next(sum, next(number(name), number(said)))
    });
    format!("{sum:016x}")
}

/// What is to be set for the part `id`, which the element `named` names, where programs name it as one that is side by side.
pub fn winner(id: &Id, named: Node<'_, '_>) -> Option<Says> {
    let kind = named.attribute("type")?;
    if !kind.to_ascii_lowercase().starts_with("win32") {
        return None;
    }
    let version = named.attribute("version")?;
    let mut numbers = version.splitn(3, '.');
    let first = format!("{}.{}", numbers.next()?, numbers.next()?);
    let language = match &*id.language {
        NEUTRAL => "none".to_owned(),
        language => shortened(language, MOST_OF_A_LANGUAGE),
    };
    let key = if id.key.is_empty() { "none" } else { &id.key };
    let name = shortened(&id.name, MOST_OF_A_NAME);
    let mark = mark(id, Some(kind), named.attribute("versionScope"), None);
    let part = format!("{}_{name}_{key}_{language}_{mark}", id.processor);
    let values = vec![
        (String::new(), (TEXT, wide(version))),
        // It is there.
        (version.to_owned(), (BYTES, vec![1])),
    ];
    Some(Says::of(
        File::Software,
        format!(r"{WINNERS}\{part}\{first}"),
        values,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::settings::Settings;
    use roxmltree::Document;

    #[test]
    fn w_fr4_a_library_is_found_by_the_name_that_the_makers_settings_have_for_it() {
        let id = |name: &str, language: &str| Id {
            name: name.to_owned(),
            key: "6595b64144ccf1df".to_owned(),
            processor: "amd64".to_owned(),
            language: language.to_owned(),
        };
        // The last words of the names of two files that every one of these systems has.
        let common = id("microsoft.windows.common-controls", NEUTRAL);
        let of_file = mark(&common, Some("win32"), None, Some("6.0.26100.1591"));
        assert_eq!(of_file, "3e0fac18e32dc903");
        let words = id("microsoft.windows.common-controls.resources", "af-za");
        let of_file = mark(&words, Some("win32"), None, Some("5.82.26100.1591"));
        assert_eq!(of_file, "09dcf860e16ed1d2");

        let told = r#"<assemblyIdentity name="Microsoft.Windows.Common-Controls" version="6.0.26100.1591" type="win32"/>"#;
        let document = Document::parse(told).unwrap();
        let mut settings = Settings::default();
        let winner = winner(&common, document.root_element()).unwrap();
        winner.put(&mut settings);
        let part = "amd64_microsoft.windows.common-controls_6595b64144ccf1df_none_62fe57338acfab7a";
        let key = settings.at(&format!(r"{WINNERS}\{part}\6.0")).unwrap();
        assert_eq!(key.value(""), Some(&(TEXT, wide("6.0.26100.1591"))));
        assert_eq!(key.value("6.0.26100.1591"), Some(&(BYTES, vec![1])));
        // What no program names in this way.
        let told = told.replace("win32", "driver");
        let document = Document::parse(&told).unwrap();
        assert!(super::winner(&common, document.root_element()).is_none());
    }
}
