//! An app's icon: the file its `.desktop` file names, or the one the distribution's icon theme
//! has under that name, as the icon theme specification finds it.

use std::collections::BTreeMap;

use dsl_integration_protocol::{icon::Image, Icon};
use dsx_base::desktop_entry::{group, list};
use dsx_base::png;

use crate::tree::{Kind, Tree};

/// The largest image taken: the largest app icons have some 100 KB.
const MAX_IMAGE: usize = 2 * 1024 * 1024;

/// The most `index.theme` is read of.
const MAX_INDEX: usize = 1024 * 1024;

/// The sizes a host's icon file holds. A picture is taken for each, the smallest that fills it.
const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The theme every other falls back to.
const LAST: &str = "hicolor";

/// Where a theme's folder is, and the folders in it that have pictures.
struct Theme {
    folders: Vec<String>,
}

/// The icons of a distribution.
pub struct Icons<'a> {
    tree: &'a dyn Tree,
    /// In the order they are asked.
    themes: Vec<Theme>,
    pixmaps: Vec<String>,
}

impl<'a> Icons<'a> {
    /// `data` are the folders packages install into, the user's first.
    pub fn new(tree: &'a dyn Tree, home: &str, data: &[String]) -> Icons<'a> {
        let mut places = vec![format!("{home}/.icons")];
        places.extend(data.iter().map(|folder| format!("{folder}/icons")));
        let mut installed: Vec<String> = places
            .iter()
            .flat_map(|place| tree.list(place))
            .filter(|(_, kind)| *kind == Kind::Folder)
            .map(|(name, _)| name)
            .collect();
        installed.sort();
        installed.dedup();
        // The distribution's own theme and those it builds on, the one every app installs into,
        // then any other: an app whose icon only one theme has still shows it.
        let mut names: Vec<String> = Vec::new();
        let mut next = vec!["default".to_owned()];
        while let Some(name) = next.pop() {
            if names.contains(&name) || name == LAST {
                continue;
            }
            for place in &places {
                if let Some(index) = tree.text(&format!("{place}/{name}/index.theme"), MAX_INDEX) {
                    let mut parents = group(&index, "Icon Theme")
                        .find(|(key, _)| *key == "Inherits")
                        .map(|(_, value)| commas(value))
                        .unwrap_or_default();
                    parents.reverse();
                    next.extend(parents);
                    break;
                }
            }
            names.push(name);
        }
        names.push(LAST.to_owned());
        for name in installed {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let themes = names
            .iter()
            .map(|name| theme(tree, &places, name))
            .filter(|theme| !theme.folders.is_empty())
            .collect();
        Icons {
            tree,
            themes,
            pixmaps: data
                .iter()
                .map(|folder| format!("{folder}/pixmaps"))
                .collect(),
        }
    }

    /// The images of the icon `name`, as a `.desktop` file's `Icon` has it: a file's path, or a
    /// name in the themes. A drawing is taken alone, since it fills every size; otherwise the
    /// pictures the sizes of a host's icon need, the largest first.
    pub fn find(&self, name: &str) -> Vec<Icon> {
        if name.starts_with('/') {
            return self.image(name).into_iter().collect();
        }
        // Some entries name the file.
        let name = [".png", ".svg", ".xpm"]
            .iter()
            .find_map(|extension| name.strip_suffix(extension))
            .unwrap_or(name);
        if name.is_empty() || name.contains('/') || name.starts_with('.') {
            return Vec::new();
        }
        let folders = self.themes.iter().map(|theme| &theme.folders);
        for folders in folders.chain([&self.pixmaps]) {
            let icons = self.in_folders(folders, name);
            if !icons.is_empty() {
                return icons;
            }
        }
        Vec::new()
    }

    fn in_folders(&self, folders: &[String], name: &str) -> Vec<Icon> {
        let mut pictures: BTreeMap<u32, Icon> = BTreeMap::new();
        for folder in folders {
            if let Some(drawing) = self.image(&format!("{folder}/{name}.svg")) {
                return vec![drawing];
            }
            if let Some(icon) = self.image(&format!("{folder}/{name}.png")) {
                if let Some(Image::Png(bytes)) = &icon.image {
                    let (width, height) = png::size(bytes).unwrap_or_default();
                    pictures.entry(width.min(height)).or_insert(icon);
                }
            }
        }
        // The largest stands for the sizes no picture fills.
        let largest = pictures.keys().next_back().copied();
        let mut wanted: Vec<u32> = SIZES
            .iter()
            .filter_map(|size| pictures.range(size..).next().map(|(size, _)| *size))
            .chain(largest)
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        wanted
            .into_iter()
            .rev()
            .filter_map(|size| pictures.remove(&size))
            .collect()
    }

    /// The image at `path`, when it is one.
    fn image(&self, path: &str) -> Option<Icon> {
        let bytes = self.tree.read(path, MAX_IMAGE)?;
        let image = if png::size(&bytes).is_some() {
            Image::Png(bytes)
        } else if path.ends_with(".svg") {
            Image::Svg(bytes)
        } else {
            return None;
        };
        Some(Icon { image: Some(image) })
    }
}

/// A list the way `index.theme` writes it: with commas, and by some with semicolons.
fn commas(value: &str) -> Vec<String> {
    list(&value.replace(',', ";"))
}

/// The folders of the theme `name`: those its `index.theme` lists for apps (or for nothing in
/// particular), in each of `places`, since a package may add pictures to a theme elsewhere.
fn theme(tree: &dyn Tree, places: &[String], name: &str) -> Theme {
    let index = places
        .iter()
        .find_map(|place| tree.text(&format!("{place}/{name}/index.theme"), MAX_INDEX));
    let Some(index) = index else {
        return Theme {
            folders: Vec::new(),
        };
    };
    let listed = group(&index, "Icon Theme")
        .filter(|(key, _)| matches!(*key, "Directories" | "ScaledDirectories"))
        .flat_map(|(_, value)| commas(value));
    let mut apps = Vec::new();
    for folder in listed {
        if folder
            .split('/')
            .any(|part| part.is_empty() || part == "..")
        {
            continue;
        }
        let context = group(&index, &folder)
            .find(|(key, _)| *key == "Context")
            .map(|(_, context)| context.to_ascii_lowercase());
        // A symbolic icon is a mask in one colour, not an app's picture.
        let of_apps = context.as_deref().is_none_or(|context| {
            context == "applications" || context == "apps" || context == "legacy"
        });
        if of_apps && !folder.contains("symbolic") && !apps.contains(&folder) {
            apps.push(folder);
        }
    }
    Theme {
        folders: places
            .iter()
            .flat_map(|place| apps.iter().map(move |f| format!("{place}/{name}/{f}")))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::Files;
    use dsx_base::png::{encode, Rgba};

    fn picture(size: u32) -> Vec<u8> {
        encode(
            &Rgba {
                width: size,
                height: size,
                pixels: vec![0xff; (size * size * 4) as usize],
            },
            true,
        )
    }

    const HICOLOR: &str = "[Icon Theme]\nName=Hicolor\n\
        Directories=16x16/apps,48x48/apps,512x512/apps,scalable/apps,48x48/actions\n\
        [16x16/apps]\nSize=16\nContext=Applications\n[48x48/actions]\nContext=Actions\n";

    fn tree() -> Files {
        Files::default().with("/usr/share/icons/hicolor/index.theme", HICOLOR)
    }

    fn data() -> Vec<String> {
        vec!["/usr/share".into()]
    }

    fn sizes(icons: &[Icon]) -> Vec<u32> {
        icons
            .iter()
            .map(|icon| match icon.image.as_ref().unwrap() {
                Image::Png(bytes) => png::size(bytes).unwrap().0,
                Image::Svg(_) => 0,
            })
            .collect()
    }

    #[test]
    fn lfr5_a_themes_pictures_are_taken_for_each_size_a_host_needs() {
        let mut tree = tree();
        for size in [16, 48, 512] {
            let path = format!("/usr/share/icons/hicolor/{size}x{size}/apps/editor.png");
            tree = tree.with(&path, picture(size));
        }
        let icons = Icons::new(&tree, "/home/me", &data());
        assert_eq!(sizes(&icons.find("editor")), [512, 48, 16]);
        assert_eq!(sizes(&icons.find("editor.png")), [512, 48, 16]);
        assert!(icons.find("missing").is_empty());
        assert!(icons.find("../editor").is_empty());
    }

    #[test]
    fn lfr5_a_drawing_fills_every_size() {
        let tree = tree()
            .with("/usr/share/icons/hicolor/48x48/apps/a.png", picture(48))
            .with("/usr/share/icons/hicolor/scalable/apps/a.svg", "<svg/>");
        let icons = Icons::new(&tree, "/home/me", &data());
        assert_eq!(sizes(&icons.find("a")), [0]);
    }

    #[test]
    fn lfr5_the_distributions_theme_and_its_parents_come_before_the_others() {
        let theme = |parents: &str| {
            format!("[Icon Theme]\nInherits={parents}\nDirectories=48/apps\n[48/apps]\nSize=48\n")
        };
        let tree = tree()
            .with(
                "/usr/share/icons/default/index.theme",
                "[Icon Theme]\nInherits=Child\n",
            )
            .with(
                "/usr/share/icons/Child/index.theme",
                theme("Parent,hicolor"),
            )
            .with("/usr/share/icons/Parent/index.theme", theme("hicolor"))
            .with("/usr/share/icons/Parent/48/apps/a.png", picture(40))
            .with("/usr/share/icons/hicolor/48x48/apps/a.png", picture(48))
            .with("/usr/share/icons/Other/index.theme", theme(""))
            .with("/usr/share/icons/Other/48/apps/b.png", picture(41));
        let icons = Icons::new(&tree, "/home/me", &data());
        assert_eq!(sizes(&icons.find("a")), [40]);
        assert_eq!(sizes(&icons.find("b")), [41]);
    }

    #[test]
    fn lfr5_an_icon_outside_the_themes_is_found_by_path_or_among_the_pixmaps() {
        let tree = tree()
            .with("/opt/app/icon.png", picture(64))
            .with("/usr/share/pixmaps/old.png", picture(32))
            .with("/usr/share/pixmaps/older.xpm", "/* XPM */");
        let icons = Icons::new(&tree, "/home/me", &data());
        assert_eq!(sizes(&icons.find("/opt/app/icon.png")), [64]);
        assert_eq!(sizes(&icons.find("old")), [32]);
        assert!(icons.find("older").is_empty());
    }
}
