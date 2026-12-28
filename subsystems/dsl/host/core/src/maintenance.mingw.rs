//! Windows: a task of the user's in its Task Scheduler.

use std::os::windows::process::CommandExt;
use std::process::Command;

use dsx_base::app_bundle::xml_escape;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::Run;
use dsx_files::feature_store::civil;

/// A program without a window, which `dsl` would have for a moment.
pub(super) const PROGRAM: &str = "dsl-open";

/// What the program is told.
pub(super) fn words(state: &str) -> Vec<String> {
    let words = ["--tidy", state];
    words.map(str::to_owned).into()
}

/// Setup removes the tasks of all users by these names.
pub(super) fn name() -> String {
    let user = dsx_base::user::current_user_sid().unwrap_or_default();
    format!("DSL unused features {user}")
}

fn schtasks(words: &[&str]) -> Result<(), String> {
    let folder = std::env::var_os("SystemRoot").ok_or("Windows does not say where it is")?;
    let done = Command::new(std::path::Path::new(&folder).join(r"System32\schtasks.exe"))
        .args(words)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|why| why.to_string())?;
    match done.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&done.stderr).trim().to_owned()),
    }
}

/// An argument as programs of Windows read it.
fn quoted(word: &str) -> String {
    // A path ends with no backslash, which would take the quote for its own, unless it is a drive.
    let end = if word.ends_with('\\') { "\\" } else { "" };
    format!("\"{word}{end}\"")
}

fn task(run: &Run) -> String {
    let (year, month, day) = civil(run.day);
    let words: Vec<String> = run.arguments.iter().map(|word| quoted(word)).collect();
    let program = run.program.display().to_string();
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Removes what no program of a Linux distribution used for long from this computer's disk</Description></RegistrationInfo>
  <Triggers><TimeTrigger><StartBoundary>{year:04}-{month:02}-{day:02}T00:00:00Z</StartBoundary></TimeTrigger></Triggers>
  <Principals><Principal id="User"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <Priority>9</Priority>
  </Settings>
  <Actions Context="User"><Exec><Command>{}</Command><Arguments>{}</Arguments></Exec></Actions>
</Task>
"#,
        xml_escape(&program),
        xml_escape(&words.join(" "))
    )
}

pub(super) fn ask(run: &Run) -> Result<(), String> {
    let file = std::env::temp_dir().join(format!("dsl-task-{}.xml", std::process::id()));
    let bytes: Vec<u8> = std::iter::once(0xfeff)
        .chain(task(run).encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let at = |why: std::io::Error| format!("{}: {why}", file.display());
    std::fs::write(&file, bytes).map_err(at)?;
    let path = file.display().to_string();
    let done = schtasks(&["/Create", "/F", "/TN", &run.name, "/XML", &path]);
    let _ = std::fs::remove_file(&file);
    done
}

pub(super) fn forget(name: &str) -> Result<(), String> {
    if schtasks(&["/Query", "/TN", name]).is_err() {
        // The user removed it.
        return Ok(());
    }
    schtasks(&["/Delete", "/F", "/TN", name])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr38_the_task_runs_once_and_names_the_program_as_it_is() {
        let task = task(&Run {
            name: "a".into(),
            program: r"C:\Program Files\A & B\dsl-open.exe".into(),
            arguments: words(r"C:\Users\a b\DSL"),
            day: 20_814,
        });
        assert!(task.contains("<StartBoundary>2026-12-27T00:00:00Z</StartBoundary>"));
        assert!(!task.contains("<Repetition>") && !task.contains("Calendar"));
        assert!(task.contains(r"<Command>C:\Program Files\A &amp; B\dsl-open.exe</Command>"));
        assert!(task.contains(r"&quot;--tidy&quot; &quot;C:\Users\a b\DSL&quot;"));
    }
}
