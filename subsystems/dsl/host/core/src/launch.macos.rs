//! macOS: a job of the user's own launchd, which keeps it apart from the app or the terminal it
//! was asked for in and stops it when the user signs out.

use std::process::{Command, Stdio};

use dsx_base::app_bundle::xml_escape;

use super::Launch;
use crate::layout;

/// What the jobs' names begin with. Each start has a name of its own: launchd still knows the
/// job before it for a moment after it ended.
const JOBS: &str = "org.thisisthepy.dsl.hostd.";

fn text(value: &str) -> String {
    format!("<string>{}</string>", xml_escape(value))
}

/// The job as launchd reads it.
fn job(name: &str, launch: &Launch<'_>) -> String {
    let program = launch.program.display().to_string();
    let arguments: String = std::iter::once(&program)
        .chain(&launch.arguments)
        .map(|argument| text(argument))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key>{}\n\
         <key>ProgramArguments</key><array>{arguments}</array>\n\
         <key>RunAtLoad</key><true/>\n\
         <key>LaunchOnlyOnce</key><true/>\n\
         <key>ProcessType</key><string>Interactive</string>\n\
         <key>ExitTimeOut</key><integer>100</integer>\n\
         </dict></plist>\n",
        text(name)
    )
}

pub fn launch(launch: &Launch<'_>) -> Result<(), String> {
    let name = format!("{JOBS}{}", std::process::id());
    let path = layout::service_job(launch.state);
    std::fs::write(&path, job(&name, launch)).map_err(|why| why.to_string())?;
    // SAFETY: has no arguments and cannot fail.
    let user = unsafe { libc::getuid() };
    let done = Command::new("/bin/launchctl")
        .args(["bootstrap", &format!("gui/{user}")])
        .arg(&path)
        .output();
    let _ = std::fs::remove_file(&path);
    let done = done.map_err(|why| why.to_string())?;
    if done.status.success() {
        return Ok(());
    }
    // A user who is signed in from afar only has no such launchd.
    Command::new(launch.program)
        .args(&launch.arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|why| {
            let said = String::from_utf8_lossy(&done.stderr);
            format!("{why}; launchctl: {}", said.trim())
        })
}

/// Has launchd forget the job this process is, which it otherwise lists until the user signs out.
pub fn over() {
    let Some(name) = std::env::var("XPC_SERVICE_NAME").ok() else {
        return;
    };
    if name.starts_with(JOBS) {
        // SAFETY: has no arguments and cannot fail.
        let user = unsafe { libc::getuid() };
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", &format!("gui/{user}/{name}")])
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr1_the_job_names_the_program_as_it_is() {
        let launch = Launch {
            program: std::path::Path::new("/Apps/A & \"B\"/dsl-hostd"),
            arguments: ["--state", "/s", "--tell", "/t", "--start", "a"]
                .map(str::to_owned)
                .into(),
            state: std::path::Path::new("/s"),
        };
        let job = job("a", &launch);
        assert!(job.contains(
            "<array><string>/Apps/A &amp; &quot;B&quot;/dsl-hostd</string><string>--state</string>"
        ));
    }
}
