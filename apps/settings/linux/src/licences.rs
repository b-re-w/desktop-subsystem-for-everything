//! Where the packages put the lists of the works they are made from, which the licence screen shows.

use std::path::Path;

use dsx_settings_licences::Folder;

/// The subsystems, each with the name of its package, whose documents have its licences.
const PACKAGES: [(&str, &str); 2] = [("DSL", "desktop-subsystem-for-linux"), ("DSG", "dsg")];

/// The folder of each installed subsystem's licences, for the app in the folder `own` (`/usr/lib/dsl/bin`). Which of
/// them a work is in is only said when there is more than one.
pub fn folders(own: &Path) -> Vec<Folder> {
    let documents = (own.ancestors().nth(3).unwrap_or(own)).join("share/doc");
    let mut folders = PACKAGES.map(|(product, package)| Folder {
        path: documents.join(package),
        product: product.to_owned(),
    });
    if folders.iter().filter(|folder| folder.has_list()).count() < 2 {
        folders = folders.map(|folder| Folder::new(folder.path));
    }
    folders.to_vec()
}
