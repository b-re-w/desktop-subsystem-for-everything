//! The apps that a system brings in packages, as its settings name them: who logs on gets them from that list.

use dsw_nt::settings::Settings;
use roxmltree::{Document, Node};
use sha2::{Digest, Sha256};

use super::chosen::below;
use super::says::with_folders;

/// Where the settings of the software have the list.
const LIST: &str = r"Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\InboxApplications";
const TOLD: &str = "appxmanifest.xml";

/// The file in which an app tells of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// Where it is among the parts, and where a system has it.
    pub part: String,
    pub path: String,
}

/// The apps of the part that `root` tells of. `part` is the name of its folder.
pub fn apps(root: Node, part: &str, is_short: bool) -> Vec<App> {
    if below(root, "appxRegistration").next().is_none() {
        return Vec::new();
    }
    let app = |one: Node| {
        let name = one.attribute("name")?;
        let last = name.rsplit('\\').next()?;
        let folder = one.attribute("destinationPath")?;
        last.eq_ignore_ascii_case(TOLD).then(|| App {
            part: format!(r"{part}\{name}"),
            path: with_folders(
                &format!(r"{}\{last}", folder.trim_end_matches('\\')),
                is_short,
            ),
        })
    };
    below(root, "file").filter_map(app).collect()
}

/// What Windows makes of who published an app, for its name: the first 64 bits of a sum, five in a letter.
fn publisher(name: &str) -> String {
    const LETTERS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let sum = Sha256::digest(bytes);
    let first = sum
        .iter()
        .take(8)
        .fold(0u128, |all, byte| all << 8 | u128::from(*byte));
    // The last letter has a bit more than there is.
    let letters = (0..13).rev();
    let letters = letters.map(|at| LETTERS[(first << 1 >> (at * 5) & 31) as usize]);
    letters.map(char::from).collect()
}

/// The whole name of the app that `told` tells of itself.
fn name(told: &[u8]) -> Option<String> {
    let told = std::str::from_utf8(told).ok()?;
    let document = Document::parse(told.trim_start_matches('\u{FEFF}')).ok()?;
    let id = below(document.root_element(), "Identity").next()?;
    let (name, version) = (id.attribute("Name")?, id.attribute("Version")?);
    let processor = id.attribute("ProcessorArchitecture").unwrap_or("neutral");
    let resources = id.attribute("ResourceId").unwrap_or_default();
    let publisher = publisher(id.attribute("Publisher")?);
    Some(format!(
        "{name}_{version}_{processor}_{resources}_{publisher}"
    ))
}

/// Puts `app` into the settings of the software. `told` is what is in its file. `None` where that is not understood.
pub fn put(app: &App, told: &[u8], software: &mut Settings) -> Option<()> {
    let key = software.key(LIST).key(&name(told)?);
    key.text("Path", &app.path);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr1_an_app_of_the_systems_is_in_the_list_by_its_whole_name() {
        let told = r#"<assembly><appxRegistration/><file name="AppxManifest.xml"
            destinationPath="$(runtime.windows)\SystemApps\A_1\"/><file name="x\appxmanifest.xml"
            destinationPath="$(runtime.windows)\B"/><file name="a.dll" destinationPath="$(runtime.windows)\B"/></assembly>"#;
        let document = Document::parse(told).unwrap();
        let all = apps(document.root_element(), "part", false);
        let app = |part: &str, path: &str| App {
            part: part.to_owned(),
            path: path.to_owned(),
        };
        let expected = [
            app(
                r"part\AppxManifest.xml",
                r"C:\Windows\SystemApps\A_1\AppxManifest.xml",
            ),
            app(r"part\x\appxmanifest.xml", r"C:\Windows\B\appxmanifest.xml"),
        ];
        assert_eq!(all, expected);
        // Windows' own publisher, whose apps all have this at the end of their names.
        let told = "\u{FEFF}<Package xmlns='x'><Identity Name='A' Version='1.0.0.0' Publisher='CN=Microsoft Windows, \
            O=Microsoft Corporation, L=Redmond, S=Washington, C=US'/></Package>";
        let mut software = Settings::default();
        put(&all[0], told.as_bytes(), &mut software).unwrap();
        let key = format!(r"{LIST}\A_1.0.0.0_neutral__cw5n1h2txyewy");
        assert!(software.at(&key).unwrap().value("Path").is_some());
        assert_eq!(put(&all[0], b"<Package/>", &mut software), None);
    }
}
