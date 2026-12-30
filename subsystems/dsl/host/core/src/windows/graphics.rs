//! What a kernel is given so that its apps draw with the GPU, on a host where a renderer of DSL's draws for
//! them ([`super::renderers`]).

use std::path::{Path, PathBuf};

use dsl_base_protocol::{
    GRAPHICS_DRIVER, GRAPHICS_FOLDER, GRAPHICS_LINK, GRAPHICS_PROCESS_LINK, GRAPHICS_WINDOWS_LINK,
};
use dsx_hal::graphics_link::LINK_NAME;
use dsx_renderer::GraphicsStreamKind;

use super::handed::beside;
use super::names::{GRAPHICS_FOLDER_HERE, RENDERER};
use crate::parts::Given;

/// The places of one kernel that lead to the renderer, by the name the guest knows each by.
pub const GRAPHICS: [(&str, GraphicsStreamKind); 4] = [
    (GRAPHICS_LINK, GraphicsStreamKind::App),
    (GRAPHICS_WINDOWS_LINK, GraphicsStreamKind::Command),
    (GRAPHICS_PROCESS_LINK, GraphicsStreamKind::ProcessPipe),
    (LINK_NAME, GraphicsStreamKind::Memory),
];

/// The folder of the guests' graphics driver, when DSL is installed with it and with its renderer,
/// and the computer has a Vulkan for that (`has_vulkan`). Which GPU there is, and whether its driver
/// works, the renderer finds out when the first app draws with it: asking would load the driver now.
pub fn driver(has_vulkan: impl FnOnce() -> bool) -> Option<PathBuf> {
    let folder = beside(GRAPHICS_FOLDER_HERE).ok()?;
    let installed = folder.join(GRAPHICS_DRIVER).is_file() && beside(RENDERER).ok()?.is_file();
    (installed && has_vulkan()).then_some(folder)
}

/// What a kernel is given so that apps draw with the GPU: the driver's folder, and that the
/// renderer takes memory of the kernel's own.
pub fn given(folder: &Path) -> Given {
    let options = [
        (
            "--system-folder",
            format!("{GRAPHICS_FOLDER}={}", folder.display()),
        ),
        ("--link-memory", format!("{LINK_NAME}=write")),
    ];
    Given {
        arguments: (options.into_iter())
            .flat_map(|(option, value)| [option.to_owned(), value])
            .collect(),
        ..Given::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr4_a_kernel_is_told_of_the_driver_and_that_the_renderer_takes_memory() {
        let folder = Path::new("DSL").join("graphics");
        let shown = format!("graphics-driver={}", folder.display());
        assert_eq!(
            given(&folder).arguments,
            [
                "--system-folder",
                shown.as_str(),
                "--link-memory",
                "graphics-memory=write"
            ]
        );
    }
}
