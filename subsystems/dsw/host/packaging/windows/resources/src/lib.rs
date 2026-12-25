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
    /// `dsw-package.exe` and its other kinds: what installs a package inside the sandbox.
    pub const PACKAGES: Name = [
        "Package installer for DSW",
        "DSW용 패키지 설치 프로그램",
        "パッケージ インストーラー (DSW 用)",
        "适用于 DSW 的软件包安装程序",
        "適用於 DSW 的套件安裝程式",
        "Instalador de paquetes para DSW",
        "Programme d'installation de paquets pour DSW",
        "Paketinstallation für DSW",
        "Instalador de pacotes para DSW",
        "Установщик пакетов для DSW",
        "Programma di installazione pacchetti per DSW",
        "Trình cài đặt gói cho DSW",
        "Penginstal paket untuk DSW",
        "Paket yükleyici (DSW için)",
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
        let all = [names::COMMAND, names::OPENER, names::PACKAGES];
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
