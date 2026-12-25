//! `dsl`: DSL's command.
//!
//! ```text
//! dsl list                 the installed distributions, and the ones that can be added
//! dsl install [<id>]       adds a distribution, or the default one
//! dsl install --image <file> <id>
//!                          adds it from its publisher's image, which was downloaded already
//! dsl remove <id>          removes a distribution and its disks, the default one too
//! dsl start                starts DSL, and ends once every distribution is up
//! dsl stop                 shuts every distribution down, and ends once DSL is gone
//! dsl status               whether DSL runs, and why it last ended when it does not
//! dsl shell                opens a shell in a distribution, starting DSL when it does not run.
//!                          It starts in the current folder as the distribution has it, and in
//!                          the home folder, saying why, when the distribution does not see it
//! dsl shell -- <command> [<argument>...]
//!                          has the shell there run one command, and ends with its exit code
//! dsl shell --cd <folder> [-- <command>...]
//!                          starts in that folder, of the host or of the distribution; `~` is
//!                          the user's home there. No shell opens when it is not there. An entry
//!                          of the start menu or of a terminal's profiles opens `--cd ~`.
//!                          On Linux and macOS a path that begins with `/` is the
//!                          distribution's, unless it is in the host user's home, in a shared
//!                          folder or on a drive other than the one at `/`; a relative path is
//!                          always the host's
//! dsl share <id>           the host's folders and drives a distribution sees
//! dsl share <id> <what> on|off
//!                          turns one on or off: `drives`, a standard folder (`Documents`), or
//!                          the whole path of a folder; at once when DSL runs. What a program has
//!                          open in a folder that is turned off gives it an error from then on
//! dsl port <id>            the ports of a distribution the host's programs reach at `localhost`
//! dsl port <id> <port> on|off [<host port>]
//!                          opens or closes one at once, and keeps it so; with another number,
//!                          that is the one it has on the host
//! dsl update               installs the newest DSL. Distributions that run are shut down only once
//!                          you said so, here or with `--stop`
//! dsl update --check       only says whether there is a newer one; with `--json`, as JSON
//! dsl --version            which DSL, kernel and distributions are installed
//! dsl settings             opens the settings app
//! dsl settings --json [--watch]
//!                          what that app shows, as one line of JSON; with `--watch` another one
//!                          at each change, until this program's input ends
//! ```
//!
//! `dsl --state <folder> ...` uses another folder than the user's own for DSL's state, for tests.

use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

use dsl_host_core::distros::{self, Processor};
use dsl_host_core::integration::shares::{Chosen, ALL_DRIVES};
use dsl_host_core::integration::shell_folder::{Folder, Places};
use dsl_host_core::integration::{self, opener};
use dsl_host_core::lock::Lock;
use dsl_host_core::running::Running;
use dsl_host_core::starting::{self, Service};
use dsl_host_core::{command_line, install, layout, places, ports, settings, update, versions};
use dsx_files::file_share::FOLDERS;
use dsx_process::session::SessionState;
use dsx_process::shell_client;
use dsx_process::terminal::NOT_STARTED;
use dsx_protocol::host_api::types::SetGuestPort;

/// Where this host's build of the settings app is, below the folder of this program.
#[cfg(windows)]
const SETTINGS_APP: &str = r"settings\DsxSettings.exe";
#[cfg(target_os = "linux")]
const SETTINGS_APP: &str = "dsx-settings";
#[cfg(target_os = "macos")]
const SETTINGS_APP: &str = "DSX Settings.app/Contents/MacOS/DsxSettings";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (named, words) = match words.as_slice() {
        ["--state", folder, rest @ ..] => (Some(PathBuf::from(folder)), rest),
        words => (None, words),
    };
    let is_named = named.is_some();
    let result = match (named.or_else(places::state), words) {
        (None, _) => Err("this user has no folder for DSL's state".to_owned()),
        (Some(state), ["list"]) => list(&state),
        (Some(state), ["install"]) => default_id().and_then(|id| add(&state, id, None)),
        (Some(state), ["install", id]) => add(&state, id, None),
        (Some(state), ["install", "--image", image, id]) => add(&state, id, Some(Path::new(image))),
        (Some(state), ["remove", id]) => install::remove(&state, id),
        (Some(state), ["start"]) => start(&state),
        (Some(state), ["stop"]) => stop(&state),
        (Some(state), ["status"]) => status(&state),
        (Some(state), ["shell", rest @ ..]) if shell_words(rest).is_some() => {
            let (cd, command) = shell_words(rest).unwrap_or_default();
            let command = command.map(command_line::line).into_iter().collect();
            return shell(&state, cd, command);
        }
        (Some(state), ["share", id]) => shared(&state, id),
        (Some(state), ["share", id, what, "on"]) => share(&state, id, what, true),
        (Some(state), ["share", id, what, "off"]) => share(&state, id, what, false),
        (Some(state), ["port", id]) => list_ports(&state, id),
        (Some(state), ["port", id, port, on, rest @ ..]) if rest.len() < 2 => {
            port_words(port, on, rest.first().copied())
                .and_then(|(port, open, host_port)| set_port(&state, id, port, open, host_port))
        }
        (Some(state), ["update", rest @ ..]) => update::run(&state, rest),
        (Some(state), ["--version"]) => versions::print(&state),
        (Some(state), ["settings"]) => open_settings(&state, is_named),
        (Some(state), ["settings", "--json"]) => {
            println!("{}", settings::once(&state));
            Ok(())
        }
        (Some(state), ["settings", "--json", "--watch"]) => {
            settings::watch(&state, std::io::stdin(), &mut std::io::stdout())
        }
        _ => Err(
            "usage: dsl list | dsl install [--image <file>] [<id>] | dsl remove <id> | dsl start | \
             dsl stop | dsl status | dsl shell [--cd <folder>] [-- <command>] | \
             dsl share <id> [<folder>|drives on|off] | dsl port <id> [<port> on|off [<host port>]] | \
             dsl update [--check [--json] | --stop] | dsl --version | dsl settings"
                .to_owned(),
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dsl: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Opens DSX's settings app, which asks this program for everything it shows.
fn open_settings(state: &Path, is_named: bool) -> Result<(), String> {
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    let app = own.with_file_name(SETTINGS_APP);
    let mut command = std::process::Command::new(&app);
    if is_named {
        let state = std::path::absolute(state).map_err(|why| why.to_string())?;
        command.arg("--state").arg(state);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|why| format!("{}: {why}", app.display()))
}

fn list(state: &Path) -> Result<(), String> {
    let installed = install::read_installed(state);
    for offered in distros::offered_on(Processor::host()) {
        let mark = if installed.contains(offered.id) {
            "*"
        } else {
            " "
        };
        let note = if offered.recommended {
            " (recommended)"
        } else {
            ""
        };
        println!("{mark} {:<16} {}{note}", offered.id, offered.name);
    }
    Ok(())
}

/// The distribution a new install has.
fn default_id() -> Result<&'static str, String> {
    distros::offered_on(Processor::host())
        .into_iter()
        .find(|offered| offered.default)
        .map(|offered| offered.id)
        .ok_or_else(|| "DSL has no distribution for this computer".to_owned())
}

fn add(state: &Path, id: &str, image: Option<&Path>) -> Result<(), String> {
    let pin = distros::offered_pin(id, Processor::host()).map_err(|why| why.to_string())?;
    install::install(state, &pin, image, &mut install::Computer)
}

/// The folder `--cd` names and the command after `--`, of the words after `shell`; `None` for
/// other words.
fn shell_words<'a>(words: &'a [&'a str]) -> Option<(Option<&'a str>, Option<&'a [&'a str]>)> {
    let (cd, words) = match words {
        ["--cd", folder, rest @ ..] => (Some(*folder), rest),
        words => (None, words),
    };
    match words {
        [] => Some((cd, None)),
        ["--", command @ ..] if !command.is_empty() => Some((cd, Some(command))),
        _ => None,
    }
}

/// The folder the shell starts in: what `--cd` names, and else the current folder, or the home
/// with a line that says why.
fn start_folder(state: &Path, cd: Option<&str>) -> Result<Folder, String> {
    let installed = install::read_installed(state);
    // The distribution a shell opens in. Without one, DSL says so as it starts.
    let Some(id) = installed.ids().first() else {
        return Ok(Folder::default());
    };
    let places = Places::of(&Chosen::read(state, id));
    if let Some(cd) = cd {
        return places.chosen(cd);
    }
    let current = std::env::current_dir().map_err(|why| format!("the current folder: {why}"));
    let (folder, why) = places.current(current);
    if let Some(why) = why {
        eprintln!("dsl: the shell opens in your home folder: {why}");
    }
    Ok(folder)
}

/// Opens a shell in the terminal this program is in, and ends as the shell does.
fn shell(state: &Path, cd: Option<&str>, command: Vec<String>) -> ExitCode {
    let spec = shell_client::here(command);
    // Before DSL is started: a folder that is not there opens nothing.
    let ended = start_folder(state, cd)
        .and_then(|folder| starting::ensure(state, None)?.shell(&spec, &folder))
        .and_then(|connection| shell_client::run(connection, spec.pty));
    let code = ended.unwrap_or_else(|error| {
        eprintln!("dsl: {error}");
        NOT_STARTED
    });
    ExitCode::from(code as u8)
}

fn check_installed(state: &Path, id: &str) -> Result<(), String> {
    if install::read_installed(state).contains(id) {
        Ok(())
    } else {
        Err(format!("{id} is not installed"))
    }
}

fn shared(state: &Path, id: &str) -> Result<(), String> {
    check_installed(state, id)?;
    let chosen = Chosen::read(state, id);
    for name in std::iter::once(ALL_DRIVES).chain(FOLDERS) {
        let on = chosen.is_on(name, integration::is_sandbox());
        println!("{} {name}", if on { "on " } else { "off" });
    }
    for folder in &chosen.folders {
        println!("on  {}", folder.display());
    }
    Ok(())
}

fn share(state: &Path, id: &str, what: &str, on: bool) -> Result<(), String> {
    check_installed(state, id)?;
    if opener::share(state, id, what, on)? {
        return Ok(());
    }
    // DSL does not run: it starts with what is chosen here.
    let mut chosen = Chosen::read(state, id);
    chosen.set(what, on)?;
    chosen
        .write(state, id)
        .map_err(|e| format!("{}: {e}", layout::settings(state, id).display()))
}

/// The words after a distribution in `dsl port`. Without a host's port it stays what it was.
fn port_words(
    port: &str,
    on: &str,
    host_port: Option<&str>,
) -> Result<(u32, bool, Option<u32>), String> {
    let number = |word: &str| {
        let number = word.parse().ok().filter(|port| (1..=65535).contains(port));
        number.ok_or_else(|| format!("a port is a number from 1 to 65535, not {word}"))
    };
    let open = ports::on_or_off(on).ok_or_else(|| format!("a port is on or off, not {on}"))?;
    Ok((number(port)?, open, host_port.map(number).transpose()?))
}

fn list_ports(state: &Path, id: &str) -> Result<(), String> {
    check_installed(state, id)?;
    for port in settings::ports_of(state, id)? {
        let on = if port.open { "on " } else { "off" };
        let at = if port.host_port == port.port {
            String::new()
        } else {
            format!(" at {}", port.host_port)
        };
        let taken = if port.taken {
            ", which another program has"
        } else {
            ""
        };
        println!("{on} {:<5}{at}{taken} {}", port.port, port.name);
    }
    Ok(())
}

fn set_port(
    state: &Path,
    id: &str,
    port: u32,
    open: bool,
    host_port: Option<u32>,
) -> Result<(), String> {
    check_installed(state, id)?;
    let kept = || {
        let chosen = ports::read(state, &[id.to_owned()]);
        let host_port = chosen.get(id, port as u16)?.host_port?;
        Some(u32::from(host_port))
    };
    let set = SetGuestPort {
        owner: id.to_owned(),
        port,
        open,
        host_port: host_port.or_else(kept).unwrap_or(0),
    };
    match Service::connect(state)? {
        Some(mut service) => service.set_port(set),
        // DSL does not run: it starts with what is chosen here.
        None => ports::keep(state, &set),
    }
}

fn start(state: &Path) -> Result<(), String> {
    let mut service = starting::ensure(state, None)?;
    let now = service.watch(|now| now.state != SessionState::Starting)?;
    match now.filter(|now| now.state != SessionState::Stopped) {
        Some(now) if now.problem.is_empty() => Ok(()),
        Some(now) => Err(now.problem),
        None => Err(starting::last_end(state)),
    }
}

fn stop(state: &Path) -> Result<(), String> {
    if !state.is_dir() {
        return Ok(());
    }
    // A service that is just starting takes no connection yet, and would run on: whoever starts
    // it holds this until it does.
    let starting = layout::starting(state);
    let alone = Lock::wait(&starting).map_err(|why| format!("{}: {why}", starting.display()))?;
    if let Some(mut service) = Service::connect(state)? {
        service.stop()?;
        // It closes the connection as it ends.
        service.watch(|_| false)?;
    }
    drop(alone);
    // What the service leaves for its last act is done once another could start.
    Running::wait(state)
        .map(drop)
        .map_err(|why| format!("{}: {why}", state.display()))
}

fn status(state: &Path) -> Result<(), String> {
    let now = match Service::connect(state)? {
        Some(mut service) => service.status()?,
        None => None,
    };
    let (word, more) = match now {
        Some(now) => {
            let word = match now.state {
                SessionState::Starting => "starting",
                SessionState::Stopping => "stopping",
                SessionState::Stopped => "stopped",
                _ => "running",
            };
            (word, [now.problem, now.reason].concat())
        }
        None => ("stopped", starting::last_end(state)),
    };
    println!("{word}");
    if !more.is_empty() {
        println!("{more}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    use dsl_host_core::layout;
    use dsl_host_core::lock::Lock;
    use dsl_host_core::running::Running;

    use super::{port_words, shell_words, stop};

    #[test]
    fn lfr1_stop_also_ends_a_service_that_is_just_starting() {
        let state = std::env::temp_dir().join(format!("dsl-stop-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        // What another `dsl` does: it holds this until the service it starts takes requests.
        let starting = Lock::wait(&layout::starting(&state)).unwrap();
        let ended = AtomicBool::new(false);
        let (says, asked) = mpsc::channel();
        std::thread::scope(|scope| {
            let stopping = scope.spawn(|| {
                says.send(()).unwrap();
                stop(&state).map(|()| ended.load(Ordering::SeqCst))
            });
            asked.recv().unwrap();
            let service = Running::wait(&state).unwrap();
            drop(starting);
            ended.store(true, Ordering::SeqCst);
            drop(service);
            assert_eq!(
                stopping.join().unwrap(),
                Ok(true),
                "stop did not wait for the service"
            );
        });
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn lfr1_stop_without_any_state_has_nothing_to_do() {
        let state = std::env::temp_dir().join(format!("dsl-none-{}", std::process::id()));
        assert_eq!(stop(&state), Ok(()));
        assert!(!state.exists());
    }

    #[test]
    fn l_fr20_the_command_opens_closes_and_moves_a_port() {
        assert_eq!(port_words("80", "off", None), Ok((80, false, None)));
        assert_eq!(
            port_words("80", "on", Some("8080")),
            Ok((80, true, Some(8080)))
        );
        for (port, on, host_port) in [
            ("0", "on", None),
            ("65536", "on", None),
            ("80", "open", None),
            ("80", "on", Some("0")),
        ] {
            assert!(port_words(port, on, host_port).is_err());
        }
    }

    #[test]
    fn lfr12_cd_and_the_command_are_told_apart() {
        assert_eq!(shell_words(&[]), Some((None, None)));
        assert_eq!(shell_words(&["--cd", "~"]), Some((Some("~"), None)));
        let command: &[&str] = &["pwd", "--cd"];
        assert_eq!(
            shell_words(&["--cd", "/srv", "--", "pwd", "--cd"]),
            Some((Some("/srv"), Some(command)))
        );
        assert_eq!(shell_words(&["--cd"]), None);
        assert_eq!(shell_words(&["--"]), None);
        assert_eq!(shell_words(&["pwd"]), None);
    }
}
