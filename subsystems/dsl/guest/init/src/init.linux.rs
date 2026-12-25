//! The first process of DSL's guest: one loop that waits for the distributions and for the host.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use dsl_base_protocol::types::{DistributionEnded, DistributionUp, ShellNotOpened};
use dsl_base_protocol::{decode, local_hello, send, Body, LINK};
use dsl_integration::watch;
use dsx_transport::{host_link, Connection, TransportError};

use crate::distribution::{self, Distribution};
use crate::jobs;
use crate::programs::{self, Programs};
use crate::shell;
use crate::sys::{self, fail};
use crate::units;

/// The signal at which systemd, as the first process of a container, powers off: `SIGRTMIN+4` as
/// the distribution's C library counts (glibc, whose first is 34). The one this program is linked
/// with counts from 35, where the same words would ask for a reboot.
const SYSTEMD_POWER_OFF: libc::c_int = 34 + 4;

/// The words of the kernel's command line that DSL reads.
#[derive(Default)]
struct CommandLine {
    distributions: Vec<String>,
    /// Whether to say what runs in a distribution once it is up (`dsl.report`), for tests.
    report: bool,
}

impl CommandLine {
    fn read() -> Self {
        let mut line = CommandLine::default();
        let text = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
        for word in text.split_whitespace() {
            if let Some(ids) = word.strip_prefix("dsl.distros=") {
                line.distributions = ids
                    .split(',')
                    .filter(|id| !id.is_empty() && !id.contains('/') && *id != "." && *id != "..")
                    .map(str::to_owned)
                    .collect();
            } else if word == "dsl.report" {
                line.report = true;
            }
        }
        line
    }
}

/// A distribution that runs.
struct Running {
    id: String,
    /// Where its systemd says that it is up.
    notify: UnixDatagram,
    up: bool,
    /// Where it asks for programs of the host's.
    programs: Option<Programs>,
}

/// DSL's service on the host, as long as it listens.
struct Host(Option<(Box<dyn Connection>, OwnedFd)>);

impl Host {
    /// Tells the service that the guest runs. Without it the distributions run all the same.
    fn reach() -> Host {
        let link = host_link::link(LINK).and_then(|link| {
            link.map(|link| {
                let waits = link.try_clone()?;
                Ok((host_link::framed(link), waits))
            })
            .transpose()
        });
        let mut host = Host(link.unwrap_or_else(|error| {
            eprintln!("dsl-init: the host's service: {error}");
            None
        }));
        let build = concat!("dsl-init ", env!("CARGO_PKG_VERSION"));
        host.tell(Body::Hello(local_hello(build)));
        host
    }

    fn tell(&mut self, body: Body) {
        let Some((connection, _)) = &mut self.0 else {
            return;
        };
        if let Err(error) = send(&mut **connection, body) {
            eprintln!("dsl-init: the host's service: {error}");
            self.0 = None;
        }
    }

    /// What is waited for until the service says something.
    fn fd(&self) -> libc::c_int {
        self.0.as_ref().map_or(-1, |(_, waits)| waits.as_raw_fd())
    }

    /// What the service said since it was asked last.
    fn asked(&mut self) -> Vec<Body> {
        let mut asked = Vec::new();
        while let Some((connection, _)) = &mut self.0 {
            match connection.recv(Some(Duration::ZERO)) {
                Ok(frame) => match decode(&frame) {
                    Ok(body) => asked.push(body),
                    Err(error) => eprintln!("dsl-init: the host's service: {error}"),
                },
                Err(TransportError::Timeout) => break,
                // It is gone. The distributions run until the power button.
                Err(_) => self.0 = None,
            }
        }
        asked
    }

    fn no_shell(&mut self, shell: u64, failure: String) {
        self.tell(Body::ShellNotOpened(ShellNotOpened { shell, failure }));
    }

    /// The distribution `id` ended, with `failure` when it was not asked to.
    fn ended(&mut self, id: &str, failure: String) {
        if !failure.is_empty() {
            eprintln!("dsl-init: {id} {failure}");
        }
        let id = id.to_owned();
        self.tell(Body::DistributionEnded(DistributionEnded { id, failure }));
    }
}

/// Asks for the jobs whose time has come and passed by `late` in every distribution that runs, and
/// gives when the next one's has.
fn ask_for_jobs(running: &BTreeMap<libc::pid_t, Running>, late: Duration) -> Option<Instant> {
    let places: Vec<_> = (running.values())
        .map(|one| Distribution::jobs(&one.id))
        .collect();
    jobs::ask(&places, SystemTime::now(), late).map(|left| Instant::now() + left)
}

/// What the kernel runs as `/sbin/poweroff` when the host presses the power button: the first
/// process is told, and stops the distributions.
pub fn power_off() -> ! {
    // SAFETY: a signal to the guest's first process, which waits for it.
    let sent = unsafe { libc::kill(1, libc::SIGTERM) };
    std::process::exit(i32::from(sent != 0));
}

pub fn main() -> ! {
    if std::process::id() != 1 {
        eprintln!("dsl-init is the guest's first process, and runs only as that");
        std::process::exit(1);
    }
    let end = run();
    if let Err(error) = &end {
        eprintln!("dsl-init: {error}");
    }
    // SAFETY: nothing of the guest runs any more, or nothing can.
    unsafe {
        libc::sync();
        libc::reboot(libc::RB_POWER_OFF);
    }
    std::process::exit(1);
}

fn run() -> io::Result<()> {
    let quiet = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
    sys::mount("proc", Path::new("/proc"), "proc", quiet, "")?;
    sys::mount("sysfs", Path::new("/sys"), "sysfs", quiet, "")?;
    sys::mount(
        "devtmpfs",
        Path::new("/dev"),
        "devtmpfs",
        libc::MS_NOSUID,
        "",
    )?;
    let cgroups = Path::new("/sys/fs/cgroup");
    sys::mount("cgroup2", cgroups, "cgroup2", quiet, "nsdelegate")?;
    distribution::share_controllers(cgroups)?;

    let mut host = Host::reach();
    let line = CommandLine::read();
    // Blocked before the first child, so none of its ends is missed.
    let signals = sys::Signals::block(&[libc::SIGCHLD, libc::SIGTERM])?;
    if crate::parts::host_has_programs() {
        programs::register();
    }
    let mut running: BTreeMap<libc::pid_t, Running> = BTreeMap::new();
    let mut integrated = Vec::new();
    for id in &line.distributions {
        let started = Distribution {
            id,
            others: &line.distributions,
            shown: line.report,
        }
        .start(&signals);
        match started {
            Ok(started) => {
                // Tells the host its apps, and has the host's folders come and go.
                integrated.push(watch::Distribution {
                    id: id.clone(),
                    root: Distribution::root(id),
                    systemd: started.systemd,
                    shares: Arc::new(started.shares),
                });
                running.insert(
                    started.systemd,
                    Running {
                        id: id.clone(),
                        notify: started.notify,
                        up: false,
                        programs: started.programs,
                    },
                );
            }
            Err(error) => host.ended(id, format!("cannot start: {error}")),
        }
    }

    ask_for_jobs(&running, jobs::TOO_LATE);
    // Its thread starts after the last distribution, whose first process is a bare copy of this one.
    if let Err(error) = watch::start(integrated) {
        eprintln!("dsl-init: the host is not told of any app: {error}");
    }

    // The processes that open a shell, until each is in its distribution.
    let mut shells: BTreeMap<libc::pid_t, u64> = BTreeMap::new();
    // When the next job of a distribution is due, while the host is idle.
    let mut next_job: Option<Instant> = None;
    // When no distribution is left (each one's systemd stopped, as at the power button), the
    // guest powers off.
    while !running.is_empty() {
        let mut waits = vec![wait_for(signals.fd()), wait_for(host.fd())];
        waits.extend(running.values().map(|one| wait_for(one.notify.as_raw_fd())));
        let asks = |one: &Running| one.programs.as_ref().map_or(-1, Programs::fd);
        waits.extend(running.values().map(|one| wait_for(asks(one))));
        // A job that is further away than a wait can be long is looked at once more on the way. The
        // milliseconds are rounded up, or the last one would be spent awake.
        let wait = next_job.map_or(-1, |due| {
            let left = due.saturating_duration_since(Instant::now());
            let left = left.as_nanos().div_ceil(1_000_000);
            libc::c_int::try_from(left).unwrap_or(libc::c_int::MAX)
        });
        // SAFETY: a list of this length, which outlives the call.
        if unsafe { libc::poll(waits.as_mut_ptr(), waits.len() as libc::nfds_t, wait) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(fail("waiting"));
        }
        for ((pid, one), wait) in running.iter_mut().zip(&waits[2..]) {
            if wait.revents != 0 {
                heard(*pid, one, line.report, &mut host);
            }
        }
        for (one, wait) in running.values().zip(&waits[2 + running.len()..]) {
            let Some(programs) = one.programs.as_ref().filter(|_| wait.revents != 0) else {
                continue;
            };
            if let Err(error) = programs.answer() {
                eprintln!(
                    "dsl-init: {} runs no program of the host's: {error}",
                    one.id
                );
            }
        }
        if waits[1].revents != 0 {
            for asked in host.asked() {
                let asked = match asked {
                    Body::OpenShell(asked) => asked,
                    Body::HostIdle(host) => {
                        next_job = if host.idle {
                            ask_for_jobs(&running, Duration::ZERO)
                        } else {
                            None
                        };
                        continue;
                    }
                    Body::WindowsPrograms(said) => {
                        let own = |one: &&mut Running| one.id == said.distribution;
                        let one = running.values_mut().find(own);
                        if let Some(programs) = one.and_then(|one| one.programs.as_mut()) {
                            programs.told(&said);
                        }
                        continue;
                    }
                    _ => continue,
                };
                let up = |one: &Running| one.up && one.id == asked.distribution;
                let opened = match running.iter().find(|(_, one)| up(one)) {
                    Some((systemd, _)) => shell::open(&asked, *systemd, &signals),
                    None => Err(io::Error::other(format!(
                        "{} is not up",
                        asked.distribution
                    ))),
                };
                match opened {
                    Ok(pid) => drop(shells.insert(pid, asked.shell)),
                    Err(error) => host.no_shell(asked.shell, error.to_string()),
                }
            }
        }
        if next_job.is_some_and(|due| due <= Instant::now()) {
            next_job = ask_for_jobs(&running, Duration::ZERO);
        }
        if waits[0].revents == 0 {
            continue;
        }
        while let Some(signal) = signals.next()? {
            if signal == libc::SIGTERM {
                for pid in running.keys() {
                    // SAFETY: a signal to a child of this process.
                    unsafe { libc::kill(*pid, SYSTEMD_POWER_OFF) };
                }
            }
        }
        // One signal may stand for the ends of several children.
        while let Some((pid, status)) = sys::ended_child() {
            if let Some(shell) = shells.remove(&pid) {
                if status != 0 {
                    host.no_shell(shell, "the guest could not open a shell".to_owned());
                }
                continue;
            }
            let Some(one) = running.remove(&pid) else {
                continue;
            };
            // A distribution that powered itself off ends as if by an interrupt.
            if libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGINT {
                println!("dsl-init: {} powered off", one.id);
                host.ended(&one.id, String::new());
            } else {
                host.ended(&one.id, format!("ended by itself ({status:#x})"));
            }
        }
    }
    Ok(())
}

fn wait_for(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

/// What a distribution's systemd said: `READY=1` once everything it was told to start is up.
fn heard(pid: libc::pid_t, one: &mut Running, report: bool, host: &mut Host) {
    let mut bytes = [0; 4096];
    while let Ok(length) = one.notify.recv(&mut bytes) {
        let text = String::from_utf8_lossy(&bytes[..length]);
        if one.up || !text.lines().any(|line| line == "READY=1") {
            continue;
        }
        one.up = true;
        println!("dsl-init: {} is up", one.id);
        let id = one.id.clone();
        host.tell(Body::DistributionUp(DistributionUp { id }));
        if report {
            match distribution::processes(pid) {
                Ok(processes) => {
                    for (number, name) in processes {
                        println!("dsl-init: {} runs {number} {name}", one.id);
                    }
                    println!("dsl-init: {} said all it runs", one.id);
                }
                Err(error) => eprintln!("dsl-init: {} did not say what it runs: {error}", one.id),
            }
        }
        // What the user turned on starts now.
        let place = Distribution::root(&one.id).join(units::UP.trim_start_matches('/'));
        if let Err(error) = std::fs::write(place, "") {
            eprintln!("dsl-init: {}'s services do not start: {error}", one.id);
        }
    }
}
