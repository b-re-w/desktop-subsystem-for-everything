//! The sandbox on this computer, with programs of our own and folders that go with the test.
//!
//! The library the programs are given is built with the workspace: `cargo build --workspace` comes
//! before these tests. They need no administrator, show no window, and leave no container, key or
//! file behind.
#![cfg(windows)]

mod package;
mod stuck;

use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use dsw_host::container::Container;
use dsw_host::host::{Windows, LIBRARY, PACKAGES};
use dsw_host::keys::Rules;
use dsw_host::store::{drives, Records};
use dsw_host_core::app::{App, Id, Permissions, Program};
use dsw_host_core::notice::{Need, Notice};
use dsw_host_core::sandbox::{Outcome, Platform, Run, Sandbox, With};
use dsx_base::com_apartment::ComApartment;
use dsx_base::user::current_user_sid;
use dsx_window::shell_link;
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
};

/// What the workspace's build left beside this package's own programs.
fn built(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_dsw")).with_file_name(name);
    assert!(path.is_file(), "no {}: build the workspace", path.display());
    path
}

/// Where the library and the probe were built for programs of another kind than the computer's own:
/// what `cargo build -p dsw-inside -p dsw-package -p dsw-helper -p dsw-probe --target <target>`
/// made.
fn built_for(target: &str, variable: &str) -> PathBuf {
    let folder = std::env::var_os(variable);
    folder.map(PathBuf::from).unwrap_or_else(|| {
        panic!(
            "{variable} must name the folder dsw-inside and dsw-probe were built to for {target}"
        )
    })
}

/// A sandbox of its own for one test.
struct Test {
    folder: PathBuf,
    sandbox: Sandbox<Windows>,
    /// Dropped last, so the clearing up is watched too.
    _watch: stuck::Watch,
}

impl Test {
    fn new() -> Test {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let watch = stuck::Watch::new();
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("DSW-Test-{}-{count}", std::process::id());
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(&name);
        fs::create_dir_all(&folder).unwrap();
        // Installed programs are where the host lets every container read.
        let programs = folder.join("programs");
        let user = current_user_sid().unwrap();
        let rules = Rules::new(&format!("D:P(A;OICI;FA;;;{user})(A;OICI;GRGX;;;AC)")).unwrap();
        let letters: Vec<u16> = programs.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the path ends with a zero, and the rules outlive the call.
        let made = unsafe { CreateDirectoryW(letters.as_ptr(), &rules.attributes()) };
        assert_ne!(made, 0, "{}", std::io::Error::last_os_error());
        fs::copy(built("dsw_inside.dll"), programs.join(LIBRARY)).unwrap();
        fs::copy(built(PACKAGES), programs.join(PACKAGES)).unwrap();
        fs::copy(built("dsw-helper.exe"), programs.join("dsw-helper64.exe")).unwrap();
        Test {
            sandbox: Sandbox(Windows {
                records: Records(folder.join("DSW").join("apps")),
                name,
                programs,
                menu: folder.join("menu"),
                show,
            }),
            folder,
            _watch: watch,
        }
    }

    /// The probe under a name that says what it installs.
    fn installer(&self, name: &str) -> PathBuf {
        let path = self.folder.join(name);
        fs::copy(built("dsw-probe.exe"), &path).unwrap();
        path
    }

    fn install(&self) -> App {
        self.install_from(&self.installer("Probe Setup.exe"))
    }

    fn install_from(&self, file: &Path) -> App {
        self.install_with(file, With::Nothing)
    }

    fn install_with(&self, file: &Path, with: With) -> App {
        match self
            .sandbox
            .install(file, with, Permissions::default(), |_| {})
        {
            Ok(Outcome::Done(app)) => app,
            other => panic!("{other:?}"),
        }
    }

    fn container(&self, id: &Id) -> Container {
        Container::of(&format!("{}.{id}", self.sandbox.0.name.to_lowercase())).unwrap()
    }

    /// Has the installed probe do `arguments`, and gives its answer.
    fn ask(&self, app: &App, arguments: &str) -> String {
        self.ask_program(app, &app.programs[0], arguments)
    }

    fn ask_program(&self, app: &App, program: &Program, arguments: &str) -> String {
        let file = self
            .container(&app.id)
            .folder()
            .unwrap()
            .join(r"S\C\answer.txt");
        let _ = fs::remove_file(&file);
        let app = self.sandbox.find(app.id.as_str()).unwrap();
        let ended = self
            .sandbox
            .0
            .run(
                Run {
                    id: &app.id,
                    program: &Program {
                        arguments: arguments.into(),
                        ..program.clone()
                    },
                    permissions: &app.permissions,
                    installs: false,
                },
                &mut |_| true,
            )
            .unwrap();
        let answer = fs::read_to_string(&file);
        assert_eq!(ended.code, 0, "{answer:?}");
        answer.unwrap()
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        for app in self.sandbox.list().unwrap_or_default() {
            let _ = self.sandbox.remove(app.id.as_str());
        }
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// In place of the dialog: the user closes it.
fn show(notice: &Notice) -> Result<bool, String> {
    assert!(notice.open_in_dsw.contains("DSW"));
    Ok(false)
}

fn has_key(root: HKEY, path: &str) -> bool {
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut key = std::ptr::null_mut();
    // SAFETY: the path ends with a zero.
    unsafe {
        let is_there = RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &mut key) == 0;
        if is_there {
            RegCloseKey(key);
        }
        is_there
    }
}

#[test]
fn w_fr11_an_installed_app_runs_and_removing_it_leaves_no_trace() {
    let test = Test::new();
    let app = test.install();
    assert_eq!(app.name, "DSW Probe");
    assert_eq!(
        app.programs[0].path,
        r"C:\Program Files\DSW Probe\probe.exe"
    );
    // Nothing of it is on the host, where the installer named its places.
    let on_host = || {
        Path::new(r"C:\Program Files\DSW Probe").exists()
            || Path::new(r"C:\Windows\dsw-probe.ini").exists()
            || has_key(HKEY_LOCAL_MACHINE, r"SOFTWARE\DSW Probe")
            || has_key(HKEY_CURRENT_USER, r"SOFTWARE\DSW Probe")
    };
    assert!(!on_host());
    assert_eq!(test.ask(&app, "installed"), "missing: []");
    assert_eq!(test.ask(&app, "child"), "missing: []");

    // The host shows it as one of the sandbox, and where it is removed.
    let entry = test.sandbox.0.menu.join("DSW Probe (Sandbox).lnk");
    let shown = {
        let _com = ComApartment::enter();
        shell_link::read(&entry).unwrap()
    };
    assert_eq!(shown.arguments, "run probe-setup \"DSW Probe\"");
    assert_eq!(shown.target, test.sandbox.0.programs.join("dsw-open.exe"));
    let name = format!("{}.probe-setup", test.sandbox.0.name);
    assert_eq!(shown.app_user_model_id, format!("{name}.DSW-Probe"));
    let picture = shown.icon.0;
    assert!(picture.is_file(), "{}", picture.display());
    let listed = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{name}");
    assert!(has_key(HKEY_CURRENT_USER, &listed));

    let folder = test.container(&app.id).folder().unwrap();
    let profile = folder.parent().unwrap().to_owned();
    let key = format!(r"Software\{}", test.sandbox.0.name);
    assert!(profile.exists() && has_key(HKEY_CURRENT_USER, &key));
    test.sandbox.remove(app.id.as_str()).unwrap();
    assert!(!profile.exists() && !has_key(HKEY_CURRENT_USER, &key));
    assert!(!entry.exists() && !has_key(HKEY_CURRENT_USER, &listed));
    assert!(!test.folder.join("DSW").exists());
    assert!(!on_host());
}

#[test]
fn w_fr11_a_host_folder_is_closed_until_the_user_opens_it() {
    let test = Test::new();
    let app = test.install();
    let id = app.id.as_str();
    let folder = test.folder.join("mine");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("note.txt"), "secret").unwrap();
    let folder = folder.to_string_lossy().into_owned();
    let read = format!("read \"{folder}\\note.txt\"");
    let write = format!("write \"{folder}\\new.txt\"");
    assert_eq!(test.ask(&app, &read), "NotFound");
    // By the kernel's own name for the file the library lets the program through, and the
    // container does not.
    let (drive, device) = drives()
        .into_iter()
        .find(|(drive, _)| folder.starts_with(*drive))
        .unwrap();
    let rest = folder.strip_prefix(&format!("{drive}:")).unwrap();
    let past = format!(r#"read "\\?\GLOBALROOT{device}{rest}\note.txt""#);
    assert_eq!(test.ask(&app, &past), "PermissionDenied");

    let open = |writes| {
        test.sandbox
            .permit(id, |may, kept| may.open(&folder, writes, kept))
            .unwrap()
    };
    open(false);
    assert_eq!(test.ask(&app, &read), "secret");
    assert_eq!(test.ask(&app, &format!("list \"{folder}\"")), "note.txt");
    assert_eq!(test.ask(&app, &write), "Err(PermissionDenied)");
    assert_eq!(test.ask(&app, &past), "PermissionDenied");

    open(true);
    assert_eq!(test.ask(&app, &write), "Ok(())");
    let rename = format!("rename \"{folder}\\new.txt\" \"{folder}\\newer.txt\"");
    assert_eq!(test.ask(&app, &rename), "Ok(())");
    let newer = Path::new(&folder).join("newer.txt");
    assert_eq!(fs::read_to_string(newer).unwrap(), "written");

    // The system copies a file in a way of its own, in both directions.
    for (from, to) in [
        (format!(r"{folder}\newer.txt"), r"C:\copy.txt".to_owned()),
        (r"C:\copy.txt".to_owned(), format!(r"{folder}\copy.txt")),
    ] {
        let copy = format!("copy \"{from}\" \"{to}\"");
        assert_eq!(test.ask(&app, &copy), "Ok(())", "{copy}");
    }
    let copy = Path::new(&folder).join("copy.txt");
    assert_eq!(fs::read_to_string(copy).unwrap(), "written");

    test.sandbox
        .permit(id, |may, _| {
            assert!(may.close(&folder));
            Ok(())
        })
        .unwrap();
    assert_eq!(test.ask(&app, &read), "NotFound");
}

#[test]
fn w_fr11_a_program_of_an_opened_folder_runs_in_the_sandbox() {
    let test = Test::new();
    let app = test.install();
    let folder = test.folder.join("tools");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("note.txt"), "note").unwrap();
    let program = folder.join("tool.exe");
    fs::copy(built("dsw-probe.exe"), &program).unwrap();
    let path = |path: &Path| path.to_string_lossy().into_owned();
    test.sandbox
        .permit(app.id.as_str(), |may, kept| {
            may.open(&path(&folder), false, kept)
        })
        .unwrap();
    let tool = Program {
        path: path(&program),
        ..Program::default()
    };
    // Started by the host's program, by a program inside, and by itself.
    let beside = "beside note.txt";
    assert_eq!(test.ask_program(&app, &tool, beside), "note note");
    let start = format!("start \"{}\" {beside}", tool.path);
    assert_eq!(test.ask(&app, &start), "note note");
    assert_eq!(test.ask_program(&app, &tool, &start), "note note");
    // It is in the container all the same.
    fs::write(test.folder.join("secret.txt"), "secret").unwrap();
    let read = format!("read \"{}\"", test.folder.join("secret.txt").display());
    assert_eq!(test.ask_program(&app, &tool, &read), "NotFound");
    let copies = test.container(&app.id).folder().unwrap().join("R");
    assert!(!copies.exists());
}

#[test]
fn w_fr11_an_installer_of_several_files_installs_from_its_folder() {
    let test = Test::new();
    let disk = test.folder.join("disk");
    fs::create_dir(&disk).unwrap();
    let file = disk.join("Disk Setup.exe");
    fs::copy(built("dsw-probe.exe"), &file).unwrap();
    fs::copy(&file, disk.join("probe.bin")).unwrap();
    let alone = test
        .sandbox
        .install(&file, With::Nothing, Permissions::default(), |_| {});
    assert!(alone.is_err(), "{alone:?}");
    let app = test.install_with(&file, With::ItsFolder);
    assert!(app.permissions.folders.is_empty());
    assert_eq!(test.ask(&app, "installed"), "missing: []");
    let read = format!("read \"{}\"", disk.join("probe.bin").display());
    assert_eq!(test.ask(&app, &read), "NotFound");
}

#[test]
fn w_fr11_an_app_its_installer_started_is_installed_while_it_goes_on() {
    let test = Test::new();
    let file = test.installer("Lasting Setup.exe");
    let mut told = false;
    let installed = test
        .sandbox
        .install(&file, With::Nothing, Permissions::default(), |app| {
            told = true;
            assert_eq!(app.programs.len(), 1);
            // The app waits for ever: removing it ends it, and so the installation.
            test.sandbox.remove(app.id.as_str()).unwrap();
        });
    assert!(
        told && matches!(installed, Ok(Outcome::Done(_))),
        "{installed:?}"
    );
    assert!(test.sandbox.list().unwrap().is_empty());
}

#[test]
fn w_fr11_an_app_sees_the_system_and_not_the_hosts_apps() {
    let test = Test::new();
    let app = test.install();
    let system = test.ask(&app, r"list C:\Windows");
    let names: Vec<String> = system.lines().map(str::to_lowercase).collect();
    for name in ["dsw-probe.ini", "system32", "fonts"] {
        let count = names.iter().filter(|found| *found == name).count();
        assert_eq!(count, 1, "{name}");
    }
    let programs = test.ask(&app, r#"list "C:\Program Files""#);
    assert_eq!(programs, "Common Files\nDSW Probe");
    let keys = test.ask(&app, "programs");
    let keys: Vec<&str> = keys.lines().collect();
    assert!(
        keys.contains(&"DSW Probe") && keys.contains(&"Microsoft"),
        "{keys:?}"
    );
    let system = [
        "classes",
        "microsoft",
        "policies",
        "odbc",
        "khronos",
        "wow6432node",
        "dsw probe",
        "nvidia corporation",
        "amd",
        "ati technologies",
        "intel",
    ];
    for key in keys {
        assert!(system.contains(&&*key.to_lowercase()), "{key}");
    }
}

/// An installer asks a drive what names its files may have, and the drive of the profile answers.
#[test]
fn w_fr11_a_drive_says_what_it_is_formatted_with() {
    let test = Test::new();
    let app = test.install();
    assert_eq!(test.ask(&app, r"volume C:\"), "NTFS 255");
    assert_eq!(test.ask(&app, "volume"), "NTFS 255");
    // One the app has no file on yet, as the drive of a folder that was opened to it.
    let of_tests = test.folder.to_str().unwrap().split_at(3).0;
    assert_eq!(test.ask(&app, &format!("volume {of_tests}")), "NTFS 255");
    // A folder is none, as on the host.
    let folder = test.ask(&app, r"volume C:\Windows\");
    assert!(folder.contains("(os error 144)"), "{folder}");
}

/// A package that installs the probe, in a folder of its own.
fn package(test: &Test, change: impl FnOnce(&mut package::Package)) -> PathBuf {
    let folder = test.folder.join("package");
    fs::create_dir(&folder).unwrap();
    let mut package = package::Package {
        program: built("dsw-probe.exe"),
        library: built("dsw_probe_action.dll"),
        beside: false,
        value_end: "[SCRIPTED]",
        condition: "1",
    };
    change(&mut package);
    package.write(&folder)
}

#[test]
fn w_fr11_a_package_is_installed_without_the_service_of_the_system() {
    let test = Test::new();
    let app = test.install_from(&package(&test, |_| {}));
    let names: Vec<&str> = app.programs.iter().map(|one| &*one.name).collect();
    assert_eq!(names, ["DSW Probe"]);
    let program = &app.programs[0];
    assert_eq!(program.path, r"C:\Program Files\DSW Probe\probe.exe");
    assert_eq!(program.arguments, "installed");
    // Its file, what its library did, and what that and its script found out, in both keys.
    assert_eq!(test.ask(&app, "installed"), "missing: []");
    // The variables it set are the app's, and the host's list of folders is still in its own.
    let folder = "C:\\Program Files\\DSW Probe\\";
    assert_eq!(test.ask(&app, "variable DSW_PROBE"), folder);
    let path = test.ask(&app, "variable Path").to_lowercase();
    let has = |folder: &str| path.split(';').any(|one| one == folder.to_lowercase());
    let system = format!(r"{}\system32", std::env::var("SystemRoot").unwrap());
    assert!(has(folder) && has(&system), "{path}");
    assert!(std::env::var_os("DSW_PROBE").is_none());
    assert!(!Path::new(r"C:\Program Files\DSW Probe").exists());
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        assert!(!has_key(root, r"SOFTWARE\DSW Probe"));
    }
}

/// The host's reader of packages works in the container as on the host. What it is refused is said for
/// both, one after the other.
#[test]
fn w_fr11_the_hosts_reader_opens_a_package_in_the_sandbox() {
    let test = Test::new();
    let installer = package(&test, |_| {}).with_file_name("Trace Setup.exe");
    fs::copy(built("dsw-probe.exe"), &installer).unwrap();
    let on_host = Command::new(&installer).arg("look").status().unwrap();
    assert!(on_host.success(), "{on_host}");
    let app = test.install_with(&installer, With::ItsFolder);
    assert_eq!(test.ask(&app, "installed"), "missing: []");
}

#[test]
fn w_fr11_a_package_finds_the_files_beside_it() {
    let test = Test::new();
    let file = package(&test, |package| package.beside = true);
    let app = test.install_with(&file, With::ItsFolder);
    assert_eq!(test.ask(&app, "installed"), "missing: []");
}

#[test]
fn w_fr11_a_package_an_installer_hands_to_the_systems_installer_is_the_sandboxs() {
    for name in ["Command Setup.exe", "Library Setup.exe"] {
        let test = Test::new();
        // Its keys are only right with what the installer says to it.
        let file = package(&test, |package| package.value_end = "[GIVEN]");
        let installer = file.with_file_name(name);
        fs::copy(built("dsw-probe.exe"), &installer).unwrap();
        let app = test.install_with(&installer, With::ItsFolder);
        assert_eq!(test.ask(&app, "installed"), "missing: []", "{name}");
    }
}

#[test]
fn w_fr11_a_package_that_does_not_fit_this_computer_leaves_nothing() {
    let test = Test::new();
    let file = package(&test, |package| package.condition = "NEVER");
    let installed = test
        .sandbox
        .install(&file, With::Nothing, Permissions::default(), |_| {});
    assert!(installed.is_err(), "{installed:?}");
    assert!(test.sandbox.list().unwrap().is_empty());
}

/// Installs and runs the probe that lies in `other`, which needs the library with this `end`.
fn is_shut_in(other: &Path, end: &str) {
    let test = Test::new();
    let library = LIBRARY.replace("64.dll", end);
    fs::copy(
        other.join("dsw_inside.dll"),
        test.sandbox.0.programs.join(library),
    )
    .unwrap();
    let file = test.folder.join("Probe Setup.exe");
    fs::copy(other.join("dsw-probe.exe"), &file).unwrap();
    if end == "32.dll" {
        // Without what changes it the program does not run, and the reason is said at once.
        let refused = test
            .sandbox
            .install(&file, With::Nothing, Permissions::default(), |_| {});
        let why = refused.unwrap_err();
        assert!(why.contains("(os error 2)"), "{why}");
        let helper = test.sandbox.0.programs.join("dsw-helper32.exe");
        fs::copy(other.join("dsw-helper.exe"), helper).unwrap();
    }
    let app = test.install_from(&file);
    assert_eq!(test.ask(&app, "installed"), "missing: []");
    assert_eq!(test.ask(&app, "child"), "missing: []");
    // From here to a program of the computer's own size, and back.
    let own = Path::new("C:\\").join("own.exe");
    let there = test
        .container(&app.id)
        .folder()
        .unwrap()
        .join(r"S\C\own.exe");
    fs::copy(built("dsw-probe.exe"), there).unwrap();
    let back = format!("start {} child", own.display());
    assert_eq!(test.ask(&app, &back), "missing: []");
    for key in [r"SOFTWARE\DSW Probe", r"SOFTWARE\WOW6432Node\DSW Probe"] {
        assert!(!has_key(HKEY_LOCAL_MACHINE, key));
    }
    let secret = test.folder.join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    let read = format!("read \"{}\"", secret.display());
    assert_eq!(test.ask(&app, &read), "NotFound");
    // A package may bring a library of this kind.
    let caller = format!("dsw-package{}", end.replace(".dll", ".exe"));
    fs::copy(other.join(PACKAGES), test.sandbox.0.programs.join(caller)).unwrap();
    let of_package = test.install_from(&package(&test, |package| {
        package.library = other.join("dsw_probe_action.dll")
    }));
    assert_eq!(test.ask(&of_package, "installed"), "missing: []");
}

#[test]
#[ignore = "needs the 32-bit library and probe, which DSW_TEST_NARROW names"]
fn w_fr11_programs_of_32_bits_are_shut_in_as_well() {
    let built = built_for("i686-pc-windows-msvc", "DSW_TEST_NARROW");
    is_shut_in(&built, "32.dll");
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "needs the library and probe of x64, which DSW_TEST_X64 names"]
fn w_fr11_programs_of_x64_are_shut_in_on_arm64_as_well() {
    let built = built_for("x86_64-pc-windows-msvc", "DSW_TEST_X64");
    is_shut_in(&built, "x64.dll");
}

#[test]
fn x_fr12_a_window_of_the_sandbox_says_so_in_its_title() {
    let test = Test::new();
    let app = test.install();
    assert_eq!(
        test.ask(&app, "window"),
        "Notepad (Sandbox)\nnotes.txt - Notepad (Sandbox)"
    );
}

#[test]
fn w_fr12_an_app_that_installs_a_driver_cannot_run_and_leaves_nothing() {
    let test = Test::new();
    let file = test.installer("Driver Setup.exe");
    let expected = Outcome::CannotRun {
        need: Need::Driver,
        open_in_dsw: false,
    };
    let installed = test
        .sandbox
        .install(&file, With::Nothing, Permissions::default(), |_| {});
    assert_eq!(installed, Ok(expected));
    assert!(test.sandbox.list().unwrap().is_empty());
    let id = Id::new("driver-setup").unwrap();
    assert!(!test
        .container(&id)
        .folder()
        .is_ok_and(|folder| folder.exists()));
}
