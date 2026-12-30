//! macOS: a job of the user's own launchd, which keeps it apart from the app or the terminal it
//! was asked for in and stops it when the user signs out.

use std::path::Path;
use std::process::{Command, Stdio};

use dsx_base::app_bundle::{plist_strings, xml_escape};

use super::Launch;
use crate::layout;

/// What the jobs' names begin with. Each start has a name of its own: launchd still knows the
/// job before it for a moment after it ended.
const JOBS: &str = "org.thisisthepy.dsl.hostd.";

/// A program for launchd to run once.
pub struct Job<'a> {
    pub name: &'a str,
    pub program: &'a Path,
    pub arguments: &'a [String],
    /// The Mach service it takes from launchd, if it has one.
    pub service: Option<&'a str>,
}

/// The job as launchd reads it.
fn text_of(job: &Job<'_>) -> String {
    let program = job.program.display().to_string();
    let arguments: Vec<&String> = std::iter::once(&program).chain(job.arguments).collect();
    let service = job.service.map_or_else(String::new, |service| {
        format!(
            "<key>MachServices</key><dict><key>{}</key><true/></dict>\n",
            xml_escape(service)
        )
    });
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>{}</string>\n\
         {}{service}\
         <key>RunAtLoad</key><true/>\n\
         <key>LaunchOnlyOnce</key><true/>\n\
         <key>ProcessType</key><string>Interactive</string>\n\
         <key>ExitTimeOut</key><integer>100</integer>\n\
         </dict></plist>\n",
        xml_escape(job.name),
        plist_strings("ProgramArguments", &arguments)
    )
}

/// Has the user's launchd run `job`, which it reads at `path` meanwhile. Otherwise the program runs by
/// itself: a user who is signed in from afar only has no such launchd.
pub fn run(job: &Job<'_>, path: &Path) -> Result<(), String> {
    std::fs::write(path, text_of(job)).map_err(|why| why.to_string())?;
    // SAFETY: has no arguments and cannot fail.
    let user = unsafe { libc::getuid() };
    let done = Command::new("/bin/launchctl")
        .args(["bootstrap", &format!("gui/{user}")])
        .arg(path)
        .output();
    let _ = std::fs::remove_file(path);
    let done = done.map_err(|why| why.to_string())?;
    if done.status.success() {
        return Ok(());
    }
    Command::new(job.program)
        .args(job.arguments)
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

pub(super) fn launch(launch: &Launch<'_>) -> Result<(), String> {
    let job = Job {
        name: &format!("{JOBS}{}", std::process::id()),
        program: launch.program,
        arguments: &launch.arguments,
        service: None,
    };
    run(&job, &layout::service_job(launch.state))
}

/// Has launchd forget the job `name`, and end it when it still runs.
pub fn forget(name: &str) {
    // SAFETY: has no arguments and cannot fail.
    let user = unsafe { libc::getuid() };
    let _ = Command::new("/bin/launchctl")
        .args(["bootout", &format!("gui/{user}/{name}")])
        .stderr(Stdio::null())
        .status();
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
        let arguments = ["--state", "/s", "--tell", "/t", "--start", "a"].map(str::to_owned);
        let mut asked = Job {
            name: "a",
            program: Path::new("/Apps/A & \"B\"/dsl-hostd"),
            arguments: &arguments,
            service: None,
        };
        let job = text_of(&asked);
        assert!(!job.contains("MachServices"));
        assert!(job.contains("<key>Label</key><string>a</string>\n"));
        assert!(job.contains(
            "<key>ProgramArguments</key><array><string>/Apps/A &amp; &quot;B&quot;/dsl-hostd</string><string>--state</string>"
        ));
        asked.service = Some("a.pictures");
        assert!(text_of(&asked)
            .contains("<key>MachServices</key><dict><key>a.pictures</key><true/></dict>\n"));
    }
}
