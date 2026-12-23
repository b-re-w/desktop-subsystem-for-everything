//! The first process of DSL's guest: one loop that waits for the distributions and for the host.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use dsl_base_protocol::types::{DistributionEnded, DistributionUp};
use dsl_base_protocol::{decode, encode, local_hello, Body, LINK};
use dsl_integration::watch;
use dsx_transport::{host_link, Connection, FrameSender, TransportError};

use crate::distribution::{self, Distribution};
use crate::jobs::{self, Place};
use crate::sys::{self, fail};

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
}

/// DSL's service on the host, as long as it listens.
struct Host {
    /// Until [`Host::start_jobs`], whose thread hears what the service says.
    connection: Option<Box<dyn Connection>>,
    sender: Option<Box<dyn FrameSender>>,
}

impl Host {
    /// Tells the service that the guest runs. Without it the distributions run all the same.
    fn reach() -> Host {
        let connection = match host_link::link(LINK) {
            Ok(link) => link.map(host_link::framed),
            Err(error) => {
                eprintln!("dsl-init: the host's service: {error}");
                None
            }
        };
        let mut host = Host {
            sender: connection.as_ref().and_then(|link| link.try_clone_sender()),
            connection,
        };
        let build = concat!("dsl-init ", env!("CARGO_PKG_VERSION"));
        host.tell(Body::Hello(local_hello(build)));
        host
    }

    fn tell(&mut self, body: Body) {
        let Some(sender) = &mut self.sender else {
            return;
        };
        if let Err(error) = sender.send(&encode(body)) {
            eprintln!("dsl-init: the host's service: {error}");
            self.sender = None;
        }
    }

    /// Starts the thread that has the distributions' jobs start while the host is idle. No child
    /// is made after it starts.
    fn start_jobs(&mut self, places: Vec<Place>) -> io::Result<()> {
        let connection = self.connection.take();
        std::thread::Builder::new()
            .name("jobs".into())
            .spawn(move || {
                jobs::ask(&places, SystemTime::now(), jobs::TOO_LATE);
                if let Some(connection) = connection {
                    follow_host(connection, &places);
                }
            })
            .map(drop)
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

/// Has the jobs start while the host is idle, until the service is gone. The thread sleeps until
/// the host says something, and while the host is idle until the next job's time as well.
fn follow_host(mut connection: Box<dyn Connection>, places: &[Place]) {
    let mut next = None;
    loop {
        let idle = match connection.recv(next) {
            Ok(frame) => match decode(&frame) {
                Ok(Body::HostIdle(host)) => host.idle,
                _ => continue,
            },
            Err(TransportError::Timeout) => true,
            Err(_) => return,
        };
        next = if idle {
            jobs::ask(places, SystemTime::now(), Duration::ZERO)
        } else {
            None
        };
    }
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
                    },
                );
            }
            Err(error) => host.ended(id, format!("cannot start: {error}")),
        }
    }

    let places = running.values().map(|one| Distribution::jobs(&one.id));
    if let Err(error) = host.start_jobs(places.collect()) {
        eprintln!("dsl-init: no job of a distribution starts: {error}");
    }
    // On a thread of its own: no child is made after it starts.
    if let Err(error) = watch::start(integrated) {
        eprintln!("dsl-init: the host is not told of any app: {error}");
    }

    // When no distribution is left (each one's systemd stopped, as at the power button), the
    // guest powers off.
    while !running.is_empty() {
        let mut waits = vec![wait_for(signals.fd())];
        waits.extend(running.values().map(|one| wait_for(one.notify.as_raw_fd())));
        // SAFETY: a list of this length, which outlives the call.
        if unsafe { libc::poll(waits.as_mut_ptr(), waits.len() as libc::nfds_t, -1) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(fail("waiting"));
        }
        for ((pid, one), wait) in running.iter_mut().zip(&waits[1..]) {
            if wait.revents != 0 {
                heard(*pid, one, line.report, &mut host);
            }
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
            for (number, name) in distribution::processes(pid) {
                println!("dsl-init: {} runs {number} {name}", one.id);
            }
            println!("dsl-init: {} said all it runs", one.id);
        }
    }
}
