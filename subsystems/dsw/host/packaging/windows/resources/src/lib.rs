//! The names, version information and icon every DSW program carries, as resources of Windows.
//!
//! Task Manager and the taskbar name a program by them. The build script of the programs calls
//! [`embed`] with each program's name of [`names`].

use std::path::Path;

use dsx_exe_resources::{languages::COUNT, Product, Program};

/// What every DSW program says of where it is from.
const PRODUCT: Product<'static> = Product {
    name: "DSW",
    company: "ThisIsThePy",
    version_variable: "DSW_VERSION",
};

/// DSW's logo: `.github/assets/dsw-logo.svg` at each size, cut to the picture itself.
const ICON: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/logo.ico");

/// What the desktop calls a program, in the order of [`dsx_exe_resources::languages::TAGS`].
pub type Name = [&'static str; COUNT];

pub mod names {
    //! What the desktop calls each DSW program. Renaming one is a change here alone.

    use super::Name;

    /// `dsw.exe`: the command.
    pub const COMMAND: Name = ["DSW command line"; super::COUNT];
    /// `dsw-open.exe`: what an entry of the start menu runs.
    pub const OPENER: Name = [
        "App opener for DSW",
        "DSW용 앱 실행기",
        "アプリ起動ツール (DSW 用)",
        "适用于 DSW 的应用启动器",
        "適用於 DSW 的應用程式啟動器",
        "Iniciador de aplicaciones para DSW",
        "Lanceur d'applications pour DSW",
        "App-Starter für DSW",
        "Iniciador de apps para DSW",
        "Средство запуска приложений для DSW",
        "Avvio app per DSW",
        "Trình mở ứng dụng cho DSW",
        "Pembuka aplikasi untuk DSW",
        "Uygulama başlatıcı (DSW için)",
    ];
    /// `dsw-kernel.exe`: the kernel's process.
    pub const KERNEL: Name = [
        "Kernel for DSW",
        "DSW용 커널",
        "カーネル (DSW 用)",
        "适用于 DSW 的内核",
        "適用於 DSW 的核心",
        "Núcleo para DSW",
        "Noyau pour DSW",
        "Kernel für DSW",
        "Kernel para DSW",
        "Ядро для DSW",
        "Kernel per DSW",
        "Nhân cho DSW",
        "Kernel untuk DSW",
        "Çekirdek (DSW için)",
    ];
    /// `dsw-wm.exe`: shows the windows of the guest's apps.
    pub const MANAGER: Name = [
        "App window manager for DSW",
        "DSW용 앱 창 관리자",
        "アプリウィンドウマネージャー (DSW 用)",
        "适用于 DSW 的应用窗口管理器",
        "適用於 DSW 的應用程式視窗管理員",
        "Administrador de ventanas de aplicaciones para DSW",
        "Gestionnaire de fenêtres d'applications pour DSW",
        "App-Fensterverwaltung für DSW",
        "Gerenciador de janelas de apps para DSW",
        "Диспетчер окон приложений для DSW",
        "Gestore finestre delle app per DSW",
        "Trình quản lý cửa sổ ứng dụng cho DSW",
        "Pengelola jendela aplikasi untuk DSW",
        "Uygulama penceresi yöneticisi (DSW için)",
    ];
    /// `dsw-app-window.exe`: has the windows of one app.
    pub const WINDOW: Name = AGENT;
    /// `dswservice.exe`: the service of the guest's system that tells the host of the windows there.
    pub const SERVICE: Name = [
        "App window service for DSW",
        "DSW용 앱 창 서비스",
        "アプリウィンドウサービス (DSW 用)",
        "适用于 DSW 的应用窗口服务",
        "適用於 DSW 的應用程式視窗服務",
        "Servicio de ventanas de aplicaciones para DSW",
        "Service de fenêtres d'applications pour DSW",
        "App-Fensterdienst für DSW",
        "Serviço de janelas de apps para DSW",
        "Служба окон приложений для DSW",
        "Servizio finestre delle app per DSW",
        "Dịch vụ cửa sổ ứng dụng cho DSW",
        "Layanan jendela aplikasi untuk DSW",
        "Uygulama penceresi hizmeti (DSW için)",
    ];
    /// `dswagent.exe`: what tells the service of the windows of one session.
    pub const AGENT: Name = [
        "App windows for DSW",
        "DSW용 앱 창",
        "アプリウィンドウ (DSW 用)",
        "适用于 DSW 的应用窗口",
        "適用於 DSW 的應用程式視窗",
        "Ventanas de aplicaciones para DSW",
        "Fenêtres d'applications pour DSW",
        "App-Fenster für DSW",
        "Janelas de apps para DSW",
        "Окна приложений для DSW",
        "Finestre delle app per DSW",
        "Cửa sổ ứng dụng cho DSW",
        "Jendela aplikasi untuk DSW",
        "Uygulama pencereleri (DSW için)",
    ];
}

/// For a build script: gives the program `bin` its name, DSW's version and DSW's logo.
pub fn embed(bin: &str, name: &Name) {
    let program = Program {
        bin,
        description: name[0],
        descriptions: Some(name),
        icon: Path::new(ICON),
    };
    PRODUCT.embed(&program, Vec::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr13_every_program_says_it_is_dsws_and_has_no_other_companys_mark() {
        let all = [
            names::COMMAND,
            names::OPENER,
            names::KERNEL,
            names::MANAGER,
            names::SERVICE,
            names::AGENT,
        ];
        for text in all.iter().flatten() {
            assert!(text.contains("DSW"), "{text} does not say whose it is");
            for mark in ["Windows", "Microsoft", "Win32"] {
                assert!(!text.contains(mark), "{text} has the mark {mark}");
            }
        }
    }

    #[test]
    fn x_fr13_the_logo_is_an_icon_with_the_sizes_the_desktop_shows() {
        let images = dsx_exe_resources::parse_ico(&std::fs::read(ICON).unwrap()).unwrap();
        for side in [16, 20, 24, 32, 40, 48, 64, 0] {
            assert!(images.iter().any(|image| image.width == side), "no {side}");
        }
    }
}
