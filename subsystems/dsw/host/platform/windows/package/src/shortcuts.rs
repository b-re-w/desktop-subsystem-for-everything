//! Shortcuts, and the icons a package has for them.

use std::path::Path;

use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PSPropertyKeyFromString};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD;

use crate::files::put;
use crate::install::{long_name, Installation};
use crate::msi::Result;

struct Shortcut {
    path: String,
    target: String,
    arguments: String,
    description: String,
    key: u16,
    icon: Option<(String, i32)>,
    show: i32,
    folder: String,
    /// More that the desktop is told, by the name of each property.
    properties: Vec<(String, String)>,
}

impl Installation {
    pub fn make_shortcuts(&self) -> Result<()> {
        let told = (self.database).table(
            "MsiShortcutProperty",
            "Shortcut_ PropertyKey PropVariantValue",
        )?;
        let columns = "Shortcut Directory_ Name Component_ Target Arguments Description Hotkey \
                       Icon_ IconIndex ShowCmd WkDir";
        for row in self.database.table("Shortcut", columns)? {
            let Some(component) = self.component(&row.text(4)) else {
                continue;
            };
            let target = row.text(5);
            let target = if target.contains('[') {
                self.session.format(&target)?
            } else {
                // The service would install the feature named here on the first use. It is there.
                self.key_path(component)?
                    .ok_or_else(|| format!("the shortcut {} leads nowhere", row.text(1)))?
            };
            let folder = row.text(12);
            let id = row.text(1);
            let mut properties = Vec::new();
            for one in told.iter().filter(|one| one.text(1) == id) {
                let value = self.session.format(&one.text(3))?;
                properties.push((self.session.format(&one.text(2))?, value));
            }
            let name = row.text(3);
            let shortcut = Shortcut {
                path: format!("{}{}.lnk", self.session.target(&row.text(2))?, {
                    let name = long_name(&name);
                    name.strip_suffix(".lnk").unwrap_or(name)
                }),
                target,
                arguments: self.session.format(&row.text(6))?,
                description: self.session.format(&row.text(7))?,
                key: row.number(8).unwrap_or(0) as u16,
                icon: self
                    .icon_file(&row.text(9))?
                    .map(|path| (path, row.number(10).unwrap_or(0))),
                show: row.number(11).unwrap_or(1),
                folder: if folder.is_empty() {
                    String::new()
                } else {
                    self.session.property(&folder)
                },
                properties,
            };
            write(&shortcut).map_err(|why| format!("making {}: {why}", shortcut.path))?;
        }
        Ok(())
    }

    /// Where the icon `name` of the package is from now on. The service keeps them in the same
    /// place.
    pub fn icon_file(&self, name: &str) -> Result<Option<String>> {
        if name.is_empty() {
            return Ok(None);
        }
        let path = Path::new(&self.session.property("WindowsFolder"))
            .join("Installer")
            .join(self.session.property("ProductCode"))
            .join(name);
        if !path.is_file() {
            put(&self.unpack("Icon", name, ".ico")?, &path, true)?;
        }
        Ok(Some(path.to_string_lossy().into_owned()))
    }
}

fn write(shortcut: &Shortcut) -> std::result::Result<(), String> {
    if let Some(folder) = Path::new(&shortcut.path).parent() {
        std::fs::create_dir_all(folder).map_err(|why| why.to_string())?;
    }
    save(shortcut).map_err(|why| why.to_string())
}

fn save(shortcut: &Shortcut) -> windows::core::Result<()> {
    let text = |text: &String| HSTRING::from(text.as_str());
    // SAFETY: COM is ready on this thread, and every text ends with a zero.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&text(&shortcut.target))?;
        link.SetArguments(&text(&shortcut.arguments))?;
        link.SetDescription(&text(&shortcut.description))?;
        link.SetWorkingDirectory(&text(&shortcut.folder))?;
        link.SetHotkey(shortcut.key)?;
        link.SetShowCmd(SHOW_WINDOW_CMD(shortcut.show))?;
        if let Some((path, number)) = &shortcut.icon {
            link.SetIconLocation(&text(path), *number)?;
        }
        let store: IPropertyStore = link.cast()?;
        for (name, value) in &shortcut.properties {
            let mut key = PROPERTYKEY::default();
            PSPropertyKeyFromString(&text(name), &mut key)?;
            store.SetValue(&key, &PROPVARIANT::from(value.as_str()))?;
        }
        store.Commit()?;
        link.cast::<IPersistFile>()?
            .Save(&text(&shortcut.path), true)
    }
}
