//! What DSL's windows go by on a Mac.

use dsx_window::program_names::ProgramNames;

/// The window manager in its log, and what its classes and threads begin with.
pub const MANAGER_NAMES: ProgramNames = ProgramNames {
    class_prefix: "DSL",
    program: "dsl-wm",
};

/// An app's window program in the same log.
pub const APP_WINDOW_NAMES: ProgramNames = ProgramNames {
    program: "dsl-app-window",
    ..MANAGER_NAMES
};

/// The program that shows every app's windows, beside the service.
pub const MANAGER: &str = "dsl-wm";

/// The program that has the windows of one app.
pub const APP_WINDOW: &str = "dsl-app-window";

/// The program that draws what the apps draw with the GPU, one for each kernel that has such apps.
pub const RENDERER: &str = "dsl-gfx";

/// The folder beside the service with the Vulkan loader that program draws with.
pub const VULKAN_FOLDER: &str = "vulkan";

/// The name the window manager hands the windows' pictures over under, for each program that has them.
pub const PICTURES_ARGUMENT: &str = "--pictures";
